//! history — 閲覧履歴（URL・タイトル・時刻）のモデルと直列化。
//!
//! 出自: `crates/shell-host/src/main.rs` の `HistoryRecord`／`record_history`／`HISTORY_CAP`
//! （closure `nav-shell`）。closure `shell-state-core` で両 shell の共有物へ昇格した。
//!
//! **戻るスタックとは別物**: 戻るスタック（`Vec<Entry>`／Java の back stack）は
//! 「今のセッションでどこから来たか」で、履歴ログは「いつ何を見たか」の永続記録。
//! 混ぜると BACK が履歴を消す／履歴が BACK を伸ばす、という定番の壊れ方をする。

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use storemin::{escape_field, unescape_field};

use crate::{site_key, v1_lines, FORMAT_V1};

/// 閲覧履歴の保持上限（古い順に破棄）。**書き込み時と読み出し時の両方で適用する**
/// ——別プロセス（別バージョン）が書いた長い blob を読んでも上限を超えない。
pub const HISTORY_CAP: usize = 500;

/// 1 件の閲覧記録。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HistoryRecord {
    pub url: String,
    pub title: String,
    /// UNIX ms（`hal::Clock`）
    pub ts: u64,
}

/// 閲覧履歴ログ（**古い順**＝追加順。表示は新しい順に反転する）。
#[derive(Clone, Default, Debug)]
pub struct HistoryLog {
    items: Vec<HistoryRecord>,
}

impl HistoryLog {
    /// 表示・直列化のための参照（古い順）。
    pub fn list(&self) -> &[HistoryRecord] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 成功した top-level ナビを記録する。`about:` の内部ページは記録しない
    /// （自前生成ページは「見た」の対象外・host `record_history` と同条件）。
    /// 上限を超えたぶんは**古い順に**捨てる。記録（または更新）したら `true`。
    ///
    /// **連続する同一 URL は畳む**（行を増やさず ts と title を更新する）: リロード・
    /// egress 同意の「やめる」後の再取得・回転からの復帰など、**同じページを取り直す経路**が
    /// いくつもあり、素直に push すると同じ URL で上限 500 を食い潰して履歴が実用性を失う。
    /// 畳むのは**直前の 1 件だけ**——「A→B→A」は 2 度目の A も記録する（訪問順の情報を保つ）。
    pub fn record(&mut self, url: &str, title: &str, ts: u64) -> bool {
        if url.is_empty() || url.starts_with("about:") {
            return false;
        }
        if let Some(last) = self.items.last_mut() {
            if last.url == url {
                last.ts = ts;
                last.title = title.to_string();
                return true;
            }
        }
        self.items.push(HistoryRecord {
            url: url.to_string(),
            title: title.to_string(),
            ts,
        });
        self.truncate_to_cap();
        true
    }

    /// 全消去（`Storage::remove` ではなく**空 blob の put** で永続する＝implement/37 §1.3）。
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// 操作対象にする host を**新しい順**に最大 `limit` 件（重複排除）。
    ///
    /// `limit` は**表示予算**（一覧の長さ＝タップ対象の数）であって寿命ではない。
    /// 予算の値は OS ごとに違ってよいので**呼び手が渡す**（共有 crate で縛らない
    /// ——資源予算は OS 依存の量＝implement/36 §1.1 と同じ判断）。
    pub fn recent_hosts(&self, limit: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.items.iter().rev() {
            if out.len() >= limit {
                break;
            }
            if let Some(h) = site_key(&r.url) {
                if !out.contains(&h) {
                    out.push(h);
                }
            }
        }
        out
    }

    fn truncate_to_cap(&mut self) {
        if self.items.len() > HISTORY_CAP {
            let drop = self.items.len() - HISTORY_CAP;
            self.items.drain(..drop);
        }
    }

    /// `v1` ヘッダ＋`<ts_ms>\t<url>\t<title>` 行（古い順）。
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = String::from(FORMAT_V1);
        out.push('\n');
        for r in &self.items {
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                r.ts,
                escape_field(&r.url),
                escape_field(&r.title)
            ));
        }
        out.into_bytes()
    }

    /// 復元。**壊れた行は skip して継続**し、上限を超える古い行は捨てる。
    pub fn deserialize(blob: &[u8]) -> HistoryLog {
        let mut out = HistoryLog::default();
        let Some(lines) = v1_lines(blob) else {
            return out;
        };
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let f: Vec<&str> = line.splitn(3, '\t').collect();
            if f.len() != 3 {
                continue;
            }
            let (Ok(ts), Some(url), Some(title)) =
                (f[0].parse::<u64>(), unescape_field(f[1]), unescape_field(f[2]))
            else {
                continue;
            };
            if url.is_empty() {
                continue;
            }
            out.items.push(HistoryRecord { url, title, ts });
        }
        out.truncate_to_cap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_skips_internal_pages() {
        let mut h = HistoryLog::default();
        assert!(h.record("https://ex.jp/", "題", 1000));
        assert!(!h.record("about:history", "履歴", 1001));
        assert!(!h.record("", "空", 1002));
        assert_eq!(h.len(), 1);
    }

    /// 連続する同一 URL は行を増やさず ts/title を更新する（リロード・cancel 復帰で
    /// 履歴が埋まらない）。**直前の 1 件だけ**が対象で、間に別ページを挟めば再び記録する。
    #[test]
    fn consecutive_duplicates_are_folded() {
        let mut h = HistoryLog::default();
        h.record("https://ex.jp/", "旧題", 100);
        h.record("https://ex.jp/", "新題", 200); // ⟳ 相当
        assert_eq!(h.len(), 1);
        assert_eq!(h.list()[0].ts, 200);
        assert_eq!(h.list()[0].title, "新題");
        // A→B→A は 2 度目の A も残す（訪問順の情報）
        h.record("https://other.jp/", "B", 300);
        h.record("https://ex.jp/", "A2", 400);
        assert_eq!(h.len(), 3);
    }

    #[test]
    fn cap_drops_oldest_on_write_and_read() {
        let mut h = HistoryLog::default();
        for i in 0..(HISTORY_CAP + 10) {
            h.record(&format!("https://ex.jp/{i}"), "t", i as u64);
        }
        assert_eq!(h.len(), HISTORY_CAP);
        assert_eq!(h.list()[0].url, format!("https://ex.jp/{}", 10), "古い順に落ちる");

        // 別実装が上限超えの blob を書いても、読み出しで上限に収まる
        let mut long = String::from("v1\n");
        for i in 0..(HISTORY_CAP + 5) {
            long.push_str(&format!("{i}\thttps://ex.jp/{i}\tt\n"));
        }
        assert_eq!(HistoryLog::deserialize(long.as_bytes()).len(), HISTORY_CAP);
    }

    #[test]
    fn round_trip_preserves_order_and_separators() {
        let mut h = HistoryLog::default();
        h.record("https://ex.jp/a?x=1\ttab", "タブ\t入り", 1_700_000_000_000);
        h.record("https://ex.jp/b", "二番目\n改行", 1_700_000_001_000);
        let blob = h.serialize();
        assert_eq!(core::str::from_utf8(&blob).unwrap().lines().count(), 3);
        let back = HistoryLog::deserialize(&blob);
        assert_eq!(back.list(), h.list());
        assert_eq!(back.serialize(), blob);
    }

    #[test]
    fn deserialize_is_tolerant() {
        let blob = "v1\nnot-a-record\nxx\thttps://ex.jp/\tt\n100\thttps://ok.jp/\tよい\n100\t\t空\n";
        let back = HistoryLog::deserialize(blob.as_bytes());
        assert_eq!(back.len(), 1, "ts 非数値・URL 空は捨てる");
        assert_eq!(back.list()[0].url, "https://ok.jp/");
    }

    /// タイトルに tab が入っても **URL 側にだけ 2 分割**しない（splitn(3) の要）
    #[test]
    fn title_may_contain_escaped_tab() {
        let mut h = HistoryLog::default();
        h.record("https://ex.jp/", "a\tb\tc", 7);
        let back = HistoryLog::deserialize(&h.serialize());
        assert_eq!(back.list()[0].title, "a\tb\tc");
    }

    #[test]
    fn recent_hosts_is_newest_first_deduped_and_capped() {
        let mut h = HistoryLog::default();
        h.record("https://a.jp/1", "", 1);
        h.record("https://b.jp/1", "", 2);
        h.record("https://a.jp/2", "", 3); // 再訪＝新しい方が残る
        h.record("about:home", "", 4); // 記録されない
        assert_eq!(h.recent_hosts(10), ["a.jp", "b.jp"]);
        assert_eq!(h.recent_hosts(1), ["a.jp"], "表示予算で切る");
        assert!(h.recent_hosts(0).is_empty());
    }

    #[test]
    fn clear_empties_but_serializes_header() {
        let mut h = HistoryLog::default();
        h.record("https://ex.jp/", "t", 1);
        h.clear();
        assert!(h.is_empty());
        assert_eq!(h.serialize(), b"v1\n".to_vec());
    }
}
