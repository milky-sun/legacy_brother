# handoff 2026-07-21（4）— 5 closure＋architecture 昇格＋backlog 2 closure 連続完遂

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。user 指示「全部・いけるところまで handoff で」→「昇格→backlog の順・おすすめ順で任せる」を受け、**①5 closure（tap play/pause＋禁則＋URL衛生＋#anchor＋unmute）②architecture 7-stage 昇格③backlog 2 closure（rowspan・UTF-16）**を、いずれも設計→独立設計レビュー→実装→検証→独立コードレビュー→回収→commit のフルサイクルで連続完遂。実機未接続のため、ホスト完全検証できるもの（layout/urlmin/engine/charsetmin）を優先し、Android のみのもの（tap/unmute）は実装＋APK ビルド検証まで（device 検証は実機提供後）。
>
> **② architecture 昇格（2026-07-21・commit a6593b8）**: 05 images・07 charset・08 inline-style・09 table・11 kinsoku・12 url-hygiene・13 anchor(engine部) を [`architecture/01`](../design/architecture/01_engine_pipeline.md)・[`00`](../design/architecture/00_overview.md) へ吸収し roadmap 7 本撤去・GLOSSARY/backlog/README/implement/コードコメント更新（独立レビュー APPROVE 回収）。残昇格＝02/03/06/10/14（device/視覚残 or 後日）。
> **③ backlog closure**: **rowspan**（[`roadmap/14`](../design/roadmap/14_table_rowspan.md)・commit 16630d8＝layout の grid 占有追跡・行数クランプ・行高 growth の線形化・レビュー APPROVE）／**UTF-16**（charsetmin BOM 付き LE/BE・サロゲート・commit＝architecture/01 §2 へ昇格済・レビュー APPROVE）。両者ホスト完全検証。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 各 closure の roadmap/implement（下記）→ 本 doc。前 handoff＝[`2026-07-21_handoff_video_playback.md`](2026-07-21_handoff_video_playback.md)（動画 第2 closure＝Android 再生バックエンド）。

## 1. 本セッションで完遂した closure（新しい順・working tree クリーン）

すべて **鉄律実証**（engine は no_std 純粋計算のまま・OS 依存を増やさない）。各 closure 独立設計レビュー＋独立コードレビュー APPROVE、指摘は回収済み。`cargo test --workspace` 全緑（268）。

1. **動画 unmute（target・§10）** — commit `fd7566f`。手動 play した動画 1 本だけ音声を鳴らす（単一・一時的音源＋音声フォーカス管理・レガシー AudioManager API/minSdk19）。あらゆる pause/画面外/フォーカス喪失/onError/遷移で無音化＋フォーカス放棄（`pauseIfPlaying`/`releaseOverlay` 先頭に集約）。engine 無改変・`VideoOverlayManager` のみ。設計＝[`roadmap/03 §10`](../design/roadmap/03_video.md)。**device 検証は保留**（実機未接続）。

2. **ページ内リンク（#anchor）** — commit `4ae6ed7`/`1642056`。同一ページ `#foo` を engine が分類し目標 Y を `LinkArea.anchor_y` に焼く。shell-host はヒットテストで得た anchor_y へ絶対スクロール（再フェッチ無し）。box（block/img/video）＋内容つき `<a name>`/`<a id>`（run 経由）を解決。hal-android は `hit_link` がアンカーリンクを skip（reload 退行防止）。**engine＋shell-host はホスト完全検証**（engine テスト2件）。設計＝[`architecture/01 §URL 解決/§engine API`](../design/architecture/01_engine_pipeline.md)（2026-07-21 昇格済・closure `in-page-anchor`）。**残＝Android 実スクロール UI（device follow-up）・cross-page `path#foo` スクロール・空`<a name>`/インライン id**（[`backlog`](../design/roadmap/04_backlog.md)）。

3. **URL 入力衛生（urlmin）** — commit `796606c`/`e0e0232`。CRLF 注入（CWE-93）等を URL 層で無害化（責務を httpmin `wire_safe` から urlmin へ引き上げ・wire_safe は defense-in-depth 残置）。タブ/改行除去＋C0制御/空白/DEL の percent-encode（http/https のみ・**file は encode 免除**＝fetch_file が literal path）＋host 禁止バイト reject。**ホスト完全検証**（urlmin テスト6件＋httpmin テスト更新）。設計＝[`architecture/01 §URL 解決`](../design/architecture/01_engine_pipeline.md)（2026-07-21 昇格済・closure `url-hygiene`）。

4. **禁則処理（日本語組版）** — commit `b717dad`/`c91bb10`。行頭禁則（`。、）」』`・小書き仮名・長音）はぶら下げ、行末禁則（開き括弧）は次行へ追い出し。layout crate 内で完結（engine/hal/paint 無改変）。**ホスト完全検証**（layout テスト4件＋render_fixture 視覚確認）。設計＝[`architecture/01 §レイアウト`](../design/architecture/01_engine_pipeline.md)（2026-07-21 昇格済・closure `kinsoku`）。

5. **動画 タップ play/pause（target・§9）** — commit `c88bbcf`/`1a1eb59`/`8d3807b`。裸動画タップで play/pause トグル・link 内動画はタップで遷移（link 優先）。案 B＝既存 `hitLink` の href 有無で判別＝engine 無改変。`onLink` にページ座標エコーバック・`userPaused`(sticky)/手動 play 優先/未タップ短絡。設計＝[`roadmap/03 §9`](../design/roadmap/03_video.md)・Plan＝[`implement/22`](../implement/22_video_tap_playpause_plan.md)。**device 検証は保留**。

## 2. 次の一手（おすすめ順）

- ~~**エラー overlay からの reload の履歴破壊修正**~~ → **2026-07-21 完遂**（commit `ed4788c` 実装＋`0191be3` 昇格）。reload 成功時に overlay 有無を（クリア前に）捕え、overlay あり＝navigate 扱い（push・現エントリ保全）／なし＝従来 in-place。engine 無改変・shell-host 完結。設計→独立設計レビュー APPROVE（Minor2 回収）→実装→独立コードレビュー APPROVE（指摘0）。回帰テスト 1 件（旧コードで落ち新コードで通る）。契約は [`architecture/01 §engine API`](../design/architecture/01_engine_pipeline.md) §エラーの契約へ昇格・closure=nav-shell。
- ~~**HostStorage の atomic 書き込み**~~ → **2026-07-21 完遂**（commit `d1bea2c` 実装＋`5e5d0f4` 昇格）。`put` を temp 書き＋同一 dir rename に（部分書き防止・crash consistency 目的で fsync はスコープ外）。キー検証先行・temp 名は許可集合外で get 不可・失敗時 temp 掃除・process-global AtomicU64 で temp 衝突排除。hal trait/core 無改変・hal-host 完結。設計→独立設計レビュー APPROVE（Minor2＋観察1 回収）→実装→独立コードレビュー APPROVE（指摘0）。テスト3件。契約は [`architecture/02 §3`](../design/architecture/02_hal_contract.md) Storage へ昇格・closure=hal-boundary。教訓は DEVELOPMENT §4.1 項4／memory `atomic-persistence-review-lens`。レビュー記録 [`notes`](2026-07-21_review_16_storage_atomic.md)。**残＝temp 残骸の起動時 GC（backlog）**。
- ~~**テーブル罫線（border 属性 hint＋border-collapse）**~~ → **2026-07-21 完遂**（commit `baa0727` 実装＋`484c1c5` 昇格）。`<table border=N>`（値なし=1）で CSS 未指定時に外周 N px・各セル 1px グレー罫線を hint 付与、`border-collapse:collapse` で二重罫線を 1 本化（各境界 1 辺・外周は table 枠 or 外周セル最外辺）。style/layout 完結・paint/engine/hal 無改変。設計レビュー 2R（Major2＋Minor4 回収）→実装→コードレビュー APPROVE（Minor2 回収）。テスト10件・render_fixture 3 ケース視認。契約は [`architecture/01 §4・§3`](../design/architecture/01_engine_pipeline.md)・closure=table-borders。**注意＝実装/レビューは 2 度テキスト化して未実行になりかけた（Edit は必ず実ツール呼び出しで・出力で反映を裏取る）**。

- ~~**HostStorage の temp 残骸 GC**~~ → **2026-07-21 完遂**（commit `e299408` 実装＋昇格）。初期化時に `.<key>.tmp.` 残骸を sweep（構文判定・best-effort・冪等）。architecture/02 §3 へ 1 文昇格・closure=hal-boundary。trivial ゆえ実装後に設計＋コード 1 回レビュー→APPROVE（Minor2 回収）。

- ~~**rowspan の architecture 昇格**~~ → **2026-07-21 完遂**（commit `d310c98`）。実装/検証済（roadmap/14・16630d8）だが §4 が「rowspan 非対応」と誤記のままだった skew を解消し architecture/01 §4 へ昇格（closure=table-rowspan・GLOSSARY 追加・roadmap/14 撤去）。撤去済み 14/17 への backlog dangling link も修正。

0. **backlog 続き（おすすめ順・ホスト検証可）**: 禁則の分離禁則/追い込み → テーブル拡張（`<caption>`/`<colgroup>`/`<col>` 等）→ ビューポート単位描画（[`roadmap/04`](../design/roadmap/04_backlog.md)）。
1. **実機タスク（device 提供後にまとめて）**: ①API19（Android 4.4）実機スモーク〔未検証・レビュー Minor-5〕 ②tap play/pause の device 検証 ③unmute の device 検証（音・フォーカス）④#anchor の Android 実スクロール UI 実装（`setScrollY`＋onLink 分岐＋anchor Y の JNI getter）。すべて実機必須。[[android-build-toolchain]] §実機テストの型。
2. ~~**architecture 昇格 ratify**~~ → **2026-07-21 実施済**: 05 images・07 charset・08 inline-style・09 table・11 kinsoku・12 url-hygiene・13 anchor(engine 部) を [`architecture/01`](../design/architecture/01_engine_pipeline.md)・[`00`](../design/architecture/00_overview.md) へ吸収し roadmap を撤去、GLOSSARY 台帳・backlog 更新（独立レビュー予定）。**残昇格**＝02/03/06/10（device/視覚残ゆえ据え置き）。
3. **backlog の残ホスト検証可テーマ**: 禁則の分離禁則/追い込み・ビューポート単位描画・CSS 拡張・テーブル拡張（rowspan 等）・charset 拡張（自動判定/UTF-16）等（[`roadmap/04`](../design/roadmap/04_backlog.md)）。
4. **ホスト動画再生バックエンド選定**（[`roadmap/03 §6`](../design/roadmap/03_video.md)・優先度低）。

## 3. 環境・検証の型

- **実機未接続**（前セッションで切断・後日提供待ち）。エミュレータは本ホスト（Apple M2）で API19 起動不可（[[android-build-toolchain]] 記録）。
- ホスト検証: `cargo test --workspace`（268 緑）・`cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（スクリーン収録権限無し→PNG を Read で視認）。
- APK ビルド: `android/build_apk.sh`（`.so`＋Java・署名まで）。この端末で毎回ビルド成功を確認。
- レビュー規約: DEVELOPMENT §5.4（多観点・独立 reviewer サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE）。デモ段階特例（§5.1）で人間 ratify 不要（独立レビュー APPROVE＋ログ機構）。
