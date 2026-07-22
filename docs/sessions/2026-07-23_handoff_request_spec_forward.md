# handoff — request-spec-forward（編集付き再送・host 完結）2026-07-23

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-22_handoff_cookie_policy.md`（cookie-policy 完遂）。
> user 方針＝**「実機なし、設計実装可能の限り進む」**・本セッション指示＝**「おすすめ順で」**。∴ 前 handoff §4 の①policy-store-android・②Android enforce 配線（実機要）を保留し、host 完結の最上位＝③ request-spec forward を実施。

## 0. このセッションの成果（1 closure・full-cycle・host 検証済）

closure **`request-spec-forward`**（`request-spec` phasing ④＝roadmap/23 §4.4/§7.4）を、計画→独立設計レビュー（APPROVE with minor→Major-1 ほか回収）→実装→独立コードレビュー（APPROVE・Minor 2 回収）→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `4c3ca6c` | feat: 4 crate host 実装（httpmin additive／fetchmin／hal-host／shell）|
| `<この後>` | doc/implement: 実装計画（implement/32）＋設計/コードレビュー回収 |
| `<この後>` | doc/memory: 完遂反映（GLOSSARY・roadmap/23 §7.4・handoff・MEMORY）|

`cargo test --workspace` **434 緑**（+12＝httpmin 3・fetchmin 4・hal-host 2・shell 3）。**engine/hal trait/hal-android 差分ゼロ**（`git diff` 空＝鉄律実証）。本 closure 由来 clippy ゼロ。

## 1. 何を作ったか（as-built）

`net-inspector` で読み取り専用だった `about:network` を **actionable** にし、ログ済み `RequestSpec` を **drop/strip 編集して再送**できる。

- **httpmin**（`lib.rs`・`spec.rs`）: `FetchOptions.initial_spec: Option<&RequestSpec>`（hop0 override・**additive**・None で既定挙動完全不変＝byte 一致維持）。hop0＋initial_spec 時は `jar.cookie_header` 算出を **skip**（strip 済み cookie を復活させない＋LRU `last_access` bump 回避）。redirect 後続 hop は build_spec に戻る。`url_string`(private)→`request_url`(pub) 化（byte-identity 移動）。
- **fetchmin**（`lib.rs`）: `fetch_spec(store,jar,connector,now,spec,log)` 新関数。**cache を読まない/書かない**（再送は常にネットへ）・**`Source::Conditional` 除去**（cache 迂回で空 304 を避ける・Minor-1 回収）・成功時のみ `persist_jar`（エラー時 non-persist＝通常 `fetch` と対称）。
- **hal-host**（`net.rs`・`lib.rs`）: `HostNet` inherent `fetch_spec(&self, spec)`（trait 面無改変＝`take_pending_request` 前例）。`strip`/`apply_edit`/`Edit` を再エクスポート（shell は httpmin 非依存ゆえ**必須**）。
- **shell-host**（`main.rs`）: `navigate` 冒頭で `about:request/<action>/<idx>[/<paramidx>]` を傍受（`about:network` と prefix 非衝突）→`handle_resend`。action＝`resend`（そのまま）/`nocookie`（`strip(_,true,false)`）/`noparams`（`strip(_,false,true)`）/`dropparam`（`apply_edit(DropParam(key))`）。不正形・範囲外・spec None は安全 no-op で about:network へ。純関数 `parse_resend`/`ResendKind` 抽出（net/env 非依存テスト）。`network_page` に再送リンク＋**redirect 開示警告**（sensitive spec〔Cookie/QueryParam〕を運ぶ redirect 行に「後続 hop で cookie/param が再付与され得る」＝Major-1）。

## 2. 設計上の判断（要 ratify＝独立設計レビュー APPROVE 済）

1. **trait 面・engine 無改変で再送を通す**: `fetch_spec` を HostNet inherent＋httpmin `initial_spec`（additive）＋fetchmin 新関数で構成。hal::Net::fetch(GET 固定)を触らず shell→HostNet 直呼び。egress が全 crate 1 commit だったのと対照的に、cookie 同様 **httpmin additive のみ**で fetchmin/hal-host/shell の 3 crate＋httpmin 完結（hal-android 透過）。
2. **host は drop/strip 編集に限定**: engine の `about:` はリンク遷移のみで text 入力欄が無く、任意値 Set 編集（`Edit::SetHeader`/`SetParam`）は値の供給源が無い＝link-only では表現不能。→ **Android overlay パネル**（text 入力）へ honest 繰り延べ。除去（drop/strip）は privacy の主目的かつリンクで表現可能。
3. **⚠️ redirect 開示警告（設計レビュー Major-1 回収）**: hop0 は initial_spec で strip されるが、redirect 後続 hop は build_spec に戻り jar cookie が**再付与**され得る（fetch_spec は egress=None ゆえ gate も無し）。ログの `RequestRecord.spec` は first-hop のみゆえ「strip したのに cookie が載る」事実が spec から読めない＝**silently ineffective な privacy 開示ギャップ**。→ network_page の redirect 行に明示警告を出す（開示で塞ぐ）。より強い enforce（fetch_spec への egress guard 導通）は follow-up。教訓＝[[demo-phase-ratify-waiver]] の劣化観測可能性と同族。
4. **再送は cache を読まない/書かない**: 再送は常にネットへ出る（ユーザー主導の side-channel）・通常ナビの cache と分離。
5. **Conditional 除去（Minor-1）**: cache 迂回で検証子を送ると空 304 が返るため落とす。
6. **再送結果はログで観測**（描画しない）: 応答 body の描画は通常ナビと同話＝範囲外。status/size/送出 spec が about:network に残る。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/32）＝**APPROVE with minor**。Major-1（strip 再送が redirect で cookie/param 再付与＝silently ineffective）→ redirect 開示警告で回収。Minor-1（条件付き GET 再送の空 304）→ fetch_spec で Conditional 除去。Minor-2（dropparam のキー単位＝重複キー全削除）→ honest note＋follow-up。Minor-3（再送応答の Set-Cookie 保存）→ cookie-policy gate 経由の旨明記。Minor-4（re-export 必須）→ 強調。Nit-1（cookie 算出の LRU 副作用）→ hop0＋initial_spec で skip。
- **コードレビュー**（実装）＝**APPROVE**（Blocker/Major **0**・Minor 2・Nit 2）。全観点を実コード＋テスト＋clippy で裏取り（engine diff 空／byte-identity な `url_string`→`request_url` 移動／initial_spec=None 非回帰／cookie 復活せず／Conditional 除去／cache 迂回／persist 対称／借用安全／parse_resend 健全／Major-1 開示／dropparam note 一致）。**Minor-1**（sensitive 判定の重複計算）→ record ループ先頭で `has_cookie`/`has_param` を 1 回計算し共用。**Minor-2**（非 sensitive redirect の弱注記テスト欠如）→ テスト追加。**Nit 2**（DropParam 重複キー UI・開示は redirect 済み record 限定 best-effort）→ follow-up 明記で据え置き。

## 4. 次のおすすめ順

1. **`policy-store-android`（実機・前々 handoff §4 ①）** — **実機接続後の最有力**。Android に SharedPreferences ベースの Java shell 永続層。⚠️実機要ゆえ user 方針下では保留継続。
2. **Android の cookie/egress/Network enforce 配線**（roadmap/06 §8） — hal-android を fetchmin 経由に（現状 `httpmin::fetch` 直呼び＝cookie/cache/egress/policy/再送を通らない）。これが済むと cookie-policy/egress-consent/net-inspector/request-spec-forward が Android でも効く。⚠️大物・実機検証込み。**各 closure の Android UI（about:network/about:cookies 相当の overlay パネル・再送/エクスポート共有インテント）はこの後**。
3. **request-spec-forward の follow-up（host）**: (1) `fetch_spec` への egress guard 導通＝redirect 再付与を開示でなく **enforce** へ格上げ（Major-1 の恒久解）。(2) `Edit::DropParamAt(index)`＝重複キーの位置指定削除（Minor-2）。(3) redirect 後続 hop の spec もログに残す（net-inspector v1 制約解消）。
4. **C ビューポート単位描画**（大物・設計から）／request-spec の POST・Referer 実送（roadmap/06 §6 フォーム＋hal::Net trait 変更＝engine 波及の大物）／doc-debt（architecture/02 の旧 ureq 記述回収・TestProfile の env 依存排除〔既知フレーク緩和〕・既存 clippy）。

⚠️user 方針＝**「実機なし、設計実装可能の限り進む」**（∴ ①②は保留・host 完結 closure を優先）。⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑・機能欠陥でない）。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**を確認。**既存 doc-debt（未変更）**: `fetchmin/cookie.rs:536` nonminimal_bool／`shell-host/main.rs`（キーボードハンドラ collapsible_match・本 closure で行番号シフト）／`httpmin/tests.rs` manual_repeat_n・bool_assert／`hal-host/net.rs` spawn_server type_complexity(test)／`layout`/`style`/`engine` の既存複数。いずれも触っていない。
- **honest scope（本 closure）**: 任意値 Set 編集・POST/フォーム・共有インテント/クリップボード・Referer 実送・再送結果の描画・cross-subdomain 自動適用は範囲外。**Android の about:network/再送 UI と enforce 配線は後続**（roadmap/06 §8 前提）。
- **architecture 昇格予約**: `initial_spec` 契約／fetchmin `fetch_spec`／HostNet inherent 再送 → `architecture/02`（Net/HTTP 状態層）／`about:request` 傍受・再送 UI → `architecture/00`（shell 診断/ポリシー面）へ検証後に吸収。closure `request-spec-forward` は GLOSSARY へ追記済。

## 6. 作業教訓（本セッション）

- **privacy 制御は「劣化を観測可能に」でも塞げる（enforce が高コストなら開示）**: strip 再送の redirect 再付与を、完全に防ぐ（egress guard 導通＝設計簡潔性とトレードオフ）でなく **UI 警告で開示**して silently ineffective を回避。ただし開示は暫定・follow-up で enforce へ格上げと明記。cookie-policy Major-1「キーの権威を 1 つに」・net-inspector「判定の権威を持つ層で確定」と同族＝**ユーザーに誤った安心を与えない**。
- **additive オプション 1 つで再送機構が trait 波及なく載る**: `FetchOptions.initial_spec`（hop0 override・None で既定不変）を挟むだけで、httpmin の redirect/cookie/response 機構をそのまま再利用しつつ「呼び手指定 spec の送出」を実現。egress（redirect を止めて差し戻す＝Copy シグナル要）と違い、cookie 同様 trait 面ゼロ変更で 3 crate＋additive 完結。
- **link-only UI の編集は drop/strip が天井**: text 入力を持たない about: 機構では任意値注入面が構造的に無い（＝副次的に安全）。編集の主目的（tracking cookie/param の除去）はリンクで表現でき、任意値編集は text 入力を持つ層（Android）へ分界するのが honest。
