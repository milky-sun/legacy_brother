# backlog — 未着手テーマ台帳

> 台帳（項目側が状態を持つ・doc 自体は状態行対象外）。**着手時に個別 doc へ起票し、昇格先を予約する**（[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。

| テーマ | 一言 | 想定の昇格先 |
|---|---|---|
| tokenizer 集約メモリ有界化 | `MAX_TOKENS`/`MAX_ATTRS_PER_TAG` はカウント系病理を塞ぐが、多数タグ×上限内属性の**集約**メモリは `MAX_BODY_BYTES`(32MiB)×増幅率(~12×) に依存し最悪 ~400MB（512MB 端末で綱渡り・[`19 §5.1`](19_threat_hardening.md)）。tokenizer のグローバル allocation/unit budget か Android 向け `MAX_BODY_BYTES` 引き下げで有界化 | architecture/01 §HTML パース契約・02 §Net |
| 遅延リソース読込 | `<img>`/`<video>` を既定 placeholder/caption→クリックで取得・全自動は許可時のみ（[`19 §3 哲学1・§5.2`](19_threat_hardening.md)・video 第1 closure の一般化・最小取得＝メモリ/帯域防御） | architecture/01 §engine API・§描画 |
| ~~細粒度ポリシー層~~（[`21`](../architecture/02_hal_contract.md) へ起票済） | cookie/redirect/リソース種別の per-site ユーザーポリシー＋egress 同意（次ホストへ運ぶ cookie/param を提示し go/no-go/データ除去。[`19 §3 哲学2・§5.3`](19_threat_hardening.md)・fuchrome T-08/T-11 を一体化）。**設計＋独立設計レビュー APPROVE 済（2026-07-22・closure `site-policy`）**・実装は §7 の 3 phasing（autofetch-policy／cookie-policy／egress-consent） | architecture/00 shell 層・02 §Net/§HTTP 状態層 |
| ビューポート単位描画 | **帯の描画は実装・検証済み（T-12・[`architecture/01 §6`](../architecture/01_engine_pipeline.md)・2026-12-12）**。ここに残るのは: 2D カリング＋パン UI（横に広いページ）・状態/リソース分離〔Status のみ永続・Resource は再取得＝取得済み画像の破棄と再取得〕・viewport 詐称〔JS 時〕＝[`19 §3 哲学3・§7`](19_threat_hardening.md) | architecture/01 §描画 |
| CSS 拡張 | セレクタ・プロパティの追加（`position`・flex の一部等） | architecture/01 §CSS |
| CSS `!important` | origin/詳細度と直交する優先度軸（inline-style 昇格時に逸脱明示・[`GLOSSARY inline-style`](../GLOSSARY.md)） | architecture/01 §CSS |
| テーブル拡張 | ~~`rowspan`~~・~~`border-collapse`~~（いずれも architecture/01 §4 へ実装/昇格済＝closure table-rowspan/table-borders）・`<caption>`/`<colgroup>`/`<col>`・`table-layout:auto`（table-layout 昇格の scope 外） | architecture/01 §レイアウト |
| CJK 精緻化（字形・韓国語） | 「CJK は一級市民」（[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)）の精緻化＝①地域別字形（簡体/繁体/日本字形の Han 統合差）の lang 対応フォント選択（現 FontProvider は単一 `sans_font()`＝trait 変更）②韓国語ハングルの折り返し（`is_cjk` の range 外）＋分かち書き。中韓レガシー charset は「charset 拡張」行に既出 | architecture/02 §FontProvider・01 §レイアウト |
| 禁則の分離禁則・追い込み | 追い込み（前行末を繰り下げ＝現状の追い出しの代替）。**注（2026-07-22 調査）**: 「分離禁則」の主眼は既に充足済＝非 CJK・非空白は Latin word バッファに集約されるため（`inline.rs::collect_units:178-195`）、**数字桁区切り "1,000" も連続約物 "……"/"‥‥"（`…`=U+2026・`‥`=U+2025 は is_cjk 範囲外）も既に 1 Word で分割されない**。残りは追い込み（追い出しの代替＝別 justification 戦略・大がかり）と単独 `…` の行頭特殊扱い等の微差のみ＝低価値。着手時は scope を明確化すること（kinsoku 昇格の scope 外） | architecture/01 §レイアウト |
| charset 拡張 | 宣言なしレガシーの統計自動判定・~~UTF-16~~（BOM 付きは実装/昇格済＝architecture/01 §2・BOM 無しは残）・ISO-2022-JP・中韓レガシー（Big5/GBK/EUC-KR）（charset-decode 昇格の scope 外） | architecture/01 §HTML パース契約 |
| ページ内リンク拡張 | ~~Android の実アンカースクロール UI~~（実装済＝`hit_anchor`+JNI `hitAnchor`+`EngineThread.scrollTo`・2026-07-22・[`implement/24`](../../implement/24_anchor_android_plan.md)）・cross-page `path#foo` の遷移後スクロール・空 `<a name>`/インライン id の解決・スクロールアニメーション（現状は即時ジャンプ）（in-page-anchor 昇格の scope 外・要 layout の run→要素 index） | architecture/01 §URL 解決・roadmap/02 |
| フォーム部品オーバーレイ | input/button/select を動画と同型の「プラットフォームオーバーレイ矩形」で借用（HAL trait 化しない＝shell 層責務。パターンは [`03_video.md §2`](03_video.md) が確立） | architecture/01 §描画・02 §1 shell 層 |
| 内部ページの拡張（旧 roadmap/24 §5） | ①~~内部ページの `#` アンカー~~（2026-12-05 に入れた・T-25＝architecture/01 §7）②内部ページの体裁（CSS・ボタン風）③`about:about`（一覧）とヘルプ ④`urlmin` に opaque scheme（`scheme:opaque-part`）を入れる案——`resolve` 契約の再設計が要り cache キー・cookie domain・egress 分類へ波及するので、要るまで採らない | architecture/01 §URL 解決 |
| タブ | 複数ページの開閉・切り替え（shell 層） | architecture/00 §三層構造 or 新 doc |
| 検索バー統合 | アドレスバー入力を検索エンジンへフォールバック | architecture/00（shell 層） |
| doc_skew_check tool | 設計日タグ・⚠️・🔗依存 の機械チェック（kagemusha 移植） | tools/＋DEVELOPMENT §2.5.1 |
| URL 入力の IME 対応 | 現状 ASCII のみ（Stage 7 の割り切り）。日本語 URL・検索語入力に必要 | architecture/00（shell 層） |
| ~~取得の非同期化~~（[`10`](10_async_fetch.md) へ起票済） | 現状ナビゲーション時に UI スレッドで同期 fetch（timeout 15s）。大きなページで固まる → shell-host の worker スレッド化で消化 | architecture/01 §engine API |
| HTTP keep-alive | httpmin は Connection: close 固定（roadmap/02）。接続再利用で多資源ページを高速化 | architecture/02 §Net |
| fetch の全体デッドライン | socket 単位 timeout では slow-drip サーバに切れない（httpmin 経路＝hal-android・一本化後は hal-host も同様——[`06`](../architecture/02_hal_contract.md)） | architecture/02 §Net |
| PSL 縮約版の同梱 | Public Suffix List 不採用の逸脱（[`architecture/02 §5.5`](../architecture/02_hal_contract.md)）。マルチラベル suffix へのスーパークッキーを塞ぐ | architecture/02 §HTTP 状態層 |
| SameSite 判定・third-party 制限 | fetch に first-party 文脈が要る（trait 面変更）。**フォーム対応（POST）時に必須化**（[`architecture/02 §5.5`](../architecture/02_hal_contract.md)） | architecture/02 §HTTP 状態層 |
| 恒久 redirect のキャッシュ | 301/308 の redirect 先記憶（現設計は redirect を経た応答を保存しない——[`architecture/02 §5.6`](../architecture/02_hal_contract.md)） | architecture/02 §HTTP 状態層 |
| 戻るの境界付き Document キャッシュ（Android） | Android は「戻る＝再フェッチ」が確定契約（メモリ制約・[`02`](02_android_port.md)）。fetchmin でも縮まないキャッシュ不可応答（no-store 等）や再パース/再デコードの CPU がなお重ければ last-N／メモリ上限付きの Document 保持を検討。**POST 対応時の再訪意味論差も要検討**（desktop は POST 結果を再表示・Android は URL を GET 再フェッチ＝別内容） | architecture/02 §Android 実装 |
| Cookie・キャッシュ・ポリシーの消去 UI | shell 層の設定操作（プライバシー・障害時の復旧手段）。egress の「常に〜」を `Prompt` へ戻す UI も無い（host・Android とも） | architecture/00（shell 層） |
| 標準適合の残り（[`25 §4`](25_conformance.md)） | ①IDNA（日本語ドメイン→punycode・全角英数と `。` の正規化。UTS #46 の表が要り no_std の容量に効くので、表の大きさを見て決める）②IPv6 リテラル（urlmin は host の `[` `]` を拒否）③宣言の無い日本語文書の文字コード推定（UTF-8 として不正なバイト列が出たら Shift_JIS/EUC-JP を試す最小の判定）④table の foster parenting（`<table>` 直下の文字・要素を表の前へ）⑤書式要素の修復（adoption agency・`<b><p>x</b>y</p>`）⑥TLS エラーの理由の表示（期限切れ／host 名不一致を区別＝`NetError` の拡張＝hal 契約の変更）⑦rustls 0.23.48 以上で `ring::default_provider` が非推奨（耐量子の鍵交換無し）＝更新時に provider を選び直す ⑧HTTP キャッシュの未対応（cache-tests の optimal で落ちる 200 以外の応答の heuristic なキャッシュ 8 件・stale-while-revalidate。check の stale-if-error。応答ヘッダの保持と 304 での更新は保存形式の変更が要る）⑨CSS・描画の未対応（WPT css/CSS2 reftest で残った 30 件: display の inline-block と table-* 20・ブロックを含むインライン 2・背景画像 `url()` 5・text-indent 2・XHTML の大文字小文字の区別 1。ほかに子結合子 `>` は子孫で近似。マージンの相殺は T-32） | architecture/01 §2・§7・02 §3 |
| フォームの残り（[`27`](27_forms_referer.md)・T-28） | ①送る文字の符号化を文書の文字コードに（Shift_JIS・EUC-JP の符号化器。今は UTF-8 だけ）②`textarea` の入力（今は中身を文字として流す）③`select` の一覧から選ぶ UI（今は押すたびに次へ）④`input type=image`・`file`・`reset` の動き ⑤`form` 属性で form の外に置いた部品（今は属していない form にも入る）⑥`select multiple`（1 つしか送らない）・disabled な option を既定の選択にしない・disabled な fieldset の最初の legend の中は有効 ⑦https のページから http の action へ送るときの警告（一般のブラウザは mixed form を警告する）⑧host の worker の単体テストの枠（エラー・同意ページの上で参照元を付けないことは autoshot でしか見ていない） | roadmap/27 §2.1 |
| サイトごとの制御の残り（旧 roadmap/21・23・2026-12-05） | ①追跡 param の denylist の拡張・外部リスト（今は組み込みの固定リスト）②RequestSpec の任意値の編集 UI（`Edit::SetParam`/`SetHeader` は純関数だけある）③Android の共有インテント（`to_curl` を外部アプリへ渡す）④POST・フォームと Referer の実送（[`roadmap/27`](27_forms_referer.md) へ起票・T-28）⑤〔済 2026-12-12・T-27: cookie を外した再送は全 hop で jar を使わない〕 ⑥iframe の追従（placeholder＋egress 同意の経路）。契約は [`architecture/02 §6`](../architecture/02_hal_contract.md) | architecture/02 §6 |
| CI | cargo build/test＋no_std 純度チェックの自動化 | user_guide or tools/ |
| 第三者ライセンスの表示 | APK と shell-host の中で、組み込んだ第三者の crate（改修版の fontdue〔`vendor/fontdue`〕・rustls・ring など crates.io の依存全部）の著作権表示とライセンスを読めるようにする（`about:licenses` など）。今は repo の `LICENSE`・`README` と各 crate の同梱ファイルにだけある（T-29 のレビューで指摘・2026-12-12） | architecture/00（shell 層の内部ページ） |
