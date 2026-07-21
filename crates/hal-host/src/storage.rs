//! Storage 実装 — プロファイルディレクトリのファイル保存。
//!
//! キーは `[A-Za-z0-9_-]` のみ許可（パストラバーサル防止）。
//! JSON 化は shell の責務（architecture/02 §trait 契約）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hal::Storage;

/// temp ファイル名の連番（プロセス内一意化。`pid` と併せ temp 衝突を排除する。
/// correctness には非依存で並行 writer の temp 相互破壊を避ける安全策——roadmap/16）
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct HostStorage {
    dir: PathBuf,
}

impl HostStorage {
    /// 既定は `~/.legacy_brother/`。`$LB_PROFILE_DIR` で上書き可。
    pub fn new() -> std::io::Result<Self> {
        let dir = match std::env::var("LB_PROFILE_DIR") {
            Ok(d) => PathBuf::from(d),
            Err(_) => {
                let home = std::env::var("HOME").map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "HOME not set",
                    )
                })?;
                PathBuf::from(home).join(".legacy_brother")
            }
        };
        std::fs::create_dir_all(&dir)?;
        let s = HostStorage { dir };
        s.sweep_temp();
        Ok(s)
    }

    pub fn with_dir(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let s = HostStorage { dir };
        s.sweep_temp();
        Ok(s)
    }

    /// 起動時 GC（roadmap/18）: 前回クラッシュで残った atomic put の temp 残骸
    /// （`.<key>.tmp.<pid>.<seq>`）を一掃する。対象は「`.` 始まり かつ `.tmp.` を
    /// 含む」名前のみ＝本体キー（`[A-Za-z0-9_-]`・`.` 無し）や無関係な dotfile は
    /// 巻き込まない。best-effort（read_dir/remove の失敗は無視・初期化は継続）。
    fn sweep_temp(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') && name.contains(".tmp.") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn path_for(&self, key: &str) -> Option<PathBuf> {
        let valid = !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !valid {
            return None;
        }
        Some(self.dir.join(key))
    }
}

impl Storage for HostStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.path_for(key)?;
        std::fs::read(path).ok()
    }

    fn put(&mut self, key: &str, value: &[u8]) {
        // キー検証を先行（不正キーは temp も本体も作らない——挙動不変）
        let Some(path) = self.path_for(key) else {
            eprintln!("storage put rejected: invalid key {key:?}");
            return;
        };
        // atomic 置換: temp へ書き切ってから同一 dir 内で rename する。
        // プロセス中断（kill/panic/worker detach）で本体が部分書きに
        // ならないことを保証する（roadmap/16）。temp 名は許可キー集合
        // （[A-Za-z0-9_-]）外の '.' を含むため get からは読まれない。
        // 書き込み/rename 失敗は黙殺せず stderr へ（shell はブラウザ継続）。
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!(".{key}.tmp.{}.{seq}", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, value) {
            eprintln!("storage put failed (tmp write): {}: {e}", tmp.display());
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        if let Err(e) = std::fs::rename(&tmp, &path) {
            eprintln!("storage put failed (rename): {}: {e}", path.display());
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn remove(&mut self, key: &str) {
        if let Some(path) = self.path_for(key) {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => eprintln!("storage remove failed: {}: {e}", path.display()),
            }
        }
    }
}

/// fetchmin の永続化面は hal::Storage をそのまま adapter する（roadmap/06 §4）
impl fetchmin::StateStore for HostStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        Storage::get(self, key)
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        Storage::put(self, key, value);
    }
    fn remove(&mut self, key: &str) {
        Storage::remove(self, key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_storage(tag: &str) -> HostStorage {
        let dir = std::env::temp_dir().join(format!("lb_storage_{tag}"));
        HostStorage::with_dir(dir).unwrap()
    }

    #[test]
    fn roundtrip() {
        let mut s = temp_storage("rt");
        s.put("bookmarks", b"[1,2,3]");
        assert_eq!(s.get("bookmarks").as_deref(), Some(&b"[1,2,3]"[..]));
        assert_eq!(s.get("nothing"), None);
    }

    #[test]
    fn remove_deletes_and_tolerates_missing() {
        let mut s = temp_storage("rm");
        s.put("cache_x", b"data");
        s.remove("cache_x");
        assert_eq!(s.get("cache_x"), None);
        s.remove("cache_x"); // 無いキーは何もしない（panic しない）
        s.remove("../evil"); // 不正キーも無害
    }

    #[test]
    fn traversal_keys_rejected() {
        let mut s = temp_storage("trav");
        s.put("../evil", b"x");
        assert_eq!(s.get("../evil"), None);
        assert_eq!(s.get("a/b"), None);
        assert_eq!(s.get(""), None);
    }

    /// クリーンな dir を用意（列挙検証用・parallel test の相互干渉を避け一意名）
    fn clean_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lb_storage_{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// 既存キーへの再 put は rename 上書きで新内容へ差し替わる（roadmap/16）
    #[test]
    fn put_overwrites_atomically() {
        let dir = clean_dir("overwrite");
        let mut s = HostStorage::with_dir(dir.clone()).unwrap();
        s.put("cache_a", b"old");
        s.put("cache_a", b"newer-and-longer");
        assert_eq!(s.get("cache_a").as_deref(), Some(&b"newer-and-longer"[..]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// put 成功後に temp 残骸（`.tmp.` を含む名前）が残らない（rename 済み）
    #[test]
    fn put_leaves_no_temp_files() {
        let dir = clean_dir("notmp");
        let mut s = HostStorage::with_dir(dir.clone()).unwrap();
        s.put("bookmarks", b"[1]");
        s.put("history", b"[]");
        s.put("bookmarks", b"[1,2]"); // 上書き
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains(".tmp.")),
            "temp 残骸なし: {names:?}"
        );
        // 本体は最新内容で残る
        assert_eq!(s.get("bookmarks").as_deref(), Some(&b"[1,2]"[..]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 不正キーの put は本体も temp も作らない（キー検証先行）
    #[test]
    fn put_rejects_invalid_key_without_temp() {
        let dir = clean_dir("invalidkey");
        let mut s = HostStorage::with_dir(dir.clone()).unwrap();
        s.put("../evil", b"x");
        s.put("a/b", b"y");
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 0, "不正キーは本体も temp も作らない");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 初期化時 GC: temp 残骸（`.tmp.` 中間ファイル）だけ掃除し本体は残す（roadmap/18）
    #[test]
    fn init_sweeps_orphan_temp() {
        let dir = clean_dir("gc");
        std::fs::create_dir_all(&dir).unwrap();
        // 本体キーファイル・複数の temp 残骸・`.tmp.` を含まない無関係 dotfile を植える
        std::fs::write(dir.join("bookmarks"), b"[1]").unwrap();
        std::fs::write(dir.join(".bookmarks.tmp.123.0"), b"partial").unwrap();
        std::fs::write(dir.join(".history.tmp.999.7"), b"partial2").unwrap();
        std::fs::write(dir.join(".keep"), b"x").unwrap(); // .tmp. を含まない dotfile
        // with_dir が起動時 GC を走らせる
        let s = HostStorage::with_dir(dir.clone()).unwrap();
        assert!(
            !dir.join(".bookmarks.tmp.123.0").exists(),
            "temp 残骸は掃除される"
        );
        assert!(
            !dir.join(".history.tmp.999.7").exists(),
            "複数の temp 残骸も一括掃除"
        );
        assert!(
            dir.join(".keep").exists(),
            ".tmp. を含まない dotfile は巻き込まない"
        );
        assert_eq!(
            s.get("bookmarks").as_deref(),
            Some(&b"[1]"[..]),
            "本体キーファイルは残る"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
