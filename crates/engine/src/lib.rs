//! engine — パイプライン統合。二段 API: load（URL+Hal→Document）と
//! render（Document+幅→Frame）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §engine API
//! （Document/Frame・ページ座標のリンク領域・truncated・エラー契約・
//! セッションコンテキスト＝Font とグリフキャッシュの保持主体）。
//! ナビ状態（履歴・ブックマーク）は持たない（shell 層の責務）。
//! 本体は Stage 2〜7 で段階実装する（本ファイルは Stage 1 の骨組み）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

#[cfg(test)]
mod tests {
    use hal::NetError;

    #[test]
    fn hal_types_are_wired() {
        // engine → hal の依存配線の確認（writer↔consumer 対）
        assert_ne!(NetError::Timeout, NetError::Dns);
    }
}
