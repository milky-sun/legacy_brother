//! html — HTML トークナイザ＋ツリービルダ（→ dom）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! （HTML サブセット・文字参照デコード・寛容なエラー回復・U+FFFD 置換）。
//! 本体は Stage 2 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use alloc::string::String;

    #[test]
    fn alloc_is_usable() {
        let s = String::from("骨組み");
        assert!(!s.is_empty());
    }
}
