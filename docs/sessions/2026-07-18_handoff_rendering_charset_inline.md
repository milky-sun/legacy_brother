# handoff 2026-07-18（続） — レンダリング系 3 closure 完了（文字コード・インラインスタイル・テーブル）→ 次=候補c Android

> **これは何か**: fresh セッション再開用 pointer 集。前回=[`2026-07-18 HTTP 状態層`](2026-07-18_handoff_http_state_design.md)（roadmap/06 ホスト完結・実2b）。環境の非自明ポイントは[`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3 が正準。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。
> **user 方針（2026-07-18・継続）**: ①実機（テスト・確保）以外は進んで良い ②次セッションも実機は保留のまま設計と実装を続行（ホスト側は完結まで可・Android 側はビルドまで可）③デモ特例＝独立レビュー APPROVE で人間 ratify 不要（[`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。**user 指示「おすすめ順で候補を全部やる」**（推奨順＝b レンダリング→c Android に a-① 畳む→a-② 非同期→d 動画）。

## 1. このセッションの到達点（候補b レンダリング系・2 closure 完了）

いずれも **設計→独立レビュー APPROVE→実装→ホスト検証（単体＋結合＋視覚描画）** まで一気通貫。純計算 core のためホスト検証＝完全検証。**残＝3 つとも architecture 昇格 ratify（人間）のみ**（images と同扱い）。

1. **文字コード対応**（[`roadmap/07`](../design/roadmap/07_charset.md) 実3・[`implement/15`](../implement/15_charset_plan.md)）: 新 core crate **`charsetmin`**（no_std・依存ゼロ）。charset 検出（BOM→HTTP ヘッダ→`<meta>` prescan 1024B→UTF-8 fallback）＋Shift_JIS(CP932)/EUC-JP デコード。**単一 WHATWG index-jis0208 表 ~22KB**（`tools/gen_jis0208.py` 生成・SJIS/EUC 共有）。配線=`html::parse_document(bytes, content_type)`＋engine の `Charset{Detect/Utf8}` で 3 経路区別（二重デコード回避）。encoding_rs 却下理由=日本語限定 feature 無し＝CJK 全部盛り数百 KB。
2. **インラインスタイル**（[`roadmap/08`](../design/roadmap/08_inline_style.md) 実3・[`implement/16`](../implement/16_inline_style_plan.md)）: `style` 属性を **origin=2（UA=0/author=1 より上）** でカスケード注入。css の `parse_declarations` 公開＋style の `compute_element` 注入のみ（新規プロパティ不要）。inline 群内は order でソース順保証（安定ソート非依存）。
3. **テーブルレイアウト**（[`roadmap/09`](../design/roadmap/09_table_layout.md) 実3・[`implement/17`](../implement/17_table_layout_plan.md)）: layout に **`layout_table`** 新設。行×列格子（thead/tbody flatten・colspan）・**fixed 風列幅**（CSS/inline/width 属性の明示尊重→残り均等）・セルはブロック整形・行高＝セル最大高。presentational hint（`width`/`bgcolor` 属性）＋`style::parse_color` 公開。UA に td/th 等の display:block・padding・th bold。独立レビューで `parse_hex` マルチバイト panic（Blocker）と colspan 列爆発（Major・`MAX_TABLE_COLS=1024`）を回収。

commit 列: charset=e8b1e39→06f0235・inline=5379b1e→0affdec・handoff=db2c864・table=b5aa7c3(増分1)→31c367f(増分2)→80bd959(panic)→2769623(実3)。working tree クリーン。

## 2. 次の一手（候補・推奨順の続き）

1. **hal-android 本実装**（候補c・[`roadmap/02`](../design/roadmap/02_android_port.md)）: 設計済み一式（JNI/ログ機構/fetchmin 配線=roadmap/06 §8）。ここで候補a-①「戻る Document キャッシュ（shell-host 契約差）」＝roadmap/02:206-211 の「戻る＝再フェッチ」逸脱の解消を畳む。ビルドまで解禁・実機スモークのみ保留。**候補b（レンダリング系）は 3 closure 完了済み**。
3. **取得の非同期化**（候補a-②）: shell-host の winit 単スレッド UI フリーズ対策。※Android は engine thread 分離で UI 固まらない設計のため製品価値は相対的に低い（ホスト開発ツールの磨き込み）。
4. **動画**（候補d・[`roadmap/03`](../design/roadmap/03_video.md) 設0）: 最重量・優先度最低。設計から。
5. （待ち・人間）charset(07)・inline-style(08)・画像(05) の architecture 昇格 ratify。実機系（DNS 実測・4.4 実機確保）。

## 3. 検証の型（確立済み）

- ホスト決定的テスト（`cargo test --workspace`。cargo は PATH に無い→`export PATH="$HOME/.cargo/bin:$PATH"`）。
- 視覚検証: `cargo run -p shell-host --example render_fixture -- <URL|file://…> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし→screencapture 不可。PNG を Read で視認）。file:// で決定的 fixture を描画できる。
- 独立設計レビューは reviewer サブエージェントに投げ、Blocker/Major/Minor＋CONFIRMED/PLAUSIBLE で回す（§5.4）。CONDITIONAL→回収→Round2 APPROVE で確定。
