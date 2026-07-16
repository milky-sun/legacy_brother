//! Storage 実装 — プロファイルディレクトリのファイル保存。
//!
//! キーは `[A-Za-z0-9_-]` のみ許可（パストラバーサル防止）。
//! JSON 化は shell の責務（architecture/02 §trait 契約）。

use std::path::PathBuf;

use hal::Storage;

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
        Ok(HostStorage { dir })
    }

    pub fn with_dir(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(HostStorage { dir })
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
        if let Some(path) = self.path_for(key) {
            // 書き込み失敗は黙殺せず stderr へ（shell はブラウザ継続）
            if let Err(e) = std::fs::write(&path, value) {
                eprintln!("storage put failed: {}: {e}", path.display());
            }
        } else {
            eprintln!("storage put rejected: invalid key {key:?}");
        }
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
    fn traversal_keys_rejected() {
        let mut s = temp_storage("trav");
        s.put("../evil", b"x");
        assert_eq!(s.get("../evil"), None);
        assert_eq!(s.get("a/b"), None);
        assert_eq!(s.get(""), None);
    }
}
