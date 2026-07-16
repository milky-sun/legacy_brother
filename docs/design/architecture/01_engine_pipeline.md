# レンダリングパイプライン契約 [2026-7-16-render-pipeline]

> 状態: 設3=実0 設計確定 · 最終更新: 2026-07-16 · SoT: このdoc
> **核心**: バイト列 → DOM → styled tree → layout tree → ディスプレイリスト → RGBA＋リンク領域、という一方向パイプライン。全段が no_std の純粋計算で、OS 機能は HAL（[`02`](02_hal_contract.md)）経由でのみ借りる。
> 全体像は [`00_overview.md`](00_overview.md)。MVP の実装順は [`roadmap/01_mvp.md`](../roadmap/01_mvp.md)。

## 1. パイプライン全景 [2026-7-16-render-pipeline]

```mermaid
flowchart LR
    B["HTML バイト列（UTF-8）"] --> H["html: トークナイズ＋ツリー構築"]
    H --> D["dom ツリー"]
    C["CSS テキスト（UA 既定＋ページ内）"] --> P["css: パース"]
    D --> S["style: カスケード/継承"]
    P --> S
    S --> L["layout: ボックスツリー＋整形"]
    L --> PT["paint: ディスプレイリスト → RGBA"]
    PT --> O["RGBA バッファ＋リンク領域リスト"]
```

各段は前段の出力のみを入力とする（後戻りしない）。入力エンコーディングは UTF-8 前提（Shift_JIS/EUC-JP は [`roadmap/04_backlog.md`](../roadmap/04_backlog.md)）。

## 2. HTML パース契約 [2026-7-16-render-pipeline]

- 対応するのは **HTML サブセット**: 要素・テキスト・属性・コメント。void 要素（`<br>`・`<img>` 等）と暗黙の終了タグ（`<p>`・`<li>` の連続等）の最小限の扱いを含む。
- `<script>` は中身を読み飛ばして**実行しない**（JS エンジンはスコープ外）。`<style>` の中身は CSS 入力として回収する。
- **寛容なエラー回復が既定**: 未閉じタグ・不正な入れ子でも panic せず、それらしいツリーを返す（壊れた入力で落ちるブラウザにしない。WHATWG の完全なエラー回復アルゴリズムの再現までは求めない）。

## 3. CSS とスタイル解決 [2026-7-16-render-pipeline]

- セレクタ: 型・クラス・ID・子孫結合子。詳細度による優先順位付け。
- プロパティ（MVP セット）: `display`（block/inline/none）・`color`・`background-color`・`font-size`・`margin`/`padding`/`border`（幅と色）・`width`。
- **UA 既定スタイルシートを内蔵**（`h1` の余白・`a` の色等。HTML が素でもそれらしく見える最低限）。
- カスケード順: UA 既定 → ページ内 `<style>`。継承プロパティ（`color`・`font-size`）は親から伝播。

## 4. レイアウト [2026-7-16-render-pipeline][2026-7-16-cjk-text]

- **ブロック整形**: 縦積み・ボックスモデル（margin/border/padding/content）。`width` 指定と auto。
- **インライン整形**: テキストと inline 要素を行ボックスに詰め、行送りする。
- **折り返しは Latin/CJK 混在対応**: Latin は単語単位（空白区切り）、CJK は文字単位で折れる。判定はコードポイント範囲（CJK 統合漢字・かな・全角記号）で行う。禁則処理（行頭の句読点回避等）は MVP では扱わない（backlog）。
- 演算は `saturating`/`checked` を既定とし、負になり得る減算で panic しない（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）。

## 5. テキストとフォント [2026-7-16-cjk-text]

🔗依存: hal-boundary（FontProvider からフォントバイト列を借りる）

- グリフのラスタライズは `fontdue`（純 Rust・no_std+alloc）に委譲する。
- **フォントデータはエンジンに埋め込まない**。HAL の FontProvider が返すバイト列（TTF/OTF）を使う。ホストは CJK グリフを含むフォントを供給する義務を負う——**日本語は一級市民**であり、豆腐（グリフ欠落）は供給側の契約違反として扱う。
- MVP は 1 書体・通常ウェイトのみ。字形サイズは `font-size` に従う。

## 6. 描画 [2026-7-16-render-pipeline]

- layout tree から**ディスプレイリスト**（矩形塗り・テキスト描画の命令列）を生成し、それを RGBA バッファへラスタライズする二段構え。ディスプレイリストを挟むのは、後続のビューポート単位描画・動画矩形の合成（[`roadmap/03`](../roadmap/03_video.md)）への進化点を確保するため。
- **MVP の描画モデル**: ページ全体（**高さ上限付き**）を一枚の RGBA に描き、shell がスクロール位置に応じて窓へスライス blit する。高さ上限はメモリ保護のための必須ガード（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)）。ビューポート単位の再描画は backlog。

## 7. URL 解決 [2026-7-16-url-resolution]

- `urlmin` が最小 URL 型（scheme・host・port・path・query）と**相対→絶対解決**（RFC 3986 のサブセット: 絶対 URL・`//` 開始・`/` 開始・相対パス・`..` 正規化）を提供する。
- リンククリック時の遷移先計算に必須。解決の基底は**リダイレクト後の最終 URL**（HAL の Net が返す。[`02 §trait 契約`](02_hal_contract.md)）。
- 既存 `url` クレートは std 依存のため不採用（[`却下案`](../却下案.md)）。

## 8. engine API [2026-7-16-render-pipeline]

🔗依存: hal-boundary（Net/Storage/Clock/FontProvider を借りる）; url-resolution（基底 URL の解決）

- 契約: **入力＝URL＋HAL 実装＋ビューポート幅、出力＝RGBA バッファ（幅×描画高さ）＋リンク領域リスト**（矩形と遷移先絶対 URL の組）。
- エンジンは**純粋関数に近い**: ナビ状態（履歴スタック・ブックマーク）を持たない。それらは shell 層の責務。この分離により、同じエンジンがホストと Android で無改変に使い回せる（鉄律の実装）。
- エラー（fetch 失敗・パース不能）は panic でなくエラーページ相当の結果を返す。

## 参考文献

- WHATWG HTML Standard（パースアルゴリズムの原典。サブセット化の参照元）: <https://html.spec.whatwg.org/>
- CSS 2.1（ボックスモデル・整形コンテキストの原典）: <https://www.w3.org/TR/CSS21/>
- RFC 3986（URI・相対参照解決）: <https://www.rfc-editor.org/rfc/rfc3986>
- Matt Brubeck, "Let's build a browser engine!": <https://limpet.net/mbrubeck/2014/08/08/toy-layout-engine-1.html>
- fontdue（純 Rust フォントラスタライザ）: <https://github.com/mooman219/fontdue>
