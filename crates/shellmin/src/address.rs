//! アドレスバーに打った文字の解釈（URL か検索語か）。host と Android の両 shell が同じ規則を使う
//! （共有 crate に寄せる＝解釈まで寄せる。architecture/00 の shell 層）。
//!
//! 規則（一般のブラウザの omnibox の縮約。辞書・履歴による推測はしない）。**迷ったら検索に
//! 送らない側へ倒す**（検索語は第三者へ出るので、URL のつもりの入力・資格情報を出さない）:
//! 1. 前後の空白を除く。空なら何もしない（None）
//! 2. `?` で始まる → 残りを検索語（Chromium の「強制検索」と同じ）
//! 3. 先頭が `scheme://`（scheme は英字で始まる英数字と `+-.`）・`about:` → そのまま URL
//!    （scheme は小文字にそろえる＝内部ページの照合は小文字）
//! 4. 移動しない scheme（`javascript:`・`data:`・`mailto:`・`tel:` など）→ 何もしない（None）。
//!    検索にも送らない（宛先などを第三者へ出さない）
//! 5. `//` で始まる → `https:` を付ける。`/` で始まる → `file://`（host のローカル file）
//! 6. 最初の `/`・`?`・`#` までを authority とし、その中に空白があれば検索語。authority の最後の
//!    `@` までは userinfo（urlmin が落とす＝送らない。`@` の後ろが host なら URL）。host が
//!    - `localhost`・IPv4（各 0〜255）・`[` で始まる IPv6・port（`:数字`）付きの名前 → `http://`
//!      （手元の開発サーバ・LAN の機器・イントラの名前は http が普通）
//!    - `.` で区切った label（英数字・`-`・非 ASCII）で、最後の label が 2 文字以上の英字・`xn--`・
//!      非 ASCII（末尾の `.` は 1 つ許す）→ `https://`
//! 7. それ以外（`foo`・`v1.2`・日本語の語など）→ 検索語。`node.js` のように URL と取り違える
//!    語は https に補われる（04_backlog「検索バー統合」の残り: DNS で失敗したら検索の案内）
//!
//! 検索は [`SEARCH_BASE`]（DuckDuckGo の HTML 版＝JavaScript 無しで結果が読める・追跡をしない）へ、
//! 検索語を `application/x-www-form-urlencoded`（UTF-8）の `q` で送る。

use alloc::string::String;

use engine::form_urlencode;

/// 検索の送り先（query の前まで）。JavaScript を持たないので、HTML だけで結果を返す版を使う
pub const SEARCH_BASE: &str = "https://html.duckduckgo.com/html/?";

/// 打った文字 → 移動する URL。空・移動しない scheme なら None
pub fn interpret(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(q) = t.strip_prefix('?') {
        return search_url(q);
    }
    if let Some(colon) = scheme_end(t) {
        let scheme = t[..colon].to_ascii_lowercase();
        let rest = &t[colon..];
        if rest.starts_with("://") || scheme == "about" {
            return Some(alloc::format!("{scheme}{rest}"));
        }
        if NON_NAVIGABLE.contains(&scheme.as_str()) {
            return None;
        }
    }
    if t.starts_with("//") {
        return Some(alloc::format!("https:{t}"));
    }
    if t.starts_with('/') {
        return Some(alloc::format!("file://{t}"));
    }
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    let authority = &t[..end];
    if authority.chars().any(char::is_whitespace) {
        return search_url(t);
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    match host_kind(host_port) {
        Some(HostKind::Local) => Some(alloc::format!("http://{t}")),
        Some(HostKind::Domain) => Some(alloc::format!("https://{t}")),
        None => search_url(t),
    }
}

/// 打っても移動しない scheme（検索にも送らない）
const NON_NAVIGABLE: &[&str] = &["javascript", "data", "mailto", "tel", "sms", "blob", "vbscript"];

/// 先頭の `scheme:` の `:` の位置（scheme は英字で始まり英数字と `+-.`）
fn scheme_end(t: &str) -> Option<usize> {
    let colon = t.find(':')?;
    let s = &t[..colon];
    let ok = s.bytes().next()?.is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    ok.then_some(colon)
}

enum HostKind {
    /// http で補う（localhost・IP・port 付きの名前）
    Local,
    /// https で補う
    Domain,
}

fn host_kind(host_port: &str) -> Option<HostKind> {
    if host_port.starts_with('[') {
        return Some(HostKind::Local); // IPv6 リテラル（urlmin は未対応＝エラーになるが検索には送らない）
    }
    let (host, has_port) = match host_port.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (h, true),
        Some(_) => return None, // `a:b` など
        None => (host_port, false),
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return None;
    }
    if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some(HostKind::Local);
    }
    if looks_like_domain(host) {
        return Some(HostKind::Domain);
    }
    if has_port && is_label(host) {
        return Some(HostKind::Local); // `nas:5000` など（port を付けるのは URL の意図）
    }
    None
}

fn is_ipv4(host: &str) -> bool {
    let parts: alloc::vec::Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

fn is_label(l: &str) -> bool {
    !l.is_empty()
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.chars().all(|c| c.is_alphanumeric() || c == '-')
}

/// 検索語 → 検索の URL。空白だけなら None
pub fn search_url(query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let mut url = String::from(SEARCH_BASE);
    url.push_str(&form_urlencode(&[(String::from("q"), String::from(q))]));
    Some(url)
}

fn looks_like_domain(host: &str) -> bool {
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    let tld_ok = (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
        || tld.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
        || !tld.is_ascii();
    tld_ok && host.split('.').all(is_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i(s: &str) -> Option<String> {
        interpret(s)
    }

    #[test]
    fn urls_get_a_scheme() {
        let u = |a: &str, b: &str| assert_eq!(i(a).as_deref(), Some(b), "{a}");
        u("  example.com ", "https://example.com");
        u("www.example.co.jp/a?b=c#d", "https://www.example.co.jp/a?b=c#d");
        u("example.com:8443/x", "https://example.com:8443/x");
        u("example.com.", "https://example.com.");
        u("example.xn--p1ai", "https://example.xn--p1ai");
        u("例え.jp", "https://例え.jp");
        u("例え.日本", "https://例え.日本");
        u("192.168.8.135:8099/postform", "http://192.168.8.135:8099/postform");
        u("localhost:8099", "http://localhost:8099");
        u("localhost.", "http://localhost.");
        u("LOCALHOST", "http://LOCALHOST");
        u("nas:5000", "http://nas:5000");
        u("[::1]:8080", "http://[::1]:8080");
        u("127.0.0.1:8080/a b", "http://127.0.0.1:8080/a b");
        u("web.archive.org/web/2020/https://example.com", "https://web.archive.org/web/2020/https://example.com");
        u("example.com/?next=https://x.jp", "https://example.com/?next=https://x.jp");
        u("HTTP://a b", "http://a b");
        u("About:history", "about:history");
        u("/tmp/a.html", "file:///tmp/a.html");
        u("//example.com/x", "https://example.com/x");
    }

    /// 資格情報・URL のつもりの入力は検索（第三者）へ送らない（2026-12-12 のレビュー Major-1）
    #[test]
    fn credentials_and_urls_are_never_searched() {
        for t in ["user:pass@example.com", "admin:admin@192.168.1.1", "admin:admin@192.168.1.1/cgi", "a@nas:5000"] {
            let u = i(t).unwrap();
            assert!(!u.starts_with(SEARCH_BASE), "{t} → {u}");
        }
        assert_eq!(i("user:pass@example.com").as_deref(), Some("https://user:pass@example.com"));
        // 移動しない scheme は何もしない（検索にも送らない）
        for t in ["javascript:alert(1)", "JavaScript:x", "data:text/html,x", "mailto:a@b.jp", "tel:0120"] {
            assert_eq!(i(t), None, "{t}");
        }
    }

    #[test]
    fn other_input_is_searched() {
        let s = |q: &str| Some(alloc::format!("{SEARCH_BASE}q={q}"));
        assert_eq!(i("rust"), s("rust"));
        assert_eq!(i("日本 語"), s("%E6%97%A5%E6%9C%AC+%E8%AA%9E"));
        assert_eq!(i("what is example.com"), s("what+is+example.com"), "authority に空白");
        assert_eq!(i("what is https://x.jp"), s("what+is+https%3A%2F%2Fx.jp"));
        assert_eq!(i("v1.2"), s("v1.2"), "最後の label が英字でない");
        assert_eq!(i("999.1.1.1"), s("999.1.1.1"), "IPv4 の各部は 255 まで");
        assert_eq!(i("?example.com"), s("example.com"), "? で始まれば強制検索");
        assert_eq!(i("-a.com"), s("-a.com"));
        assert_eq!(i("a..com"), s("a..com"));
        assert_eq!(i("c++"), s("c%2B%2B"));
        assert_eq!(i("a:b"), s("a%3Ab"));
        assert_eq!(i("   "), None);
        assert_eq!(i("?  "), None);
    }
}
