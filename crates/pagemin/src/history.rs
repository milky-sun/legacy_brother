//! history — `about:history`（閲覧履歴ページ）。
//!
//! 出自: `crates/shell-host/src/main.rs` の `history_page`／`fmt_ts`／`civil_from_days`
//! （closure `nav-shell`）。closure `shell-state-core` で `pagemin` へ移設した。
//! **意図的変更なし**（出力は移設前と byte 同一＝テストで固定）。
//!
//! 全消去の決定リンク（2 段確認）は closure `android-shell-state` で足す。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use shellmin::HistoryRecord;

/// 一覧ページの URL。
pub const HISTORY_PAGE_URL: &str = "about:history";

/// 閲覧履歴ページ（**新しい順**に表示）。
pub fn history_page(log: &[HistoryRecord]) -> String {
    let mut body = String::from("<h1>履歴</h1>");
    if log.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str("<ul>");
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

    /// **移設の挙動保存**（DEVELOPMENT §5.5）: 移設前 `shell-host::history_page` の
    /// リテラル出力と byte 同一であること（空・複数件の両方）。
    #[test]
    fn output_is_byte_identical_to_pre_move_form() {
        assert_eq!(
            history_page(&[]),
            "<html><head><title>履歴</title></head><body>\
             <h1>履歴</h1><p>まだありません。</p></body></html>"
                .replace("             ", "")
        );
        assert_eq!(
            history_page(&[
                rec("https://old.jp/", "古", 0),
                rec("https://new.jp/", "新", 1_700_000_000_000),
            ]),
            "<html><head><title>履歴</title></head><body>\
             <h1>履歴</h1><ul>\
             <li>2023-11-14 22:13 <a href=\"https://new.jp/\">新</a></li>\
             <li>1970-01-01 00:00 <a href=\"https://old.jp/\">古</a></li>\
             </ul></body></html>"
                .replace("             ", "")
        );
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
