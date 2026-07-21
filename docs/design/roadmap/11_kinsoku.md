# 禁則処理 — 日本語組版の行頭/行末禁則 [2026-7-21-kinsoku]

> 状態: 設計中（backlog「禁則処理」を起票）· 最終更新: 2026-07-21 · SoT: このdoc
> **昇格先予約**: 設計確定・実装・ホスト検証で [`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)（インライン行分割）へ吸収し、本 doc を撤去する。
> **前提**: [`architecture/01 §レイアウト`](../architecture/01_engine_pipeline.md)（インライン整形・折り返し）。実装は `crates/layout/src/inline.rs` の `place_lines`（行詰め）と `crates/layout/src/lib.rs` の `is_cjk`（CJK 判定）。engine/hal 無改変（layout crate 内で閉じる純粋計算）。

## 1. 課題 [2026-7-21-kinsoku]

🔗依存: render-pipeline（layout インライン行分割）

現状の折り返しは「CJK は 1 文字 1 折り返し単位・幅超過で改行」（`inline.rs:450`）。日本語組版では**行頭・行末に置いてはいけない文字**があり、素朴な文字境界改行はこれを破る:

- **行頭禁則**（行頭に来てはいけない）: 句読点・閉じ括弧・繰り返し記号・長音・小書き仮名（`。、）」』・ー っ ャ` 等）。
- **行末禁則**（行末に残してはいけない）: 開き括弧（`（「『【` 等）。

レガシー日本語サイト（本プロジェクトの主対象）で頻出し、見た目の品質に直結する。**モダンブラウザは JIS X 4051 準拠の禁則を行う**（[参考](#参考文献)）。

## 2. 方式＝行分割判定への 2 規則の差し込み（layout 内で完結） [2026-7-21-kinsoku]

CJK は 1 文字 1 単位（`collect_units`・`inline.rs:144`）なので、`place_lines` の折り返し判定に規則を差し込む。engine/hal/paint 無改変。**overflow による flush は 3 箇所**ある（Word `inline.rs:450`・Image `inline.rs:407`・Video `inline.rs:430`）ので、**行末追い出しは共通ヘルパ化して 3 箇所すべての flush 直前に適用**する（レビュー Minor-1 回収＝`あ「<img>` のように行末禁則文字の直後に置換要素が折り返す場合も `「` を残さない）。**ぶら下げ（行頭禁則）は `u` が句読点＝Word 分岐だけで足りる**（Image/Video は禁則対象外）。

### 2.1 行頭禁則＝ぶら下げ（hanging・追い込みでなく overflow 許容）

`line_w + w > width`（改行しようとする）とき、**今から置く単位 `u` が行頭禁則文字なら改行しない**（現在行の末尾にぶら下げる＝行幅を超えても置く）。次の非禁則単位で通常どおり改行される。

- 採用理由: **追い込み（前の文字を次行へ送る＝バックトラック）より単純**で、ぶら下げは JIS X 4051 が認める正当な処理。overflow は句読点 1〜数個分に限定＝bounded。
- 副作用: 行末の run 矩形が container 幅を数 px 超える（描画は既存の単純上書き blit ゆえ問題なし・α 合成不要）。

### 2.2 行末禁則＝追い出し（pushdown）

改行を確定する直前、**現在行の末尾が行末禁則文字なら、その末尾の連続禁則文字を次行の先頭へ繰り下げる**（追い出し）。

- **末尾空白のスキップ（レビュー Minor-2 回収）**: `flush_line!`（`inline.rs:266`）は確定時に末尾空白を落とすため、実効的な行末は末尾空白の手前。ヘルパは**末尾の `is_space` 要素を先にスキップしてから**連続行末禁則文字を pop する（`「 あ…` の incidental 空白で `「` が行末に残るのを防ぐ・flush_line! の trailing-space drop と対称）。
- **無限ループ/空行の防止**: 末尾の行末禁則文字の連続が**行全体（非空白の全単位）を占める場合は繰り下げない**（そのまま改行＝pathological 入力の bounded degradation）。真部分列のときだけ繰り下げる。
- 繰り下げた開き括弧は次行の**先頭**に来るが、開き括弧は行頭禁則ではない（行頭に置いてよい）ので 2.1 と競合しない。

### 2.3 適用順（同一改行点）

`u`（次に置く文字）と行末（今の行の末尾）は別文字ゆえ両立する。判定順:
1. `u` が行頭禁則文字 → **ぶら下げ**（改行しない・2.1）。
2. さもなくば改行を確定する前に **行末追い出し**（2.2）を適用し、`flush_line!`。

### 2.4 適用範囲（非回帰）

- 禁則文字集合は**全て CJK 範囲のコードポイント**（句読点・全角/半角括弧・小書き仮名・繰り返し記号）。**ASCII 記号（`.` `,` `)` 等）は集合に含めない**ため、ラテン語テキストの折り返しは不変（既存 `latin_word_wrapping` 等の非回帰）。
- Image/Video 単位は禁則対象外（句読点でない）。`Break`（`<br>`）・`Space` も対象外。
- 強制分割パス（巨大単語の文字割り・`inline.rs:465`）は単一単位が行幅超のラテン語向けで、禁則文字（単一 CJK 文字＝行幅未満）は通らないため無関係。

## 3. 文字集合（`crates/layout/src/lib.rs`・`is_cjk` 直後に pub 追加） [2026-7-21-kinsoku]

文字リテラルの `matches!(c, …)` スタイル（`is_cjk` の u32 範囲版と並置・可読性のため char 直書き）。小書き仮名はコードポイントが飛び飛びなので**明示列挙**する（レビュー Minor-3 回収）:

- **`is_no_start_char(c)`（行頭禁則）**:
  - 句読点・区切り: `、。，．・：；！？`（U+3001,3002,FF0C,FF0E,30FB,FF1A,FF1B,FF01,FF1F）
  - 閉じ括弧: `）」』】〕〉》〗〙〛］｝`（U+FF09,300D,300F,3011,3015,3009,300B,3017,3019,301B,FF3D,FF5D）
  - 長音・繰り返し: `ー々ゝゞヽヾ`（U+30FC,3005,309D,309E,30FD,30FE）
  - 小書きひらがな: `ぁぃぅぇぉっゃゅょゎゕゖ`（U+3041,3043,3045,3047,3049,3063,3083,3085,3087,308E,3095,3096）
  - 小書きカタカナ: `ァィゥェォッャュョヮヵヶ`（U+30A1,30A3,30A5,30A7,30A9,30C3,30E3,30E5,30E7,30EE,30F5,30F6）
  - 半角: `｡､｣･ｰ`（U+FF61,FF64,FF63,FF65,FF70）＋小書き半角カナ `ｧｨｩｪｫｬｭｮｯ`（U+FF67..=FF6F）
- **`is_no_end_char(c)`（行末禁則）**: 開き括弧 `（「『【〔〈《〖〘〚［｛`（U+FF08,300C,300E,3010,3014,3008,300A,3016,3018,301A,FF3B,FF5B）＋半角 `｢`（U+FF62）。

> 集合は JIS X 4051 の主要文字を網羅する実務的サブセット（完全表ではなく、レガシーサイト頻出の句読点・括弧・小書き仮名を確実に）。すべて `is_cjk` の CJK 範囲内＝ASCII 記号（`.` `,` `(` `)` 等）は非含（非回帰・§2.4）。将来の拡張余地は architecture 昇格時に注記。

## 4. 実装差分（`crates/layout/src/inline.rs` の `UnitKind::Word`） [2026-7-21-kinsoku]

**共通の追い出しヘルパ**を `place_lines` 内のネスト `fn`（クロージャ不可＝`&mut line`/`&mut line_w` を `flush_line!` と時間差で使うため借用衝突を避ける）として定義する。`Placed` はローカル型ゆえネスト fn から参照可:

```
// 末尾の連続行末禁則文字を pop して carry で返す（追い出し・真部分列のときだけ）。
// line_w は触らない——flush_line! が line_w=0 にリセットし run 生成も Placed.w 累積のみで
// line_w 非依存なため。呼び出し側は pop→flush→carry 再 push の順を守り、その間に line_w を
// 読まない（読む箇所は実際に無い）。
fn pop_trailing_no_end(line: &mut Vec<Placed>) -> Vec<Placed> {
    // 1) 実効行末を出す（末尾空白をスキップした位置・flush_line! と対称・Minor-2）
    // 2) そこから連続する「単一行末禁則文字の Word（image/video None）」を数える
    // 3) それが非空白実体の全部なら carry せず空 Vec（bounded・空行/無限ループ防止）
    // 4) 真部分列なら該当分を line から split_off し順序保持で返す（末尾空白は行へ戻す）
}
```

**Word 分岐（`inline.rs:450`）**の置換（`u` は必ず Word ゆえ `u.kind` 判定は不要・Nit-1）:
```
if line_w + w > width && !line.is_empty() {
    let is_hang = u.text.chars().next().map_or(false, is_no_start_char);
    if !is_hang {                              // ぶら下げ以外は通常改行＋追い出し
        let carry = pop_trailing_no_end(&mut line, &mut line_w);
        flush_line!(fs);
        for p in carry { line_w += p.w; line.push(p); } // 新行先頭へ順序保持で戻す
    }
    // is_hang のときは flush せず overflow 配置（下のぶら下げ）
}
```

**Image 分岐（`inline.rs:407`）・Video 分岐（`inline.rs:430`）**は ぶら下げ無し・追い出しのみ:
```
if line_w + dw > width && !line.is_empty() {
    let carry = pop_trailing_no_end(&mut line, &mut line_w);
    flush_line!(fs);
    for p in carry { line_w += p.w; line.push(p); }
}
```

- carry の再 push は元の順序を保つ（pop は末尾からなので carry を逆順に積んで返し、戻しは前から push）。
- 強制分割パス（`inline.rs:465`）は禁則非該当（§2.4）ゆえ無改変。

## 5. 検証方針（ホスト完全検証・実機不要） [2026-7-21-kinsoku]

`crates/layout/src/lib.rs` の `mod tests`（`Fake` 計測器＝CJK 10px/ASCII 5px @fs10・`lay(html,css,width)`）で決定的に:

- **行頭禁則（ぶら下げ）**: `lay("<p>ああ、あ</p>", 幅25)` → `runs[0].text=="ああ、"`（30px overflow）・`runs[1].text=="あ"`。禁則無しなら `"ああ"`/`"、あ"` になるはずで、差分で検証。
- **行末禁則（追い出し）**: `lay("<p>あ「あ</p>", 幅25)` → `runs[0].text=="あ"`・`runs[1].text=="「あ"`。禁則無しなら `"あ「"`/`"あ"`。
- **連続禁則の bounded**: 行全体が開き括弧のみ `"「「"` を**幅15**（1 文字 10px＝2 文字は入らない）で流し、pop すると空になるため追い出しせず通常改行＝各行 `「` 単独・2 行・panic/空行/無限ループ無しを確認。
- **非回帰**: 既存 `latin_word_wrapping`・`cjk_char_wrapping`・`mixed_latin_cjk`・`overlong_word_hard_broken_no_infinite_loop` が不変（`cargo test -p layout`）。ラテン記号が禁則対象外であること（`"a). b"` 等が従前どおり）。
- **`cargo test --workspace` 全緑**を保つ。

## 6. スコープの割り切り [2026-7-21-kinsoku]

- **ぶら下げのみ（追い込みしない）**: 行頭禁則は overflow 許容で処理し、前行末の文字を繰り下げる追い込みはしない（単純さ優先・2.1）。
- **分離禁則（`…` `‥` の分割禁止・数字の桁区切り等）は対象外**（本 closure は行頭/行末の 2 規則に限定）。
- **JIS X 4051 完全準拠ではない**（主要文字の実務サブセット・§3）。

## 参考文献

- JIS X 4051「日本語文書の組版方法」（禁則処理の原典・行頭/行末禁則文字の規定）。
- W3C「Requirements for Japanese Text Layout (JLREQ)」§行の調整処理（禁則・ぶら下げ・追い出し/追い込み）: <https://www.w3.org/TR/jlreq/>
- 既存の同型実装: CJK 折り返し（`crates/layout/src/inline.rs` の `collect_units`/`place_lines`）・`is_cjk`（`crates/layout/src/lib.rs`）。
