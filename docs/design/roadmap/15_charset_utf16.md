# charset UTF-16 デコード [2026-7-21-charset-utf16]

> 状態: 設計中（backlog「charset 拡張」の UTF-16 を起票）· 最終更新: 2026-07-21 · SoT: このdoc
> **昇格予約**: 実装・ホスト検証済で [`architecture/01 §2 HTML パース契約`](../architecture/01_engine_pipeline.md)（「UTF-16…は非対応」から UTF-16 を外し「BOM 付き UTF-16 対応」を明記）へ吸収し、[`backlog`](04_backlog.md)「charset 拡張」から UTF-16 を外す。あわせて `crates/charsetmin/src/lib.rs` の module doc（「スコープ外: UTF-16」）と `detect` 内コメント（「BOM: UTF-8 のみ確定・UTF-16 はスコープ外」）を実装に合わせて訂正（`§5`→`§2` の既存誤参照も是正）。本 doc を撤去。
> **前提**: [`architecture/01 §2`](../architecture/01_engine_pipeline.md)（closure `charset-decode`＝charsetmin の検出＋Shift_JIS/EUC-JP デコード）。実装は `crates/charsetmin/src/lib.rs`。engine/html 無改変（`decode_document` の内部で完結）。
> **核心**: 現状 UTF-16 はスコープ外で、UTF-16 BOM（`FF FE`/`FE FF`）を UTF-8 fallback で lossy 処理＝全面文字化け。BOM 付き UTF-16 は決定的に判別でき、デコードは 16bit code unit＋サロゲートペアの単純処理。`Encoding` に `Utf16Le`/`Utf16Be` を足し、BOM 検出とデコーダを追加する。

## 1. 課題 [2026-7-21-charset-utf16]

🔗依存: charset-decode（`detect`/`decode`/`Encoding`）

UTF-16 で配信される HTML（稀だが実在・特に Windows 系の一部）は、先頭 BOM が `FF FE`(LE)/`FE FF`(BE)。現 `detect` は UTF-8 BOM のみ確定し、UTF-16 BOM は素通り→`decode_utf8` の lossy で**全バイトが U+FFFD 化**して判読不能。UTF-16 は BOM で決定的に判別でき、デコードも表引き不要（code unit→コードポイント）なので、charset-decode の自然な拡張として低コストで対応できる。

## 2. 方式 [2026-7-21-charset-utf16]

### 2.1 検出（`detect`）＝**BOM のみ**（Major 回収）

- **BOM 検出だけ**（既存の UTF-8 BOM 判定の隣に追加）: 先頭 `FF FE`→`Utf16Le`・`FE FF`→`Utf16Be`（distinct バイトゆえ順序自由）。WHATWG に倣い `FF FE` は UTF-32LE と曖昧だが UTF-32 非対応ゆえ UTF-16LE 確定。
- **`utf-16*` ラベルは `label_to_encoding` に足さない**（＝未知ラベル扱い→UTF-8 fallback）。理由: meta prescan が拾えるのは ASCII 可読なバイト並び（＝実体は UTF-8/ASCII）だけで、**真の UTF-16 文書の `<meta>` は `3C 00 6D 00…` と NUL を挟み prescan に当たらない**。ゆえに `charset=utf-16` ラベルが meta で当たる文書はほぼ UTF-8 実体であり、それを UTF-16 デコードすると全面文字化けする退行になる。WHATWG も prescan で得た `utf-16*` ラベルは **UTF-8 に読み替える**。header の `utf-16` ラベルも同様に UTF-8 fallback に倒す（§3 の「BOM 無し UTF-16 非対応」と一貫）。

### 2.2 デコード（`decode_utf16(bytes, le)`）

- `decode` の match（網羅・ワイルドカード無し）に **2 アーム追加**: `Utf16Le => decode_utf16(bytes, true)`・`Utf16Be => decode_utf16(bytes, false)`。
- 一致する側の BOM（LE=`FF FE`/BE=`FE FF`）が先頭にあれば 1 個だけ落とす（`decode` 直接呼びで BOM 無しでも安全）。
- 2 バイトずつ 16bit code unit を組む（`le` で LE/BE）。
- **サロゲートペア**: high surrogate（`D800..=DBFF`）を保持し、次が low（`DC00..=DFFF`）ならペア化して `0x10000 + ((h-0xD800)<<10) + (l-0xDC00)`。**孤立 high**（直後が low でない）は **U+FFFD を出し、直後の（low でなかった）unit は消費せず次のループで通常処理する**（捨てない）。孤立 low も U+FFFD。
- **末尾の欠け**: 奇数バイト余り・末尾の孤立 high はいずれも U+FFFD（panic せず継続＝寛容の既定）。
- `char::from_u32` 失敗（理論上起きないが防御）も U+FFFD。

## 3. 意図的割り切り [2026-7-21-charset-utf16]

- **BOM 無し UTF-16 は非対応**（宣言なしの UTF-16 判定は稀・統計判定は別 backlog）。header/meta の `utf-16` ラベルがあれば LE 既定でデコードする。
- **UTF-32・ISO-2022-JP・中韓レガシー**は引き続き非対応（backlog）。

## 4. 検証方針（ホスト完全検証・実機不要） [2026-7-21-charset-utf16]

`crates/charsetmin/src/lib.rs` の `mod tests` に:

- **検出**: `FF FE …`→`Utf16Le`・`FE FF …`→`Utf16Be`・BOM がヘッダ/meta より優先。`charset=utf-16` ラベル→`Utf16Le`。
- **デコード基本**: `FF FE 42 00`（LE "B"）→`"B"`・`FE FF 00 42`（BE "B"）→`"B"`。日本語（`あ`=U+3042: LE `42 30`）→`"あ"`。BOM が落ちる。
- **サロゲート**: 😀（U+1F600・LE `3D D8 00 DE`）→`"😀"`。孤立 high（`3D D8` のみ）→U+FFFD。**孤立 high＋BMP unit**（LE `3D D8 42 00`）→`"\u{FFFD}B"`（再処理経路を lock）。孤立 low→U+FFFD。
- **ラベル退行防止（Major 回収）**: `<meta charset="utf-16">` を持つ UTF-8 実体（例 `charset=utf-16` の直後に ASCII 本文）は **UTF-8 として読める**（Utf16 にならない）。header `charset=utf-16` も UTF-8 fallback。
- **末尾欠け**: 奇数バイトで panic せず末尾 U+FFFD。
- **非回帰**: 既存の Shift_JIS/EUC-JP/UTF-8 検出・デコードが不変（`cargo test -p charsetmin`）・`cargo test --workspace` 全緑。UTF-8 BOM が UTF-16 と誤判定されない。

## 参考文献

- WHATWG Encoding Standard「UTF-16LE/BE decoder」「BOM sniff」: <https://encoding.spec.whatwg.org/#utf-16le-decoder>
- Unicode サロゲートペア（U+10000 以降の符号化）: <https://www.unicode.org/faq/utf_bom.html>
- 既存の同型: `decode_shift_jis`/`decode_euc_jp`/`detect`（closure `charset-decode`・[`architecture/01 §2`](../architecture/01_engine_pipeline.md)）。
