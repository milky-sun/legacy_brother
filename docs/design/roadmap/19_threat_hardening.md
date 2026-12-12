# 脅威耐性 — サイト側妨害への設計耐性 [2026-7-22-threat-hardening]

> 状態: MIXED（**§5.1 資源バジェット＝実2b** 実装済/ホスト検証済〔`cargo test --workspace` 306 緑〕・設計 Round 2＋実装の独立レビュー APPROVE 済／**§5.2・§5.3・§7＝設計・backlog 起票**） · 最終更新: 2026-07-22 · SoT: このdoc
> **核心**: 悪意/嫌がらせのあるサイト挙動に対する legacy_brother の**構造的耐性**を棚卸しし、残る穴を塞ぐ。参照は姉妹プロジェクト [`fuchrome`](../../../../fuchrome/docs/design/04-threat-catalog.md)（Chrome 拡張として T-01〜T-35 のサイト側妨害を分類）。**前提補正**: legacy_brother の「JS を実行しない」性質は fuchrome カタログの大半を無効化するが、これは**恒久の盾ではない**——モダンサイトのため JS は将来必須（roadmap/javascript・未起票）であり、JS が入れば全カタログが再び live になる。ゆえに本 doc は JS 導入を見据えた前向き設計とし、**設計哲学（§3）＝「取得も保持も最小限／制御はユーザー（細粒度）／状態は残しリソースは返す」**を背骨に据える。
> **本 closure の第1実装＝資源バジェット（§5.1）**。no-JS でもレンダラが殴られるメモリ爆弾を、**tokenizer のトークン上限**で塞ぐ（Round 1 の「build 段ノード上限」は tokenize の全量 materialize より下流で peak を塞げないという独立レビュー指摘 M1 を受けた修正）。
> 昇格先予約: 資源バジェットの契約を [`architecture/01 §HTML パース契約`](../architecture/01_engine_pipeline.md)（トークン/ノード上限）＋[`§描画`](../architecture/01_engine_pipeline.md)（既存の高さ上限と並記）へ。spec カバレッジ方針（§4）は安定後 [`DEVELOPMENT`](../DEVELOPMENT.md) へ昇格候補。GLOSSARY に closure `threat-hardening` 登録済み。§3 哲学が生む新テーマ（遅延リソース読込・細粒度ポリシー層）は [`backlog`](04_backlog.md) 起票済み＝着手時に個別 doc 化。
> 前提: [`architecture/00`](../architecture/00_overview.md)（三層・no_std 鉄律）・[`01`](../architecture/01_engine_pipeline.md)（パイプライン各段の既存ガード）・[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)（既出バグ族＝saturating/上限）。

## 1. 脅威モデルと fuchrome カタログの対応 [2026-7-22-threat-hardening]

fuchrome は「サイトが拡張/DevTools/ユーザーを妨害する」手法を T-01〜T-35 に分類する。legacy_brother への当てはめは **3 分類**する:

- **(A) 構造的免疫（恒久）**: legacy_brother のアーキテクチャ上、JS の有無に関わらず成立しない。
- **(B) no-JS 由来の一時免疫**: 現在 JS 非実行ゆえ不成立だが、**JS 導入で復活する**。JS closure で対処設計を要する。
- **(C) 残存脅威**: JS 非依存（HTML/CSS/ネットワーク層）で今も成立し得る。**本 doc が相手取る**。

| fuchrome | 妨害手法 | 分類 | legacy_brother での扱い |
|---|---|---|---|
| T-01/04 | 無限 `debugger` | (B) | JS 非実行で不成立。JS 導入時は **DevTools が無いので debugger は無害**だが、**無限ループは単一 UI スレッドを freeze**させる（別の害）→ JS closure で実行時間バジェット必須（§7） |
| T-02〜T-07 | DevTools 検出・reload 検出・キー封じ | (A) | DevTools 概念が無い。JS が入っても検出対象が存在しない＝恒久免疫 |
| T-08 | location 強制遷移 / `<meta refresh>` リダイレクト | **(C)** | 自動遷移＝egress の一種。**§5.3 細粒度ポリシー層（リダイレクト同意）で扱う**（現状 meta refresh は未実装＝偶然無害）。**→ 2026-12-12（T-37）**: meta refresh を辿るようにした。refresh の hop は `hal::Request.redirected_from` で Net に「refresh の文書からの redirect の hop」として渡り、egress の分類に掛かる。refresh から始まる連鎖は中継の文書のリンクを押した後の移動として緩く扱う（tracking param を外す・同意ページは出さない・Cookie は SameSite の規則に任せる・`AlwaysStrip` の宛先では cross-site の Cookie を落とす＝user の裁定 2026-12-12（T-37 の節）・architecture/02 §6.3）。待ち 5 秒超・自分自身・http(s) 以外は辿らない。location（JavaScript）は JS を持たないので無い |
| T-09 | 右クリック/選択/コピー禁止 | 一部(C) | JS ハンドラ版は(B)。`user-select:none` CSS 版は(C) だが**選択/コピー UI 自体が未実装**＝優先度低 |
| T-10 | マイニング（Worker/WASM） | (B) | Worker/WASM 無し。JS 導入時も Worker/WASM を実装しなければ継続免疫（実装するなら §7 のバジェット下に） |
| T-11 | トラッキング（beacon/XHR/geo） | 一部(B) | JS API 版は(B)。**Cookie 経由の追跡は(C)** として残る＝**§5.3 ポリシー層（cookie 細粒度権限）で扱う** |
| T-12/35 | Canvas/WebGL/Audio FP | (A)/(B) | 該当 API 無し。JS＋Canvas を実装しない限り免疫（実装時は §7 のダミー方針） |
| T-13/14/16 | 離席検出・history 汚染・webdriver | (B) | JS 非実行 |
| T-15 | adblock 検出 | (B) | JS 非実行 |
| T-17〜T-25/30/31 | 逆検出・pristine realm・DOM スペクトロスコピー | (A) | **拡張フックが存在しない**＝逆検出する対象が無い。fuchrome 固有の苦労（realm 整合性）は legacy_brother には無縁。恒久免疫 |
| T-18 | 難読化配送（多段 base64・Blob・Module Worker） | (B) | 配送された検出コードは JS 非実行で無害 |
| T-26〜T-29 | console spam/OOM・偽ログ | (B) | console 概念が無い |
| T-32 | `chrome-extension://` DOM 走査 | (A) | 拡張 URL が存在しない |
| T-33/34 | SourceMap トラップ・Service Worker | (A)/(B) | SourceMap/DevTools 概念が無い。SW は(B) |
| — | **リソース枯渇爆弾（HTML/CSS/画像）** | **(C)** | fuchrome は JS 前提で扱わないが、no-JS レンダラの**本丸**。§5.1〜5.5 で対処 |

**要点**: fuchrome が MAIN realm を soft-sandbox 化して戦った領域（T-01/02/17/21/30/31…）は、legacy_brother では「JS を動かさない」ことで**丸ごと消滅する**（(A)/(B)）。残るのは HTML/CSS/ネットワーク層の (C) のみ——多くは既存ガード（§2）で対処済みで、残りは §5 と §3 哲学の新テーマが引き受ける。

## 2. 現状の耐性棚卸し（正直な baseline） [2026-7-22-threat-hardening]

コード実査（2026-07-22）で確認した**既存の防御**。「HTML パーサ深さ制限」は当初の懸念に反し**実質対処済み**——パイプライン全体が再帰回避か上限付きで設計されている:

| 攻撃面 | 既存ガード | 在処 |
|---|---|---|
| 深いネスト → パーサ再帰スタック溢れ | tree builder は**明示スタックで反復的**（native 再帰しない） | `crates/html/src/tree.rs` `build` |
| 深いツリー → drop 時スタック溢れ | DOM は **arena（`Vec<Node>`＋`NodeId`）**＝drop が平坦 | `crates/dom/src/lib.rs`（arena 方式） |
| 深いツリー → style/走査の再帰溢れ | style は**明示スタック DFS**、`text_content`/`find_first` も明示スタック | `crates/style/src/lib.rs:107`・`crates/dom/src/lib.rs:113,131` |
| 深いネスト → layout 再帰溢れ | `MAX_DEPTH=256` で優雅に打ち切り（超過は subtree 不整形） | `crates/layout/src/lib.rs:136,188` |
| 敵対的テーブル | `MAX_TABLE_COLS=1024`・`MAX_TABLE_SPAN=1000`・rowspan は残行数クランプ | `crates/layout/src/lib.rs:140,143` |
| ページ高さ | `MAX_PAGE_HEIGHT_PX=8192`＋truncated フラグ | `crates/paint/src/lib.rs:24` |
| **応答 body 過大**（wire・chunked・EOF） | **`MAX_BODY_BYTES=32MiB`** を全 framing 経路に適用 | `crates/httpmin/src/lib.rs:24,394,418,464` |
| **gzip 爆弾**（伸長時の膨張） | `decompress_to_vec_with_limit(deflate, MAX_BODY_BYTES)` で伸長を上限クランプ | `crates/httpmin/src/lib.rs:531` |
| redirect loop | **`MAX_REDIRECTS=10`** で連鎖上限 | `crates/httpmin/src/lib.rs:30,143` |
| entity 展開爆弾（billion laughs） | 数値参照は非再帰・named は最小固定集合＝**構造的免疫**（HTML は DTD 実体定義を持たない） | `crates/html/src/entities.rs` |
| 画像 pixel-bomb（小さな圧縮画像が巨大寸法宣言→RGBA 爆発） | 単画像 `MAX_IMAGE_DIM=4096`（64MiB/枚）を委譲デコーダ設定＋自前チェックで二重に縛る | `crates/imagedec/src/lib.rs:22,54,83` |
| URL インジェクション（CRLF 注入） | urlmin 入力衛生（制御文字除去/encode） | `crates/urlmin`（closure url-hygiene） |
| 演算 under/overflow | saturating/checked 既定（[`DEVELOPMENT §4.1`](../DEVELOPMENT.md)） | 全 core |

**結論**: legacy_brother は敵対的入力に対し既に高い耐性を持つ。**残る本物の穴は §5.1（トークン膨張・本 closure で対処）のみ**——生バイトは httpmin が 32MiB へ縛るが、その 32MiB を大量の極小要素（`<b></b>` 反復）で埋めると `tokenize` が生む `Vec<Token>` が数百 MB に膨張し得る（Android4/512MB で OOM）。**画像の集約デコードは穴ではない**——単画像は `MAX_IMAGE_DIM=4096`（64MiB/枚）で capped、かつページ集約も `collect_images` の `total` 累積が `MAX_DECODED_IMAGE_BYTES=64MiB` を強制し超過で取得打ち切り（`engine/src/lib.rs:409,445-452`）＝**総量 64MiB で有界**（一過性デコードピークで最悪 ~128MiB・512MB 端末で OOM せず）。遅延読込（§5.2）は**上限を変えず「未閲覧画像の前払い取得/メモリを避ける」便益**（帯域・§1.2①）であって、穴を塞ぐものではない。

## 3. 設計哲学 — 取得も保持も最小限／制御はユーザー／状態は残しリソースは返す [2026-7-22-threat-hardening]

🔗依存: user 確定方針（2026-07-22）。レガシー端末（RAM 512MB 級）で敵対的サイトに殴られないための一貫姿勢。**原則の正典＝[`DEVELOPMENT §1.2 設計原則`](../DEVELOPMENT.md)**（2026-07-22 に法律として正典化済）——本節はその適用・展開。3 軸は独立の closure として育てる（§5 と backlog）:

1. **最小取得（fetch-minimal by default）**: 文字・構造を先に描く。`<img>`/`<video>` は既定で **placeholder / caption** 表示に留め、**ユーザーがクリックしたときに初めて取得**する。全リソースの自動取得は**ユーザーが許可したサイト/セッションのみ**。帯域とメモリを既定で節約し、敵対的 bloat の取得コストを発生させない。→ backlog「遅延リソース読込」。
2. **細粒度ポリシー（fine-grained, layered, user-customizable）**: 「何を読めるか / 何を運ぶか / 何を自動取得するか」を**サイト単位・リソース種別単位・cookie 単位**でユーザーが選べる、レイヤー化された制御 plane。cookie は「サイトがどれを読めるか」を個別粒度で選択。リダイレクト時の **egress 同意**（次ホストへ運ばれる cookie/パラメータを提示し go / no-go / データを外して行く）もこの層。→ backlog「細粒度ポリシー層」。
3. **状態/リソース分離（persist state, re-fetch resource）**: 状態依存のもの（スクロール位置・ナビ状態・展開/読込済みフラグ・ユーザーのポリシー選択）は **Status のみをローカル永続**し、Resource（画像・動画・ページ本体バイト）は**保持せずサーバから再取得**する。メモリをネットワーク（＝サーバ負荷）と交換する。これは Android の既存契約「戻る＝再フェッチ」（メモリ制約ゆえ意図的に Document を捨てる・[`architecture/01 §8`](../architecture/01_engine_pipeline.md)）を**メモリ防御の一般手段**へ昇格したもの。→ §5.5・ビューポート描画（C）に合流。

> この哲学は fuchrome の「ダミー応答・native チョークポイント」思想の legacy_brother 版。fuchrome は他人のブラウザに拡張として介入する制約下で苦労したが、**legacy_brother は自作ブラウザゆえチョークポイント（取得・cookie・描画）を最初から所有**する——同じ脅威をエンジン契約として根本から塞げる。

## 4. spec カバレッジ方針（現役・安定を先に） [2026-7-22-threat-hardening]

🔗依存: user 確定方針（2026-07-22）。RFC/WHATWG/W3C/ECMAScript spec を参照し、以下の優先度で機能を選ぶ。

1. **現役技術はカバー**: 現行のモダンサイトが日常的に依存する機能（HTTPS/現行 TLS・UTF-8・外部 CSS・主要 HTML 要素・主要 CSS プロパティ等）。MVP から契約に含める。
2. **安定技術はカバー**: spec 上安定し実装が枯れている機能（RFC 3986 URL・HTTP/1.1・CSS 2.1 ボックスモデル等）。
3. **古い・不安定・将来変わるリスクのある技術は後回し**: レガシー限定（ISO-2022-JP・BOM 無し UTF-16 等）・実験的/変更途上は [`backlog`](04_backlog.md) へ退避。
4. **際どい判断は user が決める**: カバー要否が spec の安定性・実装コスト・攻撃面のトレードオフで割れる項目は、doc に**判断待ち**として明示し user 確定を仰ぐ。

> この方針は closure を跨ぐ横断規律ゆえ、安定運用後に [`DEVELOPMENT`](../DEVELOPMENT.md) の設計規約へ昇格を検討する。

## 5. 残存脅威と対処 [2026-7-22-threat-hardening]

### 5.1 資源バジェット — tokenizer のトークン上限（第1 closure・本 doc の実装対象）

**穴**: `crates/html/src/tokenizer.rs:25` `tokenize(input) -> Vec<Token>` は全トークンを**先に materialize してから** `tree::build` に渡す。生バイトは httpmin が 32MiB へ縛る（§2）が、その 32MiB を極小要素の反復（`<b></b>`×数百万）で埋めると `Vec<Token>` が数百 MB に膨張し得る（`Token::StartTag{name:String, attrs, bool}` は 1 個数十 B＋`name` の個別ヒープ）。build 段のノード監視では**この peak に到達できない**（独立レビュー M1）。

**対処（既存ガードと同じ「上限＋優雅な打ち切り」パターン）**:
- **`MAX_TOKENS = 512*1024`**（実装済 `crates/html/src/tokenizer.rs`）: `tokenize` のループ頭で生成トークン数を監視し、上限到達で以降の入力を**読み飛ばして打ち切る**（panic せず tolerant recovery。既存 layout `MAX_DEPTH` と同じ degrade）。これが `Vec<Token>` の peak を直接縛り、下流の DOM arena・`style` の `vec![_; node_count]`（`style/src/lib.rs:103`）も transitively 縛る。512K トークンで peak は数十 MB に収まる（cited 例 `<b></b>`×数百万を早期打ち切り）。
- **`MAX_ATTRS_PER_TAG = 1024`**（実装済・実装中に発見した同族の穴）: `MAX_TOKENS` は 1 トークン扱いの**単一タグへの大量属性 `<x a a a …>`**（`attrs` Vec が数百 MB に膨張）を止められない。`parse_start_tag` の属性ループに上限を置き、到達で当該タグの残りを `>` まで読み飛ばす。1 要素 1024 属性は実 HTML で非現実的。
- **生バイトは httpmin に一元化**: parse 側に別の byte 上限を作らない（Round 1 の `MAX_INPUT_BYTES=16MiB` は httpmin の 32MiB と二重定数かつ skew を生むという独立レビュー M2 を受け撤回）。raw バイトの上限は `MAX_BODY_BYTES` が単一の正（DEVELOPMENT §4「稼働値は一元宣言」）。内部生成の `parse()` 経路（about:/エラー）は自前・小で脅威外だが、公開 API ゆえ両上限は全経路で効く。
- **残余（follow-up）**: 上記 2 上限は**カウント系の病理**（多数トークン・単一タグ大量属性）を早期打ち切りで塞ぐが、**多数タグ×上限内属性の集約**メモリは依然 `MAX_BODY_BYTES`(32MiB)×増幅率(~12×＝(String,String) の 24B / 属性 2B) に依存し最悪 ~400MB に達し得る（512MB 端末で綱渡り）。完全な有界化には tokenizer の**グローバル allocation/unit budget** か Android 向け `MAX_BODY_BYTES` の引き下げが要る。本 closure の範囲外＝backlog 候補として記録。
- **配置**: 両 const は `crates/html/src/tokenizer.rs`（tokenizer 責務）。**core・no_std 完結・engine/hal/shell 無改変**（鉄律に整合）。
- **可観測性**: 打ち切りを呼び手へ伝えるフラグは最小実装では持たない（既存 layout `MAX_DEPTH` に倣い静かに degrade）。paint の `truncated` と統一する拡張は面が広がるため follow-up 判断。
- **テスト**（実装済 `crates/html/src/lib.rs`）: (a) `<b>`×600K で node 数が上限近傍で頭打ち・panic せず、(b) 1 タグ 5000 属性が 1024 で打ち切られ `>` 以降テキストへ復帰、(c) 通常小文書は無改変（非回帰）。`cargo test -p html` 20 緑・`--workspace` 306 緑。

### 5.2 遅延リソース読込（backlog 起票・§3 哲学 1 の実装）

`<img>`/`<video>` を既定で placeholder/caption に留め、クリックで取得、全自動は許可時のみ（§3 軸 1）。既存の **video 第1 closure（矩形＋プレースホルダ・[`roadmap/03`](03_video.md)）の一般化**であり、`engine.load` の eager 取得（現状 img/CSS を直列取得・[`01 §8`](../architecture/01_engine_pipeline.md)）を「構造は即・重リソースは遅延」へ再編する。メモリ/帯域の中核＝**未閲覧画像の前払い取得を避ける**（画像の集約 RGBA は既に `MAX_DECODED_IMAGE_BYTES=64MiB` で有界だが、現状は load 時に未閲覧分まで最大 64MiB を前払いデコードする——遅延化でこれを回避。穴ではなく前払いの無駄の解消）。**設計＝[`architecture/01 §9`](../architecture/01_engine_pipeline.md)**（起票済）・昇格先＝architecture/01 §engine API・§描画。

### 5.3 細粒度ポリシー層（backlog 起票・§3 哲学 2 の実装）

cookie/redirect/リソース種別の per-site ユーザーポリシー＋egress 同意（§3 軸 2）。fuchrome T-08（自動遷移）・T-11（cookie 追跡）をここで一体に扱う。**リダイレクト同意の設計論点**（着手時 doc で詰める・現時点の方針スケッチ）:
- 全リダイレクトに確認を出すと良性遷移（HTTP→HTTPS 昇格・末尾スラッシュ・www 正規化・ログイン 302）で使い物にならない。→ **レイヤー化**: 既定ポリシーは「同一登録ドメイン内・HTTPS 昇格・新規 cookie を運ばない・追跡パラメータ無し＝自動許可／クロスサイト・cookie を別ホストへ運ぶ・追跡パラメータ付き・連鎖 N 段超＝go/no-go」。ダイアログは遷移先＋運ばれる cookie/パラメータ一覧＋**「データを外して行く」第三選択肢**。
- **ユーザーがこのポリシーを per-site でカスタマイズ**できる。cookie は「サイトがどれを読めるか」を個別粒度で選択。
- 実装は shell 層（ポリシー永続＋UI）＋エンフォース点（Net fetch・cookie アクセス・redirect）。大規模ゆえ **着手時に個別 doc 起票**（昇格先＝architecture/00 shell 層・02 §Net/§HTTP 状態層）。

### 5.4 CSS の簡略化解釈戦略（設計・§3 哲学の CSS 適用・user 方針 2026-07-22）

CSS も敵対的に重く/害にできる（巨大セレクタ・計算爆発・透明オーバーレイ）。§3 哲学と「JS・CSS は犠牲可能ゲスト」則（正典＝[`DEVELOPMENT §1.2③`](../DEVELOPMENT.md)）を CSS へ適用し、**可読性を最優先し装飾は状況で捨てる**簡略化解釈を採る（JS の三層 triage と同型）:

- **有界サブセット（spec カバレッジ §4）**: 現役・安定プロパティのみ解釈（現状 display/color/background-color/font-size/margin/padding/border/width/border-collapse）。未対応は無視（既存挙動）。新規は現役・安定を先に、実験的/変更途上は backlog。
- **コスト/効果で優先度分類**（JS 効果分類 §7 と同型）:
  - **内容の可読性に効く安価なもの**（`color`・`font-size`・`margin`・`display`・text 系）＝**高優先度・常に適用**。
  - **純装飾で高コストなもの**（複雑セレクタ・大面積 background・shadow/filter・animation/transition）＝**低優先度・資源不足時は skip**（可読性に影響しないため犠牲にできる）。
  - **敵対パターン**（`position`/`z-index`/`opacity`/`pointer-events` の透明オーバーレイ＝クリックジャッキング §5.5・巨大セレクタ列・属性/`:not()` セレクタ爆発）＝**skip または無害化**（fuchrome M12 の「削除でなく `pointer-events:none`＝レイアウト非破壊」方式）。
- **有界評価**: セレクタ数・複雑度（結合子深さ）・ルール数に上限を置き、超過で degrade（skip・panic せず）。外部 CSS の raw バイトは §2 の httpmin `MAX_BODY_BYTES` で既に縛られ、遅延化（§5.2）でも間接的に抑えられる。
- **犠牲可能なフォールバック**: CSS が高コスト/敵対的なら装飾を落とす（最悪はスタイルシート全体を捨て UA 既定へフォールバック）——**DOM・テキストは生存**（犠牲可能ゲスト則）。
- **着手時に個別 doc 起票**（昇格先＝architecture/01 §CSS・§描画）。旧「CSS 規模上限」（ルール/セレクタ数の上限）は本戦略の「有界評価」に内包。

### 5.5 クリックジャッキング（CSS 拡張と同時対処・依存関係の明示）

透明オーバーレイでクリックを奪う T-19 は CSS `position`/`z-index`/`opacity`/`pointer-events` に依存し、**現状これらが未実装ゆえ不成立**。[`backlog`](04_backlog.md)「CSS 拡張（position・flex）」を実装する**その closure の scope に、オーバーレイ検出/無効化の wiring を含める**（fuchrome M12 の「削除でなく `pointer-events:none` で無効化＝レイアウト非破壊」の知見を流用可能）。ここでは**依存関係のみ記録**。

## 6. 検証方針（第1 closure＝資源バジェット §5.1） [2026-7-22-threat-hardening]

- **ホスト決定的テスト**: (a) `MAX_TOKENS` 超の HTML（極小要素の大量反復）で token/node 数が上限で頭打ち・panic しない・上限内は正しくパースされる、(b) 上限**未満**の通常ページが従前どおり無改変にパースされる（非回帰）、(c) 打ち切り位置でツリー不整合（未閉じで後続がルート直下へ流れる等）が既存の tolerant recovery 契約に収まる。`cargo test -p html`。
- **非回帰**: `cargo test --workspace`（現在 306 緑）を割らない。既存の fixture 描画（`render_fixture`）が不変。
- **独立コードレビュー**（[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)・デモ特例 §5.1）。観点＝上限値の妥当性・degrade の優雅さ（打ち切りで token/tree 不整合を作らないか）・他 doc 整合・鉄律（core 無改変）・可観測性の要否。

## 7. JS 導入への前向き wiring [2026-7-22-threat-hardening]

🔗依存: roadmap/javascript（未起票・JS サポートの本設計）。本節は「今の設計判断が JS 導入を殺さない」ための予約に徹する（未 ratify の JS 設計を焼き込まない——[`DEVELOPMENT §2.1`](../DEVELOPMENT.md)）。

- **JS 実行の三層モデル（user 方針 2026-07-22）**: JS は三層で実装する——**①静的トリアージ**（軽い解釈で「すぐ/後回し/skip」に振り分け＝スケジューリング最適化・best-effort・`defer`/`async`/イベントハンドラ/idle と同型の「効果が要るとき実行」）／**②効果ゲート（capability）**（危険 API はダミー/不在・egress はポリシー同意＝§5.3。意図でなく**効果を chokepoint で押さえる**）／**③資源管理サンドボックス**（境界付きヒープ＋実行予算で隔離）。**核心の補正**: 任意コードの意図の静的判定は決定不能（Rice）かつ**難読化で破られる**（fuchrome T-18 多段難読化・T-01 の多形 debugger）ため、①は最適化に留め、**防御の本体は②③**に置く（fuchrome の「追跡列挙でなく native チョークポイント」の JS 版）。
- **①静的トリアージの効果分類（user 方針 2026-07-22・triage の優先度ヒューリスティクス）**: コードを効果カテゴリで分類して優先度を決める——**リスキーなものは資源に関わらず切り捨て**／**低優先度かつ資源不足時に切り捨て**。分類:

  | 効果カテゴリ | 優先度・扱い |
  |---|---|
  | 単純計算（pure computation） | Loop/計算量で render 優先度を決定（重い計算は後回し・予算内で実行） |
  | DOM 操作：大面積要素の追加・既存要素へのオーバーレイ | **低優先度**（広告/クリックジャッキングの典型＝§5.5 と連動・効果ゲート②で無害化候補） |
  | DOM 操作：CSS 操作 | 場合により低優先度（§5.4 の CSS コスト分類に従う） |
  | DOM 操作：文字・内容の追加 | **高優先度**（コンテンツ本体の可能性が高い） |
  | Listener 追加 | 操作内容で分類して優先度決定（入力/操作系は高め・観測/送信系は低め＝§5.3 egress と連動） |

  この分類は①（スケジューリング）と②（効果ゲート＝オーバーレイ/egress の抑制）の双方に効く。判定は best-effort（層①の性質）で、確実性は②③が担保する。
- **リスク API を最初から出さない（②の具体・user 方針 2026-07-22）**: 悪用面の大きい API は **(a) そもそも実装しない（Canvas 指紋・WebGL・battery 等）／(b) ダミー固定値を返す（geolocation・hardwareConcurrency・deviceMemory）／(c) allow-list 方式で危険 API を露出しない**、を**設計時点で**選ぶ。fuchrome は拡張として後付けでダミー化したが、legacy_brother は自作エンジンゆえ**契約として最初から安全**にできる（fuchrome M5/M6/M10 の判断表を「エンジン API 表面の設計」として再利用）。
- **③層の適用＝犠牲可能ゲスト**（正典＝[`DEVELOPMENT §1.2③`](../DEVELOPMENT.md)）: 第③層は予算超過/OOM で JS・高コスト CSS 文脈だけをティアダウンし、描画済み DOM/Frame は生存させる。成立条件（arena DOM の非所有ハンドル参照・no_std/HAL 境界）と「優雅な劣化の床＝素の no-JS・簡易 CSS レンダラ」は §1.2③ を参照。
- **①層の適用＝意図隠し降格**（正典＝[`DEVELOPMENT §1.2④`](../DEVELOPMENT.md)）: anti-analysis 難読化は①静的トリアージで「後回し/skip」の降格シグナルとして扱う（意図を判定せず「隠しているか」を判定＝Rice 回避）。難読化≠minify の線引き・防御本体は②③、の詳細は §1.2④ を参照。
- **資源バジェットの一般化**: §5.1 のトークン上限は、JS 導入時に**実行時間・ヒープ・イベントループ占有時間**の上限へ拡張する系列の第一歩。定数を一元宣言し（[`architecture/01 §描画`](../architecture/01_engine_pipeline.md) の `MAX_PAGE_HEIGHT_PX` に倣う）、JS closure がそこへ「script 実行バジェット」を並記できる形にする。
- **単一 UI スレッド freeze の脅威**: JS 導入後、無限ループ（fuchrome T-01 の害の本体は debugger でなく freeze）は単一スレッドを止める。[`roadmap/10 async_fetch`](10_async_fetch.md) の worker モデルと同型の「JS を別スレッド＋実行時間バジェット」設計が要る——**JS closure の必須要件として予約**。
- **viewport 詐称（§3 軸 3 の JS 面）**: ビューポート描画（C）で「見える域＋αだけ描く」際、JS 導入後は `window.innerHeight`/`matchMedia` 等へ**大きめの一貫した viewport 値**を返し、サイトに「通常サイズで閲覧中」と見せる（lazy-load/仮想化の暴発回避・離席扱い回避）。no-JS の今は効果が無いため C の JS 面 wiring として予約。
- **カタログ再活性の明示**: §1 の (B) 行（no-JS 由来の一時免疫）は JS closure で **live 脅威へ昇格**し、fuchrome の対応（ダミー応答・native チョークポイント）を「JS を動かす側」の視点で再設計する。

## 参考文献

- fuchrome 脅威カタログ（サイト側妨害 T-01〜T-35）: [`../../../../fuchrome/docs/design/04-threat-catalog.md`](../../../../fuchrome/docs/design/04-threat-catalog.md)・防御モジュール [`02-defense-modules.md`](../../../../fuchrome/docs/design/02-defense-modules.md)
- WHATWG HTML Standard（パース・`<meta http-equiv>`）: <https://html.spec.whatwg.org/>
- 既存の上限ガードの先例: [`architecture/01 §描画`](../architecture/01_engine_pipeline.md)（`MAX_PAGE_HEIGHT_PX`）・`crates/layout/src/lib.rs`（`MAX_DEPTH`/`MAX_TABLE_COLS`/`MAX_TABLE_SPAN`）・`crates/httpmin/src/lib.rs`（`MAX_BODY_BYTES`/`MAX_REDIRECTS`）
</content>
</invoke>
