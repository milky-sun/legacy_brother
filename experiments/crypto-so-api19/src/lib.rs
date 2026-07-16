//! ring の SHA-256 を実機（ARM32・bionic）で実行する実証（P3b）。
#![no_std]

extern crate alloc;

use core::ffi::c_void;

extern "C" {
    fn memalign(alignment: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

struct BionicAlloc;

// SAFETY: memalign/free は bionic の保証どおり（engine-so-api19 と同一）。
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

/// SHA-256(b"legacy_brother") の先頭 4 byte を big-endian i32 で返す。
/// 期待値はホスト側で同じ計算をして照合する。
#[no_mangle]
pub extern "C" fn Java_jp_legacybrother_hello_NativeLib_sha(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    let d = ring::digest::digest(&ring::digest::SHA256, b"legacy_brother");
    let b = d.as_ref();
    i32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

// unwind スタブ（engine-so-api19 と同じ理由）
#[no_mangle]
extern "C" fn rust_eh_personality() {}

#[no_mangle]
extern "C" fn _Unwind_Resume() -> ! {
    loop {}
}
