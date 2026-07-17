# implement — 実装仕様

> 実装 Plan・コード列挙・スキーマ・配線を**コードアンカー付き**で置く（例: `crates/html/src/lib.rs:tokenize`）。
> この層は **Claude が自己管理**する（起票・整合・更新まで自律。[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md) 監修の分担）。
> 実装に着手する closure ごとに `NN_<closure名>_plan.md` を起票し、状態 `実1 Plan済` を付す。

| doc | 状態 | 内容 |
|---|---|---|
| [01_stage1_workspace.md](01_stage1_workspace.md) | 実3 | Stage 1: ワークスペース雛形・hal trait・check.sh |
| [02_stage2_html_parse.md](02_stage2_html_parse.md) | 実3 | Stage 2: dom arena・HTML トークナイザ/ツリービルダ |
| [03_stage6_hal_host.md](03_stage6_hal_host.md) | 実3 | Stage 6: hal-host（ureq+rustls・file://・Storage・Font） |
| [04_stage3_css_style.md](04_stage3_css_style.md) | 実3 | Stage 3: css パーサ・style（カスケード・UA シート） |
| [05_stage4_layout.md](05_stage4_layout.md) | 実3 | Stage 4: layout（ブロック/インライン・CJK 折り返し） |
| [06_stage5_paint.md](06_stage5_paint.md) | 実3 | Stage 5: paint（display list・RGBA・fontdue） |
| [07_stage7_engine_shell.md](07_stage7_engine_shell.md) | 実3 | Stage 7: urlmin・engine 二段 API・shell-host |
| [08_stage8_bookmarks.md](08_stage8_bookmarks.md) | 実3 | Stage 8: ブックマーク・履歴（JSON 永続化・about: ページ） |
| [09_mvp_verification.md](09_mvp_verification.md) | 実3 | MVP 検証記録（全 11 項目クリア・2026-07-17 完成判定） |
| [10_android_blocker_probe.md](10_android_blocker_probe.md) | 実3 | Android blocker 実測（API19 ビルド go・ring 実機実行 go） |
| [11_images_plan.md](11_images_plan.md) | 実2b | 画像表示（imagedec・置換インライン・Image 命令）＋検証記録 |
| [12_android_net_probe.md](12_android_net_probe.md) | 実3 | Android net/TLS probe（libc socket・rustls no_std 実機実測） |
| [13_httpmin_plan.md](13_httpmin_plan.md) | 実2b | httpmin（no_std HTTP/1.1。単体 37 件・実機 E2E 済） |
| [14_http_state_plan.md](14_http_state_plan.md) | 実2b | HTTP 状態層（fetchmin・httpmin 拡張・hal-host 一本化・配線）＋検証記録 |
| [15_charset_plan.md](15_charset_plan.md) | 実3 | 文字コード対応（charsetmin・Shift_JIS/EUC-JP デコード＋charset 検出）＋検証記録 |
| [16_inline_style_plan.md](16_inline_style_plan.md) | 実3 | インラインスタイル（`style` 属性を origin=2 でカスケード注入）＋検証記録 |
| [17_table_layout_plan.md](17_table_layout_plan.md) | 実3 | テーブルレイアウト（`<table>` 格子・fixed 風列幅・colspan・presentational hint）＋検証記録 |
