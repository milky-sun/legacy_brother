//! layout — ボックスツリー＋ブロック/インライン整形（styled tree → 幾何付き layout tree）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! （空白正規化・Latin 単語/CJK 文字の混在折り返し・テキスト計測は
//! paint と共有の fontdue ラッパ経由・演算は saturating/checked 既定）。
//! 本体は Stage 4 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    #[test]
    fn saturating_is_the_default_style() {
        // レイアウト演算の規約確認（DEVELOPMENT §4.1-2 の underflow 予防）
        let width: usize = 10;
        let margin: usize = 20;
        assert_eq!(width.saturating_sub(margin), 0);
    }
}
