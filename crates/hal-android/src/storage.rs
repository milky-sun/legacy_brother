//! AndroidStorage — `hal::Storage` 実装（libc ファイル I/O・no_std）。
//!
//! 設計正典: docs/design/architecture/02_hal_contract.md §5.7（Android への波及＝アプリ内部ストレージの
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
use crate::set_errno;

/// read/write の 1 回ぶんのバッファ（**syscall 回数**の削減が根拠。読み出し全量は Vec に
/// 積むので瞬間メモリはバッファ幅と独立——implement/34 §4）。
const IO_CHUNK: usize = 64 * 1024;

/// read バッファの下限（小 blob でも 1〜2 回の read syscall で読み切れる幅）。
const MIN_IO_CHUNK: usize = 4 * 1024;

/// 作成するファイルの mode（アプリ専用領域・他アプリから読ませない）。
const FILE_MODE: c_int = 0o600;

/// state ディレクトリの mode。
const DIR_MODE: c_int = 0o700;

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

    /// write の実体。`sync=true` のときだけ close 前に fsync する（durability 契約）。
    /// 部分 write はループで詰め、EINTR は再試行、進捗ゼロ（`n == 0`）は EIO で打ち切る。
    fn write_impl(&mut self, name: &str, bytes: &[u8], sync: bool) -> Result<(), i32> {
        let fd = self.open_write(name)?;
        let mut off = 0usize;
        while off < bytes.len() {
            let len = core::cmp::min(IO_CHUNK, bytes.len() - off);
            // SAFETY: bytes[off..off+len] は有効な借用領域。write は読み取りのみ。
            let n = unsafe { libc::write(fd, bytes[off..].as_ptr() as *const c_void, len) };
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
        if sync {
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
        }
        close_fd(fd);
        Ok(())
    }
}

/// `StoreError` から errno を取り出す（`ProbeMismatch` は errno を持たない）。
fn probe_errno(e: &StoreError<i32>) -> Option<i32> {
    match e {
        StoreError::TempWrite { source, .. }
        | StoreError::Rename { source, .. }
        | StoreError::Remove { source, .. } => Some(*source),
        StoreError::InvalidKey | StoreError::ProbeMismatch { .. } => None,
    }
}

/// fd のファイルサイズ（`fstat`）。失敗・負値は `None`。
fn fstat_size(fd: c_int) -> Option<usize> {
    // SAFETY: st は fstat が全フィールドを埋める POD。fd は open 由来の有効な記述子。
    let mut st: libc::stat = unsafe { core::mem::zeroed() };
    let r = unsafe { libc::fstat(fd, &mut st) };
    if r != 0 || st.st_size < 0 {
        return None;
    }
    Some(st.st_size as usize)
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
        // バッファ幅はファイルサイズから決める（小 blob＝cookies/index に 64KiB を毎回
        // 確保しない・大 blob では syscall 回数を抑える。fstat 失敗時は IO_CHUNK）。
        let chunk = match fstat_size(fd) {
            Some(size) => size.clamp(MIN_IO_CHUNK, IO_CHUNK),
            None => IO_CHUNK,
        };
        let mut out: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; chunk];
        loop {
            // SAFETY: buf は chunk バイトの有効な可変領域。read は最大 chunk だけ書く。
            let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut c_void, chunk) };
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
        self.write_impl(name, bytes, true)
    }

    /// 再生成可能なデータ用（**fsync しない**）。HTTP キャッシュの本体/index は 1 ナビゲーションで
    /// サブリソースぶん put されるため、ここに fsync を課すと **blit も担う単一 engine スレッド**を
    /// 直列に塞ぐ（コードレビュー M-2）。crash consistency は rename atomicity で保たれる。
    fn write_file_fast(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
        self.write_impl(name, bytes, false)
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
            // readdir は**終端でもエラーでも NULL** を返す。区別するため errno を 0 に
            // クリアしてから呼び、NULL のとき errno を見る（コードレビュー m-8）。
            set_errno(0);
            // SAFETY: dp は opendir 由来の有効な DIR*。readdir は同 DIR に紐づく
            // エントリ（次の readdir/closedir まで有効）か、終端/エラーで NULL を返す。
            let ent = unsafe { libc::readdir(dp) };
            if ent.is_null() {
                let e = errno();
                if e != 0 {
                    // 部分リストのまま返すと「掃除できていないのに temp GC=0」に見えるので
                    // 観測可能にする（best-effort は維持＝Ok で返す）。
                    log::warn!("storage list: readdir 失敗 errno={} (部分リスト)", e);
                }
                break;
            }
            // SAFETY: ent は有効な dirent。d_name は NUL 終端の C 文字列。
            // addr_of! で参照を作らずポインタを取る（未整列フィールドの UB を避ける）。
            let name_ptr = unsafe { core::ptr::addr_of!((*ent).d_name) } as *const c_char;
            // SAFETY: name_ptr は NUL 終端の C 文字列。strlen は終端まで読むのみ。
            let len = unsafe { libc::strlen(name_ptr) };
            // SAFETY: [name_ptr, name_ptr+len) は有効な読み取り領域。
            // `c_char` は armv7 で u8・host（x86/Apple）で i8——キャストは target によって不要に
            // 見えるだけで、移植性のために残す（T-07）。
            #[allow(clippy::unnecessary_cast)]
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
        // ディレクトリ（資源枯渇・権限・SELinux）なら以後の get/put が黙って失敗し
        // cookie/cache が **silently ineffective** になる。write→read→unlink を 1 往復して
        // 実際に書けることを確かめる（temp 名で行うので残骸は起動時 GC が回収する）。
        //
        // 失敗の扱いは errno で分ける（コードレビュー M-3）:
        // - **資源枯渇（ENOSPC/EDQUOT）＝一過性**: レガシー端末では日常的に起こる。ここで
        //   `None`（=ブラウザが起動しない）にすると、privacy/性能の劣化より重い故障になる。
        //   ∴ **store を返して継続**する（jar はメモリ上で機能し、put が失敗するだけ＝
        //   空きが戻れば自然に永続が復帰する）。error ログで観測可能にする。
        // - **それ以外（EACCES/EROFS 等）＝設定・配線の不備**: 直さない限り回復しないので
        //   `None` で fail-fast（呼び手＝JNI create がハンドル 0 を返し Java がエラー表示）。
        let tag = s.temp_tag();
        if let Err(e) = s.store.probe(tag) {
            let code = probe_errno(&e);
            if code == Some(libc::ENOSPC) || code == Some(libc::EDQUOT) {
                log::error!(
                    "AndroidStorage: 空き容量不足で永続化できない（継続・永続なし） dir={} errno={:?}",
                    dir,
                    code
                );
            } else {
                log::error!(
                    "AndroidStorage: 書き込みプローブ失敗 dir={} errno={:?}",
                    dir,
                    code
                );
                return None;
            }
        }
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
            StoreError::ProbeMismatch { name } => {
                // put 経路では発生しない（probe 専用）
                log::warn!("storage put failed (probe): {}", name);
            }
        }
    }
}

impl AndroidStorage {
    /// put の実体（`durable=false` は fsync を省く＝再生成可能なデータ用・M-2）。
    fn put_inner(&mut self, key: &str, value: &[u8], durable: bool) {
        let tag = self.temp_tag();
        let r = if durable {
            self.store.put(key, value, tag)
        } else {
            self.store.put_fast(key, value, tag)
        };
        if let Err(e) = r {
            self.report_put(key, e);
        }
    }
}

impl hal::Storage for AndroidStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.store.get(key)
    }

    fn put(&mut self, key: &str, value: &[u8]) {
        self.put_inner(key, value, true);
    }

    fn remove(&mut self, key: &str) {
        if let Err(StoreError::Remove { name, source }) = self.store.remove(key) {
            log::warn!("storage remove failed: {} errno={}", name, source);
        }
    }
}

/// fetchmin の永続化面は hal::Storage をそのまま adapter する（hal-host と同型・architecture/02 §5.3）
impl fetchmin::StateStore for AndroidStorage {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        hal::Storage::get(self, key)
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        hal::Storage::put(self, key, value);
    }
    /// 再生成可能なデータ（HTTP キャッシュ）は fsync を省く（architecture/02 §5.7.1・storemin §保証）
    fn put_volatile(&mut self, key: &str, value: &[u8]) {
        self.put_inner(key, value, false);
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
        let dir = format!("{}/lb_android_store_{tag}.{}", std::env::temp_dir().display(), std::process::id());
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
        let dir = format!("{}/lb_android_store_gc.{}", std::env::temp_dir().display(), std::process::id());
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

    /// **プローブの本来の対象**＝「mkdir は通るが書けない dir」（設計レビュー M-2 の回収機構・
    /// コードレビュー m-1）。既存 dir を r-x にすると mkdir は EEXIST で通り、書き込みだけ
    /// EACCES になる——この経路で `None`（fail-fast）になることを固定する。
    #[test]
    fn existing_but_unwritable_dir_is_none() {
        // SAFETY: getuid は現在の uid を返すのみ。
        if unsafe { libc::getuid() } == 0 {
            return; // root は permission を無視するので検証にならない
        }
        let dir = format!("{}/lb_android_store_ro.{}", std::env::temp_dir().display(), std::process::id());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
        let opened = AndroidStorage::new(&dir);
        // 後始末（消せるように書き戻す）
        let _ = std::fs::set_permissions(
            &dir,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            opened.is_none(),
            "mkdir は通るが書けない dir はプローブで検出して fail-fast する"
        );
    }

    /// RawFs 層の防御（storemin は渡さないが、`list()` 由来の任意名が unlink へ渡るので
    /// ここは実際の外部入力面。混入してもディレクトリを飛び出さない＝コードレビュー m-7）
    #[test]
    fn rawfs_rejects_unsafe_names() {
        let dir = format!("{}/lb_android_store_rawfs.{}", std::env::temp_dir().display(), std::process::id());
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut fs = AndroidFs { dir: dir.clone() };
        for bad in ["../evil", "a/b", "", "a\0b"] {
            assert_eq!(fs.write_file(bad, b"x"), Err(AndroidFs::UNSAFE_NAME), "write {bad:?}");
            assert_eq!(
                fs.write_file_fast(bad, b"x"),
                Err(AndroidFs::UNSAFE_NAME),
                "write_fast {bad:?}"
            );
            assert_eq!(fs.unlink(bad), Err(AndroidFs::UNSAFE_NAME), "unlink {bad:?}");
            assert_eq!(fs.rename(bad, "ok"), Err(AndroidFs::UNSAFE_NAME), "rename {bad:?}");
            assert_eq!(fs.read(bad), Err(AndroidFs::UNSAFE_NAME), "read {bad:?}");
        }
        // 親ディレクトリを汚していない
        assert!(!std::path::Path::new(&format!("{}/evil", std::env::temp_dir().display())).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 再生成可能なデータの put（fsync 省略）も atomic に置換され temp を残さない
    #[test]
    fn volatile_put_is_atomic_and_visible() {
        use fetchmin::StateStore;
        let mut s = store("volatile");
        StateStore::put_volatile(&mut s, "cache_index", b"v1");
        assert_eq!(
            hal::Storage::get(&s, "cache_index").as_deref(),
            Some(&b"v1"[..])
        );
        StateStore::put_volatile(&mut s, "cache_index", b"v2-longer");
        assert_eq!(
            hal::Storage::get(&s, "cache_index").as_deref(),
            Some(&b"v2-longer"[..])
        );
        assert_eq!(names(&s), ["cache_index"], "temp 残骸なし");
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
