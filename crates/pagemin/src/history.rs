//! history — `about:history`（閲覧履歴ページ）。
//!
//! 出自: `crates/shell-host/src/main.rs` の `history_page`／`fmt_ts`／`civil_from_days`
//! （closure `nav-shell`）。closure `shell-state-core` で `pagemin` へ移設した。
//! 空表示の出力は移設前と byte 同一（テストで固定）。一覧の先頭に「すべて消す」リンクを
//! closure `android-shell-state` で足した（宣言済みの意図的変更）。
//!
//! **全消去は 2 段**: 500 行のリンクと同じページに 1 タップで不可逆な操作を置かない。
//! `about:history/clear` は**確認ページを描くだけ**で、消すのは `about:history/clear/confirm`。
//! タッチ端末の誤タップに undo は無い。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use shellmin::HistoryRecord;

/// 一覧ページの URL。
pub const HISTORY_PAGE_URL: &str = "about:history";

/// 決定リンクの prefix。**一覧 URL と同じ綴りで始まる**ため、傍受側は必ず
/// 「一覧 URL の完全一致」を先に判定してから prefix を見る（一覧が傍受に食われない）。
pub const HISTORY_PREFIX: &str = "about:history/";

/// 全消去の確認**ページ**（1 段目・まだ消さない）。
///
/// ⚠️ **決定 prefix の下に置かない**（`about:history/clear` にしない）——確認ページを
/// 「決定リンク」にすると、傍受ハンドラが確認ページを描くために自分自身へ再ナビして
/// **無限再帰**する（実装中に踏んで stack overflow で検出）。1 段目は**ただのページ遷移**、
/// 2 段目だけが決定、と役割を分けるとこの罠が構造的に消える。
pub const HISTORY_CLEAR_PAGE_URL: &str = "about:history-clear";

/// 全消去の**実行**（2 段目・決定リンク）。`..._PAGE_URL`（確認ページ）と取り違えないよう
/// 名前で役割を分ける（`CONFIRM` は「確認ページ」とも「確認済み実行」とも読めて危うい）。
pub const HISTORY_CLEAR_EXEC_URL: &str = "about:history/clear";

/// 閲覧履歴ページ（**新しい順**に表示）。
pub fn history_page(log: &[HistoryRecord]) -> String {
    let mut body = String::from("<h1>履歴</h1>");
    if log.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str(&format!(
            "<p><a href=\"{HISTORY_CLEAR_PAGE_URL}\">すべて消す</a></p><ul>"
        ));
        for r in log.iter().rev() {
            // 新しい順
            body.push_str(&format!(
                "<li>{} <a href=\"{}\">{}</a></li>",
                fmt_ts(r.ts),
                escape_html(&r.url),
                escape_html(&r.title)
            ));
        }
        body.push_str("</ul>");
    }
    format!("<html><head><title>履歴</title></head><body>{body}</body></html>")
}

/// 全消去の確認ページ（1 段目）。実行リンクと取消リンク（一覧へ戻る）だけを持つ。
pub fn history_clear_confirm_page(count: usize) -> String {
    format!(
        "<html><head><title>履歴を消す</title></head><body>\
         <h1>履歴を消す</h1>\
         <p>{count} 件の閲覧履歴をすべて消します。元に戻せません。</p>\
         <ul><li><a href=\"{HISTORY_CLEAR_EXEC_URL}\">消す</a></li>\
         <li><a href=\"{HISTORY_PAGE_URL}\">やめる</a></li></ul>\
         </body></html>"
    )
}

/// `about:history/` の残り（現在は `clear` のみ）を純粋にパースする。
/// 未知の綴りは `None`＝**何もせず一覧へ戻す**（安全側＝「消さない」に倒す）。
/// 1 段目（確認ページ）は決定ではなくページ遷移なのでここには来ない。
pub fn parse_history_decision(rest: &str) -> Option<HistoryAction> {
    match rest {
        "clear" => Some(HistoryAction::Clear),
        _ => None,
    }
}

/// 決定リンクが表す操作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HistoryAction {
    /// 実際に消す（確認ページを経た 2 段目）。
    Clear,
}

/// UNIX ms → "YYYY-MM-DD hh:mm"（**UTC 固定**。端末ローカル時刻は範囲外＝implement/37 §3）
fn fmt_ts(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = civil_from_days((secs / 86400) as i64);
    let rem = secs % 86400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

/// 日数（epoch 起点）→ (年, 月, 日)。Howard Hinnant の civil_from_days
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn rec(url: &str, title: &str, ts: u64) -> HistoryRecord {
        HistoryRecord {
            url: url.to_string(),
            title: title.to_string(),
            ts,
        }
    }

    /// **移設の挙動保存**（DEVELOPMENT §5.5）: 空表示は移設前 `shell-host::history_page` の
    /// リテラル出力と byte 同一。一覧は closure `android-shell-state` で「すべて消す」リンクを
    /// 足したぶんだけ異なる（宣言済みの意図的変更＝下の `list_has_clear_link_and_newest_first`）。
    #[test]
    fn empty_output_is_byte_identical_to_pre_move_form() {
        assert_eq!(
            history_page(&[]),
            "<html><head><title>履歴</title></head><body>\
             <h1>履歴</h1><p>まだありません。</p></body></html>"
                .replace("             ", "")
        );
    }

    #[test]
    fn list_has_clear_link_and_newest_first() {
        assert_eq!(
            history_page(&[
                rec("https://old.jp/", "古", 0),
                rec("https://new.jp/", "新", 1_700_000_000_000),
            ]),
            "<html><head><title>履歴</title></head><body>\
             <h1>履歴</h1><p><a href=\"about:history-clear\">すべて消す</a></p><ul>\
             <li>2023-11-14 22:13 <a href=\"https://new.jp/\">新</a></li>\
             <li>1970-01-01 00:00 <a href=\"https://old.jp/\">古</a></li>\
             </ul></body></html>"
                .replace("             ", "")
        );
    }

    /// 消去は 2 段（一覧からは確認**ページ**へ・実行リンクは確認ページにしか無い）
    #[test]
    fn clear_is_two_step() {
        let page = history_page(&[rec("https://a.jp/", "a", 0)]);
        assert!(page.contains(HISTORY_CLEAR_PAGE_URL));
        assert!(!page.contains(HISTORY_CLEAR_EXEC_URL));
        let confirm = history_clear_confirm_page(3);
        assert!(confirm.contains("3 件"));
        assert!(confirm.contains(HISTORY_CLEAR_EXEC_URL));
        assert!(confirm.contains(HISTORY_PAGE_URL), "やめる導線");
    }

    #[test]
    fn empty_page_has_no_clear_link() {
        assert!(!history_page(&[]).contains(HISTORY_CLEAR_PAGE_URL), "消すものが無い");
    }

    #[test]
    fn parse_decision_is_safe_side() {
        assert_eq!(parse_history_decision("clear"), Some(HistoryAction::Clear));
        for bad in ["", "clear/", "CLEAR", "clear/confirm", "wipe"] {
            assert_eq!(parse_history_decision(bad), None, "{bad}");
        }
    }

    /// 生成したリンクが自分のパーサへ戻る（綴りの片側変更を落とす）
    #[test]
    fn generated_confirm_link_parses_back() {
        let rest = HISTORY_CLEAR_EXEC_URL.strip_prefix(HISTORY_PREFIX).unwrap();
        assert_eq!(parse_history_decision(rest), Some(HistoryAction::Clear));
    }

    /// **確認ページは決定 prefix の下に無い**（傍受ハンドラの自己再ナビ＝無限再帰の罠）
    #[test]
    fn confirm_page_url_is_not_under_decision_prefix() {
        assert!(HISTORY_CLEAR_PAGE_URL.strip_prefix(HISTORY_PREFIX).is_none());
        assert!(HISTORY_PAGE_URL.strip_prefix(HISTORY_PREFIX).is_none());
    }

    #[test]
    fn escapes_html_in_url_and_title() {
        let page = history_page(&[rec("https://ex.jp/?a=1&b=2", "<b>t</b>", 0)]);
        assert!(page.contains("&amp;b=2"));
        assert!(!page.contains("<b>t</b>"));
    }

    /// 出自の `shell-host::fmt_ts_known_values` から移設（うるう年境界を含む）
    #[test]
    fn fmt_ts_is_utc_minutes() {
        assert_eq!(fmt_ts(1_700_000_000_000), "2023-11-14 22:13");
        assert_eq!(fmt_ts(0), "1970-01-01 00:00");
        assert_eq!(fmt_ts(31 * 86_400_000), "1970-02-01 00:00");
        // うるう年境界（2000-02-29 = epoch から 11016 日）
        assert_eq!(fmt_ts(11_016 * 86_400_000), "2000-02-29 00:00");
    }
}
