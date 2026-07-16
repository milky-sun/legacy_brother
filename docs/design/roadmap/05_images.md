# 画像表示（`<img>`＋png/jpeg） [2026-7-17-images]

> 状態: 実2b 実装済・検証要 · 最終更新: 2026-07-17 · SoT: このdoc（設計=独立 Agent 2 観点レビュー APPROVE・実装=単体＋PNG 目視＋実サイト（Wikipedia ロゴ）検証済み。**実3 昇格＝人間 ratify 待ち**。検証記録は [`implement/11`](../../implement/11_images_plan.md)）
> **昇格予約**: 実装・検証済で [`architecture/01`](../architecture/01_engine_pipeline.md) の §レイアウト（置換要素）・§描画（Image 命令）・§engine API（Document の画像ストア）へ吸収し、本 doc を撤去。あわせて [`architecture/00`](../architecture/00_overview.md) の §クレート構成（`imagedec` 追加）と §自作/委譲の線引き（画像デコード＝zune 確定）、[`GLOSSARY`](../GLOSSARY.md) の core 群を更新する。
> **核心**: 画像は **load 段で取得・デコードして Document に保持**し（render 純粋性の維持）、layout は置換インライン要素として行に流し、paint は Image 命令で blit する。デコードは vetted 純 Rust（zune-jpeg/zune-png・no_std 実証済み）に委譲。

## 1. デコーダの選定（実測済み） [2026-7-17-images]

- **zune-jpeg 0.4.21・zune-png 0.4.10**（+共通基盤 zune-core 0.4.12）を採用。
  - **no_std 適合を実測**: thumbv7em-none-eabihf ベアメタルビルド成功（2026-07-17。check.sh と同じ純度検査）。
  - 純 Rust（C 依存なし）・活発にメンテされる zune-image ファミリ。`default-features = false` で使う。
- API（実ソース確認済み）: JPEG は `jpeg_set_out_colorspace(RGBA)` で直接 RGBA8 出力。
  PNG は `png_set_strip_to_8bit(true)` で常に U8、色空間（Luma/LumaA/RGB/RGBA）は自前で RGBA8 へ詰め替える（ピクセル形式の詰め替えは「デコード」でなく変換——自作範囲逸脱ではない）。
- 形式判別は **Content-Type でなく magic bytes**（PNG=`89 50 4E 47`・JPEG=`FF D8`）——サーバの Content-Type 誤設定に強い。どちらでもなければ失敗扱い。
- gif・webp 等は対象外（失敗と同じ fallback 経路）。

## 2. 取得とガード（load 段） [2026-7-17-images]

🔗依存: hal-boundary（Net で取得）; url-resolution（src の相対解決）

- `load` が DOM 構築後に `<img src>` を文書順に回収し、**基底＝リダイレクト後の最終 URL** で解決して `Net::fetch`。成功したらデコードして **Document の画像ストア**に置く。
- **画像ストアの形状（確定）**: `Vec<RgbaImage>`（本体。RgbaImage 型は imagedec が定義）＋「絶対 URL → store index」のマップ（**重複排除**: 同一絶対 URL は 1 回だけ取得・1 エントリ）＋「dom arena index → store index」の表（layout への受け渡し用。src 不正・取得失敗の `<img>` は表に載らない）。
- **`parse_html`（エラーページ・about:）は画像を取得しない**（現行の外部 CSS と同じ扱い＝Net なしで構築）。**画像 URL への直接ナビゲーションも従来どおり非対応**（Content-Type 検査でエラーページ。対応は将来）。
- **ガード（メモリ・DoS。稼働に効く値＝定数で一元宣言）**:
  - 1 ページの取得試行上限: **ユニーク URL 32 件**（超過分は取得しない）
  - デコード寸法上限: **4096×4096**（zune の `set_max_width/height` に渡す）
  - 1 ページのデコード済み RGBA 総量上限: **64 MiB**（**超過を引き起こした画像は破棄**し、以降の取得も打ち切る）
  - 履歴スタック全体（複数 Document）の総メモリは shell 層の責務（履歴保持数の管理）——エンジンはページ単位のみ保証する。
- **時間の既知制約**: 取得は文書・外部 CSS と同じ**同期経路**（1 リクエスト timeout 15s）であり、画像が多い遅いサーバではナビゲーションが遅くなる（最悪 32×15s）。根本解決は backlog「取得の非同期化」に依存し、本設計では試行上限 32 で bound するに留める（意図的簡略）。
- **メモリの既知制約**: 総量ガードは「デコード完了後」に判定するため、**瞬間ピークは保持予算 64MiB＋単画像分（最大 64MiB）**になり得る（意図的簡略。将来最適化＝寸法先読みでフルデコード前に予算判定）。
- **予算枯渇後の扱い**: 打ち切るのは**新規 fetch のみ**。ストア済み URL を再利用する後続 `<img>`（fetch 不要）は引き続き表示する。`data:`・`javascript:` scheme の src は対象外として resolve 前に弾く（相対解決すると同一ホストへの無意味な fetch になるため）。
- 失敗（取得・判別・デコード・ガード超過）は**そのまま alt fallback**（現行挙動＝alt テキストをインライン化・無ければ 0×0）。ページ全体は継続（寛容回復）。

## 3. レイアウト（置換インライン要素） [2026-7-17-images]

- `<img>` は**置換インライン要素**として折り返し単位に載る（テキストと同じ行詰め・行またぎ折り返し）。
- **display の扱い（意図的簡略）**: `display:none` は非表示を尊重。それ以外（block 指定を含む）は**置換インラインとして扱う**——モダンサイトに頻出する `img{display:block}` reset で画像が消える事故を防ぐ（ブロック画像の正式対応は将来。既知の制限として明記）。
- **受け渡し API**: layout は Document を知らない（依存方向 engine→layout）。engine が **「dom arena index → ImageRef（store index・intrinsic 幅・高さ）」の表**を作って `layout()` の引数に渡す。ImageRef 型は layout が定義（imagedec に依存しない・寸法のみ）。既存 layout テストは引数追加（空の表）の機械的修正が発生する。
- **寸法決定**（CSS px。画像 1px＝1 CSS px を基準）:
  1. `width`/`height` 属性（正の整数のみ解釈。0・負・非数・`%` は無視）が両方あればそれ。片方なら等比。
  2. 無ければ intrinsic（デコード済み実寸）。属性の解釈は layout が行う（dom を既に持つ）。
  3. **コンテナ幅超過は等比縮小**（`max-width:100%` 相当）。行幅が要るため縮小の確定は行詰め時（place_lines 相当）に行う。縮小後は必ず行幅以下なので**画像の分割は発生しない**（幅 0 以下のコンテナではそのまま置く——テキストの `width <= 0` ガードと同じ流儀）。
- **折り返し単位への載せ方**: 折り返し単位（Unit）に**画像 variant** を追加する（寸法＋store index＋スタイル参照を運ぶ）。行内配置（Placed 相当）でも画像はテキスト run に統合せず**独立の ImageBox** として確定する（「空白のみ run を捨てる」既存フィルタの対象にしない）。
- **行ボックスとの整合（式を確定）**: 画像は**下端をベースラインに揃える**（CSS 既定 `vertical-align: baseline` の近似。画像自身の descent は 0）。行の ascent ＝ max(テキスト ascent, 行内画像高の最大)、行の descent ＝ テキスト metrics の descent（`行高1.2×font-size − ascent`）。よって**行高 = 行 ascent + テキスト descent**＝「max(テキスト行高, 画像高+テキスト descent)」。画像だけの行も同式（max_fs は画像要素の継承 font-size から取れる）。
- 画像ストアに実体が無い `<img>`（未取得・失敗）は従来どおり alt テキスト（挙動保存）。
- リンク内画像（`<a><img></a>`）はリンク領域を持つ: ImageBox が `link`（anchor の arena index）を運び、engine の links 収集がテキスト run に加えて ImageBox も走査する。

## 4. 描画（Image 命令） [2026-7-17-images]

- LayoutTree に **ImageBox**（矩形＋store index＋link）を追加し、display list に **Image 命令**（矩形＋store index）を追加。
- ラスタライズは**最近傍スケーリング**で矩形へ blit（MVP 品質。バイリニアは将来）。HiDPI は既存どおり display list の矩形が scale 倍される（engine の display list スケール処理に Image アームを追加。画像は物理 px 解像度で拡縮）。
- 描画順: 背景→ボーダー→**画像**→テキスト（画像上のキャプション文字を潰さない）。
- display list は画像ピクセルを複製せず **store index 参照**（RGBA の二重保持を避ける）。`rasterize` がスライス `&[RgbaImage]`（Document の画像ストア本体）を借りる——paint は imagedec の型に依存する（依存方向 engine→paint→imagedec で一方向を保つ）。

## 5. 変更範囲（クレート別） [2026-7-17-images]

| クレート | 変更 |
|---|---|
| 新規 `imagedec` | zune ラッパ: magic 判別＋RGBA8 正規化＋寸法ガード（no_std）。単体テストは最小 PNG/JPEG 実データ。core 群に加える（check.sh の純度検査対象） |
| engine | Document に画像ストア追加・load で回収/取得/デコード（ガード実施）・arena→ImageRef 表の構築・render で rasterize へ受け渡し・display list スケールの Image アーム・links 収集に ImageBox |
| layout | ImageRef 型・Unit の画像 variant・ImageBox・置換要素の寸法決定と行整形（ベースライン式は §3）・`layout()` に表引数追加（既存テストは空表で機械修正） |
| paint | DisplayItem::Image・最近傍 blit・`rasterize` に `&[RgbaImage]` 引数（imagedec 依存を追加） |
| hal / hal-host / css / style / dom / html | **変更なし**（Net・パースは既存のまま） |

## 参考文献

- zune-image（zune-jpeg/zune-png）: <https://github.com/etemesi254/zune-image>
- PNG シグネチャ（RFC 2083 §3.1）: <https://www.rfc-editor.org/rfc/rfc2083>
- JPEG/JFIF マーカー（ITU-T T.81）: <https://www.w3.org/Graphics/JPEG/itu-t81.pdf>
- HTML `<img>` 寸法属性: <https://html.spec.whatwg.org/multipage/embedded-content.html#the-img-element>
- CSS 2.1 置換要素・行ボックス: <https://www.w3.org/TR/CSS21/visudet.html>
