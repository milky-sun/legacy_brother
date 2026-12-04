//! Storage 実装 — プロファイルディレクトリのファイル保存。
//!
//! キー字種契約（`[A-Za-z0-9_-]`・パストラバーサル防止）・atomic 置換（temp+rename）・
//! 起動時 temp GC は **storemin**（no_std 共有機構）が持つ。本 module は
//! 「ディレクトリの所有」と「`std::fs` による byte I/O」＋「stderr 報告」だけを担う
//! （hal-android の libc 実装と同じ分界——implement/34 §1.2）。
//! JSON 化は shell の責務（architecture/02 §trait 契約）。

use std::io::Write as _;
use std::path::PathBuf;

use hal::Storage;
use storemin::{KeyStore, RawFs, StoreError, TempTag};

/// storemin の OS 面（`std::fs`）。ディレクトリを所有し、名前を path へ結合する。
struct HostFs {
    dir: PathBuf,
}

impl HostFs {
    /// 名前→path。storemin が渡すのは有効キーか temp 名のみ（`/` も `..` も含まない）だが、
    /// 万一の混入でディレクトリを飛び出さないよう防御的に弾く。
    fn path_for(&self, name: &str) -> Option<PathBuf> {
        if name.is_empty() || name.contains('/') || name.contains("..") {
            return None;
        }
        Some(self.dir.join(name))
    }

    /// 報告用のパス文字列（不正名は名前そのものを見せる）。
    fn display(&self, name: &str) -> String {
        match self.path_for(name) {
            Some(p) => p.display().to_string(),
            None => String::from(name),
        }
    }

    fn invalid(name: &str) -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("unsafe storage name {name:?}"),
        )
    }
}

impl RawFs for HostFs {
    type Error = std::io::Error;

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Self::Error> {
        let Some(path) = self.path_for(name) else {
            return Ok(None);
        };
        match std::fs::read(path) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// create-or-truncate＋**fsync**（storemin の契約＝遅延割り当て下で rename 後に
    /// 0 長になる事故を防ぐ。DEVELOPMENT §4.1-4 の durability 側）。
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
        let path = self.path_for(name).ok_or_else(|| HostFs::invalid(name))?;
        let mut f = std::fs::File::create(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    }

    /// 再生成可能なデータ用（fsync しない）。HTTP キャッシュの本体/index は 1 ナビゲーションで
    /// サブリソースぶん put されるため、ここに fsync を課すと単一イベントループを塞ぐ。
    fn write_file_fast(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
        let path = self.path_for(name).ok_or_else(|| HostFs::invalid(name))?;
        std::fs::write(path, bytes)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Self::Error> {
        let src = self.path_for(from).ok_or_else(|| HostFs::invalid(from))?;
        let dst = self.path_for(to).ok_or_else(|| HostFs::invalid(to))?;
        // std::fs::rename は Windows でも既存を置換する（MOVEFILE_REPLACE_EXISTING）
        std::fs::rename(src, dst)
    }

    fn unlink(&mut self, name: &str) -> Result<(), Self::Error> {
        let path = self.path_for(name).ok_or_else(|| HostFs::invalid(name))?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn list(&self) -> Result<Vec<String>, Self::Error> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir)?.flatten() {
            out.push(entry.file_name().to_string_lossy().into_owned());
        }
        Ok(out)
    }
}

pub struct HostStorage {
    store: KeyStore<HostFs>,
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
        HostStorage::with_dir(dir)
    }

    pub fn with_dir(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let mut s = HostStorage {
            store: KeyStore::new(HostFs { dir }),
        };
        // 起動時 GC（roadmap/18）: 前回クラッシュで残った atomic put の temp 残骸を一掃する
        // （述語は storemin::is_temp_name＝本体キーや `.tmp.` 無し dotfile は巻き込まない）。
        s.store.sweep_temp();
        Ok(s)
    }

    /// atomic put の temp タグ（pid＋**storemin が持つプロセス内共有連番**）。
    fn temp_tag() -> TempTag {
        storemin::next_tag(std::process::id())
    }

    fn body_path(&self, key: &str) -> String {
        self.store.fs().display(key)
    }

    /// put の実体（`durable=false` は fsync を省く＝再生成可能なデータ用）。
    fn put_inner(&mut self, key: &str, value: &[u8], durable: bool) {
        let tag = HostStorage::temp_tag();
        let r = if durable {
            self.store.put(key, value, tag)
        } else {
            self.store.put_fast(key, value, tag)
        };
        // 失敗は黙殺せず stderr へ（shell はブラウザ継続）。atomic 置換の詳細は storemin。
        match r {
            Ok(()) => {}
            Err(StoreError::InvalidKey) => {
                eprintln!("storage put rejected: invalid key {key:?}");
            }
            Err(StoreError::TempWrite { name, source }) => {
                let p = self.body_path(&name);
                eprintln!("storage put failed (tmp write): {p}: {source}");
            }
            Err(StoreError::Rename { source, .. }) => {
                let p = self.body_path(key);
                eprintln!("storage put failed (rename): {p}: {source}");
            }
            Err(StoreError::Remove { name, source }) => {
                // put 経路では発生しない（防御的）
                eprintln!("storage put failed (unlink): {name}: {source}");
            }
            Err(StoreError::ProbeMismatch { name }) => {
                // put 経路では発生しない（probe 専用）
                eprintln!("storage put failed (probe): {name}");
            }
        }
    }
}

impl Storage for HostStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.store.get(key)
    }

    fn put(&mut self, key: &str, value: &[u8]) {
        self.put_inner(key, value, true);
    }

    fn remove(&mut self, key: &str) {
        if let Err(StoreError::Remove { source, .. }) = self.store.remove(key) {
            let p = self.body_path(key);
            eprintln!("storage remove failed: {p}: {source}");
        }
    }
}

/// fetchmin の永続化面は hal::Storage をそのまま adapter する（architecture/02 §5.3）
impl fetchmin::StateStore for HostStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        Storage::get(self, key)
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        Storage::put(self, key, value);
    }
    /// 再生成可能なデータ（HTTP キャッシュ）は fsync を省く（architecture/02 §5.7.1・storemin §保証）
    fn put_volatile(&mut self, key: &str, value: &[u8]) {
        self.put_inner(key, value, false);
    }
    fn remove(&mut self, key: &str) {
        Storage::remove(self, key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_storage(tag: &str) -> HostStorage {
        let dir = std::env::temp_dir().join(format!("lb_storage_{tag}.{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("lb_storage_{tag}.{}", std::process::id()));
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

    /// RawFs 層の防御（storemin は渡さないが、混入したらディレクトリを飛び出さない）
    #[test]
    fn rawfs_rejects_unsafe_names() {
        let dir = clean_dir("rawfs");
        std::fs::create_dir_all(&dir).unwrap();
        let mut fs = HostFs { dir: dir.clone() };
        for bad in ["../evil", "a/b", ""] {
            assert!(fs.write_file(bad, b"x").is_err(), "write {bad:?}");
            assert!(fs.write_file_fast(bad, b"x").is_err(), "write_fast {bad:?}");
            assert!(fs.unlink(bad).is_err(), "unlink {bad:?}");
            assert!(fs.rename(bad, "ok").is_err(), "rename {bad:?}");
            assert_eq!(fs.read(bad).unwrap(), None, "read {bad:?}");
        }
        // 親ディレクトリを汚していない
        let parent_junk = dir.parent().unwrap().join("evil");
        assert!(!parent_junk.exists());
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
