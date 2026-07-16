# user_guide — build/run 手順

> 運用者向けの手順・troubleshooting を置く。

## 前提

- Rust toolchain（rustup 経由の stable）
- macOS（ホスト開発）

## build / run（MVP 実装後に有効）

```
cargo build
cargo run -p shell-host -- file://$(pwd)/tests/basic.html
cargo test
```

（実装が進んだら随時更新する）
