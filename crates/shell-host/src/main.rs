//! shell-host — ホストのブラウザ shell（winit+softbuffer・ナビ状態）。
//!
//! 契約の正準は docs/design/architecture/00_overview.md §三層構造。
//! ウィンドウ・イベントループ・UI chrome は Stage 7 スコープ
//! （本ファイルは Stage 1 の起動確認のみ）。

fn main() {
    println!(
        "legacy_brother shell-host v{} (Stage 1 skeleton)",
        env!("CARGO_PKG_VERSION")
    );
}
