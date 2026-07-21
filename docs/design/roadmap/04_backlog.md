# backlog — 未着手テーマ台帳

> 台帳（項目側が状態を持つ・doc 自体は状態行対象外）。**着手時に個別 doc へ起票し、昇格先を予約する**（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。

| テーマ | 一言 | 想定の昇格先 |
|---|---|---|
| ビューポート単位描画 | 全ページ RGBA から脱却し、スクロール時に必要域だけ再描画 | architecture/01 §描画 |
| CSS 拡張 | セレクタ・プロパティの追加（`position`・flex の一部等） | architecture/01 §CSS |
| CSS `!important` | origin/詳細度と直交する優先度軸（inline-style 昇格時に逸脱明示・[`GLOSSARY inline-style`](GLOSSARY.md)） | architecture/01 §CSS |
| テーブル拡張 | ~~`rowspan`~~（[`14`](14_table_rowspan.md) へ起票・実装/ホスト検証済）・`border-collapse`・`<caption>`/`<colgroup>`/`<col>`・`table-layout:auto`（table-layout 昇格の scope 外） | architecture/01 §レイアウト |
| 禁則の分離禁則・追い込み | `…`/`‥` の分割禁止・数字桁区切り、追い込み（前行末を繰り下げ）（kinsoku 昇格の scope 外） | architecture/01 §レイアウト |
| charset 拡張 | 宣言なしレガシーの統計自動判定・~~UTF-16~~（BOM 付きは実装/昇格済＝architecture/01 §2・BOM 無しは残）・ISO-2022-JP・中韓レガシー（Big5/GBK/EUC-KR）（charset-decode 昇格の scope 外） | architecture/01 §HTML パース契約 |
| ページ内リンク拡張 | Android の実アンカースクロール UI（`setScrollY`＋JNI）・cross-page `path#foo` の遷移後スクロール・空 `<a name>`/インライン id の解決（in-page-anchor 昇格の scope 外・要 layout の run→要素 index） | architecture/01 §URL 解決・roadmap/02 |
| フォーム部品オーバーレイ | input/button/select を動画と同型の「プラットフォームオーバーレイ矩形」で借用（HAL trait 化しない＝shell 層責務。パターンは [`03_video.md §2`](03_video.md) が確立） | architecture/01 §描画・02 §1 shell 層 |
| タブ | 複数ページの開閉・切り替え（shell 層） | architecture/00 §三層構造 or 新 doc |
| 検索バー統合 | アドレスバー入力を検索エンジンへフォールバック | architecture/00（shell 層） |
| doc_skew_check tool | 設計日タグ・⚠️・🔗依存 の機械チェック（kagemusha 移植） | tools/＋DEVELOPMENT §2.5.1 |
| URL 入力の IME 対応 | 現状 ASCII のみ（Stage 7 の割り切り）。日本語 URL・検索語入力に必要 | architecture/00（shell 層） |
| ~~取得の非同期化~~（[`10`](10_async_fetch.md) へ起票済） | 現状ナビゲーション時に UI スレッドで同期 fetch（timeout 15s）。大きなページで固まる → shell-host の worker スレッド化で消化 | architecture/01 §engine API |
| HTTP keep-alive | httpmin は Connection: close 固定（roadmap/02）。接続再利用で多資源ページを高速化 | architecture/02 §Net |
| fetch の全体デッドライン | socket 単位 timeout では slow-drip サーバに切れない（httpmin 経路＝hal-android・一本化後は hal-host も同様——[`06`](06_http_state.md)） | architecture/02 §Net |
| PSL 縮約版の同梱 | Public Suffix List 不採用の逸脱（[`06 §意図的逸脱`](06_http_state.md)）。マルチラベル suffix へのスーパークッキーを塞ぐ | architecture/02 §HTTP 状態層 |
| SameSite 判定・third-party 制限 | fetch に first-party 文脈が要る（trait 面変更）。**フォーム対応（POST）時に必須化**（[`06 §意図的逸脱`](06_http_state.md)） | architecture/02 §HTTP 状態層 |
| 恒久 redirect のキャッシュ | 301/308 の redirect 先記憶（現設計は redirect を経た応答を保存しない——[`06 §キャッシュ`](06_http_state.md)） | architecture/02 §HTTP 状態層 |
| 戻るの境界付き Document キャッシュ（Android） | Android は「戻る＝再フェッチ」が確定契約（メモリ制約・[`02`](02_android_port.md)）。fetchmin でも縮まないキャッシュ不可応答（no-store 等）や再パース/再デコードの CPU がなお重ければ last-N／メモリ上限付きの Document 保持を検討。**POST 対応時の再訪意味論差も要検討**（desktop は POST 結果を再表示・Android は URL を GET 再フェッチ＝別内容） | architecture/02 §Android 実装 |
| Cookie・キャッシュの消去 UI | shell 層の設定操作（プライバシー・障害時の復旧手段） | architecture/00（shell 層） |
| エラー overlay からの Reload の履歴破壊 | ページ A 表示中に B へ navigate 失敗（overlay=error(B)・履歴=[A]）→Cmd+R すると reload が url=B で load し成功時 `history[pos]`（=A）を B で置換＝A が履歴から消える（shell-host・旧来同一挙動）。エラーページの「再試行」導線で踏まれ得る。overlay からの reload は in-place 置換でなく navigate 扱いにするか要検討 | architecture/01（shell 層ナビ状態） |
| HostStorage の atomic 書き込み | 現 `put` は `std::fs::write`（非 atomic）。プロセス強制終了・worker detach（[`10`](10_async_fetch.md) §7）中断で単一キーファイルが部分書きになり得る（読取は寛容ゆえ致命でないが）。temp 書き＋rename 化 | architecture/02 §Storage |
| CI | cargo build/test＋no_std 純度チェックの自動化 | user_guide or tools/ |
