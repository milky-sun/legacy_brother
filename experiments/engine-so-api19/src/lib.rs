//! エンジン実コード同梱の no_std cdylib（API19 リンク実証・P2b）。
//! bionic の malloc/free に委譲する global allocator を持ち、
//! JNI 関数から HTML パースを実行してエンジンのコードを実リンクさせる。
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::ffi::c_void;

// ---- bionic libc 委譲アロケータ（API19 に存在する memalign/free を使う）----

extern "C" {
    fn memalign(alignment: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

struct BionicAlloc;

// SAFETY: memalign は要求アライメント・サイズを満たすブロックを返し（失敗時 null）、
// free は memalign 由来のポインタを解放できる（bionic の保証）。
unsafe impl core::alloc::GlobalAlloc for BionicAlloc {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        memalign(layout.align(), layout.size()) as *mut u8
    }
    unsafe fn dealloc(&self, ptr: *mut u8, _layout: core::alloc::Layout) {
        free(ptr as *mut c_void)
    }
}

#[global_allocator]
static ALLOC: BionicAlloc = BionicAlloc;

// ---- JNI 入口: HTML バイト列をパースしてノード数を返す ----

/// Java 側: package jp.legacybrother.hello / class NativeLib
/// native int parseCount(byte[] は使わず、固定 HTML で自走する簡易版)
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_hello_NativeLib_parseCount(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    let html_src = b"<html><body><h1>hello</h1><p>API19 \
        <a href=\"a.html\">link</a></p></body></html>";
    let dom = html::parse(html_src);
    // 全ノード走査（children を辿る＝Vec の alloc 経路も踏む）
    let mut count: i32 = 0;
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        count = count.wrapping_add(1);
        for &c in dom.node(id).children.iter() {
            stack.push(c);
        }
    }
    count
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

// ---- unwind シンボルのスタブ ----
// panic=abort のため到達不能だが、precompiled core/alloc が landing pad 由来の
// 参照を残すため、dlopen 時の解決用に定義だけ供給する（bionic に無いシンボル）。

#[no_mangle]
extern "C" fn rust_eh_personality() {}

#[no_mangle]
extern "C" fn _Unwind_Resume() -> ! {
    loop {}
}
