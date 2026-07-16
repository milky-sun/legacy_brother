//! paint — layout tree → ディスプレイリスト → RGBA ラスタライズ。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! （ピクセル形式は RGBA 正準・高さ上限ガード・テキストは fontdue）。
//! fontdue 依存は Stage 5 で追加する（no_std は hashbrown feature 必須）。
//! 本体は Stage 5 で実装する（本ファイルは Stage 1 の no_std 骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

/// 全ページ描画の高さ上限（px）。メモリ保護の必須ガード
/// （architecture/01 §描画。幅 720 で約 23MB）。
pub const MAX_PAGE_HEIGHT_PX: u32 = 8192;

#[cfg(test)]
mod tests {
    use super::MAX_PAGE_HEIGHT_PX;

    #[test]
    fn page_height_cap_is_declared() {
        // 「稼働に効く値は定数で明示宣言」（DEVELOPMENT §4）の配線確認
        assert_eq!(MAX_PAGE_HEIGHT_PX, 8192);
    }
}
