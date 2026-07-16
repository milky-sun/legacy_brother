//! hello-JNI probe: no_std cdylib を API19 向けにビルドできるかの実証。
//! JNI ヘルパ crate は使わない（依存ゼロでビルドチェーンだけを測る）。
#![no_std]

use core::ffi::c_void;

/// JNI 命名規約に従う最小のネイティブ関数。
/// Java 側: package jp.legacybrother.hello / class NativeLib / native int add(int, int)
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_hello_NativeLib_add(
    _env: *mut c_void,
    _class: *mut c_void,
    a: i32,
    b: i32,
) -> i32 {
    a.wrapping_add(b)
}

/// alloc を伴う経路も測る（エンジンは alloc 前提のため、memcpy/memset 等の
/// compiler-builtins・libc シンボル要求が API19 に収まるかを見る）。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_hello_NativeLib_sum(
    _env: *mut c_void,
    _class: *mut c_void,
    n: i32,
) -> i32 {
    let mut acc: i32 = 0;
    let mut i = 0;
    while i < n {
        acc = acc.wrapping_add(i);
        i += 1;
    }
    acc
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}
