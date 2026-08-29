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
//! 決定リンク（`about:bookmark/add`・`about:bookmark/remove/<idx>`）は closure
//! `android-shell-state` で足した。**一覧ページ（複数形）と決定リンク（単数形）は別綴り**
//! ——同綴りだと一覧ページ自身が傍受に食われる（既存 `about:cookie/` ⇔ `about:cookies` と同規約）。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use shellmin::Bookmark;

/// 一覧ページの URL。
pub const BOOKMARKS_PAGE_URL: &str = "about:bookmarks";

/// 決定リンクの prefix（**一覧ページとは別綴り**＝単数形）。
pub const BOOKMARK_PREFIX: &str = "about:bookmark/";

/// 「このページを追加」の決定リンク（Android のパネルが踏む入口）。
pub const BOOKMARK_ADD_URL: &str = "about:bookmark/add";

/// host shell（キーボード）向けの空表示 hint。**移設前のリテラルそのもの**。
pub const HINT_ADD_DESKTOP: &str = "Cmd+D で現在のページを追加。";

/// Android（タッチ）向けの空表示 hint。パネルのボタン名と綴りを合わせる。
pub const HINT_ADD_TOUCH: &str = "≡ パネルの「このページを追加」で追加できます。";

/// ブックマーク一覧ページ。
pub fn bookmarks_page(list: &[Bookmark], empty_hint: &str) -> String {
    let mut body = String::from("<h1>ブックマーク</h1>");
    if list.is_empty() {
        body.push_str(&format!("<p>まだありません。{}</p>", escape_html(empty_hint)));
    } else {
        body.push_str("<ul>");
        for (i, b) in list.iter().enumerate() {
            // 削除リンクは **一覧の並び（`list()` の index）**で指す＝生成と解釈が同じ並びを見る。
            // 一覧を描いた後に別経路で並びが変われば stale だが、範囲外・別対象は
            // 「消えるだけ」で害が小さく、再表示で必ず整合する（cookie/再送リンクと同じ割り切り）。
            body.push_str(&format!(
                "<li><a href=\"{}\">{}</a> <a href=\"{BOOKMARK_PREFIX}remove/{i}\">削除</a></li>",
                escape_html(&b.url),
                escape_html(&b.title)
            ));
        }
        body.push_str("</ul>");
    }
    format!("<html><head><title>ブックマーク</title></head><body>{body}</body></html>")
}

/// `about:bookmark/` の残り（`add` ／ `remove/<idx>`）を純粋にパースする。
/// 不正形・非数値は `None`＝**何もせず一覧へ戻す**（安全側・stale リンクの二重タップ対策）。
/// 生成側（[`bookmarks_page`]・[`BOOKMARK_ADD_URL`]）と同じモジュールに置き綴りを 1 箇所に保つ。
pub fn parse_bookmark_decision(rest: &str) -> Option<BookmarkAction> {
    if rest == "add" {
        return Some(BookmarkAction::Add);
    }
    rest.strip_prefix("remove/")?
        .parse::<usize>()
        .ok()
        .map(BookmarkAction::Remove)
}

/// 決定リンクが表す操作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BookmarkAction {
    /// **表示中のページ**を追加する（`about:` は `shellmin::Bookmarks::add` が拒否する）。
    Add,
    /// 一覧の `idx` 番目を削除する（範囲外は no-op）。
    Remove(usize),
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

    /// **移設の挙動保存**（DEVELOPMENT §5.5）: 空表示は移設前 `shell-host::bookmarks_page` の
    /// リテラル出力と byte 同一（hint を host が渡す限り）。
    /// 一覧行は closure `android-shell-state` で**削除リンクを足した**ぶんだけ異なる
    /// （宣言済みの意図的変更＝下の `rows_have_remove_link`）。
    #[test]
    fn empty_output_is_byte_identical_to_pre_move_form() {
        assert_eq!(
            bookmarks_page(&[], HINT_ADD_DESKTOP),
            "<html><head><title>ブックマーク</title></head><body>\
             <h1>ブックマーク</h1><p>まだありません。Cmd+D で現在のページを追加。</p>\
             </body></html>"
                .replace("             ", "")
        );
    }

    #[test]
    fn rows_have_target_link_and_remove_link() {
        assert_eq!(
            bookmarks_page(&[bm("https://a.jp/", "A"), bm("https://b.jp/", "B")], HINT_ADD_DESKTOP),
            "<html><head><title>ブックマーク</title></head><body>\
             <h1>ブックマーク</h1><ul>\
             <li><a href=\"https://a.jp/\">A</a> <a href=\"about:bookmark/remove/0\">削除</a></li>\
             <li><a href=\"https://b.jp/\">B</a> <a href=\"about:bookmark/remove/1\">削除</a></li>\
             </ul></body></html>"
                .replace("             ", "")
        );
    }

    #[test]
    fn parse_decision_covers_all_and_rejects_garbage() {
        assert_eq!(parse_bookmark_decision("add"), Some(BookmarkAction::Add));
        assert_eq!(
            parse_bookmark_decision("remove/3"),
            Some(BookmarkAction::Remove(3))
        );
        for bad in ["", "ADD", "remove", "remove/", "remove/x", "remove/-1", "drop/0"] {
            assert_eq!(parse_bookmark_decision(bad), None, "{bad}");
        }
    }

    /// 生成したリンクが自分のパーサへ戻る（片側だけ綴りを変えたら落ちる）
    #[test]
    fn generated_links_parse_back() {
        let page = bookmarks_page(&[bm("https://a.jp/", "A")], "x");
        let start = page.find(BOOKMARK_PREFIX).unwrap();
        let rest = &page[start + BOOKMARK_PREFIX.len()..];
        let end = rest.find('"').unwrap();
        assert_eq!(
            parse_bookmark_decision(&rest[..end]),
            Some(BookmarkAction::Remove(0))
        );
        assert_eq!(
            parse_bookmark_decision(BOOKMARK_ADD_URL.strip_prefix(BOOKMARK_PREFIX).unwrap()),
            Some(BookmarkAction::Add)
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
