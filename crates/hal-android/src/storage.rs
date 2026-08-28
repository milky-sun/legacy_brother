//! AndroidStorage — `hal::Storage` 実装（libc ファイル I/O・no_std）。
//!
//! 設計正典: docs/design/roadmap/06_http_state.md §8（Android への波及＝アプリ内部ストレージの
//! ファイルを libc open/read/write/unlink で扱う）。判断の記録: docs/implement/34 §1.1・§1.2。
//!
//! **キー字種契約・atomic 置換（temp+rename）・起動時 temp GC は [`storemin`] が持つ**。
//! 本 module は「ディレクトリの所有」と「libc による byte I/O」＋「logcat 報告」だけを担う
//! （hal-host の `std::fs` 実装と同じ分界＝正しさのロジックは 2 度書かない）。
//!
//! **unsafe 例外領域**（DEVELOPMENT §4）: libc 直叩き。全 unsafe に `// SAFETY:`。
//!
//! ホスト（macOS/Linux）でも同一コードがコンパイル・動作する（libc の API が同じ）ため、
//! **実機が無くても実ファイル I/O の単体テストで検証できる**（本 module 末尾のテスト）。

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};

use storemin::{KeyStore, RawFs, StoreError, TempTag};

use crate::os_errno as errno;

/// read/write の 1 回ぶんのバッファ（**syscall 回数**の削減が根拠。読み出し全量は Vec に
/// 積むので瞬間メモリはバッファ幅と独立——implement/34 §4）。
const IO_CHUNK: usize = 64 * 1024;

/// 作成するファイルの mode（アプリ専用領域・他アプリから読ませない）。
const FILE_MODE: c_int = 0o600;

/// state ディレクトリの mode。
const DIR_MODE: c_int = 0o700;

/// 書き込みプローブのキーと値（`new` で put→get→remove する。他キーと衝突しない名前）。
const PROBE_KEY: &str = "probe";
const PROBE_VALUE: &[u8] = b"ok";

/// `dir/name` の NUL 終端バイト列を作る。
///
/// storemin が渡すのは有効キー（`[A-Za-z0-9_-]`）か temp 名（`.<key>.tmp.<pid>.<seq>`）のみで
/// `/` も `..` も含まない。万一の混入でディレクトリを飛び出さないよう防御的に弾く（`None`）。
/// 内部 NUL も拒否する（C 文字列の途中終端でパスがすり替わるのを防ぐ）。
fn join_cpath(dir: &str, name: &str) -> Option<Vec<u8>> {
    if name.is_empty()
        || name.contains('/')
        || name.contains("..")
        || name.as_bytes().contains(&0)
    {
        return None;
    }
    let mut p = format!("{dir}/{name}").into_bytes();
    p.push(0);
    Some(p)
}

/// storemin の OS 面（libc）。ディレクトリを所有する。
struct AndroidFs {
    dir: String,
}

impl AndroidFs {
    /// 防御的に弾いた名前を表すエラー（errno 空間と衝突しない負値）。
    const UNSAFE_NAME: i32 = -1;

    fn open_read(&self, name: &str) -> Result<c_int, i32> {
        let path = join_cpath(&self.dir, name).ok_or(AndroidFs::UNSAFE_NAME)?;
        loop {
            // SAFETY: path は NUL 終端の有効な借用。O_RDONLY の open は fd か -1 を返す。
            let fd = unsafe { libc::open(path.as_ptr() as *const c_char, libc::O_RDONLY) };
            if fd >= 0 {
                return Ok(fd);
            }
            let e = errno();
            if e != libc::EINTR {
                return Err(e);
            }
        }
    }

    fn open_write(&self, name: &str) -> Result<c_int, i32> {
        let path = join_cpath(&self.dir, name).ok_or(AndroidFs::UNSAFE_NAME)?;
        loop {
            // SAFETY: path は NUL 終端の有効な借用。可変長引数の mode は O_CREAT に対して必須。
            let fd = unsafe {
                libc::open(
                    path.as_ptr() as *const c_char,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                    FILE_MODE,
                )
            };
            if fd >= 0 {
                return Ok(fd);
            }
            let e = errno();
            if e != libc::EINTR {
                return Err(e);
            }
        }
    }
}

/// fd を閉じる（EINTR は再試行しない＝POSIX では close 後の fd 状態が未定義のため）。
fn close_fd(fd: c_int) {
    // SAFETY: fd は open 由来の有効な記述子。close は所有権を放棄するのみ。
    unsafe {
        libc::close(fd);
    }
}

impl RawFs for AndroidFs {
    /// errno（`AndroidFs::UNSAFE_NAME` は防御的に弾いた名前）。
    type Error = i32;

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Self::Error> {
        let fd = match self.open_read(name) {
            Ok(fd) => fd,
            Err(e) if e == libc::ENOENT => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut out: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; IO_CHUNK];
        loop {
            // SAFETY: buf は IO_CHUNK バイトの有効な可変領域。read は最大 IO_CHUNK だけ書く。
            let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut c_void, IO_CHUNK) };
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
                continue;
            }
            if n == 0 {
                close_fd(fd);
                return Ok(Some(out));
            }
            let e = errno();
            if e == libc::EINTR {
                continue;
            }
            close_fd(fd);
            return Err(e);
        }
    }

    /// create-or-truncate＋**fsync**（storemin の契約）。レガシー端末は電池抜き/電池切れが
    /// 日常で、遅延割り当て（ext4/f2fs）下に同期せず rename すると本体が 0 長になり得る
    /// （cookie jar 全損）——DEVELOPMENT §4.1-4 の durability 側をここで満たす。
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
        let fd = self.open_write(name)?;
        let mut off = 0usize;
        while off < bytes.len() {
            let len = core::cmp::min(IO_CHUNK, bytes.len() - off);
            // SAFETY: bytes[off..off+len] は有効な借用領域。write は読み取りのみ。
            let n = unsafe {
                libc::write(fd, bytes[off..].as_ptr() as *const c_void, len)
            };
            if n > 0 {
                off += n as usize; // 部分 write はループで詰める
                continue;
            }
            let e = errno();
            if n < 0 && e == libc::EINTR {
                continue;
            }
            close_fd(fd);
            // n == 0（進捗ゼロ）は無限ループを避け EIO 相当として返す
            return Err(if n < 0 { e } else { libc::EIO });
        }
        // 内容をストレージまで届けてから close→rename（durability 契約）。
        loop {
            // SAFETY: fd は open_write 由来の有効な記述子。fsync は書き戻しのみ。
            let r = unsafe { libc::fsync(fd) };
            if r == 0 {
                break;
            }
            let e = errno();
            if e != libc::EINTR {
                close_fd(fd);
                return Err(e);
            }
        }
        close_fd(fd);
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Self::Error> {
        let src = join_cpath(&self.dir, from).ok_or(AndroidFs::UNSAFE_NAME)?;
        let dst = join_cpath(&self.dir, to).ok_or(AndroidFs::UNSAFE_NAME)?;
        // SAFETY: 両者 NUL 終端の有効な借用。POSIX rename は同一 FS 内で atomic に置換する。
        let r = unsafe {
            libc::rename(src.as_ptr() as *const c_char, dst.as_ptr() as *const c_char)
        };
        if r == 0 {
            Ok(())
        } else {
            Err(errno())
        }
    }

    fn unlink(&mut self, name: &str) -> Result<(), Self::Error> {
        let path = join_cpath(&self.dir, name).ok_or(AndroidFs::UNSAFE_NAME)?;
        // SAFETY: path は NUL 終端の有効な借用。
        let r = unsafe { libc::unlink(path.as_ptr() as *const c_char) };
        if r == 0 {
            return Ok(());
        }
        let e = errno();
        if e == libc::ENOENT {
            Ok(()) // 不在は成功（storemin の契約）
        } else {
            Err(e)
        }
    }

    fn list(&self) -> Result<Vec<String>, Self::Error> {
        let mut cdir = self.dir.clone().into_bytes();
        cdir.push(0);
        // SAFETY: cdir は NUL 終端の有効な借用。opendir は DIR* か NULL を返す。
        let dp = unsafe { libc::opendir(cdir.as_ptr() as *const c_char) };
        if dp.is_null() {
            return Err(errno());
        }
        let mut out = Vec::new();
        loop {
            // SAFETY: dp は opendir 由来の有効な DIR*。readdir は同 DIR に紐づく
            // エントリ（次の readdir/closedir まで有効）か、終端/エラーで NULL を返す。
            let ent = unsafe { libc::readdir(dp) };
            if ent.is_null() {
                break;
            }
            // SAFETY: ent は有効な dirent。d_name は NUL 終端の C 文字列。
            // addr_of! で参照を作らずポインタを取る（未整列フィールドの UB を避ける）。
            let name_ptr = unsafe { core::ptr::addr_of!((*ent).d_name) } as *const c_char;
            // SAFETY: name_ptr は NUL 終端の C 文字列。strlen は終端まで読むのみ。
            let len = unsafe { libc::strlen(name_ptr) };
            // SAFETY: [name_ptr, name_ptr+len) は有効な読み取り領域。
            let bytes = unsafe { core::slice::from_raw_parts(name_ptr as *const u8, len) };
            if let Ok(s) = core::str::from_utf8(bytes) {
                out.push(s.to_string());
            }
        }
        // SAFETY: dp は opendir 由来で未 close。closedir は DIR* を解放する。
        unsafe {
            libc::closedir(dp);
        }
        Ok(out)
    }
}

/// `hal::Storage`／`fetchmin::StateStore` の Android 実装。
///
/// state は `<filesDir>/state/`（Java 用途と名前空間を分離——implement/34 §1.7）。
pub struct AndroidStorage {
    store: KeyStore<AndroidFs>,
}

impl AndroidStorage {
    /// `dir`（例: `/data/data/jp.legacybrother.shell/files/state`）を掘って開く。
    ///
    /// `mkdir` は best-effort（既存＝EEXIST は成功扱い）。**書き込み可能でない**（親不在・権限
    /// 不足）場合は `None` を返し、呼び手（JNI create）が fail-fast する（implement/34 §1.6）。
    pub fn new(dir: &str) -> Option<Self> {
        if dir.is_empty() || dir.as_bytes().contains(&0) {
            log::error!("AndroidStorage: 不正な dir");
            return None;
        }
        let mut cdir = dir.to_string().into_bytes();
        cdir.push(0);
        // SAFETY: cdir は NUL 終端の有効な借用。
        let r = unsafe { libc::mkdir(cdir.as_ptr() as *const c_char, DIR_MODE as libc::mode_t) };
        if r != 0 {
            let e = errno();
            if e != libc::EEXIST {
                log::error!("AndroidStorage: mkdir 失敗 errno={}", e);
                return None;
            }
        }
        let mut s = AndroidStorage {
            store: KeyStore::new(AndroidFs {
                dir: dir.to_string(),
            }),
        };
        // **書き込みプローブ**（設計レビュー M-2）: mkdir が成功（or EEXIST）でも、書けない
        // ディレクトリ（ストレージ枯渇・権限・SELinux）なら以後の get/put が黙って失敗し
        // cookie/cache が **silently ineffective** になる。put→get→remove を 1 往復して
        // 実際に書けることを確かめ、駄目なら None（呼び手＝JNI create が fail-fast する）。
        let tag = s.temp_tag();
        if s.store.put(PROBE_KEY, PROBE_VALUE, tag).is_err()
            || s.store.get(PROBE_KEY).as_deref() != Some(PROBE_VALUE)
        {
            log::error!("AndroidStorage: 書き込みプローブ失敗 dir={}", dir);
            return None;
        }
        let _ = s.store.remove(PROBE_KEY);
        // 起動時 GC: 前回クラッシュ/kill で残った temp 残骸を掃除（本体キー・`.tmp.` 無し
        // dotfile は巻き込まない＝述語は storemin::is_temp_name）。
        let swept = s.store.sweep_temp();
        log::info!("AndroidStorage: dir={} temp GC={} 件", dir, swept);
        Some(s)
    }

    /// atomic put の temp タグ（pid＋**storemin が持つプロセス内共有連番**＝
    /// 同一 dir に 2 インスタンスができても temp 名が衝突しない）。
    fn temp_tag(&self) -> TempTag {
        // SAFETY: getpid は現プロセス ID を返すのみ（引数なし・失敗しない）。
        let pid = unsafe { libc::getpid() } as u32;
        storemin::next_tag(pid)
    }

    fn report_put(&self, key: &str, e: StoreError<i32>) {
        match e {
            StoreError::InvalidKey => {
                log::warn!("storage put rejected: invalid key {}", key);
            }
            StoreError::TempWrite { name, source } => {
                log::warn!("storage put failed (tmp write): {} errno={}", name, source);
            }
            StoreError::Rename { name, source } => {
                log::warn!("storage put failed (rename): {} errno={}", name, source);
            }
            StoreError::Remove { name, source } => {
                log::warn!("storage put failed (unlink): {} errno={}", name, source);
            }
        }
    }
}

impl hal::Storage for AndroidStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.store.get(key)
    }

    fn put(&mut self, key: &str, value: &[u8]) {
        let tag = self.temp_tag();
        if let Err(e) = self.store.put(key, value, tag) {
            self.report_put(key, e);
        }
    }

    fn remove(&mut self, key: &str) {
        if let Err(StoreError::Remove { name, source }) = self.store.remove(key) {
            log::warn!("storage remove failed: {} errno={}", name, source);
        }
    }
}

/// fetchmin の永続化面は hal::Storage をそのまま adapter する（hal-host と同型・roadmap/06 §4）
impl fetchmin::StateStore for AndroidStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        hal::Storage::get(self, key)
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        hal::Storage::put(self, key, value);
    }
    fn remove(&mut self, key: &str) {
        hal::Storage::remove(self, key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal::Storage as _;

    /// ホストの一時ディレクトリに実 store を開く（libc I/O をそのまま検証）。
    fn store(tag: &str) -> AndroidStorage {
        let dir = format!("{}/lb_android_store_{tag}", std::env::temp_dir().display());
        let _ = std::fs::remove_dir_all(&dir);
        AndroidStorage::new(&dir).expect("open")
    }

    fn names(s: &AndroidStorage) -> Vec<String> {
        let mut v: Vec<String> = s
            .store
            .fs()
            .list()
            .unwrap()
            .into_iter()
            .filter(|n| n != "." && n != "..")
            .collect();
        v.sort();
        v
    }

    #[test]
    fn roundtrip_real_io() {
        let mut s = store("rt");
        s.put("cookies", b"v1\tvalue");
        assert_eq!(s.get("cookies").as_deref(), Some(&b"v1\tvalue"[..]));
        assert_eq!(s.get("nothing"), None);
    }

    #[test]
    fn overwrite_and_no_temp_left() {
        let mut s = store("ow");
        s.put("cookies", b"old");
        s.put("cookies", b"newer-and-longer");
        assert_eq!(s.get("cookies").as_deref(), Some(&b"newer-and-longer"[..]));
        assert_eq!(names(&s), ["cookies"], "temp 残骸なし");
    }

    #[test]
    fn invalid_key_creates_nothing() {
        let mut s = store("badkey");
        s.put("../evil", b"x");
        s.put("a/b", b"y");
        s.put("", b"z");
        assert_eq!(s.get("../evil"), None);
        assert!(names(&s).is_empty(), "本体も temp も作らない");
    }

    #[test]
    fn remove_deletes_and_tolerates_missing() {
        let mut s = store("rm");
        s.put("cache_x", b"data");
        s.remove("cache_x");
        assert_eq!(s.get("cache_x"), None);
        s.remove("cache_x"); // 不在は無害
        s.remove("../evil"); // 不正キーも無害
    }

    #[test]
    fn large_value_survives_chunking() {
        let mut s = store("big");
        let data: Vec<u8> = (0..(IO_CHUNK * 2 + 12345)).map(|i| (i % 251) as u8).collect();
        s.put("cache_big", &data);
        assert_eq!(s.get("cache_big").as_deref(), Some(&data[..]));
    }

    /// 起動時 GC: crash 残骸（temp）だけ消し、本体と `.tmp.` 無し dotfile は残す
    #[test]
    fn init_sweeps_orphan_temp() {
        let dir = format!("{}/lb_android_store_gc", std::env::temp_dir().display());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/cookies"), b"[1]").unwrap();
        std::fs::write(format!("{dir}/.cookies.tmp.123.0"), b"partial").unwrap();
        std::fs::write(format!("{dir}/.cache_index.tmp.9.7"), b"partial2").unwrap();
        std::fs::write(format!("{dir}/.keep"), b"x").unwrap();
        let s = AndroidStorage::new(&dir).expect("open");
        assert_eq!(names(&s), [".keep", "cookies"]);
        assert_eq!(s.get("cookies").as_deref(), Some(&b"[1]"[..]));
    }

    /// 掘れないディレクトリは None（JNI create の fail-fast 根拠）
    #[test]
    fn unwritable_dir_is_none() {
        assert!(AndroidStorage::new("/proc/nonexistent/state").is_none());
        assert!(AndroidStorage::new("").is_none());
    }

    /// StateStore 面（fetchmin が使う）が Storage 面と同一の値を見る
    #[test]
    fn statestore_face_agrees() {
        use fetchmin::StateStore;
        let mut s = store("ss");
        StateStore::put(&mut s, "cookies", b"abc");
        assert_eq!(StateStore::get(&s, "cookies").as_deref(), Some(&b"abc"[..]));
        assert_eq!(hal::Storage::get(&s, "cookies").as_deref(), Some(&b"abc"[..]));
        StateStore::remove(&mut s, "cookies");
        assert_eq!(StateStore::get(&s, "cookies"), None);
    }
}
