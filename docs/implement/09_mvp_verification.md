# MVP 検証記録（as-was） [2026-7-17-nav-shell]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: このdoc（旧 roadmap/01 の検証チェックリストの実施記録。昇格に伴い roadmap/01 は撤去）
> **判定: MVP 完成**（2026-07-17）。全 11 項目クリア。

| # | 項目 | 検証方法・結果 |
|---|---|---|
| 1 | file:// のローカル HTML 描画（段落・見出し・色・折り返し） | render_fixture の PNG 目視（basic.html）＋ウィンドウ実操作 ✔ |
| 2 | 日本語ページが豆腐なし・CJK 文字単位折り返し | PNG 目視（japanese.html。scale=2 も確認）✔ |
| 3 | 縦スクロールで末尾到達 | **人間検証**（long.html・2026-07-17）✔ |
| 4 | リンククリック遷移（相対解決込み）・戻る/進む | **人間検証**（2026-07-17。座標系 HiDPI 変更後もズレなし）✔ |
| 5 | 実 HTTPS サイトの取得・描画（rustls） | PNG 目視（example.com・inline CSS 適用）。外部 CSS の取得・適用は engine 単体（MockNet・文書順）で検証 ✔ |
| 6 | ブックマーク永続化・履歴追記 | 単体（Browser 再構築＝再起動相当）＋**人間検証**（Cmd+D/B・2026-07-17）。履歴追記は単体で担保 ✔ |
| 7 | 全クレート build/test 通過 | check.sh（単体テスト計 79 件）✔ |
| 8 | core 群の no_std 純度 | check.sh（thumbv7em-none-eabihf ベアメタルビルド 9 クレート。fontdue 込み）✔ |
| 9 | 壊れた HTML で panic しない | html 単体（未閉じ・不正入れ子・不正 UTF-8）✔ |
| 10 | 高さ上限ガードと truncated | paint 単体（8192px クランプ）✔ |
| 11 | リダイレクト後の最終 URL 基底で相対解決 | hal-host 実ネットワーク実測（--ignored）＋engine 単体 ✔ |

検証中の設計 FB と対応: 「文字が小さい」（Retina）→ HiDPI 対応を追加（render が scale を受け、レイアウト=CSS px・ラスタライズ=物理 px。architecture/01 §engine API 更新済・2026-07-17）。
