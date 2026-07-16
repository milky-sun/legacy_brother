//! dom — DOM ノード/ツリー型。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md。
//! 本体は Stage 2 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    #[test]
    fn alloc_is_usable() {
        let mut v: Vec<u8> = Vec::new();
        v.push(1);
        assert_eq!(v.len(), 1);
    }
}
