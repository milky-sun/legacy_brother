//! shell 永続状態（ブックマーク・履歴・リソースポリシー）の **読み書きの口**（T-05）。
//!
//! 値の形（直列化）は各モデルが持ち、ここは「どのキーに・壊れた blob をどう扱い・いつ書くか」を
//! 1 つにする。以前は host shell と Android shell が同じ本体の load/save を 3 組ずつ持っていた。
//! byte の読み書きは `hal::Storage`（OS 依存）に委ねる。

use alloc::vec::Vec;

use hal::Storage;

use crate::{Bookmarks, HistoryLog, ResourcePolicy, BOOKMARKS_KEY, HISTORY_KEY, RESOURCE_POLICY_KEY};

/// 1 キーに 1 つの blob として永続するモデル。
pub trait Persisted: Default {
    /// 永続先のキー（行指向 `v1` 形式のキー）。
    const KEY: &'static str;
    fn to_blob(&self) -> Vec<u8>;
    fn from_blob(blob: &[u8]) -> Self;
}

impl Persisted for Bookmarks {
    const KEY: &'static str = BOOKMARKS_KEY;
    fn to_blob(&self) -> Vec<u8> {
        self.serialize()
    }
    fn from_blob(blob: &[u8]) -> Self {
        Bookmarks::deserialize(blob)
    }
}

impl Persisted for HistoryLog {
    const KEY: &'static str = HISTORY_KEY;
    fn to_blob(&self) -> Vec<u8> {
        self.serialize()
    }
    fn from_blob(blob: &[u8]) -> Self {
        HistoryLog::deserialize(blob)
    }
}

impl Persisted for ResourcePolicy {
    const KEY: &'static str = RESOURCE_POLICY_KEY;
    fn to_blob(&self) -> Vec<u8> {
        self.serialize()
    }
    fn from_blob(blob: &[u8]) -> Self {
        ResourcePolicy::deserialize(blob)
    }
}

/// 読む。未作成のキーは空（default）。壊れた blob の扱いは各モデルの `deserialize`（寛容）。
pub fn load<T: Persisted>(store: &dyn Storage) -> T {
    store
        .get(T::KEY)
        .map(|b| T::from_blob(&b))
        .unwrap_or_default()
}

/// 書く。**空でも `remove` せず空の blob を put する**——キーの存在が「旧形式から移行済み」の
/// 証拠で、消すと旧キーから復活し得る（DEVELOPMENT §4.1-5）。
pub fn save<T: Persisted>(store: &mut dyn Storage, value: &T) {
    store.put(T::KEY, &value.to_blob());
}

/// 読んで変えて、`change` が true を返したときだけ書く（変化の無い操作で書き込みを起こさない）。
/// 戻り値は書いたか。
pub fn update<T: Persisted>(store: &mut dyn Storage, change: impl FnOnce(&mut T) -> bool) -> bool {
    let mut value: T = load(store);
    let changed = change(&mut value);
    if changed {
        save(store, &value);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::string::String;

    #[derive(Default)]
    struct Mem {
        map: BTreeMap<String, Vec<u8>>,
        puts: usize,
    }
    impl Storage for Mem {
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.map.get(key).cloned()
        }
        fn put(&mut self, key: &str, value: &[u8]) {
            self.puts += 1;
            self.map.insert(String::from(key), value.to_vec());
        }
        fn remove(&mut self, key: &str) {
            self.map.remove(key);
        }
    }

    #[test]
    fn update_writes_only_when_changed() {
        let mut m = Mem::default();
        assert!(update(&mut m, |b: &mut Bookmarks| b.add("https://e.jp/", "E")));
        assert_eq!(m.puts, 1);
        // 範囲外の remove は変化なし（false）→ 書かない
        assert!(!update(&mut m, |b: &mut Bookmarks| b.remove(9)));
        assert_eq!(m.puts, 1, "変化の無い操作で書かない");
        assert_eq!(load::<Bookmarks>(&m).len(), 1);
    }

    #[test]
    fn clearing_keeps_the_key_as_an_empty_blob() {
        let mut m = Mem::default();
        update(&mut m, |h: &mut HistoryLog| h.record("https://e.jp/", "E", 1));
        update(&mut m, |h: &mut HistoryLog| {
            h.clear();
            true
        });
        assert!(m.get(HISTORY_KEY).is_some(), "空でもキーは残す（移行済みの証拠）");
        assert!(load::<HistoryLog>(&m).is_empty());
    }

    #[test]
    fn missing_key_loads_default() {
        let m = Mem::default();
        assert!(load::<ResourcePolicy>(&m).sites().is_empty());
    }
}
