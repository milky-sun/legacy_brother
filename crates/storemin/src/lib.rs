//! storemin — key-value 永続化の共有機構（キー字種契約・atomic 置換・temp GC）。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §5.7、
//! 判断の記録は docs/implement/34_android_http_state_plan.md §1.2。
//!
//! **なぜ crate として切るか**: `hal::Storage` の実装は OS ごとに 2 つ（hal-host=`std::fs`・
//! hal-android=libc）あるが、**壊れ方は OS に依らない**——キー字種を誤れば temp が本体として
//! 読まれ、temp 名書式が実装間で食い違えば起動時 GC が本体を消す/掃除しない、部分書きを
//! 許せばプロセス中断でデータ損失（DEVELOPMENT §4.1-4 に正典化された既出バグ族）。
//! ∴ **byte を触る面（[`RawFs`]）だけを OS 側に残し、正しさのロジックは本 crate 一箇所**に置く。
//!
//! `#![no_std]`＋alloc・**依存ゼロ**・時計もプロセス ID も持たない（temp タグは [`TempTag`] で
//! 呼び手が注入する＝httpmin が時刻を Stream 側へ置いたのと同じ流儀）。
//!
//! ## 保証（crash consistency と durability を分離して宣言する——DEVELOPMENT §4.1-4）
//! [`KeyStore::put`] は **temp へ書き切ってから同一ディレクトリ内で rename** する。
//!
//! - **crash consistency（プロセス死・ページキャッシュ生存）**: POSIX rename は atomic ゆえ、
//!   kill/panic でも本体は「旧完全 or 新完全」のいずれかになる。**保証する**。
//! - **power-loss durability（電源断）**: [`KeyStore::put`] は [`RawFs::write_file`] に
//!   **fsync 相当までを契約として要求する**（実装が守る）。ゆえに電源断でも本体は
//!   「旧完全 or 新完全」を保つ——遅延割り当て（ext4/f2fs）下で temp を同期せず rename すると、
//!   rename 後の本体が 0 長になり得る（cookie jar 全損）ため、レガシー端末（電池抜き・
//!   電池切れが日常）ではこれを非目標にできない。
//! - **再生成可能なデータは fsync しない**（[`KeyStore::put_fast`]／[`RawFs::write_file_fast`]）:
//!   失っても再取得できるだけの blob（HTTP キャッシュの本体とインデックス等）に fsync を課すと、
//!   put 頻度の高い経路（1 ナビゲーションでサブリソースぶん）で**単一 UI/engine スレッドを
//!   直列に塞ぐ**。crash consistency（rename atomicity）は `put_fast` でも保たれ、
//!   壊れるのは「最後の数世代の更新」だけ＝キャッシュは失っても正しさに影響しない
//!   （呼び手がどちらを使うかを選ぶ。既定は安全側の `put`）。
//! - **rename 自体の durability（親 dir の fsync）は目標外**: 電源断で rename が失われても
//!   本体は「旧完全」のままで、上の保証を破らない（1 世代ぶんの更新が消えるだけ）。
//!
//! crash で残る temp 残骸は [`KeyStore::sweep_temp`]（起動時 GC）が掃除し、temp 名は
//! **有効キーになり得ない**ため [`KeyStore::get`] からは決して読まれない。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// temp ファイル名の中置マーカー。`.<key>.tmp.<pid>.<seq>` の `.tmp.` 部分。
const TEMP_INFIX: &str = ".tmp.";

/// キーとして許すのは `[A-Za-z0-9_-]` の非空列（パストラバーサル防止）。
///
/// `.` `/` を含まないことが重要な不変条件——temp 名（`.` 始まり）と交差せず、
/// ディレクトリ区切りを含まないため adapter は「dir と結合するだけ」で安全になる。
pub fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// atomic put の中間ファイル名を作る（`.<key>.tmp.<pid>.<seq>`）。
///
/// pid＋seq でプロセス間・プロセス内の temp 衝突を排除する（並行 writer の temp 相互破壊回避）。
/// 先頭 `.` により [`is_valid_key`] が false＝本体キーとして読まれない。
pub fn temp_name(key: &str, tag: TempTag) -> String {
    format!(".{key}{TEMP_INFIX}{}.{}", tag.pid, tag.seq)
}

/// 起動時 GC の対象述語＝「`.` 始まり かつ `.tmp.` を含む」名前。
///
/// [`temp_name`] と**対で**ここに置く（書式と述語が別 crate に散ると GC が本体を消す/掃除しない）。
/// `.tmp.` を含まない無関係な dotfile は巻き込まない。
///
/// ⚠️ 述語は [`temp_name`] の生成物より**わずかに広い**（`.tmp.foo` のような他人の dotfile も
/// 該当する）。store は専用ディレクトリを専有する前提なので実害は無いが、
/// 共有ディレクトリで使うなら述語を厳密化すること。
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.contains(TEMP_INFIX)
}

/// 永続化書式（行指向テキスト）の**フィールド escape**＝TAB/CR/LF/`%` を `%XX` に。
///
/// **なぜ storemin に置くか**: 直列化する値（cookie の name/value・履歴の title 等）は、
/// 区切り文字（`\t`）や行区切り（`\n`）を含むと**行がずれて別のレコードに化ける**。
/// 壊れ方は OS にも値の意味にも依らない——∴ 述語は 1 実装に集約する
/// （[`KeyStore`] が「キーとファイル名の字種」を集約するのと同じ理由）。
/// 実装の出自は `fetchmin::cookie`（v1 TSV の cookie jar）で、そこから昇格した。
///
/// **`\r` を必ず含める**のが要点: `str::lines()` は行末 CR を落とすため、CR を素通しすると
/// round-trip で値が無言で変わる。`%` を escape するのは `%XX` 自体を曖昧にしないため。
pub fn escape_field(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'\t' | b'\r' | b'\n' | b'%' => {
                bytes.push(b'%');
                bytes.push(HEX[usize::from(b >> 4)]);
                bytes.push(HEX[usize::from(b & 0xf)]);
            }
            _ => bytes.push(b),
        }
    }
    // 入力は UTF-8・escape 対象は ASCII のみ→常に有効 UTF-8
    String::from_utf8(bytes).unwrap_or_default()
}

/// [`escape_field`] の逆。壊れた `%XX`・非 UTF-8 は `None`＝**その行を捨てる**
/// （寛容回復＝1 行の破損で store 全体を失わない）。
pub fn unescape_field(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(core::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// atomic put の中間ファイル名に使う一意タグ。**生成は [`next_tag`]** を使う
/// （連番を実装ごとに持つと、同一ディレクトリに 2 インスタンスを作った瞬間に
/// temp 名が衝突する＝pid+seq 方式の目的が失われる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempTag {
    /// プロセス ID（別プロセスの temp と衝突しないため）。呼び手が OS から取って渡す。
    pub pid: u32,
    /// プロセス内の連番（同一プロセスの並行/連続 put が相互破壊しないため）。
    pub seq: u32,
}

/// temp 連番（**プロセス内で共有**）。同一ディレクトリに複数の store インスタンスが
/// できても temp 名が衝突しないための一意化（correctness には非依存の安全策）。
static TEMP_SEQ: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// 次の temp タグを作る（pid は呼び手が OS から取る＝本 crate は OS を知らない）。
pub fn next_tag(pid: u32) -> TempTag {
    TempTag {
        pid,
        seq: TEMP_SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
    }
}

/// put/remove の失敗。呼び手（`hal::Storage` 実装）が OS の作法で報告する
/// （stderr / logcat）。`source` は [`RawFs::Error`] をそのまま運ぶ（情報を落とさない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError<E> {
    /// キー字種違反（本体も temp も作らない＝検証先行）。
    InvalidKey,
    /// temp への書き込みに失敗（本体は無改変。temp は後始末済み）。
    TempWrite { name: String, source: E },
    /// temp→本体の rename に失敗（本体は無改変。temp は後始末済み）。
    Rename { name: String, source: E },
    /// 本体の削除に失敗（不在は成功扱いゆえここには来ない）。
    Remove { name: String, source: E },
    /// 書き込みプローブが書けたのに読み戻せない/内容が違う（[`KeyStore::probe`]）。
    ProbeMismatch { name: String },
}

/// key-value ストアが借りる OS 面——**ファイル名と byte 列だけ**。
///
/// ディレクトリは実装が所有する（本 crate は名前しか知らない＝パス組み立ては OS 実装の責務）。
/// 渡される `name` は [`is_valid_key`] を満たすキー、または [`temp_name`] の生成物のみで、
/// **`/` も `..` も含まない**（実装は防御的に弾いてよい）。
pub trait RawFs {
    /// OS のエラー型（`std::io::Error` / errno 等）。報告のため `Debug` を要求する。
    type Error: core::fmt::Debug;

    /// 読む。不在は `Ok(None)`。
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Self::Error>;
    /// 新規作成 or 切り詰めて書く（create-or-truncate。内容を全部書き切る）。
    ///
    /// **契約**: 戻る時点で内容がストレージまで届いていること（fsync 相当）。
    /// 遅延割り当て下で「rename 後に 0 長」になる事故を防ぐための要求（§保証）。
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error>;

    /// 同上だが **fsync しない**（再生成可能なデータ用）。既定は安全側＝[`RawFs::write_file`]
    /// へ委譲するので、実装は必要になったときだけ上書きすればよい。
    fn write_file_fast(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
        self.write_file(name, bytes)
    }
    /// 同一ディレクトリ内で置換 rename（atomic であること）。
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Self::Error>;
    /// 削除。**不在は `Ok(())`**（冪等）。
    fn unlink(&mut self, name: &str) -> Result<(), Self::Error>;
    /// ディレクトリ内の名前一覧（GC 用・順序は不定）。
    fn list(&self) -> Result<Vec<String>, Self::Error>;
}

/// キー検証＋atomic 置換＋temp GC を持つ key-value ストア本体。
pub struct KeyStore<F: RawFs> {
    fs: F,
}

impl<F: RawFs> KeyStore<F> {
    pub fn new(fs: F) -> Self {
        KeyStore { fs }
    }

    /// 下位 OS 面への参照（報告用のパス整形などに使う）。
    pub fn fs(&self) -> &F {
        &self.fs
    }

    /// 読む。**不正キー・不在・読み取りエラーはすべて `None`**
    /// （壊れた 1 キーで起動不能にしない＝寛容回復）。
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        if !is_valid_key(key) {
            return None;
        }
        self.fs.read(key).ok().flatten()
    }

    /// atomic に書く: **キー検証 → temp write → rename → 失敗時 temp 後始末**。
    ///
    /// 不正キーは本体も temp も作らずに `InvalidKey`。中断されても本体は
    /// 「旧完全 or 新完全」（§保証）。
    pub fn put(
        &mut self,
        key: &str,
        value: &[u8],
        tag: TempTag,
    ) -> Result<(), StoreError<F::Error>> {
        self.put_with(key, value, tag, true)
    }

    /// `put` と同じ atomic 置換だが **fsync しない**（再生成可能なデータ用・§保証）。
    /// crash consistency（「旧完全 or 新完全」）は保たれ、失うのは最後の数世代だけ。
    pub fn put_fast(
        &mut self,
        key: &str,
        value: &[u8],
        tag: TempTag,
    ) -> Result<(), StoreError<F::Error>> {
        self.put_with(key, value, tag, false)
    }

    fn put_with(
        &mut self,
        key: &str,
        value: &[u8],
        tag: TempTag,
        durable: bool,
    ) -> Result<(), StoreError<F::Error>> {
        if !is_valid_key(key) {
            return Err(StoreError::InvalidKey);
        }
        let tmp = temp_name(key, tag);
        let written = if durable {
            self.fs.write_file(&tmp, value)
        } else {
            self.fs.write_file_fast(&tmp, value)
        };
        if let Err(e) = written {
            let _ = self.fs.unlink(&tmp);
            return Err(StoreError::TempWrite { name: tmp, source: e });
        }
        if let Err(e) = self.fs.rename(&tmp, key) {
            let _ = self.fs.unlink(&tmp);
            return Err(StoreError::Rename { name: tmp, source: e });
        }
        Ok(())
    }

    /// **書き込みプローブ**: 実際に書けるかを 1 往復（write→read→unlink）で確かめる。
    ///
    /// `mkdir` が成功（or EEXIST）でも書けないディレクトリ（資源枯渇・権限・SELinux）はあり、
    /// そこで store を使い始めると**永続に依存する機能が黙って無効**になる。呼び手は初期化時に
    /// これを呼んで検出する（挙動＝fail-fast か degrade かは呼び手が決める）。
    /// **temp 名で行う**ので、unlink に失敗して残っても起動時 GC が回収する。
    pub fn probe(&mut self, tag: TempTag) -> Result<(), StoreError<F::Error>> {
        const PROBE_BYTES: &[u8] = b"ok";
        let name = temp_name("probe", tag);
        if let Err(e) = self.fs.write_file(&name, PROBE_BYTES) {
            let _ = self.fs.unlink(&name);
            return Err(StoreError::TempWrite { name, source: e });
        }
        let read_back = self.fs.read(&name);
        let _ = self.fs.unlink(&name);
        match read_back {
            Ok(Some(v)) if v == PROBE_BYTES => Ok(()),
            Ok(_) => Err(StoreError::ProbeMismatch { name }),
            Err(e) => Err(StoreError::TempWrite { name, source: e }),
        }
    }

    /// 消す。**不正キーは何もしない**（`Ok`）・不在も `Ok`（[`RawFs::unlink`] の契約）。
    pub fn remove(&mut self, key: &str) -> Result<(), StoreError<F::Error>> {
        if !is_valid_key(key) {
            return Ok(());
        }
        self.fs.unlink(key).map_err(|e| StoreError::Remove {
            name: String::from(key),
            source: e,
        })
    }

    /// 起動時 GC: 前回クラッシュで残った temp 残骸だけを掃除する（best-effort・
    /// 列挙/削除の失敗は無視）。本体キーや `.tmp.` を含まない dotfile は巻き込まない。
    ///
    /// 戻り＝**unlink を試みた temp 名の数**（「実際に消えた数」ではない——[`RawFs::unlink`] は
    /// 不在を成功として扱う契約ゆえ、列挙後に消えた名前も成功に見える。ログ・テストで
    /// 「掃除対象が幾つ見えたか」を示す値として読む）。
    pub fn sweep_temp(&mut self) -> usize {
        let Ok(names) = self.fs.list() else {
            return 0;
        };
        let mut n = 0;
        for name in names {
            if is_temp_name(&name) {
                n += 1;
                let _ = self.fs.unlink(&name);
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::string::ToString;

    /// メモリ上の RawFs。`fail_write`/`fail_rename` で失敗注入する。
    #[derive(Default)]
    struct MemFs {
        files: BTreeMap<String, Vec<u8>>,
        fail_write: bool,
        fail_rename: bool,
    }

    impl RawFs for MemFs {
        type Error = &'static str;

        fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Self::Error> {
            Ok(self.files.get(name).cloned())
        }
        fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), Self::Error> {
            if self.fail_write {
                return Err("write");
            }
            self.files.insert(name.to_string(), bytes.to_vec());
            Ok(())
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Self::Error> {
            if self.fail_rename {
                return Err("rename");
            }
            let Some(v) = self.files.remove(from) else {
                return Err("missing");
            };
            self.files.insert(to.to_string(), v);
            Ok(())
        }
        fn unlink(&mut self, name: &str) -> Result<(), Self::Error> {
            self.files.remove(name);
            Ok(())
        }
        fn list(&self) -> Result<Vec<String>, Self::Error> {
            Ok(self.files.keys().cloned().collect())
        }
    }

    fn tag(seq: u32) -> TempTag {
        TempTag { pid: 4242, seq }
    }

    #[test]
    fn roundtrip_and_overwrite() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("bookmarks", b"[1]", tag(0)).unwrap();
        assert_eq!(s.get("bookmarks").as_deref(), Some(&b"[1]"[..]));
        s.put("bookmarks", b"[1,2]", tag(1)).unwrap();
        assert_eq!(s.get("bookmarks").as_deref(), Some(&b"[1,2]"[..]));
        assert_eq!(s.get("nothing"), None);
    }

    #[test]
    fn put_leaves_no_temp_on_success() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("cookies", b"v1", tag(0)).unwrap();
        let names = s.fs().list().unwrap();
        assert_eq!(names, ["cookies"]);
    }

    #[test]
    fn invalid_key_creates_nothing() {
        let mut s = KeyStore::new(MemFs::default());
        for bad in ["../evil", "a/b", "", "with.dot", "空白 あり"] {
            assert!(matches!(
                s.put(bad, b"x", tag(0)),
                Err(StoreError::InvalidKey)
            ));
            assert_eq!(s.get(bad), None);
        }
        assert!(s.fs().list().unwrap().is_empty(), "本体も temp も作らない");
    }

    #[test]
    fn write_failure_keeps_body_and_cleans_temp() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("cookies", b"old", tag(0)).unwrap();
        s.fs.fail_write = true;
        let e = s.put("cookies", b"new", tag(1)).unwrap_err();
        assert!(matches!(e, StoreError::TempWrite { .. }));
        assert_eq!(s.get("cookies").as_deref(), Some(&b"old"[..]), "本体は無改変");
        assert_eq!(s.fs().list().unwrap(), ["cookies"], "temp 残骸なし");
    }

    #[test]
    fn rename_failure_keeps_body_and_cleans_temp() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("cookies", b"old", tag(0)).unwrap();
        s.fs.fail_rename = true;
        let e = s.put("cookies", b"new", tag(1)).unwrap_err();
        assert!(matches!(e, StoreError::Rename { .. }));
        assert_eq!(s.get("cookies").as_deref(), Some(&b"old"[..]), "本体は無改変");
        assert_eq!(s.fs().list().unwrap(), ["cookies"], "temp 残骸なし");
    }

    #[test]
    fn remove_deletes_and_tolerates_missing_and_invalid() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("cache_x", b"data", tag(0)).unwrap();
        s.remove("cache_x").unwrap();
        assert_eq!(s.get("cache_x"), None);
        s.remove("cache_x").unwrap(); // 不在は成功
        s.remove("../evil").unwrap(); // 不正キーは何もしない
    }

    #[test]
    fn sweep_removes_only_temp() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("bookmarks", b"[1]", tag(0)).unwrap();
        // クラッシュ残骸と、`.tmp.` を含まない無関係 dotfile を植える
        s.fs.files.insert(temp_name("bookmarks", tag(9)), b"partial".to_vec());
        s.fs.files.insert(temp_name("history", tag(3)), b"partial2".to_vec());
        s.fs.files.insert(".keep".to_string(), b"x".to_vec());
        assert_eq!(s.sweep_temp(), 2);
        assert_eq!(s.fs().list().unwrap(), [".keep", "bookmarks"]);
    }

    /// temp 名は決して有効キーでない（get から読めない不変条件）＝書式と字種契約の交差不可。
    #[test]
    fn temp_names_are_never_valid_keys() {
        for key in ["cookies", "cache_index", "a", "Z-9_"] {
            let t = temp_name(key, tag(7));
            assert!(is_temp_name(&t), "{t}");
            assert!(!is_valid_key(&t), "{t} は本体キーになり得ない");
        }
        // 逆向き: 有効キーは GC 対象にならない
        for key in ["cookies", "cache_index", "a", "Z-9_"] {
            assert!(!is_temp_name(key), "{key}");
        }
    }

    /// プローブは書けるとき Ok・書けないとき Err（temp 名ゆえ残骸は GC 対象）
    #[test]
    fn probe_detects_writability() {
        let mut s = KeyStore::new(MemFs::default());
        assert!(s.probe(tag(0)).is_ok());
        assert!(s.fs().list().unwrap().is_empty(), "プローブは後始末する");
        s.fs.fail_write = true;
        assert!(matches!(s.probe(tag(1)), Err(StoreError::TempWrite { .. })));
        // プローブ名は temp 書式＝unlink 失敗で残っても起動時 GC が回収できる
        assert!(is_temp_name(&temp_name("probe", tag(2))));
    }

    /// put_fast も atomic 置換（fsync しないだけ）＝本体は旧完全 or 新完全
    #[test]
    fn put_fast_is_atomic_too() {
        let mut s = KeyStore::new(MemFs::default());
        s.put("cache_index", b"v1", tag(0)).unwrap();
        s.put_fast("cache_index", b"v2", tag(1)).unwrap();
        assert_eq!(s.get("cache_index").as_deref(), Some(&b"v2"[..]));
        assert_eq!(s.fs().list().unwrap(), ["cache_index"], "temp 残骸なし");
        s.fs.fail_rename = true;
        assert!(matches!(
            s.put_fast("cache_index", b"v3", tag(2)),
            Err(StoreError::Rename { .. })
        ));
        assert_eq!(s.get("cache_index").as_deref(), Some(&b"v2"[..]), "本体は無改変");
    }

    /// フィールド escape は TAB/CR/LF/% を round-trip する。
    /// **`\r` が要点**——`lines()` が行末 CR を落とすので、素通しすると値が無言で変わる。
    #[test]
    fn escape_field_round_trips_separators() {
        for v in [
            "plain",
            "tab\there",
            "cr\rhere",
            "lf\nhere",
            "pct%20here",
            "全部\t\r\n%混在",
            "",
        ] {
            let e = escape_field(v);
            assert!(!e.contains('\t') && !e.contains('\r') && !e.contains('\n'), "{v:?} → {e:?}");
            assert_eq!(unescape_field(&e).as_deref(), Some(v));
        }
    }

    /// 壊れた `%XX` は None＝呼び手がその行を捨てる（寛容回復）
    #[test]
    fn unescape_field_rejects_broken_escapes() {
        assert_eq!(unescape_field("%"), None);
        assert_eq!(unescape_field("%2"), None);
        assert_eq!(unescape_field("%zz"), None);
        // 非 UTF-8 になる byte 列も None（%FF 単独）
        assert_eq!(unescape_field("%FF"), None);
    }

    /// next_tag はプロセス内で単調＝別インスタンス間でも temp 名が衝突しない
    #[test]
    fn next_tag_is_process_wide_unique() {
        let a = next_tag(7);
        let b = next_tag(7);
        assert_eq!(a.pid, 7);
        assert_ne!(a.seq, b.seq, "同一 pid でも seq が進む");
        assert_ne!(temp_name("cookies", a), temp_name("cookies", b));
    }

    /// pid/seq が違えば temp 名は衝突しない（並行 writer の相互破壊回避）
    #[test]
    fn temp_names_are_unique_per_tag() {
        let a = temp_name("cookies", TempTag { pid: 1, seq: 0 });
        let b = temp_name("cookies", TempTag { pid: 1, seq: 1 });
        let c = temp_name("cookies", TempTag { pid: 2, seq: 0 });
        assert_ne!(a, b);
        assert_ne!(a, c);
    }
}
