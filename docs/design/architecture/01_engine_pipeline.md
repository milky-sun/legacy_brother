# レンダリングパイプライン契約 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: このdoc（MVP 検証記録は [`implement/09`](../../implement/09_mvp_verification.md)）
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

各段は前段の出力のみを入力とする（後戻りしない）。入力エンコーディングは UTF-8 前提（Shift_JIS/EUC-JP は [`roadmap/04_backlog.md`](../roadmap/04_backlog.md)）。不正な UTF-8 列は U+FFFD に置換して継続する（panic しない）。

## 2. HTML パース契約 [2026-7-16-render-pipeline]

- 対応するのは **HTML サブセット**: 要素・テキスト・属性・コメント。void 要素（`<br>`・`<img>` 等）と暗黙の終了タグ（`<p>`・`<li>` の連続等）の最小限の扱いを含む。
- **文字参照をデコードする**: 名前付きの最小セット（`&amp;` `&lt;` `&gt;` `&quot;` `&apos;` `&nbsp;`）と数値参照（`&#…;`・`&#x…;`）。テキストにも属性値にも適用する（`href` 内の `&amp;` を残すとリンク遷移が壊れる）。
- `<script>` は中身を読み飛ばして**実行しない**（JS エンジンはスコープ外）。`<style>` の中身は CSS 入力として回収する。
- **寛容なエラー回復が既定**: 未閉じタグ・不正な入れ子でも panic せず、それらしいツリーを返す（壊れた入力で落ちるブラウザにしない。WHATWG の完全なエラー回復アルゴリズムの再現までは求めない）。

## 3. CSS とスタイル解決 [2026-7-16-render-pipeline]

- セレクタ: 型・クラス・ID・子孫結合子。詳細度による優先順位付け。
- プロパティ（MVP セット）: `display`（block/inline/none）・`color`・`background-color`・`font-size`・`margin`/`padding`/`border`（幅と色）・`width`。`style` 属性（インラインスタイル）は MVP 対象外（backlog）。
- **外部 CSS を取得する**: `<link rel="stylesheet" href="…">` を文書の基底 URL で解決し Net で取得する（モダンサイトは外部 CSS が主流のため MVP 必須）。取得失敗・非 CSS 応答はそのシートを無視して継続する。
- **UA 既定スタイルシートを内蔵**。内容: `body` margin 8px / `h1`〜`h6` の font-size 段階（2.0/1.5/1.17/1.0/0.83/0.67 em 相当）・太字・上下マージン / `p`・`ul` の上下マージン / `li` の字下げ / `a` は色 #0000EE（`text-decoration` 未対応のため下線なし・色のみ）。
- カスケード順: UA 既定 → 文書順（`<link>`・`<style>` の出現順）。継承プロパティ（`color`・`font-size`）は親から伝播。

## 4. レイアウト [2026-7-16-render-pipeline][2026-7-16-cjk-text]

- **ブロック整形**: 縦積み・ボックスモデル（margin/border/padding/content）。`width` 指定と auto。
- **インライン整形**: テキストと inline 要素を行ボックスに詰め、行送りする。
- **折り返しは Latin/CJK 混在対応**: Latin は単語単位（空白区切り）、CJK は文字単位で折れる。判定はコードポイント範囲（CJK 統合漢字・かな・全角記号）で行う。禁則処理（行頭の句読点回避等）は MVP では扱わない（backlog）。
- **空白の正規化**: テキストの連続する空白・改行・タブは 1 個の空白へ collapse し、行頭・行末の空白は落とす（HTML ソースの整形改行を画面に出さない）。`<br>` は強制改行。
- `<img>` は MVP では画像を描かない: `alt` があればそのテキストをインラインで流し、無ければ 0×0 として扱う（画像デコードは backlog）。
- **テキスト計測**: 折り返し・行送りに必要なグリフ advance・メトリクスは、paint と共有する計測インタフェース（fontdue のラッパ）から得る。行の高さの既定は `font-size × 1.2`、ベースラインは fontdue のフォントメトリクスに従う。
- 演算は `saturating`/`checked` を既定とし、負になり得る減算で panic しない（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）。

## 5. テキストとフォント [2026-7-16-cjk-text]

🔗依存: hal-boundary（FontProvider からフォントバイト列を借りる）

- グリフのラスタライズは `fontdue`（純 Rust・no_std+alloc）に委譲する。no_std で使う際は `hashbrown` feature の明示が必須（default-features を切ると std か hashbrown の指定が要る）。
- **Font インスタンスとグリフキャッシュ（グリフ ID×サイズをキー）はナビゲーションを跨いで保持する**——日本語ページは異なり字数が多く、都度ラスタライズは再描画コストを支配する。
- **フォントデータはエンジンに埋め込まない**。HAL の FontProvider が返すバイト列（TTF/OTF）を使う。ホストは CJK グリフを含むフォントを供給する義務を負う——**日本語は一級市民**であり、豆腐（グリフ欠落）は供給側の契約違反として扱う。
- MVP は 1 書体・通常ウェイトのみ。字形サイズは `font-size` に従う。

## 6. 描画 [2026-7-16-render-pipeline]

- layout tree から**ディスプレイリスト**（矩形塗り・テキスト描画の命令列）を生成し、それを RGBA バッファへラスタライズする二段構え。ディスプレイリストを挟むのは、後続のビューポート単位描画・動画矩形の合成（[`roadmap/03`](../roadmap/03_video.md)）への進化点を確保するため。
- **MVP の描画モデル**: ページ全体（**高さ上限付き**）を一枚の RGBA に描き、shell がスクロール位置に応じて窓へスライス blit する。高さ上限はメモリ保護のための必須ガード（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）で、目安 8192px（幅 720 で約 23MB）——定数として一元宣言する。上限で切り詰めた場合は出力の truncated フラグで伝える（§engine API）。ビューポート単位の再描画は backlog。
- **ピクセル形式は RGBA を正準とする**（将来の半透明合成に備える意図的な選択。[`却下案`](../却下案.md)）。表示先の形式（softbuffer は 0RGB の u32）への変換は shell の blit 時に行う。

## 7. URL 解決 [2026-7-16-url-resolution]

- `urlmin` が最小 URL 型（scheme・host・port・path・query）と**相対→絶対解決**（RFC 3986 のサブセット: 絶対 URL・`//` 開始・`/` 開始・相対パス・`..` 正規化）を提供する。
- リンククリック時の遷移先計算に必須。解決の基底は**リダイレクト後の最終 URL**（HAL の Net が返す。[`02 §trait 契約`](02_hal_contract.md)）。
- 既存 `url` クレートは std 依存のため不採用（[`却下案`](../却下案.md)）。
- `file://` は host 空の URL として表現し、相対解決の対象に含める（ローカル HTML のテスト経路）。
- **MVP で辿るのは http / https / file のみ**: `mailto:`・`javascript:` 等の他スキームと、fragment のみのリンク（`#…`）はクリックしても無視する（ページ内スクロールは backlog）。

## 8. engine API [2026-7-17-render-pipeline]

🔗依存: hal-boundary（Net/FontProvider を借りる）; url-resolution（基底 URL の解決）

二段の契約（**取得と再レイアウトを分離**し、ウィンドウリサイズ・**Document を保持するシェルでは**戻る/進むで
再フェッチしない。※戻る時に Document を保持するかは shell の選択——shell-host は保持し再フェッチしない、
hal-android はメモリ制約で保持せず再フェッチする＝[`roadmap/02`](../roadmap/02_android_port.md) の意図的差）:

- **`load(url, hal) -> Result<Document>`**: フェッチ（外部 CSS 含む）＋パース。**Document** は最終 URL（リダイレクト後＝相対解決の基底）・タイトル（`<title>`、無ければ URL）・DOM・スタイル入力を保持する。
- **`render(document, CSS 幅, 表示スケール) -> Frame`**: レイアウト＋描画。**レイアウトは CSS px・ラスタライズは物理 px**（display list を scale 倍——HiDPI で文字がシャープなまま実寸になる。2026-07-17 検証 FB で追加）。**Frame** ＝ RGBA バッファ（物理幅×描画高さ）・描画高さ・リンク領域リスト（矩形と遷移先絶対 URL の組。**座標は物理 px のページ座標**——shell がスクロールオフセットを加味してヒットテストする）・truncated フラグ（高さ上限で切り詰めたか）。
- エンジンは**純粋計算**: ナビ状態（履歴スタック・ブックマーク）を持たない。それらは shell 層の責務。この分離により、同じエンジンがホストと Android で無改変に使い回せる（鉄律の実装）。
- **セッションコンテキスト**: engine は FontProvider から構築した Font とグリフキャッシュを保持し、`render` はそれを参照する（§テキストとフォントの「ナビゲーションを跨いで保持」の主体＝engine。キャッシュは計算資源でありナビ状態ではない——純粋計算の契約と両立）。
- **エラーページの生成**: shell が用意するエラー HTML 文字列を Document 化できるよう、`load` の HTML パース部を文字列入力で呼ぶ入口も公開する。
- **エラーの契約**: `load` の失敗（DNS/接続/TLS/timeout は `hal::Net` の Error 型で区別）は panic せず Err を返し、shell がエラーページ（自前生成の Document）を表示する。エラー表示は履歴に積まない。HTTP 4xx/5xx でも HTML ボディがあればコンテンツとして描画する。Content-Type が text 系の非 HTML はプレーンテキストとして包んで描画、それ以外はエラー扱い。

## 参考文献

- WHATWG HTML Standard（パースアルゴリズムの原典。サブセット化の参照元）: <https://html.spec.whatwg.org/>
- CSS 2.1（ボックスモデル・整形コンテキストの原典）: <https://www.w3.org/TR/CSS21/>
- RFC 3986（URI・相対参照解決）: <https://www.rfc-editor.org/rfc/rfc3986>
- Matt Brubeck, "Let's build a browser engine!": <https://limpet.net/mbrubeck/2014/08/08/toy-layout-engine-1.html>
- fontdue（純 Rust フォントラスタライザ）: <https://github.com/mooman219/fontdue>
