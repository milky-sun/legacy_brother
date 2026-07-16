# MVP — ホスト完結の最小ブラウザ [2026-7-16-nav-shell]

> 状態: 設3=実0 設計確定 · 最終更新: 2026-07-16 · SoT: 設計は [`architecture/01`](../architecture/01_engine_pipeline.md)・[`02`](../architecture/02_hal_contract.md)（本 doc は実装順と検証のみ）
> **昇格予約**: MVP 完成・検証済で architecture/00〜02 の状態行を `実3` へ bump し、本 doc の Stage 表を撤去（検証チェックリストは implement 側の検証記録へ）。
> **ゴール**: macOS 上で「file:// と https のページを描画し、日本語込みで読め、スクロール・リンク遷移・戻る/進む・ブックマーク・履歴が動く」。

## Stage 表 [2026-7-16-nav-shell]

🔗依存: render-pipeline（Stage 2〜5 の設計）; hal-boundary（Stage 6 の設計）; url-resolution（Stage 7 のリンク遷移）; cjk-text（Stage 4〜5 の折り返し・フォント）

| Stage | 内容 | 依存 | 状態 |
|---|---|---|---|
| 1 | ワークスペース雛形（core 群の `#![no_std]` 骨組み・**hal trait 定義**・build/test スクリプト） | — | **完了**（2026-07-16・[`implement/01`](../../implement/01_stage1_workspace.md)） |
| 2 | HTML サブセットパース（html+dom・文字参照デコード） | 1 | **完了**（2026-07-16・[`implement/02`](../../implement/02_stage2_html_parse.md)） |
| 3 | CSS サブセット＋スタイル解決（css+style・UA 既定シート・外部 CSS） | 2, 6 | **完了**（2026-07-16・[`implement/04`](../../implement/04_stage3_css_style.md)。外部 CSS の fetch 配線は Stage 7） |
| 4 | レイアウト（ブロック/インライン整形・空白正規化・Latin/CJK 混在折り返し） | 3 | **完了**（2026-07-16・[`implement/05`](../../implement/05_stage4_layout.md)） |
| 5 | 描画（ディスプレイリスト→RGBA・fontdue・FontProvider 注入） | 4 | **完了**（2026-07-16・[`implement/06`](../../implement/06_stage5_paint.md)） |
| 6 | 通信（hal-host 実装: ureq+rustls・file://） | 1 | **完了**（2026-07-16・[`implement/03`](../../implement/03_stage6_hal_host.md)） |
| 7 | shell-host（winit+softbuffer・アドレスバー・戻る/進む・スクロール・リンククリック＋urlmin） | 5, 6 | **実2b**（2026-07-16 実装済・描画は目視検証 OK。対話操作の検証は MVP チェックリストで。[`implement/07`](../../implement/07_stage7_engine_shell.md)） |
| 8 | ブックマーク・履歴（Storage 経由 JSON 永続化） | 7 | **実2b**（2026-07-17 実装済。再起動相当の永続化はテスト済・対話操作（Cmd+D 等）の検証は MVP チェックリストで。[`implement/08`](../../implement/08_stage8_bookmarks.md)） |

- Stage 6 は 2〜5 と独立に進められる（HAL trait は Stage 1 で定義済み・render-pipeline に依存しない）。
- Stage 7 の UI chrome（アドレスバー・ブックマーク一覧）は**エンジンと同じ fontdue で自前描画**する（winit+softbuffer にウィジェットは無い）。URL 入力は ASCII キーのみ・IME は対象外。HiDPI は物理ピクセル直描き（スケール無視）。blit 時に RGBA→0RGB u32（softbuffer の形式）へ変換。
- 各 Stage の完了条件＝単体テストが通り、配線監査（writer↔consumer 対の確認。[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)）を経て commit。

## 検証チェックリスト（MVP 完成の定義） [2026-7-16-nav-shell]

1. `cargo run -p shell-host -- file://…/tests/basic.html` — 段落・見出し・色・折り返し付きで描画される。
2. **日本語混在ページ**（`tests/japanese.html`）が豆腐なしで描画され、CJK 文字単位の折り返しが機能する。
3. マウスホイールで**縦スクロール**でき、ページ末尾まで見える。
4. リンク**クリックで遷移**（相対 URL 解決込み）し、**戻る/進む**が機能する。
5. 実 **HTTPS サイト**（`https://example.com`）を rustls 経由で取得・描画できる。**外部 CSS を持つモダンサイト**でもスタイルが適用される。
6. **ブックマーク**追加 → 再起動後も一覧に残る（JSON 永続化）。**履歴**に訪問が追記される。
7. 全クレートで `cargo build` / `cargo test` が通る（パーサ・URL 解決・レイアウトの単体テスト）。
8. core 群の no_std 純度検査（単体ビルド・`cargo tree` の std 混入チェック）が通る。
9. **壊れた HTML**（未閉じタグ・不正な入れ子のフィクスチャ）で panic せず描画される。
10. **高さ上限を超える巨大ページ**で切り詰めガードが働き、truncated が伝わる。
11. **リダイレクトを伴う実サイト**で、最終 URL を基底に相対リンクが正しく解決される。

テスト用フィクスチャ（Latin・日本語混在の最小 HTML/CSS）を `tests/` に用意し、回帰を単体テストで担保する。
