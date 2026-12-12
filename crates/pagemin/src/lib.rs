//! pagemin — shell が自前生成して描く「内部ページ」の HTML と決定リンクの解釈。
//!
//! 設計正典: docs/design/architecture/00_overview.md §3.1（共有 crate）・01 §7（about: リンク契約）。判断の記録: docs/implement/35 §1.2。
//!
//! **なぜ crate として切るか**: 内部ページは **host（shell-host）と Android（hal-android）の
//! 両 shell が描く**。ページ生成を各 shell に置くと、文言・選択肢・**受け付ける決定の綴り**が
//! drift し、片方だけ壊れても気付けない（`silently ineffective`）。∴ 生成とパースを 1 箇所に置く。
//!
//! `#![no_std]`＋alloc。依存＝`engine`（**`escape_html` 1 関数のため**——複製すると内部ページの
//! エスケープ規則が 2 つになるので依存を張る）・`httpmin`（`RequestSpec`/`Source`/`to_curl`/
//! `strip`/`apply_edit`）・`fetchmin`（`RequestRecord`/`CookieView`/`CookiePolicy`）・
//! `shellmin`（`Bookmark`/`HistoryRecord`＝ブックマーク/履歴ページが描く対象の型）・
//! `urlmin`（テストの `RequestSpec` 組み立て）。**操作キー（URL→host）の抽出は
//! `shellmin::site_key`**＝リソースポリシーの site キーと 1 実装（closure `shell-state-core`）。
//! hal-android は 4 つとも直接（または既存の依存経由で）到達済み、shell-host は `engine` に直接
//! 依存し httpmin/fetchmin 型には hal-host の再エクスポート経由で届く（同一 crate インスタンス）
//! ＝**新規の依存辺は増えない**（新規辺は 2 つの shell → pagemin のみ）。逆流も循環も無い。
//!
//! ## 決定リンクの契約
//! 内部ページのリンクは `about:<page>/<decision>` 形で、**shell が prefix で傍受**する
//! （engine は基底パース不能ページの href を素通しする＝architecture/01 §7）。
//! **一覧ページと決定リンクの prefix は必ず別綴り**にする（`about:cookies` と `about:cookie/`・
//! `about:network` と `about:request/`）——同綴りだと一覧ページ自身が傍受に食われる。
//!
//! ## モジュール
//! ページ 1 つにつき 1 モジュール（[`egress`]＝同意・[`network`]＝通信ログ・[`cookies`]＝Cookie
//! 設定・[`bookmarks`]＝ブックマーク・[`history`]＝閲覧履歴）。各モジュールが **そのページの URL 定数・HTML 生成・決定リンクのパース**を一緒に持つ
//! （生成と解釈が隣り合っていれば片方だけ変えて silently ineffective にならない）。
//! shell からは crate 直下の再エクスポートで引ける。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod blocklist;
pub mod bookmarks;
pub mod cookies;
pub mod egress;
pub mod history;
pub mod network;

pub use blocklist::{
    apply_block_action, blocklist_page, capture_block_subject, parse_block_decision, BlockAction, BlockSubject,
    BLOCKLIST_PAGE_URL, BLOCK_PREFIX,
};
pub use bookmarks::{
    bookmarks_page, parse_bookmark_decision, BookmarkAction, BOOKMARKS_PAGE_URL,
    BOOKMARK_ADD_URL, BOOKMARK_PREFIX, HINT_ADD_DESKTOP, HINT_ADD_TOUCH,
};
pub use cookies::{
    cookie_policy_label, cookies_page, merge_policy_hosts, parse_cookie_decision, parse_cookie_send_decision,
    COOKIES_PAGE_URL, COOKIE_POLICY_CHOICES, COOKIE_PREFIX,
};
pub use history::{
    history_clear_confirm_page, history_page, parse_history_decision, HistoryAction,
    HISTORY_CLEAR_EXEC_URL, HISTORY_CLEAR_PAGE_URL, HISTORY_PAGE_URL, HISTORY_PREFIX,
};
pub use egress::{
    egress_consent_page, EgressDecision, EGRESS_DECISIONS, EGRESS_PAGE_URL, EGRESS_PREFIX,
};
pub use network::{
    apply_resend, network_page, parse_resend, resend_spec, ResendKind, NETWORK_PAGE_URL,
    REQUEST_PREFIX,
};

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use httpmin::spec::Source;

/// 送出記述子の由来ラベル（同意ページと `about:network` が共有）。
pub fn source_label(s: Source) -> &'static str {
    match s {
        Source::Intrinsic => "既定",
        Source::Cookie => "Cookie",
        Source::QueryParam => "param",
        Source::Conditional => "条件付き",
        Source::Referer => "Referer",
        Source::UserEdited => "編集",
    }
}

/// エラーページの操作案内（shell ごとに違うが**文字列は本 crate が持つ**＝呼び手側リテラルにすると drift する）。
/// host（キーボードのある desktop）と Android（タッチ・⟳ ボタン）で導線が違うだけで、意味は同じ。
pub const HINT_DESKTOP: &str = "Cmd+R で再試行・Cmd+[ で戻る";
/// タッチ shell 用（⟳ ボタンは `BrowserActivity` に実在する）。
pub const HINT_TOUCH: &str = "⟳ で再試行";

/// フォームの送信（POST）の結果を再読み込みしない・復元しないときの知らせのページ（両 shell
/// 共通・architecture/02 §6.6。取り直すと POST をやり直すか、黙って GET になる）
pub const POST_RESULT_TITLE: &str = "フォームの送信の結果";

pub fn post_result_notice_html(url: &str) -> String {
    format!(
        "<html><head><title>{POST_RESULT_TITLE}</title></head><body>\
         <h1>{POST_RESULT_TITLE}</h1><p>このページはフォームの送信の結果です。取り直すと送信を\
         やり直すことになるので、取り直しません。もう一度送るときは、フォームから送ってください。</p>\
         <p>URL: {}</p></body></html>",
        escape_html(url)
    )
}

/// 読み込みエラーページ。`hint` は shell 固有の操作案内（[`HINT_DESKTOP`]／[`HINT_TOUCH`]／`None`）。
pub fn error_page_html(url: &str, msg: &str, hint: Option<&str>) -> String {
    let hint_html = match hint {
        Some(h) => format!("<p>{}</p>", escape_html(h)),
        None => String::new(),
    };
    format!(
        "<html><head><title>読み込みエラー</title></head><body>\
         <h1>読み込みエラー</h1><p>{}</p><p>URL: {}</p>{hint_html}</body></html>",
        escape_html(msg),
        escape_html(url)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// エラーページは hint の有無で shell ごとの案内を保つ（host=Cmd 案内・Android=⟳）
    #[test]
    fn error_page_keeps_platform_hint() {
        let with = error_page_html("http://x.test/", "接続失敗", Some(HINT_DESKTOP));
        assert!(with.contains("Cmd+R で再試行"));
        assert!(with.contains("接続失敗"));
        let without = error_page_html("http://x.test/", "接続失敗", None);
        assert!(!without.contains("Cmd+R"));
        assert!(without.contains("接続失敗"));
    }

    /// URL・メッセージ・hint は HTML エスケープされる（内部ページに生の < > が出ない）
    #[test]
    fn error_page_escapes() {
        let p = error_page_html("http://x/?a=1&b=2", "<script>", Some("<b>"));
        assert!(!p.contains("<script>"));
        assert!(p.contains("&lt;script&gt;"));
        assert!(p.contains("&amp;b=2"));
        assert!(!p.contains("<b>"));
    }
}
