# 文字コード対応 — Shift_JIS / EUC-JP デコード [2026-7-18-charset-decode]

> 状態: 実3 実装・検証完了 · 最終更新: 2026-07-18 · SoT: このdoc（設計 Round2 APPROVE→実装・ホスト検証まで完了＝[`implement/15`](../../implement/15_charset_plan.md)。純 no_std core のためホスト検証＝完全検証。**残＝architecture 昇格 ratify（人間）**——昇格予約どおり 01/00 へ吸収）
> **昇格予約**: 設計確定・実装・検証済で [`architecture/01`](../architecture/01_engine_pipeline.md) へ吸収する——①§1 パイプライン概説の「入力エンコーディングは UTF-8 前提」を「検出して UTF-8 へ正規化」に書き換え ②§2 HTML パース契約へ「入力バイト列の charset 検出とデコード」節を追記。[`architecture/00 §クレート構成`](../architecture/00_overview.md) の一覧へ `charsetmin` を追記（同表は既に httpmin/fetchmin/imagedec を欠くドリフトあり——昇格時に併せて一括是正）。[`backlog`](04_backlog.md) の「文字コード対応」行を撤去。本 doc を撤去。
> **核心**: レガシー日本語サイトの多くは **Shift_JIS / EUC-JP** で配信され、現状の `html::parse`（`from_utf8_lossy` の UTF-8 決め打ち——`crates/html/src/lib.rs:parse`）では全バイトが U+FFFD 化して**判読不能**になる。新 core crate **`charsetmin`**（no_std）が入力バイト列の charset を **検出**（BOM → HTTP `Content-Type` → `<meta>` prescan → fallback）し、パース前に **UTF-8 へ正規化**する。エンジン内部の文字はこれまでどおり UTF-8 のまま（`String`）——変換は入口 1 箇所に閉じ、tokenizer/tree/layout/paint は無改変。
> 前提 doc: [`architecture/01 §HTML パース契約`](../architecture/01_engine_pipeline.md)・[`architecture/00 §背景`](../architecture/00_overview.md)（閲覧対象はレガシー日本語サイトを含む）。

## 1. 背景と要求 [2026-7-18-index]

- **課題**: プロジェクト目的は「レガシー OS（Android 4 機体）での実用閲覧」で、閲覧対象にはモダンサイトだけでなく**古い日本語サイト**が含まれる。この層は Shift_JIS / EUC-JP が今なお多い。現行エンジンは入力を UTF-8 と決め打ち（`from_utf8_lossy`）するため、これらは全面文字化けし機能不全になる。
- **要求（最小）**:
  1. **Shift_JIS**（実務上は Windows-31J / CP932 として解釈——`〜`(波ダッシュ)等の CP932 2 バイトベンダ拡張・NEC/IBM 選定文字を含む慣行。`\`(0x5C) は JIS X 0201 Roman の単バイト解釈問題で別軸）と **EUC-JP** の **デコード**（バイト列→Unicode）。
  2. 入力バイト列の **charset 検出**——宣言（HTTP ヘッダ・`<meta>`）を尊重し、無ければ安全側 fallback。
  3. 未知・非対応 charset は panic せず寛容に fallback（UTF-8 lossy）。
- **スコープ外（明示）**: **エンコード**（Unicode→レガシー）は不要——エンジンは表示専用で、フォーム送信の charset 逆変換はフォーム対応時に別途。ISO-2022-JP（メール系。Web では稀）・中韓レガシー（Big5/GBK/EUC-KR）は当面対象外（§5 で backlog 予約）。
- **なぜ今**: レンダリング系 backlog の中で、未対応だと「表示はされるが読めない」＝ correctness 前提に最も近く、独立 closure でホスト検証まで完結できる（[`DEVELOPMENT §1.2`](../DEVELOPMENT.md) 需要ベース）。

## 2. 検出と置き場所 [2026-7-18-charset-decode]

🔗依存: hal-boundary（`Response.content_type` を検出ヒントに使う）; render-pipeline（`html::parse` の入口を拡張）

**決定: 変換は「バイト列→`String`」の入口 1 箇所に閉じる。検出とデコードは新 core crate `charsetmin`（no_std+alloc）に置き、`html` はそれを薄く呼ぶ。**

- **なぜ別 crate**: デコード本体は JIS X 0208→Unicode の表引き算術で、**HTML 非依存の汎用テキスト処理**（`html` はトークナイズ/ツリー構築に専念）。`*min` 命名（[`urlmin`](../../../crates/urlmin)・[`httpmin`](../../../crates/httpmin)）に揃え、クレート境界＝closure（[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)）を保つ。`<meta>` prescan はバイト走査で DOM 不要のため charsetmin に同居できる。
- **charsetmin の公開面（案）**: `Encoding { Utf8, ShiftJis, EucJp }`＋ラベル正規化。`detect(bytes, content_type: Option<&str>) -> Encoding`（BOM→ヘッダ→meta prescan→UTF-8）。`decode(bytes, Encoding) -> String`。合成入口 `decode_document(bytes, content_type) -> String`。
- **配線（実コード整合済み）**: `html::parse` の唯一の呼び出し点は `engine` 内の共有ヘルパ **`build_document(bytes, final_url, net)`**（`crates/engine/src/lib.rs:build_document`）で、これを **HTML 分岐・text 分岐・`parse_html`（about:/エラー）の 3 経路が共有**する。現状は content_type を引数に持たない。したがって単純な「`html::parse`→`parse_document` 差し替え」では 3 経路を区別できない。**配線方針**: `build_document` に検出ヒント引数 `content_type: Option<&str>` を追加し、**`Some(...)` のとき `html::parse_document`（charsetmin で検出→UTF-8 化）／`None` のとき従来 `html::parse`（UTF-8）**を選ぶ。呼び手は——HTML 分岐＝`Some(res.content_type.as_deref())`・text 分岐＝**`None`**（下記）・`parse_html`＝`None`（内部 UTF-8 既知）。
- **新規公開 API**: `html::parse_document(bytes, content_type: Option<&str>) -> dom::Dom` を追加（内部で `charsetmin::decode_document` 後に既存 tokenizer へ）。`html::parse(&[u8])`（UTF-8）は温存（`html`→`charsetmin` 依存を追加）。
- **内部 about: ページ・エラーページ**（`engine::parse_html`）は常に自前生成の UTF-8 なので検出を通さない（無駄と誤検出の回避）。
- tokenizer 以降は `&str`（UTF-8）を受ける現行契約のまま**無改変**。「文字は内部 UTF-8」の不変条件を保つ。

**検出順（WHATWG encoding sniffing のサブセット。上が優先）**:

1. **BOM**: 先頭 3 バイトが `EF BB BF` なら UTF-8 確定（BOM は全宣言に優先）。UTF-16 BOM（`FF FE`／`FE FF`）は本 closure のスコープ外——Web の UTF-16 HTML は稀で、`Encoding` にも入れない（§5 で意図的逸脱として明示）。
2. **HTTP `Content-Type` の `charset=`**: `res.content_type` から抽出（大小無視・クォート除去）。
3. **`<meta>` prescan**: 先頭 **1024 バイト**を走査し `<meta charset=…>` または `<meta http-equiv="content-type" content="…charset=…">` を探す（WHATWG の prescan 窓と同じ 1024）。tokenizer を回さない軽量バイトスキャン。**頑健性の根拠**: 区切りに使う ASCII 記号 `<`(0x3C)/`>`(0x3E)/`=`(0x3D)/`"`(0x22)/`'`(0x27)/空白(0x20) はすべて 0x40 未満だが、**Shift_JIS の trail byte は 0x40–0x7E,0x80–0xFC・EUC-JP の各バイトは 0x8E/0x8F/0xA1–0xFE** でいずれも 0x40 未満の記号と衝突しない。ゆえに多バイト文字の 2 バイト目が prescan の区切りに化けることはない（生バイト走査で安全）。
4. **fallback**: **UTF-8**（モダン既定）。宣言なしのレガシー機自動判定（Shift_JIS/EUC-JP 統計判定）は §5 で backlog 予約。

**ラベル正規化**: Encoding Standard のラベル別名を吸収する小テーブル——`shift_jis`/`shift-jis`/`sjis`/`x-sjis`/`windows-31j`/`cp932`／`ms932`→**Shift_JIS(CP932)**、`euc-jp`/`x-euc-jp`/`eucjp`→**EUC-JP**、`utf-8`/`utf8`→UTF-8。未知ラベルは fallback 扱い。

```mermaid
flowchart LR
    B["res.body（生バイト）+ Content-Type"] --> D["html::parse_document"]
    D --> S["charset 検出: BOM→ヘッダ→meta prescan→UTF-8"]
    S --> T["decode: 自作 JIS X 0208 共有表で bytes→String(UTF-8)"]
    T --> TK["tokenize（無改変）→ tree（無改変）→ dom"]
```

## 3. 変換方式の決定 [2026-7-18-charset-decode]

`bytes → String(UTF-8)` の byte→Unicode マッピング本体の用意方法。評価軸は **①バイナリサイズ（Android 4.x/armv7 の小バイナリ制約——鉄律の移植性に直結）②正しさ・保守 ③no_std 純度 ④実装コスト**。2 候補を調査（→ §参考文献）:

| 軸 | A: `encoding_rs` 委譲 | B: 自作 decode 専用表 |
|---|---|---|
| ①サイズ | ✗ **Japanese だけに絞る feature ゲートが無い**。Big5/GBK/EUC-KR 等 CJK 一式が常時リンク＝数百 KB オーダー | ◎ **~22KB**（index-jis0208 単一表 `[u16; ~11104]`・逆写像/他言語ゼロ） |
| ②正しさ/保守 | ◎ Firefox 実戦・WHATWG 完全準拠・継続保守 | △ 公式 mapping から生成し検証要（差分検証・回帰で潰す） |
| ③no_std 純度 | ○ alloc あり no_std 可。ただし encode 用データを外す手段が無い・simd-accel は nightly（不使用） | ◎ core+alloc のみ・static 表だけ・依存ゼロ |
| ④実装コスト | ◎ `for_label`＋`decode` を呼ぶだけ | ✗ 生成スクリプト＋区点算術＋テスト |

**決定: 候補 B（自作 decode 専用のコンパクトテーブル。Shift_JIS(CP932)+EUC-JP のみ）を採る。**

- **決め手は①**。encoding_rs には日本語限定の feature ゲートが存在せず、閲覧対象に中韓レガシーを積極サポートしない本プロジェクトにとって、常時リンクされる数百 KB は「小バイナリ・移植性最上位」の鉄律に対する純損失。自作なら**単一 index-jis0208 表 1 本で両和文を ~22KB**——桁が違う。③no_std 純度でも自作が上（依存ゼロ・純粋計算）。
- **[`DEVELOPMENT §1.2`](../DEVELOPMENT.md) の「自作範囲を絞る」との整合**: 同原則が委譲を促す「危険 or 巨大」の対象は暗号/TLS/画像デコーダ等の*攻撃面を持つ複雑なコード*。ここで自作するのは**静的マッピング表（データ）＋区点算術（単純）**で、危険でも巨大でもない。（既存 `crates/html/src/entities.rs` は手書き match の最小表＝生成 static 表の前例ではない。checked-in の static データという運用は §生成ツールで自前正当化する。）
- **共有の核**: Shift_JIS も EUC-JP も多バイト部は同じ **JIS X 0208** 文字集合。バイトの詰め方（Shift_JIS の 2 バイト packing／EUC-JP の 0xA1–0xFE ペア）が違うだけ。**decode 用 JIS X 0208→Unicode 表を 1 本共有**し、各コーデックは「バイト→区点(kuten)」の算術変換だけ持つ。

**テーブル構成（実装形・アンカーは実装時に確定）**:

- **共有デコード表（WHATWG index-jis0208 準拠）**: WHATWG は Shift_JIS・EUC-JP 両 decoder に**単一の index-jis0208**（pointer→コードポイントの表・長さ ~11,104）を用い、この pointer 空間に **NEC/IBM ベンダ拡張の区も内包**する。よって「純 JIS X 0208＋別テーブルで CP932 拡張」ではなく、**index-jis0208 を 1 本持てば Shift_JIS(CP932)・EUC-JP の双方を賄える**。フラット `[u16; ~11104]`（未割当は番兵値）で pointer 直引き O(1)、size ≈ ~22KB。
  - EUC-JP: `pointer = (b1-0xA1)*94 + (b2-0xA1)`（表の低位 8,836 域）。
  - Shift_JIS: WHATWG の lead/trail→pointer 算術（拡張区は pointer ≥ 8,836 に載る）。
- **半角カナ / ASCII / JIS X 0201 Roman**: 表不要の算術（Shift_JIS 0xA1–0xDF・EUC-JP は 0x8E 前置 → `U+FF61 + (b-0xA1)`）。
- **JIS X 0212**（EUC-JP 0x8F 前置・補助漢字）: Web でほぼ不使用のため decode 対象外（需要が出れば別表・§5 backlog）。
- **波ダッシュ問題**（U+301C WAVE DASH vs U+FF5E FULLWIDTH TILDE 等）: 採用する **index-jis0208 は Windows 互換で 0x8160→U+FF5E を与える**（CP932.TXT と一致・Shift_JIS を CP932 扱いする web 慣行に沿う）。差異の出やすい文字は固定回帰テストで凍結（§6）。

**生成ツール**: `tools/` に表生成スクリプトを置き、**decode の正典＝[WHATWG index-jis0208.txt](https://encoding.spec.whatwg.org/index-jis0208.txt)**（web 互換の権威）から Rust の static 配列ソースを機械生成する。[CP932.TXT](https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WINDOWS/CP932.TXT) は**既知差分の allowlist**（波ダッシュ等の意図的相違）を持って照合し、allowlist 外の乖離のみ検出する（単純 diff は意図的相違を誤検出するため相互検証にならない）。生成物は checked-in（生成スクリプトを併置し再生成可能に。手書き最小表の `entities.rs` とは別種の「生成 static」運用）。

**将来の逃げ道**: モダン中韓サイト対応を本格化してテーブルが膨らむ判断になれば、その時点で encoding_rs 委譲へ切り替え可能（`charsetmin` の公開面を保てば差し替えは局所）。

## 4. パース契約への差分 [2026-7-18-charset-decode]

昇格時に [`architecture/01`](../architecture/01_engine_pipeline.md) へ反映する契約差分（今は roadmap 側で保持）:

- **§1 パイプライン概説**: 「入力エンコーディングは UTF-8 前提（Shift_JIS/EUC-JP は backlog）」→「**入力バイト列は charset を検出して UTF-8 へ正規化してからトークナイズする**（Shift_JIS(CP932)/EUC-JP/UTF-8。検出は BOM→HTTP ヘッダ→`<meta>` prescan→UTF-8 fallback）」。
- **§2 HTML パース契約**: 新項「**charset 検出とデコード**: `html::parse_document(bytes, content_type)` が入口で `charsetmin` により検出・UTF-8 正規化する。内部生成ページ（about:/エラー）は UTF-8 既知のため検出を通さない。未知・非対応 charset・不正バイト列は panic せず lossy fallback（U+FFFD 置換で継続——寛容の既定）」。
- **§クレート構成**（architecture/00）: `charsetmin`（no_std・charset 検出＋Shift_JIS/EUC-JP デコード）を core 群へ追記。
- **公開 API**: `html::parse(&[u8])`（UTF-8・内部ページ用）を温存。追加 `html::parse_document(&[u8], Option<&str>) -> dom::Dom`（内部で `charsetmin::decode_document`）。engine 側は共有ヘルパ `build_document`（`crates/engine/src/lib.rs:build_document`）に `content_type: Option<&str>` を足し、`Some`→`parse_document`／`None`→`parse` を選ぶ（§2 配線）。
- **text 系非 HTML の二重デコード回避**（重要）: 現 text 分岐（`crates/engine/src/lib.rs:106-110`）は `from_utf8_lossy`→escape→`<pre>` 包装→`build_document`。charset 対応後は **text 分岐が自ら `charsetmin::decode_document(&res.body, res.content_type)` で UTF-8 テキスト化 → escape → `<pre>` 包装**し、その包装済み HTML を **`build_document(…, content_type=None)`（＝UTF-8 の `parse`）** で処理する。包装後に元の `charset=shift_jis` で再検出させない不変を守る（＝decode は 1 回だけ）。

## 5. 意図的逸脱と backlog 予約 [2026-7-18-index]

- **エンコード非対応**: Unicode→レガシーの逆変換は持たない（表示専用）。フォーム POST の charset 対応時に必要になれば再訪（[`backlog`](04_backlog.md) の「フォーム部品」に付随）。
- **宣言なしの自動判定なし**: `<meta>`・ヘッダとも無い Shift_JIS/EUC-JP ページは UTF-8 fallback で化ける。統計的自動判定（`shift_or_euc` 相当）は精度・サイズ・複雑さの割に稀なので **backlog 起票**（「宣言なしレガシー機の charset 自動判定」）。
- **UTF-16 非対応**: `Encoding` は `{Utf8, ShiftJis, EucJp}` の 3 種のみ。UTF-16 は Web の HTML では稀（かつ本来 HTTP/BOM で判る）なので、BOM 検出でも UTF-16 は確定させず **UTF-8 fallback で lossy 処理**する。需要が出れば `Encoding::Utf16{Le,Be}`＋decoder を別途追加（**backlog 起票**）。
- **ISO-2022-JP・中韓レガシー**: Web では稀・スコープ外。需要が出たら別 closure で追加（**backlog 起票**）。
- **`<meta>` prescan の割り切り**: 1024 バイト窓・単純バイトスキャン（完全な WHATWG prescan アルゴリズムの属性パーサ再現まではしない）。

## 6. 検証方針 [2026-7-18-index]

ホスト側で決定的に検証（実機不要）:

- **単体**: Shift_JIS/EUC-JP の既知バイト列（漢字・かな・半角カナ・CP932 拡張の代表）→ 期待 Unicode。境界（不正バイト・切れたマルチバイト末尾）で panic せず U+FFFD。
- **検出**: BOM 優先・ヘッダ・`<meta charset>`・`<meta http-equiv>`・優先順位（ヘッダ vs meta）・未知ラベル fallback・内部ページが検出を通らないこと。
- **結合**: Shift_JIS の実 HTML 断片（`<meta charset=shift_jis>` 付き）を `parse_document` に通し、タイトル・本文テキストが正しい Unicode で DOM に載ることを assert。
- **回帰**: 既存の UTF-8 ページ・不正 UTF-8 の `parse` 挙動が不変（既存テスト green 維持）。

## 参考文献

- WHATWG Encoding Standard（ラベル正規化・エンコーディング定義の原典）: <https://encoding.spec.whatwg.org/>
- WHATWG HTML Standard §encoding sniffing / prescan a byte stream（検出アルゴリズム・1024 バイト窓）: <https://html.spec.whatwg.org/multipage/parsing.html#encoding-sniffing-algorithm>
- Unicode Consortium 公式 mapping（CP932/Shift_JIS・EUC-JP のマッピング原典。自作テーブル路線の生成元）: <https://www.unicode.org/Public/MAPPINGS/>
- encoding_rs（Gecko 実装・Encoding Standard・no_std+alloc）: <https://github.com/hsivonen/encoding_rs>
