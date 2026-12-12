//! hal-android — Android(API19+) 向け JNI cdylib（no_std core 群を同梱する OS adapter）。
//!
//! 設計正典: docs/design/roadmap/02_android_port.md。実装記録: docs/implement/18_hal_android_plan.md。
//!
//! **増分1（本コミット）＝crate 骨格＋ログ機構のみ**。Net(hal::Net)・JNI 境界・Java シェルは後続増分。
//!
//! ## 構造の要点
//! - `#[cfg(target_os = "android")]` で no_std 機構（bionic 委譲アロケータ・panic handler・
//!   `__android_log_write` FFI・`JNI_OnLoad`・unwind スタブ）を隔離する。純粋ロジック
//!   （レベル写像 `android_priority`・メッセージ整形 `format_message`）は**全ターゲット共通**で
//!   コンパイルし、ホスト（macOS 等）で `cargo test` の単体テストに乗せる。
//! - これは DEVELOPMENT §4「unsafe 原則禁止」の明示的例外領域。全 unsafe に `// SAFETY:` を義務付ける。
//!   core 9 crate・hal trait は無改変（唯一の例外＝no_std `log` facade の計装）。
#![cfg_attr(target_os = "android", no_std)]

extern crate alloc;

mod net;
mod session;
mod storage;
pub use net::AndroidNet;
pub use session::Session;
pub use storage::AndroidStorage;

/// `hal::Clock` 実装（履歴のタイムスタンプ源）。
///
/// **壁時計の時刻源（`libc::time`）を ms 化するだけ**。履歴の表示は分単位（`pagemin::history` の
/// `fmt_ts`）なので ms 精度に用途は無い（implement/37 §2.1）。取得の期限には別に単調な時計
/// （`clock_gettime(CLOCK_MONOTONIC)`・net.rs の `monotonic_ms`）を使う。`clock_gettime` は 2026-12-12 に
/// 足した bionic のシンボルで、API19 の sysroot の libc.so にあることを照合した。
pub struct AndroidClock;

impl hal::Clock for AndroidClock {
    fn unix_millis(&self) -> u64 {
        net::now_unix().saturating_mul(1000)
    }
}

// JNI 境界は android 限定（JVM 前提・jni-sys 使用）。ロジックは session.rs（host テスト済み）に委譲。
#[cfg(target_os = "android")]
mod jni;

use alloc::vec::Vec;
use log::{Level, Record};

/// logcat のタグ（NUL 終端 C 文字列）。roadmap/02 §ログ機構で固定。
/// android の write_log_raw 専用。ホストの非テストビルドでは未使用（no-op logger）。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const TAG: &[u8] = b"legacy_brother\0";

// ---- OS 面の共有ヘルパ（net.rs / storage.rs が共有）----

/// 直近の errno。OS ごとにアクセス方法が違う（libc 直叩きの唯一の窓口＝実装間で
/// 取り方が食い違わないよう 1 箇所に置く）。
#[cfg(target_os = "android")]
pub(crate) fn os_errno() -> i32 {
    // SAFETY: __errno() は bionic の有効な errno ポインタを返す。
    unsafe { *libc::__errno() }
}
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) fn os_errno() -> i32 {
    // SAFETY: __error() は Darwin の有効な errno ポインタを返す。
    unsafe { *libc::__error() }
}
#[cfg(target_os = "linux")]
pub(crate) fn os_errno() -> i32 {
    // SAFETY: __errno_location() は glibc/musl の有効な errno ポインタを返す。
    unsafe { *libc::__errno_location() }
}
#[cfg(not(any(
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "linux"
)))]
pub(crate) fn os_errno() -> i32 {
    compile_error!("os_errno: 未対応ターゲット（android/darwin/linux のみ）");
}

/// errno を書き換える（`readdir` のように「NULL が終端かエラーか」を errno で判別する
/// API のため、呼び出し前に 0 クリアする用途に限る）。
pub(crate) fn set_errno(v: i32) {
    #[cfg(target_os = "android")]
    // SAFETY: __errno() は thread-local な errno への有効なポインタを返す（bionic）。
    unsafe {
        *libc::__errno() = v;
    }
    #[cfg(target_os = "linux")]
    // SAFETY: __errno_location() は thread-local な errno への有効なポインタを返す。
    unsafe {
        *libc::__errno_location() = v;
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    // SAFETY: __error() は thread-local な errno への有効なポインタを返す（Darwin）。
    unsafe {
        *libc::__error() = v;
    }
}

// ---- 純粋ロジック（全ターゲット共通・ホスト単体テスト対象）----

/// `log::Level` → Android log priority（`android_LogPriority`）への写像。
///
/// VERBOSE=2 / DEBUG=3 / INFO=4 / WARN=5 / ERROR=6 / FATAL=7。
/// FATAL は panic handler 専用で、通常ログ（この関数）は使わない（roadmap/02 §ログ機構）。
fn android_priority(level: Level) -> i32 {
    match level {
        Level::Error => 6, // ANDROID_LOG_ERROR
        Level::Warn => 5,  // ANDROID_LOG_WARN
        Level::Info => 4,  // ANDROID_LOG_INFO
        Level::Debug => 3, // ANDROID_LOG_DEBUG
        Level::Trace => 2, // ANDROID_LOG_VERBOSE
    }
}

/// 文字列を C 文字列（NUL 終端バイト列）へ変換する。
///
/// `__android_log_write` は NUL 終端 C 文字列を要求する。C 文字列で途中終端されないよう
/// **内部 NUL は空白へ置換**し、末尾に NUL を 1 個付ける（必ず非空＝`as_ptr()` は非 NULL）。
/// logger と panic handler の双方から使う共通ヘルパ（契約の非対称崩れを防ぐ）。
fn to_cstring_bytes(s: &str) -> Vec<u8> {
    let mut bytes = s.as_bytes().to_vec();
    for b in bytes.iter_mut() {
        if *b == 0 {
            *b = b' ';
        }
    }
    bytes.push(0);
    bytes
}

/// ログレコードを `__android_log_write` 用の NUL 終端バイト列へ整形する。
///
/// 書式は `"<target>: <message>"`（target で logcat フィルタしやすくする）。
fn format_message(record: &Record) -> Vec<u8> {
    to_cstring_bytes(&alloc::format!("{}: {}", record.target(), record.args()))
}

// ---- log::Log 実装（logger 実体。JNI_OnLoad で注入）----

struct AndroidLogger;

impl log::Log for AndroidLogger {
    fn enabled(&self, _metadata: &log::Metadata) -> bool {
        // レベル絞りは set_max_level に委ねる（log crate が enabled 前に max_level で足切りする）。
        true
    }

    fn log(&self, record: &Record) {
        let prio = android_priority(record.level());
        let msg = format_message(record);
        write_log_raw(prio, &msg);
    }

    fn flush(&self) {}
}

// LOGGER / init_logger は JNI_OnLoad（android のみ）から使う。ホストは注入経路が無いため dead_code。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
static LOGGER: AndroidLogger = AndroidLogger;

/// logger を注入し、最大レベルを Debug に設定する（デモ設定・roadmap/02。将来 release=Info）。
///
/// `set_logger` は多重呼び出しで `Err`。`JNI_OnLoad` は 1 プロセス 1 回だが、
/// 二重ロード等の異常でも panic させないため結果は無視する。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn init_logger() {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Debug);
}

// ---- FFI（android のみ real・他ターゲットは no-op でホストテストを通す）----

#[cfg(target_os = "android")]
fn write_log_raw(prio: i32, msg_cstr: &[u8]) {
    use core::ffi::{c_char, c_int};
    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    // SAFETY: TAG は 'static NUL 終端、msg_cstr は format_message が末尾 NUL を付与した
    // 生存中の借用（この呼び出し中は生きている）。__android_log_write は liblog.so（全 API に存在・
    // -llog で DT_NEEDED 明示リンク）で、引数を読み取るのみ・所有権を取らない・NULL は渡さない。
    unsafe {
        __android_log_write(
            prio as c_int,
            TAG.as_ptr() as *const c_char,
            msg_cstr.as_ptr() as *const c_char,
        );
    }
}

/// ホスト（テスト）ビルドでは liblog が無いため no-op。
#[cfg(not(target_os = "android"))]
fn write_log_raw(_prio: i32, _msg_cstr: &[u8]) {}

// ============================================================================
// 以降は android ターゲット限定の no_std 機構（ホストビルドは std が供給する）。
// ============================================================================

/// JNI エントリ。`System.loadLibrary("legacy_brother")` 時に呼ばれる。
///
/// logger を注入し、`JNI_VERSION_1_6`（API19 で可）を返す。
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn JNI_OnLoad(
    _vm: *mut core::ffi::c_void,
    _reserved: *mut core::ffi::c_void,
) -> core::ffi::c_int {
    const JNI_VERSION_1_6: core::ffi::c_int = 0x0001_0006;
    init_logger();
    log::info!("hal-android: JNI_OnLoad — logger 注入完了（max_level=Debug）");
    JNI_VERSION_1_6
}

// ---- bionic 委譲アロケータ（API19 に存在する memalign/free を使う）----

#[cfg(target_os = "android")]
mod android_alloc {
    use core::alloc::{GlobalAlloc, Layout};
    use core::ffi::c_void;

    extern "C" {
        fn memalign(alignment: usize, size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    struct BionicAlloc;

    // SAFETY: memalign は要求アライメント・サイズを満たすブロックを返し（失敗時 null）、
    // free は memalign 由来のポインタを解放できる（bionic の保証・engine-so-api19 で実測）。
    unsafe impl GlobalAlloc for BionicAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            memalign(layout.align(), layout.size()) as *mut u8
        }
        unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
            free(ptr as *mut c_void)
        }
    }

    #[global_allocator]
    static ALLOC: BionicAlloc = BionicAlloc;
}

// ---- panic handler（FATAL を logcat へ書いてから abort。黙って落ちない）----

/// プロセスを即終了する（bionic `abort`）。panic handler と unwind スタブから使う。
#[cfg(target_os = "android")]
fn abort_process() -> ! {
    extern "C" {
        fn abort() -> !;
    }
    // SAFETY: abort は bionic に存在し、戻らない（プロセスを即終了する）。
    unsafe { abort() }
}

#[cfg(target_os = "android")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    const ANDROID_LOG_FATAL: i32 = 7;
    let bytes = to_cstring_bytes(&alloc::format!("FATAL panic: {}", info));
    write_log_raw(ANDROID_LOG_FATAL, &bytes);
    abort_process()
}

// ---- unwind シンボルのスタブ ----
// panic=abort のため到達不能だが、precompiled core/alloc が landing pad 由来の参照を残すため、
// dlopen 時の解決用に定義だけ供給する（bionic に無いシンボル・engine-so-api19 と同じ流儀）。

#[cfg(target_os = "android")]
#[no_mangle]
extern "C" fn rust_eh_personality() {}

#[cfg(target_os = "android")]
#[no_mangle]
extern "C" fn _Unwind_Resume() -> ! {
    // panic=abort ＋ panic handler が全 panic を横取りするため到達不能。万一到達しても
    // busy-hang でなく abort する（「黙って落ちない」方針と一貫させる）。
    abort_process()
}

// ============================================================================
// ホスト単体テスト（純粋ロジックの検証。android 機構はビルド通過で担保）。
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;

    #[test]
    fn priority_mapping_matches_android_log_priority() {
        // liblog の android_LogPriority 定数と一致（VERBOSE=2..ERROR=6）。
        assert_eq!(android_priority(Level::Trace), 2);
        assert_eq!(android_priority(Level::Debug), 3);
        assert_eq!(android_priority(Level::Info), 4);
        assert_eq!(android_priority(Level::Warn), 5);
        assert_eq!(android_priority(Level::Error), 6);
    }

    #[test]
    fn tag_is_nul_terminated() {
        assert_eq!(*TAG.last().unwrap(), 0);
        assert_eq!(&TAG[..TAG.len() - 1], b"legacy_brother");
    }

    #[test]
    fn to_cstring_bytes_terminates_and_sanitizes() {
        // 通常文字列: 末尾 NUL 1 個・本文一致。
        let b = to_cstring_bytes("abc");
        assert_eq!(b, b"abc\0");
        // 内部 NUL は空白へ。末尾 NUL は 1 個のみ。
        let b = to_cstring_bytes("a\0b\0c");
        assert_eq!(b, b"a b c\0");
        assert_eq!(b.iter().filter(|&&x| x == 0).count(), 1);
        // 空文字列でも非空（as_ptr が非 NULL である契約）。
        assert_eq!(to_cstring_bytes(""), b"\0");
    }

    #[test]
    fn format_message_is_nul_terminated_with_target_and_body() {
        // Record は format_args! の一時値を借用するので、build→format_message を
        // **1 文に閉じる**（文をまたぐと一時値が先に落ちる＝E0716。clippy がこれを
        // 拾って hal-android のテスト target を compile 不能にしていた既存 doc-debt）。
        let bytes = format_message(
            &Record::builder()
                .args(format_args!("hello {}", 42))
                .level(Level::Info)
                .target("engine")
                .build(),
        );
        // 末尾 NUL 1 個。
        assert_eq!(*bytes.last().unwrap(), 0);
        // 本文（NUL を除く）は "engine: hello 42"。
        let text = core::str::from_utf8(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(text, "engine: hello 42");
    }

    #[test]
    fn format_message_replaces_interior_nul_with_space() {
        let msg = Record::builder()
            .args(format_args!("a\0b"))
            .level(Level::Warn)
            .target("t")
            .build();
        let bytes = format_message(&msg);
        // 末尾以外に NUL が無いこと（内部 NUL は空白へ置換済み）。
        assert_eq!(bytes.iter().filter(|&&b| b == 0).count(), 1);
        let text = core::str::from_utf8(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(text, "t: a b");
    }

    #[test]
    fn logger_log_is_noop_on_host_and_does_not_panic() {
        // ホストでは write_log_raw が no-op。Log::log がクラッシュしないことのみ確認。
        use log::Log;
        let logger = AndroidLogger;
        let record = Record::builder()
            .args(format_args!("smoke"))
            .level(Level::Debug)
            .target("hal-android")
            .build();
        assert!(logger.enabled(record.metadata()));
        logger.log(&record);
        logger.flush();
    }
}
