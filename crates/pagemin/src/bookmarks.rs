//! bookmarks — `about:bookmarks`（ブックマーク一覧ページ）。
//!
//! 出自: `crates/shell-host/src/main.rs` の `bookmarks_page`（closure `nav-shell`）。
//! closure `shell-state-core` で `pagemin` へ移設した（両 shell が同じページを描く）。
//!
//! **宣言する意図的変更は 1 点**: 空表示の hint を引数化した——移設前は「Cmd+D で現在の
//! ページを追加。」と host のキーボード操作を焼き込んでいたため、Android に出すと存在しない
//! 操作を案内する（`error_page_html` が `HINT_DESKTOP`/`HINT_TOUCH` を引数に取るのと同じ形）。
//! host が [`HINT_ADD_DESKTOP`] を渡す限り**出力は移設前と byte 同一**（テストで固定）。
//!
//! 決定リンク（追加・削除）は closure `android-shell-state` で足す。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use shellmin::Bookmark;

/// 一覧ページの URL。
pub const BOOKMARKS_PAGE_URL: &str = "about:bookmarks";

/// host shell（キーボード）向けの空表示 hint。**移設前のリテラルそのもの**。
pub const HINT_ADD_DESKTOP: &str = "Cmd+D で現在のページを追加。";

/// ブックマーク一覧ページ。
pub fn bookmarks_page(list: &[Bookmark], empty_hint: &str) -> String {
    let mut body = String::from("<h1>ブックマーク</h1>");
    if list.is_empty() {
        body.push_str(&format!("<p>まだありません。{}</p>", escape_html(empty_hint)));
    } else {
        body.push_str("<ul>");
        for b in list {
            body.push_str(&format!(
                "<li><a href=\"{}\">{}</a></li>",
                escape_html(&b.url),
                escape_html(&b.title)
            ));
        }
        body.push_str("</ul>");
    }
    format!("<html><head><title>ブックマーク</title></head><body>{body}</body></html>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn bm(url: &str, title: &str) -> Bookmark {
        Bookmark {
            url: url.to_string(),
            title: title.to_string(),
        }
    }

    /// **移設の挙動保存**（DEVELOPMENT §5.5）: host が既存 hint を渡したときの出力が、
    /// 移設前 `shell-host::bookmarks_page` のリテラル出力と byte 同一であること。
    #[test]
    fn output_is_byte_identical_to_pre_move_form() {
        // 空一覧（移設前の literal: "まだありません。Cmd+D で現在のページを追加。"）
        assert_eq!(
            bookmarks_page(&[], HINT_ADD_DESKTOP),
            "<html><head><title>ブックマーク</title></head><body>\
             <h1>ブックマーク</h1><p>まだありません。Cmd+D で現在のページを追加。</p>\
             </body></html>"
                .replace("             ", "")
        );
        // 2 件（li/a の綴りと順序）
        assert_eq!(
            bookmarks_page(&[bm("https://a.jp/", "A"), bm("https://b.jp/", "B")], HINT_ADD_DESKTOP),
            "<html><head><title>ブックマーク</title></head><body>\
             <h1>ブックマーク</h1><ul>\
             <li><a href=\"https://a.jp/\">A</a></li>\
             <li><a href=\"https://b.jp/\">B</a></li>\
             </ul></body></html>"
                .replace("             ", "")
        );
    }

    #[test]
    fn empty_page_uses_given_hint() {
        let page = bookmarks_page(&[], "≡ パネルの「このページを追加」で追加。");
        assert!(page.contains("パネル"));
        assert!(!page.contains("Cmd+D"), "hint は呼び手が決める");
    }

    #[test]
    fn escapes_html_in_url_and_title() {
        let page = bookmarks_page(&[bm("https://ex.jp/?a=1&b=2", "<script>x</script>")], "x");
        assert!(page.contains("&amp;b=2"));
        assert!(!page.contains("<script>"));
    }
}
