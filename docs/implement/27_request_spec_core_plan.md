# 実装計画 27 — request-spec-core（architecture/02 §6.4 P1・host-only）

> 設計 SoT: [`architecture/02 §6.4`](../design/architecture/02_hal_contract.md)（設計＋独立設計レビュー APPROVE 済）。本 doc は**実装フェーズ**の作業計画。closure = `request-spec`（[`GLOSSARY`](../design/GLOSSARY.md) へ昇格予約）。
> 範囲: httpmin の `send_request` を **`build_spec`→`to_wire`** の 2 段へリファクタ＋`to_curl`/`strip`/`apply_edit` 純関数＋ユニットテスト。**engine/hal trait 無改変・host 完結**。Network/egress UI は後続 closure（net-inspector / egress-consent）。

## 1. 目的と非目標

- **目的**: 送出 HTTP リクエストを httpmin の wire inline 構築（`lib.rs:248-272`）から、**データ先行の `RequestSpec`**（method・URL・query・由来タグ付き headers）へ据え直す。以降の net-inspector / egress-consent / エクスポートの共通基盤。
- **回帰の芯（最重要）**: **未編集 spec の `to_wire` が現 `send_request` 出力と byte 一致**。既存テスト（redirect・cookie hop・条件付き GET・注入ガード）が**期待値無改変で緑**。
- **非目標**（後続）: Network タブ UI・egress gate 回収・再送 `fetch_spec`・Android 共有インテント・POST/Referer。本 closure では `to_curl`/`strip`/`apply_edit` は**純関数＋テストのみ**（production 呼び手は後続で加わる。`pub` ゆえ dead_code にはならない）。

## 2. データモデル（httpmin 内・no_std・hal 非依存）

- `enum Method { Get }`（拡張枠）。
- `enum Source { Intrinsic, Cookie, QueryParam, Conditional, Referer, UserEdited }`（由来タグ・architecture/02 §6.4 の表）。
- `struct Header { name, value, source }`。
- `struct Param { key, value: Option<String>, source }`（`=` 無しキー=None・`b=`=Some("")）。
- `struct Query { raw: Option<String>, params: Vec<Param>, edited: bool }`
  - **`raw` が直列化の権威**。`edited==false` なら `to_wire` は raw を verbatim（byte 一致の芯・M1）。`params` は編集 view（raw を分解）。編集すると `edited=true`→params から canonical 再直列化。
- `struct RequestSpec { method, url: Url, query: Query, headers: Vec<Header> }`（body は GET ゆえ持たない＝拡張枠）。
  - **`url.query` は build_spec 後 to_wire が参照しない**（query の権威は `Query` 側）。url は path/host/scheme/port の供給源。

## 3. 操作（純関数）

- `build_spec(url, port, default_port, cookie, extra) -> RequestSpec`: 現 send_request の inline 構築をデータ生成へ分離。headers は **Host→Connection→Accept-Encoding→User-Agent（Intrinsic）→Cookie→extra（Conditional）** の順で積む（=現 wire のヘッダ順＝byte 一致）。
- `to_wire(&spec) -> Result<Vec<u8>, FetchError>`: request 行（`{METHOD} {path[?query]} HTTP/1.1`）＋各ヘッダ `{name}: {value}\r\n`＋`\r\n`。**全ヘッダに `header_name_safe`/`header_value_safe` を適用**（現 send_request は cookie/extra のみ検査だが Intrinsic は常に安全＝挙動不変）。**編集時のみ再構成 query に wire ガード再適用（M2）**。
- `to_curl(&spec) -> String`: `curl -H '…' '<url>'`。Host は curl が URL から導くゆえ除外・他ヘッダは verbatim。single-quote エスケープ（`'\''`）。
- `strip(spec, drop_cookies, drop_query_params) -> RequestSpec`: egress「外して行く」＝Cookie ヘッダ／QueryParam を除去（除去したら `edited=true`）。
- `apply_edit(spec, &Edit) -> RequestSpec`: `Edit::{DropHeader, SetHeader, DropParam, SetParam}`。Set 系は既存を差し替え（source→UserEdited）or 追加。param 変更は `edited=true`。

## 4. リファクタ（挙動保存）

`send_request` を薄いラッパへ:
```
let spec = build_spec(url, port, default_port, cookie, extra);
let wire = to_wire(&spec)?;   // 検査失敗は従来どおり Io（書き込み前）
stream.write_all(&wire)?;
```
`fetch_with` の呼び出し面は無改変。`wire_safe`（fetch_with:147 の URL 事前検査）も無改変で残す（未編集 raw query は既に通過済）。

## 5. 検証

1. **byte 一致（回帰の芯）**: 代表 URL（default/non-default port・query 有無・cookie 有・extra 有）で `to_wire(build_spec(...))` が旧 send_request 相当の wire に一致（既存 `request_line_and_host_header` 等がそのまま緑＝実質の証明。加えて新テストで直接 assert）。
2. **adversarial query verbatim（M1）**: `a=1&&b=`・`x`（`=`無）・重複/末尾 `&`・percent-encoding・順序が**未編集で byte 保存**（`Query::from_raw`→`wire_string` round-trip）。
3. **wire 注入ガード（M2）**: `UserEdited` ヘッダに CR/LF/制御→`to_wire` が Io。param 編集で再構成した query に生 CR/LF→Io。
4. **純関数遷移**: `strip`/`apply_edit` の keep/drop/edit・由来タグ割当（Intrinsic/Cookie/QueryParam/Conditional）・`to_curl` 形式/エスケープ。
5. **非回帰**: `cargo test --workspace` 全緑・警告ゼロ。

## 6. 鉄律の分界

RequestSpec・全操作は no_std 純ロジック（httpmin）。engine 無改変・`hal::Net` trait 無改変（本 closure は httpmin 内部のみ）。`build_spec`/`to_wire` は send_request が唯一の production 呼び手・他 3 関数は後続 closure で配線。
