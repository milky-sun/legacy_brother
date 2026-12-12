//! アドレスバーに打った文字の解釈（URL か検索語か）。host と Android の両 shell が同じ規則を使う
//! （共有 crate に寄せる＝解釈まで寄せる。architecture/00 の shell 層）。
//!
//! 規則（一般のブラウザの omnibox の縮約。辞書・履歴による推測はしない）:
//! 1. 前後の空白を除く。空なら何もしない（None）
//! 2. `?` で始まる → 残りを検索語（Chromium の「強制検索」と同じ）
//! 3. `://` を含む・`about:` で始まる → そのまま URL
//! 4. `/` で始まる → `file://` を付ける（host のローカル file）
//! 5. 空白を含む → 検索語
//! 6. host の部分（最初の `/`・`?`・`#` まで。`:数字` の port は許す）が
//!    - `localhost`・IPv4 の dotted quad → `http://`（手元の開発サーバ・LAN の機器は http が普通）
//!    - `.` で区切った空でない label（英数字と `-`）で、最後の label が 2 文字以上の英字 → `https://`
//! 7. それ以外（`foo`・`v1.2`・日本語の語など）→ 検索語
//!
//! 検索は [`SEARCH_BASE`]（DuckDuckGo の HTML 版＝JavaScript 無しで結果が読める・追跡をしない）へ、
//! 検索語を `application/x-www-form-urlencoded`（UTF-8）の `q` で送る。

use alloc::string::String;

use engine::form_urlencode;

/// 検索の送り先（query の前まで）。JavaScript を持たないので、HTML だけで結果を返す版を使う
pub const SEARCH_BASE: &str = "https://html.duckduckgo.com/html/?";

/// 打った文字 → 移動する URL。空なら None
pub fn interpret(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(q) = t.strip_prefix('?') {
        return search_url(q);
    }
    if t.contains("://") || starts_with_ignore_case(t, "about:") {
        return Some(String::from(t));
    }
    if t.starts_with('/') {
        return Some(alloc::format!("file://{t}"));
    }
    if t.chars().any(char::is_whitespace) {
        return search_url(t);
    }
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    let host_port = &t[..end];
    let host = match host_port.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return search_url(t), // `mailto:x`・`a:b` など
        None => host_port,
    };
    if host.eq_ignore_ascii_case("localhost") || urlmin::is_ip_host(host) {
        return Some(alloc::format!("http://{t}"));
    }
    if looks_like_domain(host) {
        return Some(alloc::format!("https://{t}"));
    }
    search_url(t)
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
    let mut labels = host.split('.');
    let Some(tld) = host.rsplit('.').next() else {
        return false;
    };
    if !host.contains('.') || tld.len() < 2 || !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    labels.all(|l| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len()
        && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i(s: &str) -> Option<String> {
        interpret(s)
    }

    #[test]
    fn urls_get_a_scheme() {
        assert_eq!(i("  example.com "), Some("https://example.com".into()));
        assert_eq!(i("www.example.co.jp/a?b=c#d"), Some("https://www.example.co.jp/a?b=c#d".into()));
        assert_eq!(i("example.com:8443/x"), Some("https://example.com:8443/x".into()));
        assert_eq!(i("192.168.8.135:8099/postform"), Some("http://192.168.8.135:8099/postform".into()));
        assert_eq!(i("localhost:8099"), Some("http://localhost:8099".into()));
        assert_eq!(i("LOCALHOST"), Some("http://LOCALHOST".into()));
        assert_eq!(i("http://a b"), Some("http://a b".into()), "scheme があればそのまま");
        assert_eq!(i("About:history"), Some("About:history".into()));
        assert_eq!(i("/tmp/a.html"), Some("file:///tmp/a.html".into()));
    }

    #[test]
    fn other_input_is_searched() {
        let s = |q: &str| Some(alloc::format!("{SEARCH_BASE}q={q}"));
        assert_eq!(i("rust"), s("rust"));
        assert_eq!(i("日本 語"), s("%E6%97%A5%E6%9C%AC+%E8%AA%9E"));
        assert_eq!(i("what is example.com"), s("what+is+example.com"), "空白があれば検索");
        assert_eq!(i("v1.2"), s("v1.2"), "最後の label が英字でない");
        assert_eq!(i("?example.com"), s("example.com"), "? で始まれば強制検索");
        assert_eq!(i("mailto:a@b.jp"), s("mailto%3Aa%40b.jp"));
        assert_eq!(i("-a.com"), s("-a.com"));
        assert_eq!(i("a..com"), s("a..com"));
        assert_eq!(i("c++"), s("c%2B%2B"));
        assert_eq!(i("   "), None);
        assert_eq!(i("?  "), None);
    }
}
