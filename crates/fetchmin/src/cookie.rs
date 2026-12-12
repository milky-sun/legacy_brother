//! Cookie jar — RFC 6265 サブセット（受理・送出・上限・永続化）。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §5.4〜5.5。
//! 意図的逸脱（PSL 不採用・SameSite は保存のみ）も同 §6 が正準。

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use storemin::{escape_field, unescape_field};
use urlmin::Url;

use crate::policy::{is_ip, CookiePolicy};

// ---- 稼働に効く値（architecture/02 §5.8） ----

/// 1 Cookie の name+value 上限（RFC 6265 §6.1 の下限要求）
pub const MAX_COOKIE_BYTES: usize = 4096;
/// 1 domain あたりの上限（RFC 6265 §6.1）
pub const MAX_COOKIES_PER_DOMAIN: usize = 50;
/// jar 全体の上限（最悪 2.4MiB＝レガシー機 heap 配慮・RFC 推奨 3000 から縮小）
pub const MAX_COOKIES_TOTAL: usize = 600;

/// SameSite 属性（RFC 6265bis §4.1.2.7・§5.7・§5.8.3。2026-12-12 から送出と受け取りの判定に
/// 使う＝architecture/02 §6.6）。`Unset` は属性が無い・未知の値＝RFC の "Default"（Lax 相当で扱う）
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

/// UI 表示用の cookie サマリ（architecture/02 §6.2 の「現在の cookie 一覧」）。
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
    /// 利用者が「送らない」を選んだ（[`Jar::set_withheld`]）。保管と更新は続く
    pub withheld: bool,
    /// 今 Jar に保管している。false は「送らない」の選択だけが残っている行（path・フラグは意味を持たない）
    pub stored: bool,
}

/// Cookie jar。時刻は set_now で注入（no_std で時計を持たない——architecture/02 §5.3）。
pub struct Jar {
    cookies: Vec<Cookie>,
    now_unix: u64,
    dirty: bool,
    /// per-host cookie ポリシー（architecture/02 §6.2）。Allow（既定）は載せない。
    /// enforce は `header_for`/`store_from` の前段。永続は cookie blob とは別キー
    /// （`crate::COOKIE_POLICY_KEY`・orchestration は lib.rs＝cookie.rs は StateStore 非依存）。
    policies: BTreeMap<String, CookiePolicy>,
    /// policy テーブルの永続 dirty（cookie 本体の `dirty` とは独立）。
    policy_dirty: bool,
    /// 利用者が送らないと選んだ Cookie（domain, name）。どの要求にも付けない（保管・更新は続ける）。
    /// 永続は policy の blob の `!withhold` 行（2026-12-12・T-38・user の裁定 2026-12-12「利用者が送る Cookie を選べる」）
    withheld: BTreeSet<(String, String)>,
}

/// policy の blob で、送らない Cookie の行の頭。policy の行は host で始まり tab では始まらないので
/// 混ざらない（host `!withhold` もあり得るので `!` だけでは足りない）。古い版は行を trim してから
/// 読むので、host `!withhold`・未知の token として読み飛ばす（ただし古い版で policy を変えると blob を
/// 書き直し、送らない選択は消える＝architecture/02 §6.2）
const WITHHOLD_LINE: &str = "\t!withhold";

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
            withheld: BTreeSet::new(),
        }
    }

    /// Cookie（domain, name）を送るか送らないかを選ぶ。送らない Cookie も保管と更新は続ける
    /// （戻せば次の要求から付く）。tab・改行を含む名前は永続の行を壊すので受け付けない
    pub fn set_withheld(&mut self, domain: &str, name: &str, withheld: bool) {
        if domain.contains(['\t', '\n', '\r']) || name.contains(['\t', '\n', '\r']) {
            return;
        }
        let key = (domain.to_string(), name.to_string());
        let changed = if withheld { self.withheld.insert(key) } else { self.withheld.remove(&key) };
        if changed {
            self.policy_dirty = true;
        }
    }

    /// 送らないと選んだ Cookie か
    pub fn is_withheld(&self, domain: &str, name: &str) -> bool {
        self.withheld.contains(&(domain.to_string(), name.to_string()))
    }

    /// `Cookie:` の値（`a=1; b=2`）から、`host` への要求で送らないと選んだ名前を外す（再送＝
    /// `fetch_spec` の hop 0 は記録した時点の写しなので、Jar を通らない）。全部外れたら None
    /// 通常の取得と同じ選択にするため、同じ名前・値で、送らないにしていない Cookie を `host` へ送る
    /// なら残す（`a.e.com` の host-only の `sid` は、`e.com` の `sid` を送らないにしても送る）。
    /// 分からないときは外す（安全側）
    pub fn drop_withheld(&self, host: &str, header: &str) -> Option<String> {
        let kept: Vec<&str> = header
            .split(';')
            .map(str::trim)
            .filter(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                let sent_normally = self.cookies.iter().any(|c| {
                    c.name == name
                        && c.value == value
                        && domain_match_cookie(c, host)
                        && !self.withheld.contains(&(c.domain.clone(), c.name.clone()))
                });
                sent_normally || !self.withheld.iter().any(|(d, n)| n == name && (host == d || domain_match(host, d)))
            })
            .filter(|pair| !pair.is_empty())
            .collect();
        (!kept.is_empty()).then(|| kept.join("; "))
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

    // ---- per-host cookie ポリシー（architecture/02 §6.2・EgressGuard と対称） ----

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
        for (domain, name) in &self.withheld {
            out.push_str(WITHHOLD_LINE);
            out.push('\t');
            out.push_str(domain);
            out.push('\t');
            out.push_str(name);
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
            if let Some(rest) = line.strip_prefix(WITHHOLD_LINE).and_then(|r| r.strip_prefix('\t')) {
                if let Some((domain, name)) = rest.split_once('\t') {
                    self.withheld.insert((domain.to_string(), name.to_string()));
                }
                continue;
            }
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
                withheld: self.withheld.contains(&(c.domain.clone(), c.name.clone())),
                stored: true,
            })
            // 送らないと選んだが今は保管していない Cookie（session の Cookie が再起動で消えた、など）も
            // 出す（戻す手段を失わない）。stored: false
            .chain(
                self.withheld
                    .iter()
                    .filter(|(d, n)| !self.cookies.iter().any(|c| c.domain == *d && c.name == *n))
                    .map(|(d, n)| CookieView {
                        domain: d.clone(),
                        name: n.clone(),
                        path: String::new(),
                        secure: false,
                        http_only: false,
                        session: false,
                        withheld: true,
                        stored: false,
                    }),
            )
            .collect()
    }

    /// Set-Cookie 1 本の受理（RFC 6265 §5.2〜5.3 サブセット）。
    /// 拒否は黙って無視（寛容——ブラウザは不正 Cookie で落ちない）。
    pub fn store_from(&mut self, url: &Url, set_cookie: &str) {
        self.store_from_ctx(url, set_cookie, httpmin::CookieContext::SAME_SITE_NAVIGATION);
    }

    /// [`Self::store_from`] に要求の文脈を添える（SameSite・RFC 6265bis §5.7）:
    /// `SameSite=None` は Secure でなければ捨てる（step 19）。None 以外は、別サイトの要求で、
    /// かつトップレベルの移動でない応答（別サイトの画像・CSS）からは受け取らない（step 20）
    pub fn store_from_ctx(&mut self, url: &Url, set_cookie: &str, ctx: httpmin::CookieContext) {
        // per-host ポリシー gate（architecture/02 §6.2）: Deny は受理しない（no-op）。
        let policy = self.policy_for(&url.host);
        if policy == CookiePolicy::Deny {
            return;
        }
        let Some(mut parsed) = parse_set_cookie(set_cookie, url, self.now_unix) else {
            return;
        };
        if parsed.same_site == SameSite::None && !parsed.secure {
            return;
        }
        if parsed.same_site != SameSite::None && !ctx.same_site && !ctx.top_level {
            return;
        }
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
    /// 文書の無い移動（同じサイトの GET の移動）として選ぶ
    pub fn header_for(&mut self, url: &Url) -> Option<String> {
        self.header_for_ctx(url, httpmin::CookieContext::SAME_SITE_NAVIGATION)
    }

    /// [`Self::header_for`] に要求の文脈を添える（SameSite・RFC 6265bis §5.8.3）: 別サイトの要求
    /// なら、Strict は送らない。Lax と属性無し（Default）は「安全な method」かつ「トップレベルの
    /// 移動」のときだけ送る。None はいつも送る（Ladybird の `cookie_matches_url` と同じ形。
    /// Chromium の Lax+POST の緩和は入れない＝§8.8.6 の一時措置）
    pub fn header_for_ctx(&mut self, url: &Url, ctx: httpmin::CookieContext) -> Option<String> {
        // per-host ポリシー gate（architecture/02 §6.2）: Deny は送出しない。
        // SessionOnly/Allow は送出制限なし（差は store 時の永続だけ）。
        if self.policy_for(&url.host) == CookiePolicy::Deny {
            return None;
        }
        let now = self.now_unix;
        let secure_ok = url.scheme == "https";
        let withheld = &self.withheld;
        let mut matched: Vec<&mut Cookie> = self
            .cookies
            .iter_mut()
            .filter(|c| {
                !matches!(c.expiry_unix, Some(e) if e <= now)
                    && (!c.secure || secure_ok)
                    && domain_match_cookie(c, &url.host)
                    && path_match(&url.path, &c.path)
                    && same_site_allows(c.same_site, ctx)
                    && (withheld.is_empty() || !withheld.iter().any(|(d, n)| *d == c.domain && *n == c.name))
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

    /// 上限の強制: 失効 purge → domain 内 LRU → 全体 LRU（architecture/02 §5.4）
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

    /// 永続 Cookie のみを v1 TSV へ（session cookie は書かない——architecture/02 §5.4）
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = String::from("v1\n");
        for c in &self.cookies {
            let Some(expiry) = c.expiry_unix else { continue };
            if expiry <= self.now_unix {
                continue;
            }
            // name・value は最後の 2 フィールド（TSV 11 列——architecture/02 §5.4）
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape_field(&c.domain),
                u8::from(c.host_only),
                escape_field(&c.path),
                u8::from(c.secure),
                u8::from(c.http_only),
                c.same_site.as_str(),
                expiry,
                c.created_unix,
                c.last_access_unix,
                escape_field(&c.name),
                escape_field(&c.value),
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
                (unescape_field(f[0]), unescape_field(f[2]), unescape_field(f[9]), unescape_field(f[10]))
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
    fn cookie_header(&mut self, url: &Url, ctx: httpmin::CookieContext) -> Option<String> {
        self.header_for_ctx(url, ctx)
    }
    fn store(&mut self, url: &Url, set_cookie_value: &str, ctx: httpmin::CookieContext) {
        self.store_from_ctx(url, set_cookie_value, ctx);
    }
}

/// SameSite の送出の判定（RFC 6265bis §5.8.3）
fn same_site_allows(s: SameSite, ctx: httpmin::CookieContext) -> bool {
    if ctx.same_site {
        return true;
    }
    match s {
        SameSite::None => true,
        SameSite::Strict => false,
        SameSite::Lax | SameSite::Unset => ctx.safe_method && ctx.top_level,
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
            // RFC 6265 §5.2.4: 空や `/` で始まらない値は「default-path」を意味し、前の Path を
            // **上書きする**（無視ではない・§5.3 は最後の Path を使う）。http-state PATH0030。
            path = (av.starts_with('/') && ctl_free(av)).then(|| String::from(av));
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

    // Domain 属性の受理判定（architecture/02 §5.4）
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
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400; // [0, 399]
    let mp = i64::from((m + 9) % 12); // Mar=0
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
