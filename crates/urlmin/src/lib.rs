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
        let s = strip_fragment(s.trim());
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
            return Some(Url {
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
        Some(Url {
            scheme,
            host,
            port,
            path,
            query,
        })
    }

    /// 相対参照の解決。fragment のみの参照は None（クリック無視の契約）。
    pub fn resolve(&self, reference: &str) -> Option<Url> {
        let r = reference.trim();
        let r = strip_fragment(r);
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
            return Some(u);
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
        Some(u)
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
    fn resolve_from_file_base() {
        let base = p("file:///Users/x/docs/index.html");
        assert_eq!(
            base.resolve("sub/page.html").unwrap().to_string(),
            "file:///Users/x/docs/sub/page.html"
        );
    }
}
