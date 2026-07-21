# handoff 2026-07-21（5）— backlog/品質 closure 4 本＋rowspan 昇格

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。前 handoff [`2026-07-21_handoff_multi_closure.md`](2026-07-21_handoff_multi_closure.md)（5 closure＋architecture 7-stage 昇格＋backlog 2 closure）の続きとして、user 指示「続けて・可能な限りタスクを片付ける」を受け、**backlog/品質の 4 closure＋rowspan の architecture 昇格**を、いずれも設計→独立設計レビュー→実装→検証→独立コードレビュー→回収→昇格→commit のフルサイクルで連続完遂。実機未接続のため全てホスト完全検証（engine/hal trait/paint 等 core 無改変＝鉄律実証）。`cargo test --workspace` 全緑 303・working tree クリーン。
>
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（鉄律・レビュー規約 §5.4・デモ特例 §5.1・§4.1 既出バグ族） → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 各 closure の commit → 本 doc。

## 1. 本セッションで完遂した項目（新しい順・working tree クリーン）

すべて **鉄律実証**（engine は no_std 純粋計算のまま・OS 依存を増やさない）。各 closure 独立設計レビュー＋独立コードレビュー APPROVE、指摘は回収済み。

1. **rowspan の architecture 昇格**（cleanup）— commit `d310c98`/`ad9bb59`。実装/ホスト検証済（前セッションの roadmap/14・commit 16630d8・layout テスト 4 件緑）だが [`architecture/01 §4`](../design/architecture/01_engine_pipeline.md) が「rowspan 非対応」と誤記のまま残っていた skew を解消し昇格（closure=`table-rowspan`・GLOSSARY 追加・roadmap/14 撤去）。撤去済み 14/17 への backlog dangling link も修正。

2. **temp 残骸 GC**（closure=`hal-boundary`）— commit `e299408`/`1a1f05a`。atomic put がクラッシュで残す `.<key>.tmp.<pid>.<seq>` を `HostStorage` 初期化時（`new`/`with_dir`）に `sweep_temp` で一掃。対象は「`.` 始まり かつ `.tmp.` を含む」名前のみ＝本体キー（`[A-Za-z0-9_-]`・`.` 無し）や無関係 dotfile は構造上巻き込まない。best-effort・冪等。契約は [`architecture/02 §3`](../design/architecture/02_hal_contract.md)。trivial ゆえ実装後に設計＋コードを 1 回の独立レビューで検証（proportionate）→APPROVE（Minor2 回収）。

3. **テーブル罫線**（closure=`table-borders`）— commit `baa0727`/`484c1c5`。レガシー定番の `<table border=N>`（値なし=1・0/不正は無効）で CSS 未指定時に table 外周 N px・各セル 1px グレー罫線を presentational hint 付与（author CSS が優先）。`border-collapse:collapse`（既定 separate・非継承簡易実装で table ノードの値のみ layout が見る）でセル境界の二重罫線を 1 本化——各境界はちょうど 1 辺が描き（内部縦=左セル右辺・内部横=上セル下辺）、外周は `table_has_frame` なら table 枠・偽なら外周セル最外辺（欠落も二重も無し）。**style/layout 完結・paint/engine/hal 無改変**。設計レビュー **2R**（Major2〔外周辺の矛盾で枠消失・hint 適用タイミング〕＋Minor4 回収）→実装→コードレビュー APPROVE（Minor2〔値なし border・collapse×span テスト〕回収）。テスト 10 件・`render_fixture` で separate/collapse/CSS td 罫線 collapse(枠なし) の 3 ケース視認。契約は [`architecture/01 §4・§3`](../design/architecture/01_engine_pipeline.md)。

4. **HostStorage atomic put**（closure=`hal-boundary`）— commit `d1bea2c`/`5e5d0f4`。`put` を「本体へ直接 `std::fs::write`」から「temp 書き＋同一 dir rename（POSIX atomic）」へ。プロセス中断で本体が部分書きにならない（crash consistency 目的・電源断 durability=fsync はスコープ外）。キー検証先行・temp 名は許可集合外で get 不可・失敗時 temp 掃除・process-global `AtomicU64` で temp 衝突排除。契約は [`architecture/02 §3`](../design/architecture/02_hal_contract.md)。設計レビュー APPROVE（Minor2＋観察1 回収）→コードレビュー APPROVE（指摘0）。**教訓を [`DEVELOPMENT §4.1`](../design/DEVELOPMENT.md) 項4「非 atomic な永続化書き込み」へ正典化**（crash consistency と power-loss durability の分離／temp orphan GC／`std::fs::rename` の Windows 置換の 3 観点）＋memory 薄い pointer。レビュー記録 [`notes/2026-07-21_review_16_storage_atomic.md`](../notes/2026-07-21_review_16_storage_atomic.md)。

5. **エラー overlay reload の履歴破壊修正**（closure=`nav-shell`）— commit `ed4788c`/`0191be3`。ページ A 表示中に B へ navigate 失敗（overlay=error(B)・履歴=[A]）→reload 成功で `history[pos]`（=A）を B で in-place 置換して A が消えるデータ損失。`reload()` 成功時に overlay 有無を（クリア前に）捕え分岐＝overlay あり→navigate 扱い（push・現エントリ保全）／なし→従来 in-place。**engine 無改変・shell-host 完結**。契約は [`architecture/01 §engine API`](../design/architecture/01_engine_pipeline.md) §エラーの契約。回帰テスト 1 件（旧コードで落ち新コードで通る）。

## 2. 次の一手（おすすめ順）

0. **backlog 続き（ホスト検証可・おすすめ順）**: **禁則の分離禁則/追い込み**（`…`/`‥` の分割禁止・数字桁区切り・前行末の繰り下げ＝layout の `kinsoku` closure 拡張・中規模フィーチャー）→ テーブル拡張（`<caption>`/`<colgroup>`/`<col>`）→ ビューポート単位描画（全ページ RGBA から脱却・architecture 変更を伴う大物）→ CSS 拡張（`position`・flex 一部）（[`roadmap/04_backlog.md`](../design/roadmap/04_backlog.md)）。
1. **実機タスク（device 提供後にまとめて）**: ①API19（Android 4.4）実機スモーク〔未検証〕 ②tap play/pause の device 検証 ③unmute の device 検証 ④#anchor の Android 実スクロール UI（`setScrollY`＋onLink 分岐＋anchor Y の JNI getter）。すべて実機必須。実機テストの型は前々 handoff 参照（screencap+pull で端末側撮影）。
2. **据え置きの architecture 昇格**: `02`（Android 移植）・`03`（動画）・`06`（HTTP 状態層）・`10`（取得の非同期化）は device/視覚残 or 後日ゆえ未昇格（[`roadmap/README.md`](../design/roadmap/README.md)）。

## 3. 環境・検証・作業の型

- **実機未接続**（後日提供待ち）。エミュレータは本ホスト（Apple M2）で API19 起動不可。
- **ホスト検証**: `cargo test --workspace`（303 緑）・`cargo run -q -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（**この端末はスクリーン収録権限なし**→出力 PNG を Read で視認）。`cargo` は `source "$HOME/.cargo/env"` 後に使用。
- **レビュー規約**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）: 多観点・独立 reviewer サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE。**デモ段階特例（§5.1）**で独立レビュー APPROVE＋ログ機構により人間 ratify 不要。REQUEST_CHANGES は回収して再レビュー（`SendMessage` で同一 reviewer を context 保持のまま再開可）。trivial closure は設計＋コードを 1 回にまとめる proportionate 運用も可。
- **昇格チェックリスト**（[`DEVELOPMENT §2.5.1`](../design/DEVELOPMENT.md)）: 移行節の日付を昇格日へ・closure 名維持・roadmap doc/README 行撤去・backlog 消込・GLOSSARY 更新。撤去 doc への dangling link に注意（grep で検査）。
- **commit 規律**（§5.5）: 細かく・`git add -A` 禁止（明示 add）・日本語・末尾 Co-Authored-By。本セッションは各 closure を「実装／昇格／doc・memory」の 2〜3 commit に分割。
- **⚠️ 作業教訓（本セッションで実害寸前）**: **Edit/tool 呼び出しが稀にテキスト化して未実行になる**ことがある（table-borders の style 編集・Minor 回収が 2 度未実行になりかけた）。**編集後は必ず grep/build 出力で反映を裏取る**（信じて次へ進まない）。MEMORY にも記録。
