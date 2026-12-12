# レンダリングパイプライン契約 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-12-12 · SoT: このdoc（MVP 検証記録は [`implement/09`](../../implement/09_mvp_verification.md)）
> **核心**: バイト列 → DOM → styled tree → layout tree → ディスプレイリスト → RGBA＋リンク領域、という一方向パイプライン。全段が no_std の純粋計算で、OS 機能は HAL（[`02`](02_hal_contract.md)）経由でのみ借りる。
> 全体像は [`00_overview.md`](00_overview.md)。MVP の検証記録は [`implement/09`](../../implement/09_mvp_verification.md)。

## 1. パイプライン全景 [2026-7-16-render-pipeline]

```mermaid
flowchart LR
    B["HTML バイト列（UTF-8）"] --> H["html: トークナイズ＋ツリー構築"]
    H --> D["dom ツリー"]
    C["CSS テキスト（UA 既定＋外部 link＋ページ内）"] --> P["css: パース"]
    D --> S["style: カスケード/継承"]
    P --> S
    S --> L["layout: ボックスツリー＋整形"]
    L --> PT["paint: ディスプレイリスト → RGBA"]
    PT --> O["RGBA バッファ＋リンク領域リスト"]
```

各段は前段の出力のみを入力とする（後戻りしない）。**入力バイト列は charset を検出して UTF-8 へ正規化してからトークナイズする**（Shift_JIS(CP932)/EUC-JP/UTF-8。検出＝BOM→HTTP `Content-Type`→`<meta>` prescan〔先頭 1024B〕→UTF-8 fallback。詳細は §2）。不正・非対応・切れたマルチバイト列は U+FFFD に置換して継続する（panic しない）。

## 2. HTML パース契約 [2026-7-16-render-pipeline][2026-7-21-charset-decode][2026-12-4-charset-conformance][2026-12-4-html-conformance][2026-12-4-conformance]

- **charset 検出とデコード**: `html::parse_document(bytes, content_type)` が入口で `charsetmin`（no_std core crate）により charset を検出し UTF-8 へ正規化する（検出順＝BOM→HTTP ヘッダ→`<meta>` prescan→UTF-8 fallback）。デコード本体は自作の WHATWG index-jis0208 共有表（~22KB・Shift_JIS(CP932)/EUC-JP を 1 表で賄う。encoding_rs は日本語限定 feature が無く数百 KB になるため不採用——移植性の鉄律）。**内部生成ページ（about:/エラー）は UTF-8 既知のため検出を通さない**。tokenizer 以降は `&str`（UTF-8）を受ける契約のまま無改変（「文字は内部 UTF-8」の不変条件）。**BOM 付き UTF-16（LE/BE・`FF FE`/`FE FF`・サロゲート対応）も対応**（裸 `utf-16` ラベルは真の UTF-16 文書の `<meta>` が prescan に当たらない性質上 UTF-8 実体に付くため UTF-8 fallback＝WHATWG 準拠）。ISO-2022-JP・中韓レガシー・宣言なしの統計自動判定・BOM 無し UTF-16・UTF-32 は非対応（[`backlog`](../roadmap/04_backlog.md)）。
  - **符号化（フォームの送信・2026-12-12・T-33）**: `charsetmin::encode_html(s, enc)` が Encoding Standard §13 の Shift_JIS・EUC-JP の encoder（index jis0208 を順に引く＝逆引きの表を持たずメモリを増やさない。Shift_JIS は pointer 8272〜8835 を除く。U+00A5→0x5C・U+203E→0x7E・U+2212→U+FF0D・半角カナ）。符号化できない文字は `&#N;`（error mode html）。表の全文字が decode と往復することをテストで見る。使い方は §10
  - **WHATWG Encoding への適合（2026-12-04 実測）**: label は Encoding Standard の表（`encodings.json`）の UTF-8・Shift_JIS・EUC-JP 全件を受ける（加えて慣行の `cp932`・`eucjp`）。Shift_JIS・EUC-JP の decoder は**エラー処理まで WHATWG のアルゴリズムどおり**（lead 付きエラーで次のバイトが ASCII なら再処理・非 ASCII なら消費）で、全 1・2 バイト列と lead＋任意＋`A` の 3 バイト列（JIS X 0212 を除く 196,576 通り）で仕様どおりに書いた参照 decoder と一致する（[`Task.md` T-18](../../Task.md)）。
- 対応するのは **HTML サブセット**: 要素・テキスト・属性・コメント。void 要素（`<br>`・`<img>` 等）と暗黙の終了タグ（`<p>`・`<li>` の連続等）の最小限の扱いを含む。
- **文字参照をデコードする**: 名前付きは HTML 4.01 の 252 個＋`&apos;`＋大文字の旧形式 6 個（値は WHATWG `entities.json`・`crates/html/src/entity_table.rs`。WHATWG の残り 2 千弱は実サイトで稀なので持たない）と数値参照（`&#…;`・`&#x…;`・`;` 無しも可）。`;` 無しの旧形式（`&nbsp`・`&copy` など WHATWG の 106 個）も受け、**属性値では直後が英数字か `=` なら参照にしない**（`href="?a=1&copy=2"` を壊さない）。テキストにも属性値にも適用する（`href` 内の `&amp;` を残すとリンク遷移が壊れる）。
- **WHATWG に合わせた細部（2026-12-04）**: タグ名は空白・`/`・`>` まで（カスタム要素 `<my-app>` を割らない）。`<?…>`（XML 宣言）は `<!…>` と同じく捨てる（本文に出さない）。`<pre>`・`<listing>` 直後の改行 1 つは捨てる。数値参照は WHATWG の補正どおり（`&#128;`–`&#159;` は windows-1252 として読む・0・サロゲート・範囲外は U+FFFD）。
  - **暗黙の終了と挿入（2026-12-04・T-23）**: `<p>` は WHATWG が「p を閉じる」とする要素の開始で、button scope の中を探して閉じる。`<li>`・`<dd>`/`<dt>` は開いている同種を special 要素の手前まで探して閉じる（入れ子のリストは壊さない）。`<button>` の中の `<button>` は外側を閉じる。表は `<table>` 直下の行・セルに暗黙の `<tbody>`・`<tr>` を入れ、行・セル・行グループの開始で直近の `<table>` より上に開いているものを閉じる（`</td></tr>` を省いた表）。foster parenting と書式要素の修復（adoption agency）は未対応（[`backlog`](../roadmap/04_backlog.md)）。
  - 適合の実測と下限は [`roadmap/25`](../roadmap/25_conformance.md)（html5lib-tests の tokenizer・WPT `html/syntax/parsing` の tree construction・`tools/conformance.sh`）。panic・時間超過は 0。
- `<script>` は中身を読み飛ばして**実行しない**（JS エンジンはスコープ外）。`<style>` の中身は CSS 入力として回収する。
- **寛容なエラー回復が既定**: 未閉じタグ・不正な入れ子でも panic せず、それらしいツリーを返す（壊れた入力で落ちるブラウザにしない。WHATWG の完全なエラー回復アルゴリズムの再現までは求めない）。

## 3. CSS とスタイル解決 [2026-7-16-render-pipeline][2026-7-21-inline-style][2026-7-21-table-borders]

- セレクタ: 型・クラス・ID・子孫結合子。詳細度による優先順位付け（グループはマッチしたうちの最大の詳細度）。
- **CSS の回復規則は CSS 2.1 §4.2 に従う**（[`roadmap/25 §3`](../roadmap/25_conformance.md)）: `{` `}` `;` `,` は文字列・エスケープ・入れ子の括弧の外でだけ区切る。グループに構文として無効なセレクタ（空・`#1digit` など）があればルールごと捨て、構文は有効だが非対応のセレクタ（擬似クラス・属性・`+` `~`）はそのセレクタだけ捨てる。識別子のエスケープは復号する。名前が識別子でない・改行で閉じた文字列を含む・`!` の後が `important` でない宣言は捨てる。EOF で閉じていない括弧・ブロックは閉じたものとして読む。
- 値: 長さは px・em・ex・in・cm・mm・pt・pc と単位無しの 0。色は `#rgb`・`#rrggbb`・`rgb()`（整数か百分率・範囲外は丸める）・名前。明示の `inherit` は対応プロパティすべてで親の値を写す。
- プロパティ（対応セット）: `display`（block/inline/none）・`color`・`background-color`・`font-size`・`margin`/`padding`/`border`（幅と色）・`width`・`border-collapse`（collapse/separate・table の罫線モデル＝§4）。
- **`style` 属性（インラインスタイル）を author 由来の最優先スタイルとして適用**する: `compute_element` が `el.attr("style")` を宣言ブロックとしてパースし（`css::parse_declarations`）、カスケードに **origin=2**（UA=0・author セレクタ=1 の上位）で注入する。同一 origin 内はソース左→右順を key で保証（ショートハンド→ロングハンド合成の後勝ちが崩れない）。`!important` は非対応（優先度の別軸・[`backlog`](../roadmap/04_backlog.md)）。
- **外部 CSS を取得する**: `<link rel="stylesheet" href="…">` を文書の基底 URL で解決し Net で取得する（モダンサイトは外部 CSS が主流のため MVP 必須）。取得失敗・非 CSS 応答はそのシートを無視して継続する。
- **UA 既定スタイルシートを内蔵**。内容: `body` margin 8px / `h1`〜`h6` の font-size 段階（2.0/1.5/1.17/1.0/0.83/0.67 em 相当）・太字・上下マージン / `p`・`ul` の上下マージン / `li` の字下げ / `a` は色 #0000EE（`text-decoration` 未対応のため下線なし・色のみ）。
- カスケード順: UA 既定 → 文書順（`<link>`・`<style>` の出現順）。継承プロパティ（`color`・`font-size`）は親から伝播。

## 4. レイアウト [2026-7-16-render-pipeline][2026-7-16-cjk-text][2026-7-21-table-layout][2026-7-21-kinsoku][2026-7-21-images][2026-7-21-table-borders][2026-7-21-table-rowspan][2026-12-5-lazy-resources][2026-12-12-margin-collapse]

- **ブロック整形**: 縦積み・ボックスモデル（margin/border/padding/content）。`width` 指定と auto。
- **縦マージンの相殺**（CSS 2.1 §8.3.1・2026-12-12）: 隣り合う兄弟の下・上マージン、親と最初・最後の子のマージン（親のその辺に border・padding が無いとき）、中身も border・padding も無い箱の上下のマージンを 1 つにする。値は「正の最大＋負の最小」。ルート要素（`html`）と表のセルは中と相殺しない（新しい block formatting context）。表のマージンは兄弟・親と相殺する。float・clearance・`height` は engine に無いので、その規則は持たない。実装は `layout` の `Collapse`（相殺中のマージンを兄弟・親子の間で持ち回し、最初に中身を置いたところで確定する）
- **インライン整形**: テキストと inline 要素を行ボックスに詰め、行送りする。
- **折り返しは Latin/CJK 混在対応**: Latin は単語単位（空白区切り）、CJK は文字単位で折れる。判定はコードポイント範囲（CJK 統合漢字・かな・全角記号）で行う。
- **禁則処理（日本語組版・JIS X 4051 主要サブセット）**: 行頭禁則（句読点 `。、`・閉じ括弧・小書き仮名・長音等）は**ぶら下げ**（overflow 許容で改行しない）、行末禁則（開き括弧 `（「『` 等）は末尾の連続禁則文字を**次行へ追い出す**。禁則文字は全て CJK 範囲ゆえ ASCII 記号は非該当（Latin 折り返し不変）。分離禁則・追い込みは非対応（[`backlog`](../roadmap/04_backlog.md)）。
- **テーブルレイアウト**: `<table>`/`<tr>`/`<td>`/`<th>` を格子配置する（`<thead>`/`<tbody>`/`<tfoot>` は行グループとして flatten）。**列幅は fixed 風**（明示幅〔CSS `width`〔inline 含む〕・HTML `width` 属性〕を尊重し、残り幅を未指定列へ均等配分）。セル内容は列幅で折り返し、各セルはブロック整形コンテキスト＋border/padding。行高＝行内セルの最大高で揃える。`colspan`・`rowspan` 対応——グリッド占有追跡（`build_grid`）で rowspan セルが占める格子を下の行がスキップし正しい列へ流れる。行高は上から確定し、rowspan セルの箱高は跨ぐ行高の和、不足は最終跨ぎ行へ growth（内容超過は下方 overflow・実効 rowspan は残行数へクランプして panic 回避）。`<caption>`/`<colgroup>`・`table-layout:auto` は非対応（[`backlog`](../roadmap/04_backlog.md)）。
- **テーブル罫線**: `<table border=N>`（値なしは `1`・`0`/不正は無効）を presentational hint とし、CSS 由来 border が未指定のときだけ table 外周に `N` px・各セルに `1` px のグレー罫線を付与する（author CSS が優先）。`border-collapse`（既定 `separate`・table への指定のみ有効＝非継承の簡易実装）が `collapse` のとき、セル境界の二重罫線を **1 本化**する——各境界はちょうど 1 辺が描き（内部縦＝左セルの右辺・内部横＝上セルの下辺）、外周は table 枠があれば table が、無ければ外周セルの最外辺が担う（欠落も二重も生じない）。`separate` は各セルが 4 辺を描く（＝CSS 準拠）。辺の間引きは描画前に `border_width` を辺単位で 0 化して行い、描画（paint）は無改変。
- **空白の正規化**: テキストの連続する空白・改行・タブは 1 個の空白へ collapse し、行頭・行末の空白は落とす（HTML ソースの整形改行を画面に出さない）。`<br>` は強制改行。
- **`<img>`（置換インライン要素）**: 状態は 3 つ（§9）。**取得済み**は Document の画像ストア（§8）の画像を、表示寸法（`width`/`height` 属性→intrinsic・コンテナ幅で等比クランプ）で行に流し、§6 で Image 命令として blit する。**未取得**は placeholder ボックスで場所を予約する（寸法は属性＞既定 120×90 CSS px。CSS の `width` は使わない＝取得後の寸法決定と揃えないと読み込み時にレイアウトが跳ねるため。両属性があれば取得前後で動かない）。**取得失敗**（非対応形式・URL 解決不能を含む）は `alt` テキストをインラインに流す（`layout::FailedImages`）。
- **テキスト計測**: 折り返し・行送りに必要なグリフ advance・メトリクスは、paint と共有する計測インタフェース（fontdue のラッパ）から得る。行の高さの既定は `font-size × 1.2`、ベースラインは fontdue のフォントメトリクスに従う。
- 演算は `saturating`/`checked` を既定とし、負になり得る減算で panic しない（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）。

## 5. テキストとフォント [2026-7-16-cjk-text][2026-12-12-font-lazy-glyphs]

🔗依存: hal-boundary（FontProvider からフォントバイト列を借りる）

- グリフのラスタライズは `fontdue`（純 Rust・no_std+alloc）に委譲する。no_std で使う際は `hashbrown` feature の明示が必須（default-features を切ると std か hashbrown の指定が要る）。
- **fontdue はグリフを遅延で作る改修版を使う**（`vendor/fontdue`・`[patch.crates-io]`・2026-12-12・T-29）: 上流の `Font::from_bytes` は全グリフの輪郭を前もって作るので、Android の NotoSansCJK（65,535 グリフ・18.7MB）では Native Heap が約 339MB 常駐し、フォントの読み込みに約 6 秒かかっていた。改修版はフォントのバイト列だけを持ち、グリフが要るたびにその 1 つだけ輪郭を作る（ラスタライズのコードは上流のまま＝画素は一致）。KYV43 で Native Heap 約 339MB → 約 27MB、TOTAL PSS 約 396MB → 約 84MB、読み込み 6.1 秒 → 0.2 秒。改修の中身と確かめたことは [`vendor/fontdue/LEGACY_BROTHER.md`](../../../vendor/fontdue/LEGACY_BROTHER.md)。
- **Font インスタンスとグリフキャッシュ（グリフ ID×サイズをキー）はナビゲーションを跨いで保持する**——日本語ページは異なり字数が多く、都度ラスタライズは再描画コストを支配する。
- **フォントデータはエンジンに埋め込まない**。HAL の FontProvider が返すバイト列（TTF/OTF）を使う。ホストは CJK グリフを含むフォントを供給する義務を負う——**CJK（中日）は一級市民**であり、豆腐（グリフ欠落）は供給側の契約違反として扱う（正典＝[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)。韓国語・地域別字形は精緻化）。
- MVP は 1 書体・通常ウェイトのみ。字形サイズは `font-size` に従う。

## 6. 描画 [2026-7-16-render-pipeline][2026-7-21-images][2026-12-5-lazy-resources][2026-12-12-viewport-render]

- layout tree から**ディスプレイリスト**（矩形塗り・テキスト描画・**画像 blit（Image 命令＝ストア index＋配置矩形・最近傍 scale）**・未取得画像の placeholder〔枠＋caption「画像」〕の命令列）を生成し、それを RGBA バッファへラスタライズする二段構え。ディスプレイリストを挟むのは、後続のビューポート単位描画・動画矩形の合成（[`roadmap/03`](../roadmap/03_video.md)）への進化点を確保するため。
- **描画モデル＝帯の描画**（2026-12-05 実装・2026-12-12 実機検証・closure `viewport-render`）: レイアウトとディスプレイリストまでは全ページで作って持ち（`Page`・§8）、ラスタライズは**スクロール位置のまわりの帯**だけ行う。画素バッファの大きさは画面で決まり、ページの高さでは増えない。
  - **帯＝全ページの切り出し**: `paint::rasterize_band` はキャンバスに整数の原点のずれ `y0` を持たせ、各命令の座標から `y0` を引いてから丸める（整数のずれは丸めと交換できる）。∴帯は全ページを描いて同じ行を切り出したものと**画素単位で一致**する（性質テストで固定）。帯と交わらない命令は飛ばす（文字の縦の範囲は baseline の上 2×size・下 1×size と仮定する＝極端に背の高いグリフで帯の境目だけ差が出得る）。`rasterize` は `rasterize_band(0, 高さ)` で、実装は 1 本。
  - **帯の置き方**: 帯の高さは画面の高さの 3 倍（`shellmin::BAND_SCREENS`）。見える範囲が帯からはみ出したら、見える範囲を中央にして描き直し、帯の中なら blit だけ。置き方と「覆うか」の判定は `shellmin::band_around`／`band_covers` が両 shell の唯一の定義。
  - **誰が描くか**: `Page` は画像ストアの `Arc` の写しを持つので、**`Page` と同じフォントの Engine があれば Document 無しで描ける**。shell-host は UI スレッドが自分の Engine で描く（worker は次のナビの取得で塞がることがあり、帯を worker に頼むとその間スクロールが白くなる＝[`DEVELOPMENT §4.1`](../DEVELOPMENT.md) の 9）。Android は engine thread が JNI `paintBand` で direct ByteBuffer へ直接描く（[`roadmap/02`](../roadmap/02_android_port.md) の JNI 契約）。
  - **高さの上限**: 画素の上限は帯には掛けない。代わりにレイアウトの高さを `MAX_LAYOUT_HEIGHT_PX`（物理 px・1,000,000）で切り、超えたら `Page::truncated` を立てる（f32 の座標の精度と Android の `int` の scrollY に収まる大きさ。DOM の大きさは tokenizer の資源予算で別に抑える）。
  - **互換の契約**: `render` は残り、`layout_page` と `paint_band(0, min(高さ, 8192))` の合成として 1 枚の RGBA を返す（内部ページの toolbar・reftest・既存テストが使う）。8,192px（`paint::MAX_PAGE_HEIGHT_PX`）を超えた分は `Frame::truncated` で伝える。
  - 実測（KYV43・2026-12-12・[`implement/38`](../../implement/38_viewport_render.md)）: CSS で 20,000px を超えるページを末尾まで描け、アンカーで 61,858px 先へ飛べる。同じページで PSS は旧 485MB → 416MB（Java heap 72 → 37MB）。残りの大半はフォントの解析の常駐分だった（§5・T-29 で遅延化し、同じページで約 101MB）。
- **ピクセル形式は RGBA を正準とする**（将来の半透明合成に備える意図的な選択。[`却下案`](../却下案.md)）。表示先の形式（softbuffer は 0RGB の u32）への変換は shell の blit 時に行う。

## 7. URL 解決 [2026-7-16-url-resolution][2026-7-21-url-hygiene][2026-7-21-in-page-anchor][2026-12-4-egress-consent-android][2026-12-4-url-conformance][2026-12-4-conformance]

- `urlmin` が最小 URL 型（scheme・host・port・path・query）と**相対→絶対解決**（RFC 3986 のサブセット: 絶対 URL・`//` 開始・`/` 開始・相対パス・`..` 正規化）を提供する。
- **host・port・path の正規化**（RFC 3986 と WHATWG URL が一致して定める範囲・2026-12-04）: ①userinfo（`user:pass@`）は host に含めず捨てる（区切りは最後の `@`・資格情報は扱わない）②絶対 URL の path も dot-segment を除く（空セグメント `//` は保つ）③既定 port（http:80・https:443）は省く・空の port は port 無し・65535 超は URL ごと拒否（既定 port へ落とさない）④**数で終わる host は WHATWG の IPv4 parser で dotted-quad に正規化**し、不正なら URL ごと拒否する。
  - なぜ: 同じ宛先に別の host 文字列が立つと、cookie・egress・site policy が別の宛先として判定する。特に `0x7f.1`・`2130706433` は OS の resolver が 127.0.0.1 として解決するのに、文字列のままでは `fetchmin::is_ip` も per-host policy も名前として扱っていた。
  - **WHATWG に寄せたもの（2026-12-04・T-22）**: `\` を `/` として読む（http/https/file と相対参照・query より前）。host の禁止文字（`%`・`:`・`[`・`]`・`<`・`>`・`^`・`|` など）を含む URL は拒否（IPv6 リテラルも拒否＝未対応）。非 ASCII の path/query は `Url` では UTF-8 のまま持ち、**wire に出す直前（httpmin の request line）でだけ** percent-encode する（表示・履歴は日本語のまま）。**文書の中の参照**（リンク・画像・CSS・動画・POST の action）は、Shift_JIS・EUC-JP の文書なら query の非 ASCII を先に文書の文字コードで percent-encode してから解決する（URL Standard の URL parser の encoding・query state。special-query percent-encode set の外の ASCII＝`{`・`\` など trail バイトは素のまま・符号化できない文字は `%26%23N%3B`・特別でない scheme と path・fragment は UTF-8。`engine::encode_query_in`・2026-12-12・T-34）。IDNA は未対応（[`backlog`](../roadmap/04_backlog.md)）。
  - 適合の実測と下限は [`roadmap/25`](../roadmap/25_conformance.md)（WPT `url/resources/urltestdata.json`・`tools/conformance.sh`）。
- リンククリック時の遷移先計算に必須。解決の基底は**リダイレクト後の最終 URL**（HAL の Net が返す。[`02 §trait 契約`](02_hal_contract.md)）。
- **入力衛生（URL 層でのインジェクション無害化）**: `urlmin` が parse/resolve 入口で ASCII タブ/改行（U+0009/000A/000D）を除去し（CRLF 注入 CWE-93 を無害化）、http/https の path/query の C0 制御・空白・DEL を percent-encode、host に禁止バイトがあれば拒否する（非 ASCII と既存 `%XX` は温存）。`file://` は消費側が literal path で読むため encode 免除。これで wire への制御文字混入を URL 型の時点で塞ぐ（下流 httpmin の wire ガードは defense-in-depth で残置）。
- 既存 `url` クレートは std 依存のため不採用（[`却下案`](../却下案.md)）。
- `file://` は host 空の URL として表現し、相対解決の対象に含める（ローカル HTML のテスト経路）。
- **辿るのは http / https / file のみ**: `mailto:`・`javascript:` 等の他スキームは無視する。この条項は**基底がパースできるページ**（実 Web ページ・`file://`）に適用する。例外は次項。
- **内部生成ページの `about:` リンクは verbatim に通す**（`engine::make_link` の navigate 枝）: shell が自前生成して `parse_html` へ渡すページ（エラーページ・`about:network`・`about:cookies`・egress 同意・`about:bookmarks`・`about:history`）は基底がパースできない（`Url` 化できない）。このとき **href が `about:` 前置なら絶対化せずそのまま `LinkArea` に載せ**、shell が prefix で傍受して決定として処理する。`about:` に限るのは、無条件に素通しすると空 href・`javascript:`・`mailto:` まで載り、上の scheme 許可リストが崩れるため。実 Web ページは httpmin がパース済み `Url` から `final_url` を組むので必ず再パースでき、この経路を通らない。同じ内部ページの**同一ページアンカー（`#foo`）**も有効で、`LinkArea.href` には生の `final_url`（fragment を除く）を載せ、`anchor_y` で shell がスクロールする（2026-12-05・T-25）。
  - なぜ engine で直すか: 決定リンクの綴りを `about://…` にすれば engine 無改変でも通るが、それは「内部ページを `pagemin` 経由で作る限り」しか守られない。engine の契約として固定すれば、`pagemin` を経由しない将来の内部ページにも効き、テストで守れる（`crates/engine/src/lib.rs` の about: 系テスト）。
  - 再発防止は「描ける」でなく「**押せる**」を固定するテスト（内部ページを render して `Frame.links` の hit を見る・両 shell）。この欠陥は 3 closure の決定リンクが元からクリック不能のまま「実装済み」と称されていた実例（2026-08-29 に実測で発見）。
  - 残余: 基底がパースできないページでは同一ページアンカー（`#foo`）が落ちる（`make_link` が生の `final_url` を持たないため・[`backlog`](../roadmap/04_backlog.md)）。
- **同一ページ内アンカー（`#foo`）**: engine が `collect_links` で pure fragment リンクを分類し、`id`/`<a name>` を持つ要素のページ Y を解決して `LinkArea.anchor_y` に載せる（§8）。shell はヒットテストで得た `anchor_y` へ**再フェッチせず絶対スクロール**する。未登録アンカー・bare `#` は無視。別ページの `path#foo` は path へ navigate（fragment ドロップ・cross-page スクロールは [`backlog`](../roadmap/04_backlog.md)）。shell 実装＝host（`shell-host` `ClickAction::Anchor`）／Android（`hal-android` `hit_anchor`→JNI `hitAnchor`→`EngineThread.scrollTo` 絶対スクロール・device 検証済 2026-07-22・[`implement/24`](../../implement/24_anchor_android_plan.md)）。

## 8. engine API [2026-7-17-render-pipeline][2026-7-21-images][2026-7-21-in-page-anchor][2026-7-21-nav-shell][2026-12-5-lazy-resources][2026-12-12-viewport-render][2026-12-5-forms-referer]

🔗依存: hal-boundary（Net/FontProvider を借りる）; url-resolution（基底 URL の解決）

二段の契約（**取得と再レイアウトを分離**し、ウィンドウリサイズ・**Document を保持するシェルでは**戻る/進むで
再フェッチしない。※戻る時に Document を保持するかは shell の選択——shell-host は保持し再フェッチしない、
hal-android はメモリ制約で保持せず再フェッチする＝[`roadmap/02`](../roadmap/02_android_port.md) の意図的差）:

- **`load(url, hal) -> Result<Document>`**: フェッチ（外部 CSS）＋パース。**画像（`<img src>`・`<video poster>`）は取得しない**（§9）。**Document** は最終 URL（リダイレクト後＝相対解決の基底）・タイトル（`<title>`、無ければ URL）・DOM・スタイル入力・**画像ストア**（デコード済み RGBA 本体〔`images`〕＋「dom index→store index」表〔`image_refs`〕・load 直後は空）と、**画像取得の会計**（「絶対 URL→store index」表 `loaded_by_url`〔`None`＝取得失敗を記録して再試行しない〕・デコード済みバイトの累計 `decoded_bytes`）を保持する。
- **`load_from(url, referrer, hal)` / `load_request(&hal::Request, hal)`**（2026-12-12・§10）: 要求を起こした文書の URL（参照元）や POST の body を添えた load。`load` は参照元なしの GET。文書の CSS・画像は、その文書を `initiator` にした**トップレベルでない**要求で取る（Referer・SameSite の判定は Net 実装・[`02 §6.6`](02_hal_contract.md)）。`Document.post_result`＝フォームの送信（POST）の結果か（shell は戻る・再読み込みで取り直さない）。`Document.serial`＝文書ごとの通し番号（§10 の `ControlRef` と組）。
- **`load_image(document, node, hal)` / `load_all_images(document, hal)`**: 指定の `<img>`（または全画像と poster）を取得・デコードして画像ストアへ入れる。同じ URL は 1 回しか取得しない。上限（ユニーク URL 数 `MAX_IMAGE_FETCHES`・デコード総量 `MAX_DECODED_IMAGE_BYTES`）は取得の累積に掛かり、失敗も試行数に数える。取得とデコードはここで済ませ、render の純粋性を保つ。
- **`image_manifest(document) -> Vec<ResourceCandidate>`**: 画像の候補（種別・絶対 URL・dom node）を**取得せずに**列挙する。絶対化できない候補は載らない。取得したかどうかに依らず全部を返し、どれを取るかの判断は shell のポリシー（[`02 §6.5`](02_hal_contract.md)）が持つ。
- **`layout_page(document, CSS 幅, 表示スケール) -> Page`**（両 shell の主経路・§6）: スタイル解決・レイアウト・ディスプレイリスト（倍率を掛けた後）まで行い、**画素は描かない**。**Page** ＝ディスプレイリスト・物理 px の幅と高さ（1 以上・`MAX_LAYOUT_HEIGHT_PX` で切る）・リンク領域・動画オーバーレイ矩形・未取得画像の領域・truncated（レイアウトの高さの上限で切ったか）・**画像ストアの写し**。画像ストアは 1 枚ずつ `Arc` に入れてあり（`Document::images: Vec<Arc<RgbaImage>>`）、写しは `Arc` の複製だけで画素を複写しない。当たり判定 `image_at` は `Page` が持ち、`Frame` は委譲する（両 shell の定義は 1 か所）。画像の取得・幅の変更のときは `layout_page` をやり直し、shell は今の scrollY のまま帯を描き直す。
- **`paint_band(page, y0, 高さ) -> Vec<u8>`／`paint_band_into(page, y0, 高さ, &mut [u8]) -> bool`**: ページ座標 `y0` から高さ分の帯を RGBA に描く（ページの高さを超えた分は白）。`_into` は呼び手のバッファ（長さ＝幅×高さ×4 ちょうど・違えば触らず false）へ直接描く（Android の direct ByteBuffer 用）。**`Page` だけで描ける**（同じフォントの別の Engine でも同じ画素）。帯は全ページを描いて切り出したものと画素単位で一致する（§6）。
- **`render(document, CSS 幅, 表示スケール) -> Frame`**（互換の契約・`layout_page`＋`paint_band(0, min(高さ, 8192))` の合成）: レイアウト＋描画。**レイアウトは CSS px・ラスタライズは物理 px**（display list を scale 倍——HiDPI で文字がシャープなまま実寸になる。2026-07-17 検証 FB で追加）。**Frame** ＝ RGBA バッファ（物理幅×描画高さ）・描画高さ・リンク領域リスト（矩形＋遷移先絶対 URL＋`anchor_y`〔同一ページアンカーの目標 Y・`None`＝navigate〕。**座標は物理 px のページ座標**——shell がスクロールオフセットを加味してヒットテストする）・動画オーバーレイ矩形リスト（[`roadmap/03`](../roadmap/03_video.md)）・**未取得画像の領域リスト**（`image_areas`＝矩形＋dom node。`<img>` のみ・リンク内の画像はリンクが優先するので載らない）・truncated フラグ（8,192px か、レイアウトの高さの上限で切り詰めたか）。
- エンジンは**純粋計算**: ナビ状態（履歴スタック・ブックマーク）を持たない。それらは shell 層の責務。この分離により、同じエンジンがホストと Android で無改変に使い回せる（鉄律の実装）。
- **セッションコンテキスト**: engine は FontProvider から構築した Font とグリフキャッシュを保持し、`render` はそれを参照する（§テキストとフォントの「ナビゲーションを跨いで保持」の主体＝engine。キャッシュは計算資源でありナビ状態ではない——純粋計算の契約と両立）。
- **エラーページの生成**: shell が用意するエラー HTML 文字列を Document 化できるよう、`load` の HTML パース部を文字列入力で呼ぶ入口も公開する。
- **エラーの契約**: `load` の失敗（DNS/接続/TLS/timeout は `hal::Net` の Error 型で区別）は panic せず Err を返し、shell がエラーページ（自前生成の Document）を表示する。エラー表示は履歴に積まない。HTTP 4xx/5xx でも HTML ボディがあればコンテンツとして描画する。Content-Type が text 系の非 HTML はプレーンテキストとして包んで描画、それ以外はエラー扱い。**エラー表示（履歴外の一時表示＝overlay）からのリロードで load が成功した場合は、現在の履歴エントリを置換せず新規エントリとして積む（navigate 扱い）**——overlay は履歴外の別 URL の一時表示であって置換対象ではないため（通常ページのリロードは従来どおり履歴位置を保って in-place 置換）。

- **`<meta http-equiv=refresh>`（2026-12-12・T-37）**: `Engine::load_request` が、読んだ文書の最初の有効な refresh（HTML §4.2.5.3 の shared declarative refresh steps で content を解析・`noscript` の中も＝scripting は無効）を、待たずに同じ移動の中の 1 hop として辿る（redirect と同じ扱い＝履歴は置き換え・要求を起こしたのは refresh の文書）。辿らない（標準との差）: 待ち 5 秒超（`MAX_FOLLOW_DELAY_SECS`・定期の再読込の用途＝通信を食う）・自分自身・http(s) 以外の行き先。1 回の移動で最大 `MAX_REFRESH_HOPS`（3。各 hop は新しい取得なので、取得の全体の期限と redirect の上限は hop ごとに数え直す）。行き先が取れないとき・上限で止めたときは、行き先へのリンクを置いた案内の文書にする（中継の文書は白紙のことが多い）。待ちの長い refresh の文書はそのまま出す。refresh の hop は Net に `hal::Request.redirected_from` つきで渡し、egress の分類を掛ける（[`02 §6.3`](02_hal_contract.md)）。内部ページは持たない（`Document.refresh` はネットワークの HTML だけ）。HTTP の `Refresh` ヘッダは未対応

## 9. 遅延リソース — 画像は既定で取得しない [2026-12-5-lazy-resources]

> 昇格 2026-12-05（旧 roadmap/20・T-14）。実装記録は [`implement/23`](../../implement/23_lazy_image_android_plan.md)（Android）と旧 roadmap/20 §8（as-built・本節に吸収）。

[`DEVELOPMENT §1.2①`](../DEVELOPMENT.md)「取得も保持も最小限」の実装。`<img>` を load 時に一括取得せず、既定で placeholder を描き、**ユーザーが選んだ画像だけ**を取得する（動画が既に placeholder＋`VideoArea` で、再生は shell という形と同じ型）。

- **便益**: ①未閲覧の画像の帯域を使わない ②load 時に未閲覧分の RGBA まで前払いしない。デコード総量はもともと `MAX_DECODED_IMAGE_BYTES`（64MiB）で有界なので、上限は変えず「前払いを避ける」ことが便益（無限の穴を塞ぐものではない）。
- **engine の契約**: load は取得しない（§8）。取得は shell が `load_image`（1 枚）か `load_all_images`（全部・per-site の「常に画像取得」と「全取得」）で呼ぶ。新しい HAL trait は無く、既存の `Net` を使う。engine は no_std の純粋計算のまま。
- **URL は DOM が正**: 画像要求の事前表は持たない。URL は node から都度引いて絶対化し、寸法は layout が属性を読む（冗長な表を持たず整合が崩れない）。layout の placeholder 化の条件と engine の取得可否は同じ判定を使う（片方だけ直すと「押しても反応しない placeholder」ができる）。URL が解決できない画像は取得失敗として記録し、alt へ落とす。
- **shell の配線**: タップの解決順は **link → video → image**。リンク内の `<img>` はリンクが優先する（遷移）。裸の `<img>` の placeholder をタップするとその 1 枚だけを取得して再 render する（Android は scroll 位置を保ち、動画の重ね表示は作り直さず位置だけ追従させる）。`<video poster>` は `load_all_images` でだけ取得する（裸の動画のタップは再生を優先）。
- **残り（backlog）**: placeholder の caption に alt を出す（今は固定の「画像」）／上限に達して取得できない placeholder を見分けられるようにする／リンク内 placeholder の取得手段（長押しなど）／スクロール域だけの自動取得と、取得済み画像の破棄・再取得（ビューポート描画）。

## 10. フォーム [2026-12-5-forms-referer]

> 昇格 2026-12-12（旧 roadmap/27 の `forms-get`・`forms-post`・T-28・user が T-28-3 の A を承認）。設計時の比較・レビューの経過の全文は commit `2ef7767` 時点の `docs/design/roadmap/27_forms_referer.md` と [`docs/Task.md`](../../Task.md) T-28。送出（POST・Referer・Origin・SameSite）の規則は [`02 §6.6`](02_hal_contract.md)。未実装の残りは [`roadmap/04_backlog`](../roadmap/04_backlog.md)「フォームの残り」。

engine は部品を描き、値を持ち、送信の形（URL か URL と body）を決める。入力の UI（IME）と移動は shell が持つ。

- **部品の layout**: `input`（text 系・password・submit・button/reset・checkbox・radio）・`button`・`select` を置換インラインの箱にする（hidden・image・file は出さない。button の中身・select の option は流さない）。描画は既存の `BlockBox`（枠と背景）と `TextRun`（値・文言・灰色の placeholder）で、paint は無改変。文字入力の幅は `size` 属性（既定 20・上限 200）の文字数×font-size の半分。当たり判定は `Page.controls`・`Page::control_at`。
- **値は DOM の属性に持つ**（`value`・`checked`・option の `selected`）。readonly は変えない・`maxlength` は文字数で切る。
- **API**（`crates/engine/src/forms.rs`）: `activate_control(doc, ControlRef) -> ControlAction`（EditText／Choose／Changed／Navigate(URL)／Post{url, body}／Unsupported／None）・`set_control_value`・`select_option`・`submit_form`（Enter＝implicit submission）。`ControlRef{doc: serial, node}` は文書を跨ぐと効かない（読込中・戻った後に古い node が別の要素へ届かない）。操作の解釈（選択は押すたびに次へ・文字の確定と送信）は両 shell 共通の `shellmin::press_control`・`commit_text`（`FormStep`）。
- **entry list**（HTML §4.10.21.4 の必要な部分）: name の無い部品・disabled（fieldset の disabled を含む）は除く・checkbox/radio は checked だけ（value 既定 on）・送信ボタンは押したものだけ・select は選ばれた option の value か文字。
- **送信の形**（HTML §4.10.22.3）: `formmethod`・`formaction`・`formenctype` は form に勝つ。不正な method は GET。GET は action の query を urlencoded で置き換えて移動。POST は action の URL のまま body に urlencoded（`FORM_URLENCODED`＝`application/x-www-form-urlencoded`・charset なし）。`method=dialog`・`multipart/form-data`・`text/plain`・http(s) 以外の action（`javascript:` など）・**https の文書から http への POST** は `Unsupported`。**符号化**（2026-12-12・T-33）: form は HTML §4.10.21.6「pick an encoding for the form」で選んだ符号化で送る——`accept-charset` があればその最初の対応するラベル（対応するものが無ければ UTF-8）、無ければ文書の文字コード（`Document.encoding`＝charset 検出の結果。内部ページは UTF-8）。UTF-16 は UTF-8（Encoding Standard「get an output encoding」）。値は URL Standard の urlencoded serializer のとおり、改行を CRLF にしてから `charsetmin::encode_html` で符号化し percent-encode する（符号化できない文字は `&#N;`＝error mode html）。hidden の `_charset_` には符号化の名前（`Shift_JIS` など・§4.10.21.4）。`accept-charset` のラベルは標準の表だけで引く（`charsetmin::form_encoding_for_label`。UTF-16 系・replacement 系は UTF-8、文書の検出だけが受ける慣行の別名 `cp932`・`eucjp` は無効）。標準との差: 符号化器を持たない正しいラベル（`iso-8859-1` など）は飛ばす。文書の文字コードは `build_document` が 1 回だけ検出し、その結果でデコードと送信の両方をする（ずれない）。
- **implicit submission**（HTML §4.10.21.2）: Enter は既定ボタン（最初の送信ボタン）を押したのと同じ（disabled なら送らない・画像の既定ボタンは `Unsupported`）。既定ボタンが無ければ、送信を妨げる欄（text 系。color・range を除く）が 1 つのときだけ送る。
- **shell**: host はクリックの判定をリンク → 部品 → 画像の順にし、文字入力を押すとキー入力をその欄へ向ける（Enter で送信・Esc で終える）。Android は文字入力でダイアログ（送信／OK／取消・IME の確定も送信）。GET の送信はリンクと同じ移動の経路（履歴・egress の gate・参照元）。POST の扱い（body を Java へ渡さない・戻る・再読み込みで再送しない）は [`02 §6.6`](02_hal_contract.md)。

## 参考文献

- WHATWG HTML Standard（パースアルゴリズムの原典。サブセット化の参照元）: <https://html.spec.whatwg.org/>
- CSS 2.1（ボックスモデル・整形コンテキストの原典）: <https://www.w3.org/TR/CSS21/>
- RFC 3986（URI・相対参照解決）: <https://www.rfc-editor.org/rfc/rfc3986>
- Matt Brubeck, "Let's build a browser engine!": <https://limpet.net/mbrubeck/2014/08/08/toy-layout-engine-1.html>
- fontdue（純 Rust フォントラスタライザ）: <https://github.com/mooman219/fontdue>
