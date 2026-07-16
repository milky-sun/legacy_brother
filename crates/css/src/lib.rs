//! css — CSS トークナイザ＋パーサ（→ スタイルシート型）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! （セレクタ＝型/クラス/ID/子孫・MVP プロパティセット）。
//! 本体は Stage 3 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    #[test]
    fn alloc_is_usable() {
        let v: Vec<u8> = Vec::with_capacity(4);
        assert_eq!(v.capacity(), 4);
    }
}
