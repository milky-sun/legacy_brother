//! hal-host — ホスト（macOS 等）の HAL 実装。std 可。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §ホスト実装
//! （Net＝ureq 3.x＋rustls・file://・Storage＝JSON ファイル・
//! FontProvider＝CJK 込みフォント）。
//! 実装は Stage 6 スコープ（本ファイルは Stage 1 の骨組み）。

#[cfg(test)]
mod tests {
    #[test]
    fn hal_traits_are_visible() {
        // hal-host → hal の依存配線の確認
        fn _takes_net<T: hal::Net>(_: &T) {}
    }
}
