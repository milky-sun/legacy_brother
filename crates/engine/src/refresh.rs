//! `<meta http-equiv="refresh">`（HTML Standard §4.2.5.3 の Refresh 状態・「shared declarative
//! refresh steps」）。設計は architecture/01 §8。
//!
//! 標準は「時間が来たら移動する（履歴は置き換え）」。ここでは **待たずに、同じ移動の中で
//! redirect の 1 hop として辿る**（[`crate::Engine::load_request`]）ので、置き換えは自然に満たす。
//! 次は辿らない（標準との差・安全側と軽さのため）:
//! - 待ち時間が [`MAX_FOLLOW_DELAY_SECS`] を超えるもの（定期的な再読込の用途が主＝通信を食う）
//! - 自分自身への refresh（URL 無し・同じ URL＝再読込）
//! - http・https でない行き先（`javascript:`・`data:`・`file:` など）

use alloc::string::String;
use alloc::vec::Vec;

use dom::{Dom, NodeKind};
use urlmin::Url;

/// これより長く待つ refresh は辿らない（秒）
pub const MAX_FOLLOW_DELAY_SECS: u64 = 5;
/// 1 回の移動で辿る refresh の最大数（refresh の輪を断つ）。各 hop は新しい取得なので、取得の
/// 全体の期限（60 秒）と HTTP の redirect の上限（10）は hop ごとに数え直す＝1 回の移動は最長で
/// (1+3)×60 秒・要求 (1+3)×11 回まで
pub const MAX_REFRESH_HOPS: usize = 3;

/// 文書の最初の有効な refresh（標準: 最初に成功したものだけが効く）→ (待ち秒, 行き先の文字列)。
/// 行き先の文字列は解決前（URL が無ければ None＝自分自身）
pub(crate) fn find(dom: &Dom) -> Option<(u64, Option<String>)> {
    let mut stack = Vec::from([dom.root()]);
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            if el.name == "meta"
                && el.attr("http-equiv").is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh"))
            {
                if let Some(r) = el.attr("content").and_then(parse) {
                    return Some(r);
                }
            }
        }
        stack.extend(dom.children(id).iter().rev().copied());
    }
    None
}

/// content 属性の解析（shared declarative refresh steps の 1〜11。URL の解決は呼び手）
pub(crate) fn parse(input: &str) -> Option<(u64, Option<String>)> {
    let b = input.as_bytes();
    let ws = |c: u8| matches!(c, b'\t' | b'\n' | b'\x0C' | b'\r' | b' ');
    let mut p = 0;
    let skip_ws = |p: &mut usize| {
        while *p < b.len() && ws(b[*p]) {
            *p += 1;
        }
    };
    skip_ws(&mut p);
    let start = p;
    while p < b.len() && b[p].is_ascii_digit() {
        p += 1;
    }
    let time = if p == start {
        if p >= b.len() || b[p] != b'.' {
            return None;
        }
        0
    } else {
        // 桁が多すぎても失敗にはせず、辿らない長さとして扱う
        input[start..p].parse::<u64>().unwrap_or(u64::MAX)
    };
    while p < b.len() && (b[p].is_ascii_digit() || b[p] == b'.') {
        p += 1;
    }
    if p < b.len() {
        if !(b[p] == b';' || b[p] == b',' || ws(b[p])) {
            return None;
        }
        skip_ws(&mut p);
        if p < b.len() && (b[p] == b';' || b[p] == b',') {
            p += 1;
            skip_ws(&mut p);
        }
    }
    if p >= b.len() {
        return Some((time, None));
    }
    let mut url_string = &input[p..];
    // `url` `=` の前置き（標準の手順 11）: `U` が合わなければ「skip quotes」へ。`U` の後の `R`・`L`・
    // `=` が合わなければ「parse」へ（urlString は前置きを含む元のまま＝`update.html` を `pdate.html`
    // にしない）
    let mut to_parse = false;
    if p < b.len() && b[p].eq_ignore_ascii_case(&b'u') {
        p += 1;
        for c in *b"rl" {
            if p < b.len() && b[p].eq_ignore_ascii_case(&c) {
                p += 1;
            } else {
                to_parse = true;
                break;
            }
        }
        if !to_parse {
            skip_ws(&mut p);
            if p >= b.len() || b[p] != b'=' {
                to_parse = true;
            } else {
                p += 1;
                skip_ws(&mut p);
            }
        }
    }
    if !to_parse {
        // skip quotes
        let quote = if p < b.len() && (b[p] == b'"' || b[p] == b'\'') {
            let q = b[p] as char;
            p += 1;
            Some(q)
        } else {
            None
        };
        url_string = &input[p..];
        if let Some(q) = quote {
            if let Some(i) = url_string.find(q) {
                url_string = &url_string[..i];
            }
        }
    }
    Some((time, Some(String::from(url_string))))
}

/// 辿る行き先（絶対 URL）。辿らないなら None（モジュールの doc の条件）
pub(crate) fn target(
    refresh: &Option<(u64, Option<String>)>,
    doc_url: &str,
    enc: charsetmin::Encoding,
) -> Option<String> {
    let (delay, url) = refresh.as_ref()?;
    if *delay > MAX_FOLLOW_DELAY_SECS {
        return None;
    }
    let base = Url::parse(doc_url)?;
    // URL の前後の空白は URL parser が落とす（C0 制御と空白）
    let to = base.resolve(&crate::encode_query_in(url.as_deref()?.trim(), enc))?;
    if to.scheme != "http" && to.scheme != "https" {
        return None;
    }
    let to = alloc::string::ToString::to_string(&to);
    let strip = |u: &str| String::from(u.split('#').next().unwrap_or(u));
    if strip(&to) == strip(&alloc::string::ToString::to_string(&base)) {
        return None; // 自分自身（再読込）は辿らない
    }
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<(u64, Option<String>)> {
        parse(s)
    }
    fn some(t: u64, u: &str) -> Option<(u64, Option<String>)> {
        Some((t, Some(String::from(u))))
    }

    #[test]
    fn content_is_parsed_as_the_standard_says() {
        assert_eq!(p("0;URL='https://ex.jp/a'"), some(0, "https://ex.jp/a"));
        assert_eq!(p(" 3 ; url = \"/b?c=d\" x"), some(3, "/b?c=d"));
        assert_eq!(p("0, http://ex.jp/c"), some(0, "http://ex.jp/c"));
        assert_eq!(p("0; /d"), some(0, "/d"));
        assert_eq!(p("1.5; url=/e"), some(1, "/e"), "小数部は読み捨てる");
        assert_eq!(p(".5;url=/f"), some(0, "/f"));
        assert_eq!(p("0;url"), some(0, "url"), "`=` が無ければ前置きごと URL");
        // `U` で始まる相対 URL は前置きの途中で外れたら元のまま（2026-12-12 のレビュー Minor-1）
        assert_eq!(p("0; update.html"), some(0, "update.html"));
        assert_eq!(p("0;uk/index.html"), some(0, "uk/index.html"));
        assert_eq!(p("0; uri.html"), some(0, "uri.html"));
        assert_eq!(p("0;u"), some(0, "u"));
        assert_eq!(p("0;ur"), some(0, "ur"));
        assert_eq!(p("0;URL x"), some(0, "URL x"), "`=` が無い");
        assert_eq!(p("0; URL='/g"), some(0, "/g"), "閉じ引用符が無ければ末尾まで");
        assert_eq!(p("10"), Some((10, None)));
        assert_eq!(p("5;"), Some((5, None)));
        assert_eq!(p("x;url=/h"), None);
        assert_eq!(p("0x"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn only_short_cross_url_http_refreshes_are_followed() {
        use charsetmin::Encoding::{ShiftJis, Utf8};
        let t = |r: Option<(u64, Option<String>)>| target(&r, "https://ex.jp/p?x=1#f", Utf8);
        assert_eq!(t(some(0, "/l?u=1")).as_deref(), Some("https://ex.jp/l?u=1"));
        assert_eq!(t(some(5, "  http://other.jp/ ")).as_deref(), Some("http://other.jp/"));
        assert_eq!(t(some(6, "/l")), None, "待ちが長い");
        assert_eq!(t(Some((0, None))), None, "URL 無し＝自分自身");
        assert_eq!(t(some(0, "/p?x=1#g")), None, "同じ URL");
        assert_eq!(t(some(0, "javascript:alert(1)")), None);
        assert_eq!(t(some(0, "data:text/html,x")), None);
        assert_eq!(t(some(0, "file:///etc/passwd")), None);
        assert_eq!(t(None), None);
        // query は文書の文字コードで
        let r = some(0, "/s?q=あ");
        assert_eq!(target(&r, "http://ex.jp/", ShiftJis).as_deref(), Some("http://ex.jp/s?q=%82%A0"));
    }
}
