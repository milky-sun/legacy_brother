# backlog — 未着手テーマ台帳

> 台帳（項目側が状態を持つ・doc 自体は状態行対象外）。**着手時に個別 doc へ起票し、昇格先を予約する**（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。

| テーマ | 一言 | 想定の昇格先 |
|---|---|---|
| 文字コード対応 | Shift_JIS/EUC-JP（レガシーサイトに多い）。no_std で使える変換の調査から | architecture/01 §HTML パース契約 |
| ビューポート単位描画 | 全ページ RGBA から脱却し、スクロール時に必要域だけ再描画 | architecture/01 §描画 |
| CSS 拡張 | セレクタ・プロパティの追加（`position`・flex の一部等） | architecture/01 §CSS |
| style 属性 | インラインスタイル（`style="…"`）の解釈 | architecture/01 §CSS |
| ページ内リンク | fragment（`#anchor`）へのスクロール | architecture/01 §URL 解決 |
| 禁則処理 | 行頭句読点回避等の日本語組版 | architecture/01 §レイアウト |
| テーブルレイアウト | レガシーサイトの主構造。`<table>` の格子レイアウト | architecture/01 §レイアウト |
| フォーム部品オーバーレイ | input/button/select を動画と同型の「プラットフォームオーバーレイ矩形」で借用 | architecture/01 §描画・02 §trait 契約 |
| タブ | 複数ページの開閉・切り替え（shell 層） | architecture/00 §三層構造 or 新 doc |
| 検索バー統合 | アドレスバー入力を検索エンジンへフォールバック | architecture/00（shell 層） |
| doc_skew_check tool | 設計日タグ・⚠️・🔗依存 の機械チェック（kagemusha 移植） | tools/＋DEVELOPMENT §2.5.1 |
| URL 入力の IME 対応 | 現状 ASCII のみ（Stage 7 の割り切り）。日本語 URL・検索語入力に必要 | architecture/00（shell 層） |
| 取得の非同期化 | 現状ナビゲーション時に UI スレッドで同期 fetch（timeout 15s）。大きなページで固まる | architecture/01 §engine API |
| HTTP keep-alive | httpmin は Connection: close 固定（roadmap/02）。接続再利用で多資源ページを高速化 | architecture/02 §Net |
| HTTP 経路の一本化 | hal-host（ureq）を httpmin へ寄せ、host/android で同一経路にする | architecture/02 §Net |
| hal-host の伸長後ガード | ureq の 32MiB 制限は伸長前のみ＝gzip 爆弾に無防備（httpmin は伸長後も制限） | architecture/02 §Net |
| fetch の全体デッドライン | socket 単位 timeout では slow-drip サーバに切れない（httpmin/hal-android） | architecture/02 §Net |
| urlmin の入力衛生 | 制御文字を reject/percent-encode しない（httpmin 側の wire ガードで防御中——責務の正筋は urlmin） | architecture/01 §URL 解決 |
| Cookie | 現状ゼロ設計。モダンサイトのログイン・同意状態に必須。置き場所（Net 層 or エンジン）と Storage 永続化の設計が要る | architecture/02 §Net＋新節 |
| HTTP キャッシュ | 現状ゼロ設計（毎回フル取得）。レガシー機の遅い回線で効く。Cookie と同時に設計するのが効率的 | architecture/02 §Net |
| CI | cargo build/test＋no_std 純度チェックの自動化 | user_guide or tools/ |
