# user_guide — build/run 手順

> 運用者向けの手順・troubleshooting。

## 前提

- Rust toolchain（rustup 経由の stable。`rust-toolchain.toml` が pin）
- macOS（ホスト開発。CJK フォントは Arial Unicode 等をシステムから自動検出）

## build / test

```
cargo build
bash tools/check.sh        # build・test・no_std 純度・clippy の 4 段検査
bash tools/conformance.sh  # 公開の適合テスト集で一致数を測る（要ネットワーク・core を変えたら）
```

## 起動

```
cargo run -p shell-host                          # ホームページ
cargo run -p shell-host -- \
  "file://$(pwd)/tests/basic.html"               # ローカル HTML
cargo run -p shell-host -- https://example.com/  # 実サイト
```

## 操作

| 操作 | 機能 |
|---|---|
| 文字入力 / Enter | アドレスバー編集・移動（scheme 無しは https:// 補完） |
| ホイール・↑↓・PageUp/Down | スクロール |
| 左クリック | リンク遷移 |
| Cmd(Ctrl)+R | リロード |
| Cmd+[ / Cmd+]（Alt+←/→） | 戻る / 進む |
| Cmd+D | 現在ページをブックマーク追加 |
| Cmd+B / Cmd+Y | ブックマーク一覧 / 履歴（about: 内部ページ） |

## 検証ツール（ウィンドウ不要のレンダリング確認）

```
cargo run -p shell-host --example render_fixture -- \
  <URL> <出力.png> [幅]
```

## troubleshooting

- **起動時「フォント読込失敗」**: CJK フォントが見つからない。`LB_FONT_PATH` に TTF/OTF/TTC を指定。
- **プロファイルの場所**: 既定 `~/.legacy_brother/`（`LB_PROFILE_DIR` で変更可）。ブックマーク・履歴の JSON が入る。
- **HTTPS で通信エラー**: rustls 同梱の CA（webpki 系）で検証。timeout は 15 秒。
