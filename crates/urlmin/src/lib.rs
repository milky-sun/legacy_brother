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
        let cleaned = sanitize_input(s.trim()); // タブ/改行除去（architecture/01 §2）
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
        if authority.is_empty() {
            return None;
        }
        let (host, port) = match authority.rfind(':') {
            Some(i) if authority[i + 1..].bytes().all(|b| b.is_ascii_digit())
                && !authority[i + 1..].is_empty() =>
            {
                (
                    authority[..i].to_ascii_lowercase(),
                    authority[i + 1..].parse::<u16>().ok(),
                )
            }
            _ => (authority.to_ascii_lowercase(), None),
        };
        let (path, query) = split_query(path_query);
        let path = if path.is_empty() {
            String::from("/")
        } else {
            String::from(path)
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
        let r0 = sanitize_input(reference.trim()); // タブ/改行除去（architecture/01 §2）
        let r = strip_fragment(&r0);
        if r.is_empty() {
            return None; // fragment のみ・空
        }
        // 絶対 URL
        if r.contains("://") {
            return Url::parse(r);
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

/// URL を確定（architecture/01 §3.1）: host に禁止バイト（<=0x20 || ==0x7f）があれば拒否。
/// http/https は path/query の禁止バイトを percent-encode する（file は encode 免除・§2.3＝
/// 消費側 fetch_file が literal path を使い decode しないため）。冪等（再適用しても安全）。
fn finish(mut u: Url) -> Option<Url> {
    if u.host.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return None;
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

/// dot-segment 除去（RFC 3986 5.2.4 の簡略版）。
/// root を超える `..` はクランプ。末尾 `/.`・`/..` はディレクトリ扱い。
fn remove_dot_segments(path: &str) -> String {
    let trailing_slash = path.ends_with('/')
        || path.ends_with("/.")
        || path.ends_with("/..");
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    let mut result = String::from("/");
    result.push_str(&out.join("/"));
    if trailing_slash && result.len() > 1 {
        result.push('/');
    }
    result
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
}
