//! JNI 境界（増分3b）— `jp.legacybrother.shell.NativeEngine` の native メソッド実装。
//!
//! **android ターゲット限定**（JVM が無いホストでは無意味）。`jni-sys` の型・vtable のみを使い、
//! エクスポートは JNI 命名規約の**静的解決**（`Java_jp_legacybrother_shell_NativeEngine_*`・
//! RegisterNatives 不使用・roadmap/02:168-170）。ロジックは `Session`（host テスト済み）に委譲する。
//!
//! ## スレッド契約（roadmap/02 §スレッド契約）
//! 全 native メソッドは Java 側の**単一 engine thread** から呼ばれる前提（Session は Send/Sync でなく
//! Rust 側は同期プリミティブを持たない）。下り呼び出しは JVM 管理スレッドから来るため Attach/Detach
//! 不要・JNIEnv/jobject は呼び出しを跨いで保持しない・Rust 側でスレッドを作らない・上り callback 無し。
//!
//! ## 文字列（roadmap/02:144-147）
//! 文字列は方向を問わず**生 UTF-8 の `byte[]`**（`NewStringUTF`/`GetStringUTFChars` は Modified UTF-8 で
//! 非 BMP を壊すため使わない）。Java 側は `new String(b, UTF_8)`/`str.getBytes(UTF_8)`。
//!
//! ## unsafe（DEVELOPMENT §4 明示例外領域）
//! JNI・生ポインタ操作は unsafe 必須。全 unsafe に `// SAFETY:`。

use alloc::boxed::Box;
use alloc::vec::Vec;

use jni_sys::{
    jbyte, jbyteArray, jboolean, jclass, jfloat, jint, jintArray, jlong, jobject, jsize, JNIEnv,
};

use crate::net::SessionNet;
use crate::session::{CODE_INTERNAL, CODE_INVALID_URL};
use crate::{AndroidNet, AndroidStorage, Session};

/// paintBand 用の追加コード（roadmap/02:158-159）: dst が direct でない / 容量不足。
const CODE_BUFFER_NOT_DIRECT: jint = -10;
const CODE_BUFFER_TOO_SMALL: jint = -11;

// ---- JNI ヘルパ ----

/// `byte[]` を `Vec<u8>` へコピーする（null は None）。
///
/// # Safety
/// `env` は有効な JNIEnv、`arr` は有効な jbyteArray か null。
unsafe fn read_byte_array(env: *mut JNIEnv, arr: jbyteArray) -> Option<Vec<u8>> {
    if arr.is_null() {
        return None;
    }
    let len = ((**env).v1_1.GetArrayLength)(env, arr);
    if len < 0 {
        return None;
    }
    let mut buf = alloc::vec![0u8; len as usize];
    // SAFETY: buf は len バイトの有効領域。GetByteArrayRegion は [0,len) を buf へコピーする
    // （jbyte=i8 と u8 はバイト表現同一・ポインタキャストで写す）。
    ((**env).v1_1.GetByteArrayRegion)(env, arr, 0, len, buf.as_mut_ptr() as *mut jbyte);
    Some(buf)
}

/// `&[u8]` から新しい `byte[]` を作る（確保失敗は null）。
///
/// # Safety
/// `env` は有効な JNIEnv。
unsafe fn new_byte_array(env: *mut JNIEnv, data: &[u8]) -> jbyteArray {
    let len = data.len() as jsize;
    let arr = ((**env).v1_1.NewByteArray)(env, len);
    if arr.is_null() {
        // 確保失敗(OOM)は JVM に pending 例外を残す。null は「ヒット無し」等の正常値でもあるため、
        // 例外をクリアして純粋に null を返す（roadmap/02: 例外でなくコード/null で運ぶ契約・レビュー Minor）。
        // SAFETY: env は有効。ExceptionClear は pending 例外を消すのみ。
        ((**env).v1_1.ExceptionClear)(env);
        return core::ptr::null_mut();
    }
    // SAFETY: arr は len 要素の配列、data は len バイトの有効領域（jbyte とバイト同一）。
    ((**env).v1_1.SetByteArrayRegion)(env, arr, 0, len, data.as_ptr() as *const jbyte);
    arr
}

/// `&[jint]` から新しい `int[]` を作る（確保失敗は null）。`new_byte_array` と同型。
///
/// # Safety
/// `env` は有効な JNIEnv。
unsafe fn new_int_array(env: *mut JNIEnv, data: &[jint]) -> jintArray {
    let len = data.len() as jsize;
    let arr = ((**env).v1_1.NewIntArray)(env, len);
    if arr.is_null() {
        // OOM は pending 例外を残す。null は「範囲外」等の正常値でもあるため例外をクリアして
        // 純粋に null を返す（new_byte_array と同じ契約）。
        // SAFETY: env は有効。ExceptionClear は pending 例外を消すのみ。
        ((**env).v1_1.ExceptionClear)(env);
        return core::ptr::null_mut();
    }
    // SAFETY: arr は len 要素の int 配列、data は len 個の有効領域。
    ((**env).v1_1.SetIntArrayRegion)(env, arr, 0, len, data.as_ptr());
    arr
}

/// `int[]` を `Vec<jint>` へコピーする（null/負長は空 Vec）。`read_byte_array` の int 版。
///
/// # Safety
/// `env` は有効な JNIEnv、`arr` は有効な jintArray か null。
unsafe fn read_int_array(env: *mut JNIEnv, arr: jintArray) -> Vec<jint> {
    if arr.is_null() {
        return Vec::new();
    }
    let len = ((**env).v1_1.GetArrayLength)(env, arr);
    if len < 0 {
        return Vec::new(); // read_byte_array と同じ境界条件（len==0 は空 Vec を返す）
    }
    let mut buf = alloc::vec![0 as jint; len as usize];
    // SAFETY: buf は len 個の有効領域。GetIntArrayRegion は [0,len) を buf へコピーする。
    ((**env).v1_1.GetIntArrayRegion)(env, arr, 0, len, buf.as_mut_ptr());
    buf
}

/// ハンドル(`long`)を `&mut Session` へ。null は None。navigate/rerender（状態変更）用。
///
/// # Safety
/// `h` は create が返した生きた Session ポインタか 0。単一 engine thread からのみ呼ぶ契約のため
/// 排他は不要（同時に複数の &mut を作らない）。
unsafe fn session_mut<'a>(h: jlong) -> Option<&'a mut Session> {
    (h as *mut Session).as_mut()
}

/// ハンドル(`long`)を `&Session` へ。null は None。読み取り専用アクセサ用
/// （`&mut` の生成面を必要な箇所に絞る＝aliasing サーフェス縮小・レビュー Minor）。
///
/// # Safety
/// `session_mut` と同じ（生きたハンドル／単一スレッド契約）。
unsafe fn session_ref<'a>(h: jlong) -> Option<&'a Session> {
    (h as *const Session).as_ref()
}

/// jint の CSS 幅を 1 以上の u32 へ（負値・0 は 1 に丸め）。
fn css_width_u32(css_width: jint) -> u32 {
    css_width.max(1) as u32
}

// ---- native メソッド（クラス jp.legacybrother.shell.NativeEngine）----

/// `long create(byte[] fontTtf, byte[] filesDirUtf8)` — フォントを parse し、
/// **HTTP 状態層の永続先**（`<filesDir>/state`）を開いて Session を確保。失敗はハンドル 0。
///
/// filesDir は Java の `getFilesDir().getAbsolutePath()`（Android では常に有効）。空・非 UTF-8・
/// 掘れない/書けないは異常事態ゆえ **fail-fast**（`Option<Store>` の二経路を作らない
/// ——implement/34 §1.6）。Java は既存のフォント不在時と同じくエラー表示へ落ちる。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_create(
    env: *mut JNIEnv,
    _class: jclass,
    font_ttf: jbyteArray,
    files_dir_utf8: jbyteArray,
) -> jlong {
    // SAFETY: env/font_ttf は JVM が渡す有効値。
    let ttf = match unsafe { read_byte_array(env, font_ttf) } {
        Some(v) if !v.is_empty() => v,
        _ => {
            log::error!("create: fontTtf が null/空");
            return 0;
        }
    };
    // SAFETY: env/files_dir_utf8 は JVM が渡す有効値。
    let Some(dir_bytes) = (unsafe { read_byte_array(env, files_dir_utf8) }) else {
        log::error!("create: filesDir が null");
        return 0;
    };
    let Ok(files_dir) = core::str::from_utf8(&dir_bytes) else {
        log::error!("create: filesDir が非 UTF-8");
        return 0;
    };
    // state は filesDir 直下でなく 1 段掘る（Java 用途と名前空間を分離＝implement/34 §1.7）
    let state_dir = alloc::format!("{}/state", files_dir.trim_end_matches('/'));
    let Some(store) = AndroidStorage::new(&state_dir) else {
        log::error!("create: state ディレクトリを開けない: {}", state_dir);
        return 0;
    };
    // shell 永続状態（ブックマーク/履歴/リソースポリシー）用に**同じディレクトリ**を
    // もう 1 つ開く（キー空間は net 状態と分離済み＝host shell も同型）。
    // ⚠️ 2 つとも **最初の put より前に**開く——`AndroidStorage::new` は毎回起動時 GC
    // （`sweep_temp`）を走らせるので、後から開くと先発の in-flight temp を掃きかねない。
    let Some(shell_store) = AndroidStorage::new(&state_dir) else {
        log::error!("create: shell 状態の state を開けない: {}", state_dir);
        return 0;
    };
    let net: Box<dyn SessionNet> = Box::new(AndroidNet::new(store));
    match Session::new(
        &ttf,
        net,
        Box::new(shell_store),
        Box::new(crate::AndroidClock),
    ) {
        Ok(s) => {
            let ptr = Box::into_raw(Box::new(s));
            log::info!("create: session={:p} state={}", ptr, state_dir);
            ptr as jlong
        }
        Err(e) => {
            log::error!("create: Session::new 失敗: {}", e);
            0
        }
    }
}

/// `int navigate(long h, byte[] urlUtf8, int cssWidth, float scale)` — load＋render。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_navigate(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    url_utf8: jbyteArray,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("navigate: 無効なハンドル");
        return CODE_INTERNAL;
    };
    // SAFETY: env/url_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, url_utf8) }) else {
        return CODE_INVALID_URL;
    };
    let Ok(url) = core::str::from_utf8(&bytes) else {
        log::error!("navigate: URL が非 UTF-8");
        return CODE_INVALID_URL;
    };
    session.navigate(url, css_width_u32(css_width), scale)
}

/// `int navigateFromPage(long h, byte[] urlUtf8, int fromDoc, int cssWidth, float scale)` — navigate と
/// 同じだがページの中のリンク・フォームからの移動。`fromDoc`（タップしたときの `docSerial`）の文書が
/// 今も表示中なら参照元にする（Referer・architecture/02 §6.6）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_navigateFromPage(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    url_utf8: jbyteArray,
    from_doc: jint,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("navigateFromPage: 無効なハンドル");
        return CODE_INTERNAL;
    };
    // SAFETY: env/url_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, url_utf8) }) else {
        return CODE_INVALID_URL;
    };
    let Ok(url) = core::str::from_utf8(&bytes) else {
        log::error!("navigateFromPage: URL が非 UTF-8");
        return CODE_INVALID_URL;
    };
    session.navigate_from_page(url, from_doc as u32, css_width_u32(css_width), scale)
}

/// `int navigatePost(long h, int fromDoc, int cssWidth, float scale)` — フォームの POST を送る
/// （`FORM_POST` の後）。body は Session の中にあり、Java を通らない（architecture/02 §6.6）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_navigatePost(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    from_doc: jint,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("navigatePost: 無効なハンドル");
        return CODE_INTERNAL;
    };
    session.navigate_post(from_doc as u32, css_width_u32(css_width), scale)
}

/// `void dropPendingPost(long h)` — 送らなかった POST（body）を捨てる（Java が読込中で受け付け
/// なかったとき・独立レビュー m-4）
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_dropPendingPost(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    if let Some(session) = unsafe { session_mut(h) } {
        session.drop_pending_post();
    }
}

/// `boolean isPostResult(long h)` — 表示中の文書がフォームの送信（POST）の結果か。Java は戻るの
/// 履歴の 1 件ごとに持ち、戻る・再読み込みで取り直さず `showPostNotice` を呼ぶ
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_isPostResult(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jboolean {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    match unsafe { session_ref(h) } {
        Some(s) => s.current_is_post_result(),
        None => false,
    }
}

/// `int showPostNotice(long h, byte[] urlUtf8, int cssWidth, float scale)` — POST の結果へ戻る・
/// 再読み込みするときの知らせのページ（取り直さない・architecture/02 §6.6）
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_showPostNotice(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    url_utf8: jbyteArray,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("showPostNotice: 無効なハンドル");
        return CODE_INTERNAL;
    };
    // SAFETY: env/url_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, url_utf8) }) else {
        return CODE_INVALID_URL;
    };
    let Ok(url) = core::str::from_utf8(&bytes) else {
        return CODE_INVALID_URL;
    };
    session.show_post_notice(url, css_width_u32(css_width), scale)
}

/// `int docSerial(long h)` — 表示中の文書の通し番号（タップの時点で控え、リンク・部品の操作と
/// 組にして返す。u32 のビットをそのまま int に入れる）。無効ハンドル・文書無しは 0。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_docSerial(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    match unsafe { session_ref(h) } {
        Some(s) => s.doc_serial() as jint,
        None => 0,
    }
}

/// `int navigateRestore(long h, byte[] urlUtf8, int cssWidth, float scale)` — navigate と同じだが
/// **閲覧履歴に記録しない**（BACK／egress cancel 後の復帰＝新しい訪問ではない）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_navigateRestore(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    url_utf8: jbyteArray,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("navigateRestore: 無効なハンドル");
        return CODE_INTERNAL;
    };
    // SAFETY: env/url_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, url_utf8) }) else {
        return CODE_INVALID_URL;
    };
    let Ok(url) = core::str::from_utf8(&bytes) else {
        log::error!("navigateRestore: URL が非 UTF-8");
        return CODE_INVALID_URL;
    };
    session.navigate_restore(url, css_width_u32(css_width), scale)
}

/// `int reload(long h, byte[] urlUtf8, int cssWidth, float scale)` — **キャッシュを強制検証**して
/// load＋render（architecture/02 §5.6 の ForceRevalidate）。navigate と同じ戻り値表。
///
/// フラグの寿命は native 側の 1 コールに閉じる（Java へ setter を出さない＝戻し忘れで
/// 以後ずっと no-cache になる漏れを構造的に排除——implement/34 §1.4）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_reload(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    url_utf8: jbyteArray,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一 engine thread 契約で排他不要。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("reload: 無効なハンドル");
        return CODE_INTERNAL;
    };
    // SAFETY: env/url_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, url_utf8) }) else {
        return CODE_INVALID_URL;
    };
    let Ok(url) = core::str::from_utf8(&bytes) else {
        log::error!("reload: URL が非 UTF-8");
        return CODE_INVALID_URL;
    };
    session.navigate_reload(url, css_width_u32(css_width), scale)
}

/// `int loadImage(long h, int node, int cssWidth, float scale)` — 未取得画像プレースホルダの
/// クリック取得（architecture/01 §9）。当該 node を取得して再フェッチせず再 render（スクロールは Java 保持）。
/// 戻り＝エラーコード（0=成功・成否によらず再 render）。無効ハンドル/負 node/Document 未保持は
/// CODE_INTERNAL。arena 範囲外の（正の）node は engine 側 no-op で CODE_OK（placeholder 継続）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_loadImage(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    node: jint,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: 単一スレッド契約（engine thread のみ）。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    // 負値は無効ノード＝no-op（usize へ変換不能）。範囲外の大きな値は engine 側が末尾 None→false。
    let Ok(node_index) = usize::try_from(node) else {
        return CODE_INTERNAL;
    };
    session.load_image(node_index, css_width_u32(css_width), scale)
}

/// `int rerender(long h, int cssWidth, float scale)` — 再フェッチせず再レイアウト。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_rerender(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: 単一スレッド契約。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    session.rerender(css_width_u32(css_width), scale)
}

/// `int frameWidth(long h)` — 現在ページの幅（物理 px）。ページ無しは 0。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameWidth(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: 単一スレッド契約。
    unsafe { session_ref(h) }
        .and_then(|s| s.page())
        .map(|f| f.width as jint)
        .unwrap_or(0)
}

/// `int frameHeight(long h)` — 現在ページの高さ（物理 px・全ページ。画素は帯だけ＝`paintBand`）。
/// ページ無しは 0。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameHeight(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: 単一スレッド契約。
    unsafe { session_ref(h) }
        .and_then(|s| s.page())
        .map(|f| f.height as jint)
        .unwrap_or(0)
}

/// `boolean frameTruncated(long h)` — レイアウトの高さの上限（`engine::MAX_LAYOUT_HEIGHT_PX`）で
/// 切り詰めたか。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameTruncated(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jboolean {
    // SAFETY: 単一スレッド契約。
    let truncated = unsafe { session_ref(h) }
        .and_then(|s| s.page())
        .map(|f| f.truncated)
        .unwrap_or(false);
    if truncated {
        jni_sys::JNI_TRUE
    } else {
        jni_sys::JNI_FALSE
    }
}

/// Java の int（負は 0 とみなす）を u32 に。
fn non_negative(v: jint) -> u32 {
    u32::try_from(v).unwrap_or(0)
}

/// `int bandHeight(long h, int viewH)` — 見える範囲の高さ `viewH` に対する帯の高さ（物理 px・
/// architecture/01 §6）。scroll に依らない。ページ無しは 0。Java はこの高さで Bitmap を確保する。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_bandHeight(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    view_h: jint,
) -> jint {
    // SAFETY: 単一スレッド契約。
    unsafe { session_ref(h) }
        .and_then(|s| s.band_height(non_negative(view_h)))
        .map_or(0, |v| v as jint)
}

/// `boolean bandCovers(long h, int y0, int bandH, int scroll, int viewH)` — 帯 `(y0, bandH)` が
/// 見える範囲のうちページの中の部分を覆うか（`shellmin::band_covers`）。ページ無しは false。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_bandCovers(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    y0: jint,
    band_h: jint,
    scroll: jint,
    view_h: jint,
) -> jboolean {
    // SAFETY: 単一スレッド契約。
    let covers = unsafe { session_ref(h) }.and_then(|s| s.page()).is_some_and(|p| {
        shellmin::band_covers(
            non_negative(y0),
            non_negative(band_h),
            non_negative(scroll),
            non_negative(view_h),
            p.height,
        )
    });
    if covers {
        jni_sys::JNI_TRUE
    } else {
        jni_sys::JNI_FALSE
    }
}

/// `int paintBand(long h, int scroll, int viewH, ByteBuffer dst)` — 見える範囲のまわりの帯を
/// direct ByteBuffer へ**直接**描き（中間の画素バッファを作らない）、帯の上端のページ座標を返す。
/// 書くのは先頭の `frameWidth × bandHeight(viewH) × 4` バイト（行 stride＝width×4・パディング無し）。
/// dst が direct でない＝-10 / 容量不足＝-11 / ページ無し等＝-9。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_paintBand(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    scroll: jint,
    view_h: jint,
    dst: jobject,
) -> jint {
    // SAFETY: 単一スレッド契約。帯の描画は engine の glyph キャッシュを書くので session_mut。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    let view_h = non_negative(view_h);
    let (Some(width), Some(band_h)) = (session.page().map(|p| p.width), session.band_height(view_h))
    else {
        return CODE_INTERNAL;
    };
    // SAFETY: env/dst は JVM が渡す有効値。direct でない ByteBuffer はアドレス NULL。
    let addr = unsafe { ((**env).v1_4.GetDirectBufferAddress)(env, dst) };
    if addr.is_null() {
        return CODE_BUFFER_NOT_DIRECT;
    }
    // SAFETY: 同上。
    let cap = unsafe { ((**env).v1_4.GetDirectBufferCapacity)(env, dst) };
    // 32 bit（armv7）で桁あふれしないよう checked で掛ける（あふれたら容量不足として扱う）
    let Some(need) = (width as usize).checked_mul(band_h as usize).and_then(|n| n.checked_mul(4))
    else {
        return CODE_BUFFER_TOO_SMALL;
    };
    if cap < 0 || (cap as usize) < need {
        return CODE_BUFFER_TOO_SMALL;
    }
    // SAFETY: addr は cap(>=need) バイトの direct buffer 先頭で、JVM が buffer を生かしている
    // この呼び出しの間だけ使う。Rust 側の他の領域とは重ならない。
    let out = unsafe { core::slice::from_raw_parts_mut(addr as *mut u8, need) };
    match session.paint_band_into(non_negative(scroll), view_h, out) {
        Some(y0) => y0 as jint,
        None => CODE_INTERNAL,
    }
}

/// `byte[] hitLink(long h, int pageX, int pageY)` — ヒットした href（UTF-8）。無しは null。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_hitLink(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    page_x: jint,
    page_y: jint,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return core::ptr::null_mut();
    };
    match session.hit_link(page_x as f32, page_y as f32) {
        // SAFETY: env は有効・href は生存中の借用。
        Some(href) => unsafe { new_byte_array(env, href.as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `int hitImage(long h, int pageX, int pageY)` — 未取得画像プレースホルダのヒットテスト（architecture/01 §9）。
/// ヒットした `<img>` の DOM arena index。無し/無効ハンドルは -1。リンク判定の後に呼ぶ契約
/// （`<a><img>` は遷移優先——順序は link→video→image）。読み取りのみ＝session_ref。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_hitImage(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    page_x: jint,
    page_y: jint,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return -1;
    };
    match session.hit_image(page_x as f32, page_y as f32) {
        // arena index は通常 i32 に収まるが、超過は防御的に -1（無し扱い）。
        Some(node) => jint::try_from(node).unwrap_or(-1),
        None => -1,
    }
}

/// `int hitControl(long h, int pageX, int pageY)` — フォーム部品のヒットテスト（architecture/01 §4
/// forms-get）。部品の DOM arena index・無し/無効ハンドルは -1。読み取りのみ＝session_ref。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_hitControl(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    page_x: jint,
    page_y: jint,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return -1;
    };
    match session.hit_control(page_x as f32, page_y as f32) {
        Some(node) => jint::try_from(node).unwrap_or(-1),
        None => -1,
    }
}

/// `int activateControl(long h, int fromDoc, int node, int cssWidth, float scale)` — フォーム部品を
/// 押した。`fromDoc` はタップしたときの `docSerial`（文書が替わっていれば何もしない）。
/// 戻りは `FORM_*`（`session.rs`）か負のエラーコード。負の node は何もしない（`FORM_NONE`）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_activateControl(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    from_doc: jint,
    node: jint,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: 単一スレッド契約。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    match usize::try_from(node) {
        Ok(n) => session.activate_control(from_doc as u32, n, css_width_u32(css_width), scale),
        Err(_) => crate::session::FORM_NONE,
    }
}

/// `int setControlValue(long h, int fromDoc, int node, byte[] valueUtf8, boolean submit, int cssWidth,
/// float scale)` — 文字入力の値を変え、`submit` なら送る URL を用意する。`fromDoc` は
/// `activateControl` と同じ。戻りは `FORM_*` か負のエラーコード。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_setControlValue(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    from_doc: jint,
    node: jint,
    value: jbyteArray,
    submit: jboolean,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: 単一スレッド契約。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    let Ok(n) = usize::try_from(node) else {
        return crate::session::FORM_NONE;
    };
    // SAFETY: env/value は JVM が渡す有効値か null。
    let bytes = unsafe { read_byte_array(env, value) }.unwrap_or_default();
    let v = alloc::string::String::from_utf8_lossy(&bytes);
    session.set_control_value(from_doc as u32, n, &v, submit, css_width_u32(css_width), scale)
}

/// `byte[] controlPayloadUtf8(long h)` — フォームの結果の文字（入力の初期値か送信の URL）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_controlPayloadUtf8(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    match unsafe { session_ref(h) } {
        // SAFETY: env は有効・payload は生存中の借用。
        Some(s) => unsafe { new_byte_array(env, s.control_payload().as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `int hitAnchor(long h, int pageX, int pageY)` — 同一ページアンカー（`#foo`）のヒットテスト
/// （roadmap/13→architecture/01 §7・§8）。ヒットしたアンカーの目標スクロール Y（physical px・非負）。
/// アンカー無し/無効ハンドルは -1（有効な Y は非負ゆえ -1 と衝突しない・Y=0=先頭も区別可能）。
/// リンク判定の後・動画/画像判定の前に呼ぶ契約（`hitLink` と排他）。読み取りのみ＝session_ref。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_hitAnchor(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    page_x: jint,
    page_y: jint,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return -1;
    };
    session.hit_anchor(page_x as f32, page_y as f32).unwrap_or(-1)
}

/// `int frameVideoCount(long h)` — 現在 Frame の動画オーバーレイ矩形の数。無効/Frame 無しは 0。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameVideoCount(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    unsafe { session_ref(h) }
        .map(|s| s.frame_videos().len() as jint)
        .unwrap_or(0)
}

/// `int[] frameVideoRect(long h, int index)` — `[x,y,w,h]`（ページ座標・物理 px）。
/// 範囲外/無効ハンドルは null。右端・下端は `round(x+w)-round(x)` で導き、paint プレースホルダ
/// との 1px 境界差を避ける（Plan Minor-1）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameVideoRect(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    index: jint,
) -> jintArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return core::ptr::null_mut();
    };
    let videos = session.frame_videos();
    let Some(v) = usize::try_from(index).ok().and_then(|i| videos.get(i)) else {
        return core::ptr::null_mut();
    };
    // 矩形計算（floor 丸め・paint との境界一致）は session.rs に集約しホストで単体テスト済み。
    let rect = crate::session::video_rect_px(v);
    // SAFETY: env は有効。
    unsafe { new_int_array(env, &rect) }
}

/// `byte[] frameVideoSrc(long h, int index)` — 再生元 src（絶対 URL・UTF-8）。範囲外/無効は null。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameVideoSrc(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    index: jint,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return core::ptr::null_mut();
    };
    let videos = session.frame_videos();
    match usize::try_from(index).ok().and_then(|i| videos.get(i)) {
        // SAFETY: env は有効・src は生存中の借用。
        Some(v) => unsafe { new_byte_array(env, v.src.as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `byte[] frameVideoPoster(long h, int index)` — 静止画 poster（絶対 URL・UTF-8）。
/// poster 無し/範囲外/無効は null。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_frameVideoPoster(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    index: jint,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return core::ptr::null_mut();
    };
    let videos = session.frame_videos();
    match usize::try_from(index)
        .ok()
        .and_then(|i| videos.get(i))
        .and_then(|v| v.poster.as_deref())
    {
        // SAFETY: env は有効・poster は生存中の借用。
        Some(p) => unsafe { new_byte_array(env, p.as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `int imageManifestCount(long h)` — 現在 doc の画像候補 manifest の件数（roadmap/22 §3・
/// loading-panel）。navigate 前・無効ハンドルは 0。`frameVideoCount` と同型。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_imageManifestCount(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    unsafe { session_ref(h) }
        .map(|s| s.image_manifest_len() as jint)
        .unwrap_or(0)
}

/// `int imageManifestNode(long h, int index)` — index の候補ノード（`loadImages`/`loadImage` に
/// 渡す dom arena index）。範囲外/無効は -1。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_imageManifestNode(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    index: jint,
) -> jint {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    unsafe { session_ref(h) }
        .and_then(|s| usize::try_from(index).ok().and_then(|i| s.image_manifest_node(i)))
        .and_then(|node| jint::try_from(node).ok())
        .unwrap_or(-1)
}

/// `byte[] imageManifestUrl(long h, int index)` — index の候補 URL（絶対・UTF-8・表示用）。
/// 範囲外/無効は null。`frameVideoSrc` と同型。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_imageManifestUrl(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    index: jint,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return core::ptr::null_mut();
    };
    match usize::try_from(index).ok().and_then(|i| session.image_manifest_url(i)) {
        // SAFETY: env は有効・url は生存中の借用。
        Some(url) => unsafe { new_byte_array(env, url.as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `int loadImages(long h, int[] nodes, int cssWidth, float scale)` — 複数の未取得画像 node を
/// 一括取得して 1 回だけ再 render（roadmap/22 §3.2・loading-panel の「全取得」／許可分バッチ）。
/// 戻り＝エラーコード（0=成功）。null/空配列は fetch 無しで再 render のみ。負値 node は
/// usize 変換不能ゆえ除外（他は engine 側が末尾 None→false で無害）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_loadImages(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    nodes: jintArray,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: 単一スレッド契約。
    let Some(session) = (unsafe { session_mut(h) }) else {
        return CODE_INTERNAL;
    };
    // SAFETY: env/nodes は JVM が渡す有効値か null。
    let raw = unsafe { read_int_array(env, nodes) };
    // 負値は無効ノード＝除外（usize 変換不能）。範囲外の大きな値は engine 側で無害。
    let indices: Vec<usize> = raw.into_iter().filter_map(|n| usize::try_from(n).ok()).collect();
    session.load_images(&indices, css_width_u32(css_width), scale)
}

/// `byte[] typedUrlUtf8(byte[] inputUtf8)` — アドレスバーに打った文字 → 移動する URL（UTF-8。
/// URL なら scheme を補い、それ以外は検索の URL＝`shellmin::address`）。空・非 UTF-8 は null。
/// Session を持たない純関数（どのスレッドからでもよい）
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_typedUrlUtf8(
    env: *mut JNIEnv,
    _class: jclass,
    input_utf8: jbyteArray,
) -> jbyteArray {
    // SAFETY: env/input_utf8 は JVM が渡す有効値。
    let Some(bytes) = (unsafe { read_byte_array(env, input_utf8) }) else {
        return core::ptr::null_mut();
    };
    let Some(url) = core::str::from_utf8(&bytes).ok().and_then(shellmin::address::interpret) else {
        return core::ptr::null_mut();
    };
    // SAFETY: env は有効。
    unsafe { new_byte_array(env, url.as_bytes()) }
}

/// `byte[] currentTitleUtf8(long h)` — 現在ページのタイトル（UTF-8）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_currentTitleUtf8(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    match unsafe { session_ref(h) } {
        // SAFETY: env は有効・title は生存中の借用。
        Some(s) => unsafe { new_byte_array(env, s.current_title().as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `byte[] currentUrlUtf8(long h)` — 現在ページの最終 URL（UTF-8）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_currentUrlUtf8(
    env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jbyteArray {
    // SAFETY: 単一スレッド契約。読み取りのみ＝session_ref。
    match unsafe { session_ref(h) } {
        // SAFETY: env は有効・url は生存中の借用。
        Some(s) => unsafe { new_byte_array(env, s.current_url().as_bytes()) },
        None => core::ptr::null_mut(),
    }
}

/// `int imageAlwaysState(long h)` — 表示中ページの site が「常に画像取得」か
/// （1=ON / 0=OFF / -1=site を持たない＝ボタンを出さない）。パネルのボタン表示用。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_imageAlwaysState(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約。
    let Some(session) = (unsafe { session_ref(h) }) else {
        return -1;
    };
    match session.image_always_state() {
        Some(true) => 1,
        Some(false) => 0,
        None => -1,
    }
}

/// `int toggleImageAlways(long h, int cssWidth, float scale)` — 表示中ページの site の
/// 「常に画像取得」をトグルして永続し、ON なら即取得＋再 render。戻りはトグル後の状態
/// （1/0）か負のエラーコード。**ポリシーの判定・掃除・blacklist 尊重は Rust 側**
/// （`shellmin`）で、Java は真偽 1 個を受け取るだけ（implement/37 §2.5）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_toggleImageAlways(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
    css_width: jint,
    scale: jfloat,
) -> jint {
    // SAFETY: h は create 由来のハンドル、単一スレッド契約。
    let Some(session) = (unsafe { session_mut(h) }) else {
        log::error!("toggleImageAlways: 無効なハンドル");
        return CODE_INTERNAL;
    };
    session.toggle_image_always(css_width_u32(css_width), scale)
}

/// `void destroy(long h)` — Session を解放（以後そのハンドルは無効）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_shell_NativeEngine_destroy(
    _env: *mut JNIEnv,
    _class: jclass,
    h: jlong,
) {
    if h != 0 {
        log::info!("destroy: session={:#x}", h);
        // SAFETY: h は create が Box::into_raw で返した Session ポインタ。二重 destroy は
        // Java 側がハンドルを無効化する契約で防ぐ（単一スレッド）。
        drop(unsafe { Box::from_raw(h as *mut Session) });
    }
}
