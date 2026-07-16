//! urlmin — 最小 URL 型・相対→絶対解決（RFC 3986 サブセット）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §URL 解決
//! （scheme/host/port/path/query・`..` 正規化・file:// は host 空）。
//! 既存 `url` クレートは std 依存のため自作（docs/design/却下案.md）。
//! 本体は Stage 7 までに実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use alloc::string::String;

    #[test]
    fn alloc_is_usable() {
        let s = String::from("https://example.com/");
        assert!(s.starts_with("https"));
    }
}
