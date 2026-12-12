//! html — HTML トークナイザ＋ツリービルダ（→ dom）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! §HTML パース契約。実装 Plan は docs/implement/02_stage2_html_parse.md。
//!
//! - HTML サブセット: 要素・テキスト・属性・コメント・void 要素・
//!   暗黙の終了タグ
//! - 文字参照デコード（テキスト・属性値の両方）
//! - `<script>` は破棄・`<style>` は Text 子として保持
//! - 寛容なエラー回復（未閉じ・不正入れ子・不正 UTF-8 で panic しない）
//! - 空白は正規化**しない**（collapse は layout の契約）

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod entities;
mod entity_table;
mod tokenizer;
mod tree;

use alloc::string::String;

pub use entities::decode_entities;

/// HTML バイト列 → DOM ツリー（UTF-8 前提）。
/// 不正な UTF-8 列は U+FFFD に置換して継続する（契約）。
/// 内部生成ページ（about:/エラー）など UTF-8 が既知の入力に使う。
pub fn parse(bytes: &[u8]) -> dom::Dom {
    let text: String = String::from_utf8_lossy(bytes).into_owned();
    let tokens = tokenizer::tokenize(&text);
    tree::build(tokens)
}

/// デコード済みの UTF-8 文字列 → DOM ツリー（engine が charset を 1 回だけ検出して
/// 自分でデコードするとき用。写しを作らない）
pub fn parse_str(text: &str) -> dom::Dom {
    tree::build(tokenizer::tokenize(text))
}

/// HTML バイト列 → DOM ツリー。charset を検出して UTF-8 へ正規化してから
/// トークナイズする（architecture/01 charset-decode）。`content_type` は HTTP の
/// `Content-Type` 値（あれば検出ヒント）。ネットワーク由来の HTML に使う。
pub fn parse_document(bytes: &[u8], content_type: Option<&str>) -> dom::Dom {
    let text = charsetmin::decode_document(bytes, content_type);
    let tokens = tokenizer::tokenize(&text);
    tree::build(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dom::{Dom, NodeId, NodeKind};

    /// 要素名の子リストを平坦に取り出すテストヘルパ
    fn child_names(dom: &Dom, id: NodeId) -> alloc::vec::Vec<&str> {
        dom.children(id)
            .iter()
            .filter_map(|&c| match &dom.node(c).kind {
                NodeKind::Element(e) => Some(e.name.as_str()),
                _ => None,
            })
            .collect()
    }

    fn first_el(dom: &Dom, name: &str) -> NodeId {
        dom.find_first(name).expect(name)
    }

    #[test]
    fn nesting_basic() {
        let d = parse(b"<html><body><p>hi</p></body></html>");
        let body = first_el(&d, "body");
        assert_eq!(child_names(&d, body), ["p"]);
        assert_eq!(d.text_content(body), "hi");
    }

    #[test]
    fn attributes_three_forms_and_entity_in_href() {
        let d = parse(br#"<a href="?a=1&amp;b=2" data-x=5 disabled>x</a>"#);
        let a = first_el(&d, "a");
        if let NodeKind::Element(e) = &d.node(a).kind {
            // 契約: 属性値の &amp; はデコードされる（リンク遷移の正しさ）
            assert_eq!(e.attr("href"), Some("?a=1&b=2"));
            assert_eq!(e.attr("data-x"), Some("5"));
            assert_eq!(e.attr("disabled"), Some(""));
        } else {
            panic!("not element");
        }
    }

    #[test]
    fn entities_in_text_named_and_numeric() {
        let d = parse("<p>a &lt;b&gt; &amp; &#x3042;&#12354;&nbsp;</p>".as_bytes());
        let p = first_el(&d, "p");
        assert_eq!(d.text_content(p), "a <b> & ああ\u{A0}");
    }

    #[test]
    fn unknown_entity_kept_literal() {
        let d = parse(b"<p>&unknown; &amp;</p>");
        let p = first_el(&d, "p");
        assert_eq!(d.text_content(p), "&unknown; &");
    }

    #[test]
    fn void_elements_do_not_nest() {
        let d = parse(b"<p>a<br>b<img src=x>c</p>");
        let p = first_el(&d, "p");
        // p の子: Text("a") br Text("b") img Text("c")
        assert_eq!(d.children(p).len(), 5);
        let br = first_el(&d, "br");
        assert!(d.children(br).is_empty());
        assert_eq!(d.text_content(p), "abc");
    }

    #[test]
    fn implicit_close_p_and_li() {
        let d = parse(b"<p>one<p>two");
        assert_eq!(child_names(&d, d.root()), ["p", "p"]);

        let d = parse(b"<ul><li>a<li>b</ul>");
        let ul = first_el(&d, "ul");
        assert_eq!(child_names(&d, ul), ["li", "li"]);
    }

    #[test]
    fn heading_cross_close() {
        let d = parse(b"<h1>a<h2>b");
        assert_eq!(child_names(&d, d.root()), ["h1", "h2"]);
    }

    #[test]
    fn block_start_closes_open_p() {
        let d = parse(b"<p>x<div>y</div>");
        assert_eq!(child_names(&d, d.root()), ["p", "div"]);
        let p = first_el(&d, "p");
        assert_eq!(d.text_content(p), "x");
    }

    #[test]
    fn recovery_unclosed_tags_no_panic() {
        let d = parse(b"<div><span>x");
        let div = first_el(&d, "div");
        assert_eq!(child_names(&d, div), ["span"]);
        assert_eq!(d.text_content(div), "x");
    }

    #[test]
    fn mismatched_end_tag_ignored() {
        let d = parse(b"<div></span>text</div>");
        let div = first_el(&d, "div");
        assert_eq!(d.text_content(div), "text");
        // </div> でちゃんと閉じている（後続はルート直下へ）
        let d2 = parse(b"<div></span>a</div>b");
        assert_eq!(d2.text_content(first_el(&d2, "div")), "a");
    }

    #[test]
    fn script_content_dropped_even_with_fake_tags() {
        let d = parse(b"<script>var a = \"<p>not a tag\";</script>after");
        let script = first_el(&d, "script");
        assert!(d.children(script).is_empty());
        assert!(d.find_first("p").is_none());
        assert_eq!(d.text_content(d.root()), "after");
    }

    #[test]
    fn style_content_preserved_raw() {
        let d = parse(b"<style>p > a { color: red; }</style>");
        let style = first_el(&d, "style");
        // rawtext: entity 非適用・'>' もそのまま
        assert_eq!(d.text_content(style), "p > a { color: red; }");
    }

    #[test]
    fn comment_node_and_doctype_skipped() {
        let d = parse(b"<!DOCTYPE html><!-- memo --><p>x</p>");
        assert_eq!(child_names(&d, d.root()), ["p"]);
        let has_comment = d
            .children(d.root())
            .iter()
            .any(|&c| matches!(d.node(c).kind, NodeKind::Comment(_)));
        assert!(has_comment);
    }

    #[test]
    fn invalid_utf8_replaced_no_panic() {
        let d = parse(b"<p>\xFF\xFEabc</p>");
        let p = first_el(&d, "p");
        let t = d.text_content(p);
        assert!(t.contains('\u{FFFD}'));
        assert!(t.contains("abc"));
    }

    #[test]
    fn isolated_lt_is_text() {
        let d = parse(b"<p>a < b</p>");
        let p = first_el(&d, "p");
        assert_eq!(d.text_content(p), "a < b");
    }

    #[test]
    fn japanese_text_preserved_verbatim() {
        let d = parse("<p>こんにちは、世界。改行\nと 空白 は保持</p>".as_bytes());
        let p = first_el(&d, "p");
        // 空白正規化は layout の契約——パーサは生のまま保持する
        assert_eq!(d.text_content(p), "こんにちは、世界。改行\nと 空白 は保持");
    }

    #[test]
    fn title_extraction_path_works() {
        let d = parse(
            "<html><head><title>枯れ兄</title></head><body>x</body></html>"
                .as_bytes(),
        );
        let title = first_el(&d, "title");
        assert_eq!(d.text_content(title), "枯れ兄");
    }

    #[test]
    fn token_cap_truncates_element_flood_no_panic() {
        // 極小要素の大量反復（roadmap/19 §5.1・資源バジェット）。上限
        // 512K トークンを超える <b> を流しても panic せず、ノード数が
        // 頭打ちになる（tolerant recovery＝以降の入力を読み飛ばす）。
        let src = "<b>".repeat(600_000); // 600K StartTag > MAX_TOKENS(512K)
        let d = parse(src.as_bytes());
        // 上限が効けばノード数は入力の要素数(600K)より十分小さく、
        // MAX_TOKENS 近傍で頭打ちになる。
        assert!(d.node_count() < 600_000, "cap should truncate flood");
        assert!(d.node_count() > 400_000, "should parse up to the cap");
    }

    #[test]
    fn attr_cap_truncates_attr_flood_and_resumes_text() {
        use alloc::string::String;
        // 単一タグへの大量属性（roadmap/19 §5.1）。上限 1024 で打ち切り、
        // '>' 以降のテキストへ正しく復帰する。
        let mut src = String::from("<x");
        for _ in 0..5000 {
            src.push_str(" a");
        }
        src.push_str(">tail");
        let d = parse(src.as_bytes());
        let x = first_el(&d, "x");
        if let NodeKind::Element(e) = &d.node(x).kind {
            assert!(e.attrs.len() <= 1024, "attrs should be capped");
        } else {
            panic!("not element");
        }
        // 打ち切り後もタグ外テキストへ復帰している
        assert!(d.text_content(d.root()).contains("tail"));
    }

    #[test]
    fn normal_small_doc_unaffected_by_caps() {
        // 上限未満の通常文書は従前どおり無改変にパースされる（非回帰）。
        let d = parse(b"<div id=a class=b><p>hi</p></div>");
        let div = first_el(&d, "div");
        if let NodeKind::Element(e) = &d.node(div).kind {
            assert_eq!(e.attr("id"), Some("a"));
            assert_eq!(e.attr("class"), Some("b"));
        } else {
            panic!("not element");
        }
        assert_eq!(d.text_content(div), "hi");
    }

    // --- T-16: html5lib-tests / WPT html/syntax/parsing で見つかった差 ---

    #[test]
    fn xml_declaration_is_not_rendered_as_text() {
        let d = parse(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html><body>x</body></html>");
        assert_eq!(d.text_content(d.root()).trim(), "x");
    }

    #[test]
    fn custom_element_name_keeps_hyphen() {
        let d = parse(b"<my-app data-v=1><x-y>t</x-y></my-app>");
        let app = first_el(&d, "my-app");
        assert_eq!(child_names(&d, app), ["x-y"]);
        if let NodeKind::Element(e) = &d.node(app).kind {
            assert_eq!(e.attrs, [("data-v".into(), "1".into())], "`-app` が属性に化けない");
        }
        assert!(d.find_first("my").is_none());
    }

    #[test]
    fn newline_right_after_pre_is_dropped_once() {
        let d = parse(b"<pre>\n\nfoo\n</pre><pre>\r\nbar</pre><p>\nbaz</p>");
        let pres: alloc::vec::Vec<_> = d.children(d.root()).to_vec();
        assert_eq!(d.text_content(pres[0]), "\nfoo\n", "最初の改行 1 つだけ捨てる");
        assert_eq!(d.text_content(pres[1]), "bar", "CRLF も 1 つの改行");
        assert_eq!(d.text_content(pres[2]), "\nbaz", "pre 以外は触らない");
    }

    #[test]
    fn numeric_references_follow_whatwg_fixups() {
        let d = parse(b"<p>&#146;&#150;&#128;&#x9F;|&#0;|&#xD800;|&#99999999999;|&#65;&#x3042;|&#x;</p>");
        assert_eq!(
            d.text_content(d.root()),
            "\u{2019}\u{2013}\u{20AC}\u{178}|\u{FFFD}|\u{FFFD}|\u{FFFD}|A\u{3042}|&#x;"
        );
    }

    #[test]
    fn named_references_html4_set_and_legacy_forms() {
        let d = parse("<p>&copy;&hellip;&mdash;&raquo;&yen;&rarr;&lang;|&copy 2026|&notit;|&nbsp|&AMP;|&unknown;</p>".as_bytes());
        assert_eq!(
            d.text_content(d.root()),
            "\u{A9}\u{2026}\u{2014}\u{BB}\u{A5}\u{2192}\u{27E8}|\u{A9} 2026|\u{AC}it;|\u{A0}|&|&unknown;"
        );
    }

    #[test]
    fn legacy_reference_in_attribute_is_not_decoded_before_alnum_or_equals() {
        let d = parse(br#"<a href="?a=1&copy=2&reg;&ampx&copy" title="&copy x">t</a>"#);
        let a = first_el(&d, "a");
        if let NodeKind::Element(e) = &d.node(a).kind {
            // `&copy=` と `&ampx` は参照にしない（URL の query を壊さない）・`;` 付きと末尾は参照
            assert_eq!(e.attr("href"), Some("?a=1&copy=2\u{AE}&ampx\u{A9}"));
            assert_eq!(e.attr("title"), Some("\u{A9} x"));
        }
    }

    // --- T-23: WHATWG「in body」「in table」の暗黙クローズ ---

    fn shape(d: &Dom, id: NodeId) -> alloc::string::String {
        let mut out = alloc::string::String::new();
        for &c in d.children(id) {
            match &d.node(c).kind {
                NodeKind::Element(e) => {
                    out.push_str(&e.name);
                    out.push('(');
                    out.push_str(&shape(d, c));
                    out.push(')');
                }
                NodeKind::Text(t) => out.push_str(t),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn p_is_closed_through_inline_ancestors_but_not_through_button() {
        let d = parse(b"<p><span>a<div>b");
        assert_eq!(shape(&d, d.root()), "p(span(a))div(b)");
        let d = parse(b"<p><button><div>b");
        assert_eq!(shape(&d, d.root()), "p(button(div(b)))", "button scope は越えない");
        let d = parse(b"<p>a<section>b<figure>c");
        assert_eq!(shape(&d, d.root()), "p(a)section(bfigure(c))");
    }

    #[test]
    fn list_items_close_siblings_but_not_nested_lists() {
        let d = parse(b"<ul><li>a<div>b<li>c</ul>");
        assert_eq!(shape(&d, d.root()), "ul(li(adiv(b))li(c))", "div は越えて閉じる");
        let d = parse(b"<ul><li>a<ul><li>b</ul><li>c</ul>");
        assert_eq!(shape(&d, d.root()), "ul(li(aul(li(b)))li(c))", "入れ子のリストは壊さない");
        let d = parse(b"<dl><dt>t<dd>d<dt>u</dl>");
        assert_eq!(shape(&d, d.root()), "dl(dt(t)dd(d)dt(u))");
        let d = parse(b"<button>a<button>b");
        assert_eq!(shape(&d, d.root()), "button(a)button(b)");
    }

    #[test]
    fn table_rows_and_cells_close_and_tbody_is_implied() {
        let d = parse(b"<table><tr><td>a<td>b<tr><td>c</table>");
        assert_eq!(shape(&d, d.root()), "table(tbody(tr(td(a)td(b))tr(td(c))))");
        let d = parse(b"<table><td>x</table>");
        assert_eq!(shape(&d, d.root()), "table(tbody(tr(td(x))))");
        let d = parse(b"<table><tr><td><table><tr><td>in</table>z<td>y</table>");
        assert_eq!(
            shape(&d, d.root()),
            "table(tbody(tr(td(table(tbody(tr(td(in))))z)td(y))))",
            "入れ子の表の中の行は外の表を閉じない"
        );
        let d = parse(b"<table><thead><tr><th>h<tbody><tr><td>d</table>");
        assert_eq!(shape(&d, d.root()), "table(thead(tr(th(h)))tbody(tr(td(d))))");
    }
}
