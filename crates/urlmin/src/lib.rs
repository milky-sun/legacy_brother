//! urlmin — 最小 URL 型・相対→絶対解決（RFC 3986 サブセット）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §URL 解決。
//! 実装 Plan は docs/implement/07_stage7_engine_shell.md。
//! `url` クレートは std 依存のため自作（docs/design/却下案.md）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// 小文字化済み（http / https / file）
    pub scheme: String,
    /// file:// は空（契約）
    pub host: String,
    pub port: Option<u16>,
    /// 常に '/' 始まり
    pub path: String,
    pub query: Option<String>,
}

impl Url {
    /// 絶対 URL のパース。fragment は捨てる。
    pub fn parse(s: &str) -> Option<Url> {
        let cleaned = backslash_to_slash(&sanitize_input(s.trim())); // タブ/改行除去（architecture/01 §2）
        let s = strip_fragment(&cleaned);
        let scheme_end = s.find("://")?;
        let scheme = s[..scheme_end].to_ascii_lowercase();
        if scheme.is_empty()
            || !s[..scheme_end]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-')
        {
            return None;
        }
        let rest = &s[scheme_end + 3..];
        if scheme == "file" {
            // file:///path — host は空
            let (path, query) = split_query(rest);
            let path = if path.is_empty() {
                String::from("/")
            } else if path.starts_with('/') {
                String::from(path)
            } else {
                format!("/{path}")
            };
            return finish(Url {
                scheme,
                host: String::new(),
                port: None,
                path,
                query,
            });
        }
        // authority 部と path 部
        let (authority, path_query) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => match rest.find('?') {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            },
        };
        // userinfo（`user:pass@`）は host ではない（RFC 3986 §3.2.1・WHATWG URL とも）。資格情報は
        // 扱わないので捨てる。区切りは**最後の** `@`（WHATWG）——`http://good.com@evil.com/` の
        // host は evil.com。捨てずに host に残すと policy/cookie の判定先がずれる（T-17）。
        let authority = match authority.rfind('@') {
            Some(i) => &authority[i + 1..],
            None => authority,
        };
        if authority.is_empty() {
            return None;
        }
        let (host, port) = match authority.rfind(':') {
            Some(i) if authority[i + 1..].bytes().all(|b| b.is_ascii_digit())
                && !authority[i + 1..].is_empty() =>
            {
                // 範囲外（> 65535）は URL ごと拒否（WHATWG）。`None` に落とすと黙って既定 port へ繋ぐ。
                (
                    authority[..i].to_ascii_lowercase(),
                    Some(authority[i + 1..].parse::<u16>().ok()?),
                )
            }
            // 空の port（`host:`）は port 無し（RFC 3986 §3.2.3 `port = *DIGIT`・WHATWG 同じ）
            Some(i) if i + 1 == authority.len() => (authority[..i].to_ascii_lowercase(), None),
            _ => (authority.to_ascii_lowercase(), None),
        };
        let host = canonical_ipv4(host)?;
        let (path, query) = split_query(path_query);
        // 絶対 URL の path も dot-segment を除く（RFC 3986 §5.2.2 は R.path にも適用・WHATWG 同じ）。
        let path = if path.is_empty() {
            String::from("/")
        } else {
            remove_dot_segments(path)
        };
        finish(Url {
            scheme,
            host,
            port,
            path,
            query,
        })
    }

    /// 相対参照の解決。fragment のみの参照は None（クリック無視の契約）。
    pub fn resolve(&self, reference: &str) -> Option<Url> {
        let r0 = backslash_to_slash(&sanitize_input(reference.trim())); // タブ/改行除去（architecture/01 §2）
        let r = strip_fragment(&r0);
        if r.is_empty() {
            return None; // fragment のみ・空
        }
        // scheme のある参照（URL Standard: `scheme:` で始まれば相対でない）。
        // - `scheme://…` は絶対 URL（**先頭の scheme で判定**する。query に `://` を含む相対参照
        //   `/url?q=https://…` を絶対と取り違えない）
        // - 基底と同じ special scheme の `http:foo` は相対として読む（URL Standard の special relative）
        // - 基底と違う special scheme の `http:foo` は `http://foo`（special authority）
        // - それ以外（`javascript:`・`mailto:`・`tel:`・`data:` など）はこの型で表せないので None
        // （2026-12-12: 以前は相対パスとして基底のディレクトリへ合成していた）
        let mut r = r;
        if let Some(scheme) = scheme_prefix(r) {
            let rest = &r[scheme.len() + 1..];
            if rest.starts_with("//") {
                return Url::parse(r);
            }
            let special = ["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s));
            if special && !scheme.eq_ignore_ascii_case(&self.scheme) {
                return Url::parse(&format!("{scheme}://{}", rest.trim_start_matches('/')));
            }
            if scheme.eq_ignore_ascii_case(&self.scheme) && self.scheme != "file" {
                r = &r[scheme.len() + 1..];
                if r.is_empty() {
                    return finish(self.clone());
                }
            } else {
                return None;
            }
        }
        // scheme 相対（//host/path）
        if let Some(rest) = r.strip_prefix("//") {
            return Url::parse(&format!("{}://{}", self.scheme, rest));
        }
        // query のみ
        if let Some(q) = r.strip_prefix('?') {
            let mut u = self.clone();
            u.query = if q.is_empty() {
                None
            } else {
                Some(String::from(q))
            };
            return finish(u);
        }
        let (ref_path, query) = split_query(r);
        let mut u = self.clone();
        u.query = query;
        if ref_path.starts_with('/') {
            u.path = remove_dot_segments(ref_path);
        } else {
            // base のディレクトリと合成
            let dir = match self.path.rfind('/') {
                Some(i) => &self.path[..=i],
                None => "/",
            };
            u.path = remove_dot_segments(&format!("{dir}{ref_path}"));
        }
        finish(u)
    }
}

impl core::fmt::Display for Url {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        write!(f, "{}", self.path)?;
        if let Some(q) = &self.query {
            write!(f, "?{q}")?;
        }
        Ok(())
    }
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// 入力から ASCII タブ/改行（U+0009/000A/000D）を除去（WHATWG URL・architecture/01 §2）。
/// CRLF 注入はここで生 CR/LF が消えて無害化される。含まなければ高速路で複製のみ。
fn sanitize_input(s: &str) -> String {
    if !s.bytes().any(|b| b == b'\t' || b == b'\n' || b == b'\r') {
        return String::from(s);
    }
    s.chars()
        .filter(|&c| c != '\t' && c != '\n' && c != '\r')
        .collect()
}

/// 禁止バイト（C0 制御 0x00..=0x1F・空白 0x20・DEL 0x7F）を percent-encode（architecture/01 §3.1）。
/// 非 ASCII（>=0x80）・既存 %XX・印字可能 ASCII はそのまま（UTF-8 妥当性を保つ・冪等）。
fn encode_forbidden(s: &str) -> String {
    if s.bytes().all(|b| b > 0x20 && b != 0x7f) {
        return String::from(s); // 高速路: 変換不要
    }
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b <= 0x20 || b == 0x7f {
            out.push(b'%');
            out.push(HEX[(b >> 4) as usize]);
            out.push(HEX[(b & 0x0f) as usize]);
        } else {
            out.push(b); // 印字可能 ASCII・非 ASCII 継続バイトは verbatim
        }
    }
    // 置換したのは単一 ASCII バイト（<=0x20 || ==0x7f）のみで、UTF-8 継続バイト（0x80..=0xBF）を
    // 分断しない＝out は必ず妥当 UTF-8。fail-open（未 encode 原文へフォールバック）を避けるため
    // expect で不変条件を明示する（到達不能・防御関数が禁止バイトを漏らさないことを保証）。
    String::from_utf8(out).expect("forbidden bytes are single ASCII; UTF-8 stays valid")
}

/// `\` を `/` として読む（WHATWG URL: special scheme の authority と path）。実ページの href に
/// Windows 流の `\` が混ざるため・全ブラウザ共通（T-22）。対象は query・fragment より前だけで、
/// scheme が http/https/file か、scheme の無い相対参照のときだけ。
fn backslash_to_slash(s: &str) -> String {
    let end = s.find(['?', '#']).unwrap_or(s.len());
    if !s[..end].contains('\\') {
        return String::from(s);
    }
    let special = match s.find(':') {
        Some(i) if s[..i].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.') && i > 0 => {
            let sc = &s[..i];
            ["http", "https", "file"].iter().any(|x| sc.eq_ignore_ascii_case(x))
        }
        _ => true, // scheme 無し＝相対参照（base は http/https/file のみ）
    };
    if !special {
        return String::from(s);
    }
    let mut out = s[..end].replace('\\', "/");
    out.push_str(&s[end..]);
    out
}

/// host に置けない文字（WHATWG の forbidden domain code point のうち、分解の後に残り得るもの）。
/// `%`（percent-encode された host は decode しない＝拒否が安全側）・`:`（port の分解に失敗した残り）・
/// `[` `]`（IPv6 リテラルは未対応）など。名前として DNS に流すより URL ごと拒否する（T-22）。
fn host_forbidden(b: u8) -> bool {
    b <= 0x20 || b == 0x7f || b"#%/:<>?@[\\]^|".contains(&b)
}

/// URL を確定（architecture/01 §3.1）: host に禁止バイト（<=0x20 || ==0x7f）があれば拒否。
/// http/https は path/query の禁止バイトを percent-encode する（file は encode 免除・§2.3＝
/// 消費側 fetch_file が literal path を使い decode しないため）。冪等（再適用しても安全）。
fn finish(mut u: Url) -> Option<Url> {
    if u.host.bytes().any(host_forbidden) {
        return None;
    }
    // 既定 port は省く（RFC 3986 §6.2.3・WHATWG）。`:80` 付きと無しを同じ URL に揃える。
    if matches!((u.scheme.as_str(), u.port), ("http", Some(80)) | ("https", Some(443))) {
        u.port = None;
    }
    if u.scheme != "file" {
        u.path = encode_forbidden(&u.path);
        u.query = u.query.map(|q| encode_forbidden(&q));
    }
    Some(u)
}

fn strip_fragment(s: &str) -> &str {
    match s.find('#') {
        Some(i) => &s[..i],
        None => s,
    }
}

fn split_query(s: &str) -> (&str, Option<String>) {
    match s.find('?') {
        Some(i) => {
            let q = &s[i + 1..];
            (
                &s[..i],
                if q.is_empty() {
                    None
                } else {
                    Some(String::from(q))
                },
            )
        }
        None => (s, None),
    }
}

/// dot-segment 除去（RFC 3986 §5.2.4）。`path` は `/` 始まり。
/// root を超える `..` はクランプ。末尾 `/.`・`/..` はディレクトリ扱い。
/// **空セグメント（`//`）は保つ**——`/web/2020/https://x/` のように意味を持つ path がある。
fn remove_dot_segments(path: &str) -> String {
    let body = path.strip_prefix('/').unwrap_or(path);
    let mut out: Vec<&str> = Vec::new();
    let mut dir_tail = false;
    for seg in body.split('/') {
        dir_tail = false;
        match seg {
            "." => dir_tail = true,
            ".." => {
                out.pop();
                dir_tail = true;
            }
            s => out.push(s),
        }
    }
    if dir_tail {
        out.push(""); // 末尾の `.`・`..` は空セグメントを残す＝ディレクトリ（WHATWG と同じ）
    }
    let mut result = String::from("/");
    result.push_str(&out.join("/"));
    result
}

/// host が「数で終わる」なら WHATWG URL の IPv4 parser で dotted-quad に正規化する。
/// 数で終わるのに IPv4 として不正なら `None`（URL ごと拒否）。数で終わらなければそのまま返す。
///
/// 理由（T-17）: `0x7f.1`・`2130706433`・`127.1` は OS の resolver（`inet_aton` 系）が
/// 127.0.0.1 として解決するのに、文字列のままだと `fetchmin::is_ip` も per-host policy も
/// 名前として扱い、同じ宛先に別名が立つ。正規化して 1 つの表記に揃える。
fn canonical_ipv4(host: String) -> Option<String> {
    let trimmed = host.strip_suffix('.').unwrap_or(&host);
    let last = trimmed.rsplit('.').next().unwrap_or("");
    let ends_in_number =
        !last.is_empty() && (last.bytes().all(|b| b.is_ascii_digit()) || ipv4_number(last).is_some());
    if !ends_in_number {
        return Some(host);
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut nums: Vec<u64> = Vec::with_capacity(parts.len());
    for part in &parts {
        nums.push(ipv4_number(part)?);
    }
    let (last_n, init) = nums.split_last()?;
    if init.iter().any(|&n| n > 255) {
        return None;
    }
    if *last_n >= 256u64.pow(5 - nums.len() as u32) {
        return None;
    }
    let mut addr: u64 = *last_n;
    for (i, &n) in init.iter().enumerate() {
        addr += n << (8 * (3 - i));
    }
    let b = (addr as u32).to_be_bytes();
    Some(format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3]))
}

/// WHATWG URL「IPv4 number parser」: `0x` 始まりは 16 進・`0` 始まり（2 桁以上）は 8 進・他は 10 進。
/// 空は不正。値は 2^32 を超えたら不正扱い（上位の判定で弾くので飽和で足りる）。
fn ipv4_number(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let (digits, radix) = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (h, 16)
    } else if s.len() > 1 && s.starts_with('0') {
        (&s[1..], 8)
    } else {
        (s, 10)
    };
    if digits.is_empty() {
        return Some(0); // `0x` 単独は 0
    }
    let mut v: u64 = 0;
    for c in digits.chars() {
        let d = c.to_digit(radix)? as u64;
        v = v.saturating_mul(radix as u64).saturating_add(d).min(1 << 33);
    }
    Some(v)
}

/// 参照の先頭の `scheme:`（RFC 3986 の文字・`/` `?` `#` より前の `:`）の scheme 部分
fn scheme_prefix(r: &str) -> Option<&str> {
    let colon = r.find(':')?;
    let scheme = &r[..colon];
    let mut chars = scheme.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    ok.then_some(scheme)
}

// ---- サイト（同じ登録ドメインの近似）----
// fetchmin（egress・Referer）と httpmin（SameSite・Origin）が同じ定義を使うためここに置く。

/// 同じ origin か（scheme・host・port。port の省略は scheme の既定。HTML の same origin）
pub fn same_origin(a: &Url, b: &Url) -> bool {
    let port = |u: &Url| u.port.unwrap_or(if u.scheme == "https" { 443 } else { 80 });
    a.scheme == b.scheme && a.host.eq_ignore_ascii_case(&b.host) && port(a) == port(b)
}

/// 同一登録ドメイン近似（PSL 不採用・誤分類は安全側 false=cross-site へ）。
///
/// host 完全一致 ∨ ドット境界付き dotted-suffix（`www.example.com` ⊃ `example.com`）。
/// **素の `ends_with` は使わない**（`notevil.com`⊅`evil.com`）——`cookie.rs` の
/// `domain_match` と同じドット境界ガードを双方向に適用。IP は等価のみ。
pub fn same_site(a: &Url, b: &Url) -> bool {
    let ha = a.host.as_str();
    let hb = b.host.as_str();
    if ha.eq_ignore_ascii_case(hb) {
        return true;
    }
    if is_ip_host(ha) || is_ip_host(hb) {
        return false; // IP は完全一致のみ same-site
    }
    dotted_suffix(ha, hb) || dotted_suffix(hb, ha)
}

/// host が base の dotted-suffix か（`host="www.example.com", base="example.com"` → true）。
/// base は 2 ラベル以上（ドットを含む）＝bare TLD 一致（`foo.com` vs `com`）を弾く。
fn dotted_suffix(host: &str, base: &str) -> bool {
    host.len() > base.len()
        && base.contains('.')
        && host.ends_with(base)
        && host.as_bytes()[host.len() - base.len() - 1] == b'.'
}

/// IPv4 dotted-quad か（IPv6 ブラケットは urlmin 非対応——roadmap/02 注記）。
/// **cookie の domain 判定（fetchmin `cookie.rs`）と same-site 判定の唯一の定義**——2 つが別基準に
/// ずれると「cookie は IP 扱い・egress は名前扱い」の食い違いが生じるため 1 つに保つ。
pub fn is_ip_host(host: &str) -> bool {
    let parts: alloc::vec::Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}


#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn p(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn parse_basic_and_port_and_query() {
        let u = p("https://example.com/a/b?x=1#frag");
        assert_eq!(u.scheme, "https");
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, None);
        assert_eq!(u.path, "/a/b");
        assert_eq!(u.query.as_deref(), Some("x=1"));

        let u = p("http://EXAMPLE.com:8080");
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, Some(8080));
        assert_eq!(u.path, "/");
    }

    #[test]
    fn parse_file_scheme_empty_host() {
        let u = p("file:///Users/x/test.html");
        assert_eq!(u.scheme, "file");
        assert_eq!(u.host, "");
        assert_eq!(u.path, "/Users/x/test.html");
    }

    #[test]
    fn display_roundtrip() {
        for s in [
            "https://example.com/a/b?x=1",
            "http://h:81/",
            "file:///tmp/a.html",
        ] {
            assert_eq!(p(s).to_string(), s);
        }
    }

    #[test]
    fn resolve_non_special_scheme_is_not_relative() {
        // URL Standard: scheme のある参照は相対パスではない（2026-12-12 の修正）
        let base = p("https://example.com/a/b");
        assert_eq!(base.resolve("javascript:void(0)"), None);
        assert_eq!(base.resolve("mailto:x@example.com"), None);
        assert_eq!(base.resolve("tel:0120"), None);
        assert_eq!(base.resolve("JavaScript:alert(1)"), None);
        // 基底と同じ special scheme は相対として読む
        assert_eq!(base.resolve("https:c").unwrap().to_string(), "https://example.com/a/c");
        // 基底と違う special scheme は special authority（`http://c/`・URL Standard）
        assert_eq!(base.resolve("http:c").unwrap().to_string(), "http://c/");
        // `:` を含むが scheme でない相対パス（先頭が数字・`/` の後）
        assert_eq!(base.resolve("./a:b").unwrap().to_string(), "https://example.com/a/a:b");
        assert_eq!(base.resolve("1:2").unwrap().to_string(), "https://example.com/a/1:2", "数字で始まるのは scheme でない");
    }
    /// 絶対かは先頭の scheme で決める（query の `://` で取り違えない）・別の special scheme の
    /// `http:c` は `http://c/`（URL Standard の special authority）
    #[test]
    fn resolve_query_with_url_inside_stays_relative() {
        let base = Url::parse("https://example.com/a/b").unwrap();
        let r = |s: &str| base.resolve(s).map(|u| alloc::string::ToString::to_string(&u));
        assert_eq!(r("/url?q=https://other.com/x").as_deref(), Some("https://example.com/url?q=https://other.com/x"));
        assert_eq!(r("redir?u=http://a.b/").as_deref(), Some("https://example.com/a/redir?u=http://a.b/"));
        assert_eq!(r("http://other.com/p?n=https://x").as_deref(), Some("http://other.com/p?n=https://x"));
        assert_eq!(r("http:c").as_deref(), Some("http://c/"));
        assert_eq!(r("https:c").as_deref(), Some("https://example.com/a/c"));
    }


    #[test]
    fn resolve_absolute_and_scheme_relative() {
        let base = p("https://example.com/a/b");
        assert_eq!(
            base.resolve("http://other.jp/x").unwrap().to_string(),
            "http://other.jp/x"
        );
        assert_eq!(
            base.resolve("//cdn.example.com/y").unwrap().to_string(),
            "https://cdn.example.com/y"
        );
    }

    #[test]
    fn resolve_root_and_query_and_relative() {
        let base = p("https://example.com/a/b?old=1");
        assert_eq!(
            base.resolve("/top").unwrap().to_string(),
            "https://example.com/top"
        );
        assert_eq!(
            base.resolve("?n=2").unwrap().to_string(),
            "https://example.com/a/b?n=2"
        );
        assert_eq!(
            base.resolve("c/d").unwrap().to_string(),
            "https://example.com/a/c/d"
        );
    }

    #[test]
    fn resolve_dot_segments_and_root_clamp() {
        let base = p("https://example.com/a/b/c");
        assert_eq!(
            base.resolve("../x").unwrap().to_string(),
            "https://example.com/a/x"
        );
        assert_eq!(
            base.resolve("../../../../x").unwrap().to_string(),
            "https://example.com/x"
        );
        assert_eq!(
            base.resolve("./y").unwrap().to_string(),
            "https://example.com/a/b/y"
        );
    }

    #[test]
    fn fragment_only_is_none() {
        let base = p("https://example.com/a");
        assert!(base.resolve("#top").is_none());
        assert!(base.resolve("").is_none());
    }

    #[test]
    fn hygiene_strips_tab_newline() {
        // CRLF/タブは入力から除去（注入無害化）。path が結合され CR/LF が消える。
        let u = p("http://h/a\r\nb\tc");
        assert_eq!(u.host, "h");
        assert_eq!(u.path, "/abc");
        // scheme/authority に紛れた改行も除去
        let u = p("htt\r\np://h/x");
        assert_eq!(u.scheme, "http");
        assert_eq!(u.path, "/x");
    }

    #[test]
    fn hygiene_encodes_controls_and_space() {
        // 空白・NUL・DEL は percent-encode（大文字 hex）。
        assert_eq!(p("http://h/a b").path, "/a%20b");
        assert_eq!(p("http://h/a\u{0}b").path, "/a%00b");
        assert_eq!(p("http://h/a\u{7f}b").path, "/a%7Fb");
        // query も同様
        assert_eq!(p("http://h/?x= y").query.as_deref(), Some("x=%20y"));
    }

    #[test]
    fn hygiene_preserves_non_ascii_and_existing_encoding() {
        // 非 ASCII（日本語）はそのまま（encode しない・UTF-8 温存）
        let u = p("http://h/日本?q=α");
        assert_eq!(u.path, "/日本");
        assert_eq!(u.query.as_deref(), Some("q=α"));
        // 作者明示の %XX は二重エンコードしない（冪等）
        assert_eq!(p("http://h/x%0d%0a").path, "/x%0d%0a");
    }

    #[test]
    fn hygiene_rejects_control_in_host() {
        // host に制御・空白があれば不正 URL として拒否（percent-encode 不可）
        assert!(Url::parse("http://h\u{1}/").is_none());
        assert!(Url::parse("http://h evil/").is_none());
    }

    #[test]
    fn hygiene_file_scheme_not_encoded() {
        // file scheme は encode 免除（消費側 fetch_file が literal path・decode しない・§2.3）。
        let u = p("file:///Users/x/My Docs/a.html");
        assert_eq!(u.path, "/Users/x/My Docs/a.html"); // %20 にならない
        // リンク経由（resolve）でも空白 literal のまま＝ローカルファイルが読める
        let base = p("file:///Users/x/My Docs/index.html");
        assert_eq!(
            base.resolve("b c.html").unwrap().path,
            "/Users/x/My Docs/b c.html"
        );
    }

    #[test]
    fn hygiene_resolve_sanitizes_reference() {
        let base = p("https://example.com/a/b");
        // 相対参照の空白も encode
        assert_eq!(base.resolve("c d").unwrap().path, "/a/c%20d");
        // query のみ参照の CR/LF は除去
        assert_eq!(
            base.resolve("?q=\r\nx").unwrap().query.as_deref(),
            Some("q=x")
        );
    }

    #[test]
    fn resolve_from_file_base() {
        let base = p("file:///Users/x/docs/index.html");
        assert_eq!(
            base.resolve("sub/page.html").unwrap().to_string(),
            "file:///Users/x/docs/sub/page.html"
        );
    }

    // --- T-17: WPT url/resources/urltestdata.json から採った期待値 ---

    #[test]
    fn userinfo_is_not_host() {
        assert_eq!(p("http://user:pass@example.com/x").host, "example.com");
        // 区切りは最後の `@`（見た目の偽装 `good.com@evil.com` は evil.com）
        assert_eq!(p("http://good.com@evil.com/").host, "evil.com");
        assert_eq!(p("http://::@c@d:2").to_string(), "http://d:2/");
        assert!(Url::parse("http://user@/").is_none(), "userinfo だけで host 空は拒否");
    }

    #[test]
    fn absolute_path_dot_segments_removed_empty_segments_kept() {
        assert_eq!(p("http://example.com/foo/bar/../ton/../../a").path, "/a");
        assert_eq!(p("http://example.com/foo/.").path, "/foo/");
        assert_eq!(p("http://example.com/foo/../../..").path, "/");
        // 空セグメントは保つ（WPT: `////../..` → `//`）
        assert_eq!(p("http://example.com////../..").path, "//");
        assert_eq!(
            p("https://web.archive.org/web/2020/https://x.jp/").path,
            "/web/2020/https://x.jp/"
        );
        let base = p("https://example.com/a//b/c");
        assert_eq!(base.resolve("../x").unwrap().path, "/a//x");
    }

    #[test]
    fn default_port_is_elided() {
        assert_eq!(p("http://foo:80/").to_string(), "http://foo/");
        assert_eq!(p("https://foo:443/").port, None);
        assert_eq!(p("https://foo:80/").port, Some(80), "scheme の既定でなければ残す");
        assert_eq!(p("http://f:00000000000000000000080/c").to_string(), "http://f/c");
        assert_eq!(p("http://f:/c").host, "f", "空の port は port 無し");
        assert!(Url::parse("http://f:65536/c").is_none(), "範囲外の port は既定へ落とさず拒否");
    }

    #[test]
    fn numeric_ipv4_hosts_are_canonicalized() {
        for (input, host) in [
            ("http://0xffffffff", "255.255.255.255"),
            ("http://4294967295", "255.255.255.255"),
            ("http://192.168.257", "192.168.1.1"),
            ("http://192.0x00A80001", "192.168.0.1"),
            ("http://256", "0.0.1.0"),
            ("http://1.2.3.4./", "1.2.3.4"),
            ("http://0x7f.1/", "127.0.0.1"),
            ("http://0177.0.0.1/", "127.0.0.1"),
            ("http://127.0.0.1/", "127.0.0.1"),
        ] {
            assert_eq!(p(input).host, host, "{input}");
        }
        for bad in [
            "http://256.256.256.256",
            "http://192.168.0.257",
            "http://1.2.3.4.5",
            "http://09.2.3.4",
            "http://0x100.2.3.4",
            "http://10000000000",
            "http://example.123/",
        ] {
            assert!(Url::parse(bad).is_none(), "{bad} は不正な IPv4");
        }
        // 数で終わらない host は触らない
        assert_eq!(p("http://a1.example/").host, "a1.example");
        assert_eq!(p("http://1.example/").host, "1.example");
    }

    // --- T-22: WHATWG 寄せ（`\` の扱い・host の禁止文字）---

    #[test]
    fn backslash_is_slash_before_query() {
        assert_eq!(p("http:\\\\foo.com\\a\\b?x=\\y").to_string(), "http://foo.com/a/b?x=\\y");
        let base = p("http://example.org/foo/bar");
        assert_eq!(base.resolve("\\\\x\\hello").unwrap().to_string(), "http://x/hello");
        assert_eq!(base.resolve("\\x").unwrap().to_string(), "http://example.org/x");
        assert_eq!(base.resolve("a\\b#c\\d").unwrap().path, "/foo/a/b");
        // host に紛れた `\` は区切りになる（`evil.com\@good.com` の host は evil.com）
        assert_eq!(p("http://evil.com\\@good.com/").host, "evil.com");
    }

    #[test]
    fn forbidden_host_code_points_are_rejected() {
        for bad in ["http://a%41.com/", "http://[::1]/", "http://a<b/", "http://a^b/", "http://a|b/", "http://a:b:80/"] {
            assert!(Url::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(p("http://日本語.jp/").host, "日本語.jp", "非 ASCII は IDNA 未対応のまま通す");
    }
}
