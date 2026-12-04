//! legacy_state — 旧 JSON キーから行指向 v1 キーへの**一度きりの移行**（implement/37 §1.3）。
//!
//! **ここだけが serde を残す場所**。共有 crate（`shellmin`）は旧形式を知らない
//! ——Android は旧キーを持ったことが無く、移行は host のプロファイルにしか要らない。
//! 移行が終われば本 module ごと落とせる（依存も 1 本減る）。
//!
//! ## 不変条件（レビュー MA-2 の回収）
//! 1. **「未移行」＝新キーが `get()` で `None`**（キー不在）。`Some(空 blob)` は
//!    「移行済みで中身が空」であって未移行ではない——さもないと**ユーザーが全消去した直後に
//!    旧 JSON から復活する**（削除の取り消し＝不可逆の逆方向の事故）。
//!    ∴ 各 shell の「全消去」は `Storage::remove` でなく**空の v1 blob を put** する。
//! 2. **旧キーの撤去は読み戻し確認の後**（`Storage::put` は成否を返さない）。確認できなければ
//!    旧キーを残し、次回起動で再試行する（冪等）。
//! 3. **新キーが在るなら、毎起動で旧キーを `remove`**——put 成功〜remove 前にプロセスが落ちると
//!    旧キーが残り、以後は 1 の判定で移行が走らないため **remove が二度と再試行されない**
//!    （旧キーが永久に居座る）。
//! 4. ただし**撤去するのは「読める」旧 blob だけ**。parse 不能な blob を空へ潰したうえで消すと
//!    手作業での復旧余地まで失う（「データを失わない」の宣言と噛み合わない）。

use std::collections::BTreeMap;

use hal::Storage;
use serde::Deserialize;
use shellmin::{
    Bookmarks, HistoryLog, ImageMode, Pattern, ResourcePolicy, BOOKMARKS_KEY, HISTORY_KEY,
    RESOURCE_POLICY_KEY,
};

/// 旧キー（JSON）。読み出し専用＝どこからも書かない。
const LEGACY_BOOKMARKS_KEY: &str = "bookmarks";
const LEGACY_HISTORY_KEY: &str = "history";
const LEGACY_RESOURCE_POLICY_KEY: &str = "resource_policy";
/// さらに古い `autofetch-policy`（architecture/02 §6.5）の「常に全取得」site 集合。
const LEGACY_AUTOFETCH_KEY: &str = "autofetch_sites";

#[derive(Deserialize)]
struct LegacyBookmark {
    url: String,
    title: String,
}

#[derive(Deserialize)]
struct LegacyHistoryRecord {
    url: String,
    title: String,
    ts: u64,
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq, Eq)]
enum LegacyImageMode {
    #[default]
    Placeholder,
    Always,
}

#[derive(Deserialize)]
enum LegacyPattern {
    Exact(String),
    HostSuffix(String),
    PathPrefix { host: String, prefix: String },
}

#[derive(Deserialize, Default)]
struct LegacySitePolicy {
    #[serde(default)]
    image: LegacyImageMode,
    #[serde(default)]
    blacklist: Vec<LegacyPattern>,
}

#[derive(Deserialize, Default)]
struct LegacyResourcePolicy {
    #[serde(default)]
    sites: BTreeMap<String, LegacySitePolicy>,
}

/// 起動時に一度呼ぶ（冪等）。3 キーそれぞれを独立に移行する
/// ——1 つが失敗しても他は進む（部分移行でデータを失わない）。
pub fn migrate_legacy_state(storage: &mut dyn Storage) {
    migrate_bookmarks(storage);
    migrate_history(storage);
    migrate_resource_policy(storage);
}

fn migrate_bookmarks(storage: &mut dyn Storage) {
    if storage.get(BOOKMARKS_KEY).is_some() {
        // 不変条件 3。**撤去するのは「読めた」旧 blob だけ**——parse 不能な blob は
        // 手作業での復旧余地として残す（不変条件 4・独立コードレビュー MI-4）。
        remove_if_parsable::<Vec<LegacyBookmark>>(storage, LEGACY_BOOKMARKS_KEY);
        return;
    }
    let Some(raw) = storage.get(LEGACY_BOOKMARKS_KEY) else {
        return;
    };
    // **parse 不能なら旧キーを残す**（新キーは書く）。空へ潰したうえで旧 blob を消すと
    // 手作業での復旧余地まで失う＝「データを失わない」の宣言と噛み合わない
    // （独立コードレビュー MI-4）。
    let parsed: Result<Vec<LegacyBookmark>, _> = serde_json::from_slice(&raw);
    let corrupt = parsed.is_err();
    let legacy = parsed.unwrap_or_default();
    let mut list = Bookmarks::default();
    for b in &legacy {
        list.add(&b.url, &b.title);
    }
    let blob = list.serialize();
    storage.put(BOOKMARKS_KEY, &blob);
    if !corrupt && storage.get(BOOKMARKS_KEY).as_deref() == Some(blob.as_slice()) {
        storage.remove(LEGACY_BOOKMARKS_KEY); // 不変条件 2
    }
}

fn migrate_history(storage: &mut dyn Storage) {
    if storage.get(HISTORY_KEY).is_some() {
        remove_if_parsable::<Vec<LegacyHistoryRecord>>(storage, LEGACY_HISTORY_KEY);
        return;
    }
    let Some(raw) = storage.get(LEGACY_HISTORY_KEY) else {
        return;
    };
    let parsed: Result<Vec<LegacyHistoryRecord>, _> = serde_json::from_slice(&raw);
    let corrupt = parsed.is_err();
    let legacy = parsed.unwrap_or_default();
    let mut log = HistoryLog::default();
    for r in &legacy {
        log.record(&r.url, &r.title, r.ts);
    }
    let blob = log.serialize();
    storage.put(HISTORY_KEY, &blob);
    if !corrupt && storage.get(HISTORY_KEY).as_deref() == Some(blob.as_slice()) {
        storage.remove(LEGACY_HISTORY_KEY);
    }
}

/// リソースポリシーは**旧キーが 2 段**（`autofetch_sites` → `resource_policy`(JSON)）ある。
/// 鎖を保つため、両方を**包含読み**して 1 つの v1 blob へ畳む（既存 blacklist は保持）。
fn migrate_resource_policy(storage: &mut dyn Storage) {
    if storage.get(RESOURCE_POLICY_KEY).is_some() {
        remove_if_parsable::<LegacyResourcePolicy>(storage, LEGACY_RESOURCE_POLICY_KEY);
        remove_if_parsable::<Vec<String>>(storage, LEGACY_AUTOFETCH_KEY);
        return;
    }
    let legacy_json = storage.get(LEGACY_RESOURCE_POLICY_KEY);
    let legacy_autofetch = storage.get(LEGACY_AUTOFETCH_KEY);
    if legacy_json.is_none() && legacy_autofetch.is_none() {
        return;
    }
    let mut p = ResourcePolicy::default();
    let mut corrupt = false;
    if let Some(raw) = &legacy_json {
        let parsed: Result<LegacyResourcePolicy, _> = serde_json::from_slice(raw);
        corrupt |= parsed.is_err();
        let legacy = parsed.unwrap_or_default();
        for (host, site) in &legacy.sites {
            if site.image == LegacyImageMode::Always {
                p.set_image_mode(host, ImageMode::Always);
            }
            for pat in &site.blacklist {
                p.insert_blacklist_pattern(host, to_pattern(pat));
            }
        }
    }
    if let Some(raw) = &legacy_autofetch {
        let parsed: Result<Vec<String>, _> = serde_json::from_slice(raw);
        corrupt |= parsed.is_err();
        p.merge_autofetch(&parsed.unwrap_or_default());
    }
    let blob = p.serialize();
    storage.put(RESOURCE_POLICY_KEY, &blob);
    if !corrupt && storage.get(RESOURCE_POLICY_KEY).as_deref() == Some(blob.as_slice()) {
        storage.remove(LEGACY_RESOURCE_POLICY_KEY);
        storage.remove(LEGACY_AUTOFETCH_KEY);
    }
}

/// 移行済みの状態で残っている旧キーを掃除する（不変条件 3）。**読める blob だけ**消す
/// ——parse 不能な blob は「移行で空へ潰れた可能性がある」ので、復旧余地として残す（不変条件 4）。
fn remove_if_parsable<T: serde::de::DeserializeOwned>(storage: &mut dyn Storage, key: &str) {
    let Some(raw) = storage.get(key) else {
        return;
    };
    if serde_json::from_slice::<T>(&raw).is_ok() {
        storage.remove(key);
    }
}

fn to_pattern(p: &LegacyPattern) -> Pattern {
    match p {
        LegacyPattern::Exact(u) => Pattern::Exact(u.clone()),
        LegacyPattern::HostSuffix(s) => Pattern::HostSuffix(s.clone()),
        LegacyPattern::PathPrefix { host, prefix } => Pattern::PathPrefix {
            host: host.clone(),
            prefix: prefix.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 決定的なテスト用 Storage（env プロファイルに依存しない＝既知フレークを増やさない）。
    /// `fail_put` で「put が黙って失敗する」（`Storage::put` は成否を返さない）を再現する。
    #[derive(Default)]
    struct MemStorage {
        map: HashMap<String, Vec<u8>>,
        fail_put: bool,
    }

    impl Storage for MemStorage {
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.map.get(key).cloned()
        }
        fn put(&mut self, key: &str, value: &[u8]) {
            if self.fail_put {
                return; // 書けなかったが呼び手には分からない
            }
            self.map.insert(key.to_string(), value.to_vec());
        }
        fn remove(&mut self, key: &str) {
            self.map.remove(key);
        }
    }

    fn seeded() -> MemStorage {
        let mut s = MemStorage::default();
        s.map.insert(
            LEGACY_BOOKMARKS_KEY.to_string(),
            br#"[{"url":"https://a.jp/","title":"A"},{"url":"https://b.jp/","title":"B"}]"#.to_vec(),
        );
        s.map.insert(
            LEGACY_HISTORY_KEY.to_string(),
            br#"[{"url":"https://h.jp/","title":"H","ts":1700000000000}]"#.to_vec(),
        );
        s.map.insert(
            LEGACY_RESOURCE_POLICY_KEY.to_string(),
            br#"{"sites":{"ex.jp":{"image":"Always","blacklist":[{"Exact":"https://ads.ex.jp/a.png"},{"HostSuffix":"trk.net"},{"PathPrefix":{"host":"cdn.ex.jp","prefix":"/t"}}]}}}"#.to_vec(),
        );
        s
    }

    #[test]
    fn migrates_all_three_keys_and_removes_legacy() {
        let mut s = seeded();
        migrate_legacy_state(&mut s);

        let bm = Bookmarks::deserialize(&s.get(BOOKMARKS_KEY).unwrap());
        assert_eq!(bm.len(), 2);
        assert_eq!(bm.list()[1].title, "B");

        let log = HistoryLog::deserialize(&s.get(HISTORY_KEY).unwrap());
        assert_eq!(log.len(), 1);
        assert_eq!(log.list()[0].ts, 1_700_000_000_000);

        // **全パターン種別が生き残る**（データを失わない＝insert_blacklist_pattern の存在理由）
        let p = ResourcePolicy::deserialize(&s.get(RESOURCE_POLICY_KEY).unwrap());
        assert!(p.is_always("ex.jp"));
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert!(p.is_blacklisted("ex.jp", "https://x.trk.net/t.gif"));
        assert!(p.is_blacklisted("ex.jp", "https://cdn.ex.jp/t/1.js"));

        for k in [
            LEGACY_BOOKMARKS_KEY,
            LEGACY_HISTORY_KEY,
            LEGACY_RESOURCE_POLICY_KEY,
        ] {
            assert!(s.get(k).is_none(), "旧キー {k} が残っている");
        }
    }

    /// さらに古い `autofetch_sites` も同じ v1 blob へ畳む（鎖を保つ・包含読み）
    #[test]
    fn folds_autofetch_sites_chain_preserving_blacklist() {
        let mut s = seeded();
        s.map.insert(
            LEGACY_AUTOFETCH_KEY.to_string(),
            br#"["old.jp","ex.jp"]"#.to_vec(),
        );
        migrate_legacy_state(&mut s);
        let p = ResourcePolicy::deserialize(&s.get(RESOURCE_POLICY_KEY).unwrap());
        assert!(p.is_always("old.jp"), "旧 autofetch が Always になる");
        assert!(p.is_always("ex.jp"));
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"), "blacklist を潰さない");
        assert!(s.get(LEGACY_AUTOFETCH_KEY).is_none());
    }

    /// put が黙って失敗したら**旧キーを残す**（次回起動で再試行＝データ喪失なし）
    #[test]
    fn keeps_legacy_when_put_silently_fails() {
        let mut s = seeded();
        s.fail_put = true;
        migrate_legacy_state(&mut s);
        assert!(s.get(BOOKMARKS_KEY).is_none());
        assert!(s.get(LEGACY_BOOKMARKS_KEY).is_some(), "旧キーを消してはいけない");
        assert!(s.get(LEGACY_HISTORY_KEY).is_some());
        assert!(s.get(LEGACY_RESOURCE_POLICY_KEY).is_some());
        // 書けるようになれば次回起動で移行される（冪等リトライ）
        s.fail_put = false;
        migrate_legacy_state(&mut s);
        assert_eq!(Bookmarks::deserialize(&s.get(BOOKMARKS_KEY).unwrap()).len(), 2);
        assert!(s.get(LEGACY_BOOKMARKS_KEY).is_none());
    }

    /// **削除したデータが復活しない**（レビュー MA-2）: 全消去は空 v1 blob の put で表す。
    /// 新キーが「存在する」以上、旧 JSON は二度と読まれない。
    #[test]
    fn cleared_state_is_not_resurrected_from_legacy_json() {
        let mut s = seeded();
        migrate_legacy_state(&mut s);
        // ユーザーが全消去（空 blob を put・キーは残す）
        s.put(BOOKMARKS_KEY, &Bookmarks::default().serialize());
        s.put(HISTORY_KEY, &HistoryLog::default().serialize());
        // 旧 JSON を意図的に戻しても（別プロセスの取りこぼし等）復活しない
        s.map.insert(
            LEGACY_BOOKMARKS_KEY.to_string(),
            br#"[{"url":"https://a.jp/","title":"A"}]"#.to_vec(),
        );
        migrate_legacy_state(&mut s);
        assert!(Bookmarks::deserialize(&s.get(BOOKMARKS_KEY).unwrap()).is_empty());
        assert!(HistoryLog::deserialize(&s.get(HISTORY_KEY).unwrap()).is_empty());
        assert!(s.get(LEGACY_BOOKMARKS_KEY).is_none(), "居座った旧キーは撤去される");
    }

    /// 壊れた JSON でも起動不能にしない（空扱いで移行）が、**旧 blob は残す**
    /// ——空へ潰したうえで消すと手作業の復旧余地まで失う（独立コードレビュー MI-4）。
    #[test]
    fn corrupt_legacy_json_degrades_to_empty_but_keeps_raw() {
        let mut s = MemStorage::default();
        s.map.insert(LEGACY_BOOKMARKS_KEY.to_string(), b"{not json".to_vec());
        migrate_legacy_state(&mut s);
        assert!(Bookmarks::deserialize(&s.get(BOOKMARKS_KEY).unwrap()).is_empty());
        assert_eq!(
            s.get(LEGACY_BOOKMARKS_KEY).as_deref(),
            Some(&b"{not json"[..]),
            "壊れた旧 blob は消さない"
        );
        // 2 回目以降の起動でも**壊れた blob は残る**（不変条件 4）。読める blob なら掃除される。
        migrate_legacy_state(&mut s);
        assert!(s.get(LEGACY_BOOKMARKS_KEY).is_some(), "壊れた blob は掃除しない");
        s.map.insert(
            LEGACY_BOOKMARKS_KEY.to_string(),
            br#"[{"url":"https://x.jp/","title":"X"}]"#.to_vec(),
        );
        migrate_legacy_state(&mut s);
        assert!(s.get(LEGACY_BOOKMARKS_KEY).is_none(), "読める旧 blob は掃除する");
    }

    /// 旧キーが無ければ何も書かない（新規プロファイル＝Android と同じ初期状態）
    #[test]
    fn no_legacy_means_no_write() {
        let mut s = MemStorage::default();
        migrate_legacy_state(&mut s);
        assert!(s.map.is_empty(), "移行対象が無いのにキーを作らない");
    }
}
