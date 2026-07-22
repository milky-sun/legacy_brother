//! Cookie jar — RFC 6265 サブセット（受理・送出・上限・永続化）。
//!
//! 契約の正準は docs/design/roadmap/06_http_state.md §5〜6。
//! 意図的逸脱（PSL 不採用・SameSite は保存のみ）も同 §6 が正準。

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use urlmin::Url;

use crate::policy::CookiePolicy;

// ---- 稼働に効く値（roadmap/06 §9） ----

/// 1 Cookie の name+value 上限（RFC 6265 §6.1 の下限要求）
pub const MAX_COOKIE_BYTES: usize = 4096;
/// 1 domain あたりの上限（RFC 6265 §6.1）
pub const MAX_COOKIES_PER_DOMAIN: usize = 50;
/// jar 全体の上限（最悪 2.4MiB＝レガシー機 heap 配慮・RFC 推奨 3000 から縮小）
pub const MAX_COOKIES_TOTAL: usize = 600;

/// SameSite 属性（保存のみ・判定には使わない——roadmap/06 §6）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    Unset,
    Lax,
    Strict,
    None,
}

impl SameSite {
    fn as_str(self) -> &'static str {
        match self {
            SameSite::Unset => "-",
            SameSite::Lax => "lax",
            SameSite::Strict => "strict",
            SameSite::None => "none",
        }
    }
    fn from_str(s: &str) -> Option<SameSite> {
        match s {
            "-" => Some(SameSite::Unset),
            "lax" => Some(SameSite::Lax),
            "strict" => Some(SameSite::Strict),
            "none" => Some(SameSite::None),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// 小文字。host_only なら受信ホストそのもの
    pub domain: String,
    pub host_only: bool,
    /// 常に '/' 始まり
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// None ＝ session cookie（永続化しない）
    pub expiry_unix: Option<u64>,
    pub created_unix: u64,
    pub last_access_unix: u64,
}

/// UI 表示用の cookie サマリ（roadmap/21 §4 の「現在の cookie 一覧」）。
/// **値は含めない**——診断ページ（about:cookies）に保管中の秘密を晒さない（計画 §1-4）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieView {
    pub domain: String,
    pub name: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// 永続でない（expiry 無し）＝プロセス終了で消える。
    pub session: bool,
}

/// Cookie jar。時刻は set_now で注入（no_std で時計を持たない——roadmap/06 §4）。
pub struct Jar {
    cookies: Vec<Cookie>,
    now_unix: u64,
    dirty: bool,
    /// per-host cookie ポリシー（roadmap/21 §4）。Allow（既定）は載せない。
    /// enforce は `header_for`/`store_from` の前段。永続は cookie blob とは別キー
    /// （`crate::COOKIE_POLICY_KEY`・orchestration は lib.rs＝cookie.rs は StateStore 非依存）。
    policies: BTreeMap<String, CookiePolicy>,
    /// policy テーブルの永続 dirty（cookie 本体の `dirty` とは独立）。
    policy_dirty: bool,
}

impl Default for Jar {
    fn default() -> Self {
        Self::new()
    }
}

impl Jar {
    pub fn new() -> Jar {
        Jar {
            cookies: Vec::new(),
            now_unix: 0,
            dirty: false,
            policies: BTreeMap::new(),
            policy_dirty: false,
        }
    }

    /// fetch 前に呼ぶ（失効フィルタ・Max-Age 変換・last_access の基準時刻）
    pub fn set_now(&mut self, now_unix: u64) {
        self.now_unix = now_unix;
    }

    /// 永続化が必要な変更があったか（書き出したら clear_dirty）
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    // ---- per-host cookie ポリシー（roadmap/21 §4・EgressGuard と対称） ----

    /// host のポリシー（未設定＝既定 Allow）。
    pub fn policy_for(&self, host: &str) -> CookiePolicy {
        self.policies.get(host).copied().unwrap_or_default()
    }

    /// host のポリシーを設定（Allow はエントリ削除＝既定へ戻す）。policy_dirty を立てる。
    pub fn set_policy(&mut self, host: &str, policy: CookiePolicy) {
        match policy {
            CookiePolicy::Allow => {
                self.policies.remove(host);
            }
            _ => {
                self.policies.insert(host.to_string(), policy);
            }
        }
        self.policy_dirty = true;
    }

    /// policy テーブルに永続すべき変更があるか（cookie 本体の dirty とは独立）。
    pub fn is_policy_dirty(&self) -> bool {
        self.policy_dirty
    }
    pub fn clear_policy_dirty(&mut self) {
        self.policy_dirty = false;
    }

    /// policy テーブルを `host\ttoken` 行へ直列化（Allow=既定は書かない・egress blob 同型）。
    /// host は tab/改行を含まない（urlmin が保証）ため escape 不要（egress と同基準）。
    pub fn serialize_policies(&self) -> Vec<u8> {
        let mut out = String::new();
        for (host, p) in &self.policies {
            if *p == CookiePolicy::Allow {
                continue;
            }
            out.push_str(host);
            out.push('\t');
            out.push_str(p.token());
            out.push('\n');
        }
        out.into_bytes()
    }

    /// `host\ttoken` blob から policy テーブルを復元（破損行・未知トークンは skip）。
    pub fn load_policies(&mut self, blob: &[u8]) {
        let Ok(text) = core::str::from_utf8(blob) else {
            return;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((host, tok)) = line.split_once('\t') {
                if let Some(p) = CookiePolicy::from_token(tok) {
                    // Allow は既定ゆえ載せない（Deny/SessionOnly のみ保持）
                    if p != CookiePolicy::Allow {
                        self.policies.insert(host.to_string(), p);
                    }
                }
            }
        }
        self.policy_dirty = false; // 復元は変更でない
    }

    /// UI 用の非既定ポリシー一覧（host, policy）を安定順（BTreeMap 順）で返す。
    pub fn policy_list(&self) -> Vec<(String, CookiePolicy)> {
        self.policies
            .iter()
            .map(|(h, p)| (h.clone(), *p))
            .collect()
    }

    /// UI 用の保管 cookie サマリ（値は含めない——計画 §1-4）。
    pub fn views(&self) -> Vec<CookieView> {
        self.cookies
            .iter()
            .map(|c| CookieView {
                domain: c.domain.clone(),
                name: c.name.clone(),
                path: c.path.clone(),
                secure: c.secure,
                http_only: c.http_only,
                session: c.expiry_unix.is_none(),
            })
            .collect()
    }

    /// Set-Cookie 1 本の受理（RFC 6265 §5.2〜5.3 サブセット）。
    /// 拒否は黙って無視（寛容——ブラウザは不正 Cookie で落ちない）。
    pub fn store_from(&mut self, url: &Url, set_cookie: &str) {
        // per-host ポリシー gate（roadmap/21 §4）: Deny は受理しない（no-op）。
        let policy = self.policy_for(&url.host);
        if policy == CookiePolicy::Deny {
            return;
        }
        let Some(mut parsed) = parse_set_cookie(set_cookie, url, self.now_unix) else {
            return;
        };
        // SessionOnly: 永続 cookie を session へ降格（プロセス終了で消える）。
        // **将来失効ぶんだけ** None 化する——削除指示（過去 expiry / Max-Age<=0）を
        // 誤って生存させないため（`expired_now` 判定より前に降格させない）。
        if policy == CookiePolicy::SessionOnly
            && matches!(parsed.expiry_unix, Some(e) if e > self.now_unix)
        {
            parsed.expiry_unix = None;
        }
        // Secure 属性付きは https 応答からのみ受理（平文からの注入・上書き防止）
        if parsed.secure && url.scheme != "https" {
            return;
        }
        // 逆方向の保護: 平文（非 https）からは既存 Secure Cookie を
        // 上書き・削除できない（RFC 6265bis の secure 保護。session fixation 防止）
        if url.scheme != "https"
            && self.cookies.iter().any(|c| {
                c.secure
                    && c.domain == parsed.domain
                    && c.path == parsed.path
                    && c.name == parsed.name
            })
        {
            return;
        }
        // 同一 (domain, path, name) の既存を除去（上書き・削除指示の両方）
        let existed = self.cookies.len();
        self.cookies.retain(|c| {
            !(c.domain == parsed.domain && c.path == parsed.path && c.name == parsed.name)
        });
        let removed = existed != self.cookies.len();
        // 失効指示（過去 Expires / Max-Age<=0）は削除のみ
        let expired_now = matches!(parsed.expiry_unix, Some(e) if e <= self.now_unix);
        if !expired_now {
            self.cookies.push(parsed);
        }
        if removed || !expired_now {
            self.dirty = true;
        }
        self.enforce_limits();
    }

    /// この URL へ送る Cookie ヘッダ値（RFC 6265 §5.4）。送出分の last_access を更新。
    pub fn header_for(&mut self, url: &Url) -> Option<String> {
        // per-host ポリシー gate（roadmap/21 §4）: Deny は送出しない。
        // SessionOnly/Allow は送出制限なし（差は store 時の永続だけ）。
        if self.policy_for(&url.host) == CookiePolicy::Deny {
            return None;
        }
        let now = self.now_unix;
        let secure_ok = url.scheme == "https";
        let mut matched: Vec<&mut Cookie> = self
            .cookies
            .iter_mut()
            .filter(|c| {
                !matches!(c.expiry_unix, Some(e) if e <= now)
                    && (!c.secure || secure_ok)
                    && domain_match_cookie(c, &url.host)
                    && path_match(&url.path, &c.path)
            })
            .collect();
        if matched.is_empty() {
            return None;
        }
        // path 長の降順 → 作成時刻の昇順
        matched.sort_by(|a, b| {
            b.path
                .len()
                .cmp(&a.path.len())
                .then(a.created_unix.cmp(&b.created_unix))
        });
        let mut out = String::new();
        for c in matched.iter_mut() {
            if !out.is_empty() {
                out.push_str("; ");
            }
            out.push_str(&c.name);
            out.push('=');
            out.push_str(&c.value);
            c.last_access_unix = now;
        }
        Some(out)
    }

    /// 上限の強制: 失効 purge → domain 内 LRU → 全体 LRU（roadmap/06 §5）
    fn enforce_limits(&mut self) {
        let now = self.now_unix;
        let before = self.cookies.len();
        self.cookies
            .retain(|c| !matches!(c.expiry_unix, Some(e) if e <= now));
        if self.cookies.len() != before {
            self.dirty = true;
        }
        // domain ごとの超過を LRU で削る
        loop {
            let over: Option<String> = {
                let mut counts: Vec<(&str, usize)> = Vec::new();
                for c in &self.cookies {
                    match counts.iter_mut().find(|(d, _)| *d == c.domain.as_str()) {
                        Some((_, n)) => *n += 1,
                        None => counts.push((c.domain.as_str(), 1)),
                    }
                }
                counts
                    .iter()
                    .find(|(_, n)| *n > MAX_COOKIES_PER_DOMAIN)
                    .map(|(d, _)| d.to_string())
            };
            match over {
                Some(domain) => self.evict_lru(Some(&domain)),
                None => break,
            }
        }
        while self.cookies.len() > MAX_COOKIES_TOTAL {
            self.evict_lru(None);
        }
    }

    fn evict_lru(&mut self, domain: Option<&str>) {
        let victim = self
            .cookies
            .iter()
            .enumerate()
            .filter(|(_, c)| domain.is_none_or(|d| c.domain == d))
            .min_by_key(|(_, c)| c.last_access_unix)
            .map(|(i, _)| i);
        if let Some(i) = victim {
            self.cookies.remove(i);
            self.dirty = true;
        }
    }

    /// 永続 Cookie のみを v1 TSV へ（session cookie は書かない——roadmap/06 §5）
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = String::from("v1\n");
        for c in &self.cookies {
            let Some(expiry) = c.expiry_unix else { continue };
            if expiry <= self.now_unix {
                continue;
            }
            // name・value は最後の 2 フィールド（TSV 11 列——roadmap/06 §5）
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape(&c.domain),
                u8::from(c.host_only),
                escape(&c.path),
                u8::from(c.secure),
                u8::from(c.http_only),
                c.same_site.as_str(),
                expiry,
                c.created_unix,
                c.last_access_unix,
                escape(&c.name),
                escape(&c.value),
            ));
        }
        out.into_bytes()
    }

    /// v1 TSV から復元。破損行・失効分は捨てて継続（起動不能にしない）。
    pub fn deserialize(data: &[u8], now_unix: u64) -> Jar {
        let mut jar = Jar::new();
        jar.now_unix = now_unix;
        let Ok(text) = core::str::from_utf8(data) else {
            return jar;
        };
        let mut lines = text.lines();
        if lines.next() != Some("v1") {
            return jar;
        }
        for line in lines {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 11 {
                continue;
            }
            let (Some(domain), Some(path), Some(name), Some(value)) =
                (unescape(f[0]), unescape(f[2]), unescape(f[9]), unescape(f[10]))
            else {
                continue;
            };
            let (Some(host_only), Some(secure), Some(http_only)) =
                (parse_bool(f[1]), parse_bool(f[3]), parse_bool(f[4]))
            else {
                continue;
            };
            let Some(same_site) = SameSite::from_str(f[5]) else {
                continue;
            };
            let (Ok(expiry), Ok(created), Ok(last_access)) =
                (f[6].parse::<u64>(), f[7].parse::<u64>(), f[8].parse::<u64>())
            else {
                continue;
            };
            if expiry <= now_unix || name.is_empty() {
                continue;
            }
            jar.cookies.push(Cookie {
                name,
                value,
                domain,
                host_only,
                path,
                secure,
                http_only,
                same_site,
                expiry_unix: Some(expiry),
                created_unix: created,
                last_access_unix: last_access,
            });
        }
        jar.enforce_limits();
        jar.dirty = false; // 復元は変更でない
        jar
    }
}

impl httpmin::CookieJar for Jar {
    fn cookie_header(&mut self, url: &Url) -> Option<String> {
        self.header_for(url)
    }
    fn store(&mut self, url: &Url, set_cookie_value: &str) {
        self.store_from(url, set_cookie_value);
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

// ---- Set-Cookie の parse（RFC 6265 §5.2） ----

fn parse_set_cookie(s: &str, url: &Url, now: u64) -> Option<Cookie> {
    let mut parts = s.split(';');
    let pair = parts.next()?;
    let eq = pair.find('=')?;
    let name = pair[..eq].trim();
    let value = pair[eq + 1..].trim();
    if name.is_empty() || name.len() + value.len() > MAX_COOKIE_BYTES {
        return None;
    }
    // 制御文字は name/value とも拒否（wire も永続化書式も壊さない）
    if !ctl_free(name) || !ctl_free(value) {
        return None;
    }

    let mut domain: Option<String> = None;
    let mut path: Option<String> = None;
    let mut secure = false;
    let mut http_only = false;
    let mut same_site = SameSite::Unset;
    let mut expires: Option<u64> = None;
    let mut max_age: Option<i64> = None;

    for attr in parts {
        let (an, av) = match attr.find('=') {
            Some(i) => (attr[..i].trim(), attr[i + 1..].trim()),
            None => (attr.trim(), ""),
        };
        if an.eq_ignore_ascii_case("expires") {
            expires = parse_cookie_date(av);
        } else if an.eq_ignore_ascii_case("max-age") {
            if !av.is_empty()
                && av
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| b.is_ascii_digit() || (i == 0 && b == b'-'))
            {
                max_age = av.parse::<i64>().ok();
            }
        } else if an.eq_ignore_ascii_case("domain") {
            let d = av.strip_prefix('.').unwrap_or(av).to_ascii_lowercase();
            if !d.is_empty() {
                domain = Some(d);
            }
        } else if an.eq_ignore_ascii_case("path") {
            if av.starts_with('/') && ctl_free(av) {
                path = Some(String::from(av));
            }
        } else if an.eq_ignore_ascii_case("secure") {
            secure = true;
        } else if an.eq_ignore_ascii_case("httponly") {
            http_only = true;
        } else if an.eq_ignore_ascii_case("samesite") {
            same_site = match av.to_ascii_lowercase().as_str() {
                "lax" => SameSite::Lax,
                "strict" => SameSite::Strict,
                "none" => SameSite::None,
                _ => SameSite::Unset,
            };
        }
    }

    // Domain 属性の受理判定（roadmap/06 §5）
    let (domain, host_only) = match domain {
        Some(d) => {
            if !domain_match(&url.host, &d) {
                return None; // 受信ホストと domain-match しない指定は Cookie ごと拒否
            }
            // TLD 直指定ガード（ドット無し・ホスト自身とも不一致）＋ IP は完全一致のみ
            if (!d.contains('.') && d != url.host) || (is_ip(&url.host) && d != url.host) {
                return None;
            }
            (d, false)
        }
        None => (url.host.clone(), true),
    };

    // Max-Age が Expires より優先（RFC 6265 §5.3）
    let expiry_unix = match max_age {
        Some(secs) if secs <= 0 => Some(0), // 即失効＝削除指示
        Some(secs) => Some(now.saturating_add(secs as u64)),
        None => expires,
    };

    Some(Cookie {
        name: String::from(name),
        value: String::from(value),
        domain,
        host_only,
        path: path.unwrap_or_else(|| default_path(&url.path)),
        secure,
        http_only,
        same_site,
        expiry_unix,
        created_unix: now,
        last_access_unix: now,
    })
}

fn ctl_free(s: &str) -> bool {
    s.bytes().all(|b| b >= 0x20 && b != 0x7f)
}

/// default-path（RFC 6265 §5.1.4）: 最右 '/' までを取る。'/' が先頭のみなら "/"
fn default_path(uri_path: &str) -> String {
    if !uri_path.starts_with('/') {
        return String::from("/");
    }
    match uri_path.rfind('/') {
        Some(0) | None => String::from("/"),
        Some(i) => String::from(&uri_path[..i]),
    }
}

/// domain-match（RFC 6265 §5.1.3）。host は小文字前提（urlmin が保証）
fn domain_match(host: &str, domain: &str) -> bool {
    if host == domain {
        return true;
    }
    if is_ip(host) {
        return false;
    }
    host.len() > domain.len()
        && host.ends_with(domain)
        && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
}

fn domain_match_cookie(c: &Cookie, host: &str) -> bool {
    if c.host_only {
        host == c.domain
    } else {
        domain_match(host, &c.domain)
    }
}

/// path-match（RFC 6265 §5.1.4）
fn path_match(req_path: &str, cookie_path: &str) -> bool {
    if req_path == cookie_path {
        return true;
    }
    req_path.starts_with(cookie_path)
        && (cookie_path.ends_with('/')
            || req_path.as_bytes().get(cookie_path.len()) == Some(&b'/'))
}

/// IPv4 dotted-quad か（IPv6 ブラケットは urlmin 非対応——roadmap/02 注記）
fn is_ip(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

// ---- cookie-date の parse（RFC 6265 §5.1.1 のトークン走査。IMF-fixdate／
//      rfc850／asctime を同じアルゴリズムで拾う） ----

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

pub(crate) fn parse_cookie_date(s: &str) -> Option<u64> {
    let mut time: Option<(u32, u32, u32)> = None;
    let mut day: Option<u32> = None;
    let mut month: Option<u32> = None;
    let mut year: Option<i64> = None;

    // delimiter＝英数字と ':' 以外（RFC 6265 の date-token 分割）
    for token in s.split(|c: char| !c.is_ascii_alphanumeric() && c != ':') {
        if token.is_empty() {
            continue;
        }
        if time.is_none() {
            if let Some(t) = parse_time_token(token) {
                time = Some(t);
                continue;
            }
        }
        if day.is_none() && token.len() <= 2 && token.bytes().all(|b| b.is_ascii_digit()) {
            day = token.parse().ok();
            continue;
        }
        if month.is_none() && token.len() >= 3 {
            let pre = token[..3].to_ascii_lowercase();
            if let Some(m) = MONTHS.iter().position(|x| *x == pre) {
                month = Some(m as u32 + 1);
                continue;
            }
        }
        if year.is_none() && token.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(mut y) = token.parse::<i64>() {
                // 2 桁年の補正（RFC 6265 §5.1.1）
                if token.len() == 2 {
                    y += if y >= 70 { 1900 } else { 2000 };
                }
                year = Some(y);
            }
        }
    }

    let (h, mi, sec) = time?;
    let (day, month, year) = (day?, month?, year?);
    // 年は 1601..=9999 に制限（RFC の下限＋巨大年による乗算オーバーフロー防止。
    // DEVELOPMENT §4: サーバ制御値で panic/wrap しない）
    if !(1..=31).contains(&day) || !(1601..=9999).contains(&year) || h > 23 || mi > 59 || sec > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86400 + u64::from(h) * 3600 + u64::from(mi) * 60 + u64::from(sec))
}

fn parse_time_token(token: &str) -> Option<(u32, u32, u32)> {
    let mut it = token.split(':');
    let h = parse_1or2(it.next()?)?;
    let m = parse_1or2(it.next()?)?;
    let s = parse_1or2(it.next()?)?;
    if it.next().is_some() {
        return None;
    }
    Some((h, m, s))
}

fn parse_1or2(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// 1970-01-01 からの日数（Howard Hinnant の days_from_civil・うるう年込み）
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400; // [0, 399]
    let mp = i64::from((m + 9) % 12); // Mar=0
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

// ---- 永続化書式の escape（TAB/CR/LF/% を %XX に） ----

pub(crate) fn escape(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'\t' | b'\r' | b'\n' | b'%' => {
                bytes.push(b'%');
                bytes.push(HEX[usize::from(b >> 4)]);
                bytes.push(HEX[usize::from(b & 0xf)]);
            }
            _ => bytes.push(b),
        }
    }
    // 入力は UTF-8・escape 対象は ASCII のみ→常に有効 UTF-8
    String::from_utf8(bytes).unwrap_or_default()
}

pub(crate) fn unescape(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(core::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
