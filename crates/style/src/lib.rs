//! style — カスケード/継承/計算値（dom + css → styled tree）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! （カスケード順＝UA 既定 → 文書順・継承プロパティの伝播）。
//! 本体は Stage 3 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    #[test]
    fn alloc_is_usable() {
        let v: Vec<u32> = Vec::new();
        assert!(v.is_empty());
    }
}
