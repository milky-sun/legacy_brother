# handoff — request-spec-forward-enforce（cross-site 再付与を enforce＋DropParamAt・host 完結）2026-07-23

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝`2026-07-23_handoff_request_spec_forward.md`（request-spec-forward 完遂）。
> user 方針＝**「実機なし、設計実装可能の限り進む」**・本セッション指示＝**「おすすめ順で」**。∴ 前 handoff §4 の①policy-store-android・②Android enforce 配線（実機要）を保留し、host 完結の最上位＝③ request-spec-forward follow-up を実施。

## 0. このセッションの成果（1 closure・full-cycle・host 検証済）

closure **`request-spec-forward-enforce`**（request-spec-forward follow-up (1)(2)＝roadmap/23 §7.4）を、計画→独立設計レビュー（APPROVE with minor→Major＋Minor 3＋Nit 3 回収）→実装→独立コードレビュー（APPROVE・Blocker/Major/Minor 0・Nit 1 回収）→commit までフルサイクルで完遂。

| commit | 内容 |
|---|---|
| `1074793` | feat: 4 crate host 実装（httpmin spec.rs additive／fetchmin／hal-host／shell）|
| `7299a56` | doc/implement: 実装計画（implement/33）＋設計/コードレビュー回収 |
| `<この後>` | doc/memory: 完遂反映（GLOSSARY・roadmap/23 §7.4・handoff・MEMORY）|

`cargo test --workspace`（`--test-threads=1`）**442 緑**（+7＝fetchmin 4・httpmin spec 2・hal-host net E2E 1）。**engine/hal trait/hal-android 差分ゼロ**（`git diff` 空＝鉄律実証）。httpmin 差分は `spec.rs`＋`spec/tests.rs` のみで **fetch/redirect 経路無改変**。本 closure 由来 clippy ゼロ。

## 1. 何を作ったか（as-built）

`request-spec-forward` の設計レビュー Major-1（strip 再送しても redirect 後続 hop は build_spec に戻り jar cookie/param が再付与され得る＝silently ineffective・暫定で UI 警告開示）を、**cross-site について実 enforce へ格上げ**＋重複キーの位置指定削除。

- **fetchmin**（`lib.rs`）: `fetch_spec(store,jar,connector,now,spec,log,egress)` に `egress: Option<&mut EgressGuard>` を追加し `FetchOptions.egress = egress.map(|g| g as &mut dyn EgressHook)` へ配線。hop0 は `initial_spec` verbatim（classify 対象外）・hop1+ の cross-site 追跡が classify に掛かる。`Err` アームに「`interactive=false` ゆえ `EgressBlocked` 到達不能」注記。
- **hal-host**（`net.rs`）: `HostNet::fetch_spec`（**inherent 署名不変**＝`fetch_spec(&self, spec)`）内で `self.egress.borrow_mut().interactive = false` を毎回設定して guard を渡す。`once` は触れない（fetch 側がリセット・再送は温存が正・doc 明記＝コードレビュー Nit-1）。
- **httpmin**（`spec.rs`）: `Edit::DropParamAt(usize)` 追加＝位置指定削除（重複キー片側・`index < len` のみ `remove`＋`edited=true`・範囲外は raw verbatim 温存の安全 no-op）。fetch/redirect 経路は無改変。
- **shell-host**（`main.rs`）: `ResendKind::DropParam`→`DropParamAt` 改名・`handle_resend` を `Edit::DropParamAt(p)` 直渡しに（**caller 範囲ガード `p < params().len()` 温存**＝範囲外は「再送しない」であって「無編集で再送」ではない＝コードレビュー Minor-3）。`network_page` の redirect 開示 note を実態へ更新。

## 2. 設計上の判断（要 ratify＝独立設計レビュー APPROVE 済）

1. **再送は `interactive=false`（サブリソース扱い）で egress を通す**: `policy::classify` は cross-site＋(cookie∨tracking) を `interactive=true`→`Stop`／`false`→`Strip{drop_cookie,rewritten_query}` に落とす。再送は arm された top-level ナビでない＝`false` が正しく、**cross-site 追跡 hop の cookie/tracking を silent strip**（Major-1 の cross-site leak を enforce）。`Stop` 不発ゆえ `EgressBlocked`→`take_pending_request` の**再入 gate フロー不要**（`handle_resend` が結果を捨てる現状のまま安全）。
2. **⚠️ same-site 再付与は据え置き（honest 開示）**: egress モデルは same-site 遷移を良性として `Auto`＝strip 再送でも same-site redirect 先へ jar cookie が再付与される。egress-consent の設計境界（追跡＝cross-site のみ enforce）と一貫し privacy 主脅威（cross-site tracking）は塞がる。→ network_page 警告で開示。
3. **⚠️ 開示 note の hedge（設計レビュー Major）**: network_page は redirect 先 host の `EgressPolicy` を持たない。宛先を `AlwaysAllow` にすれば `classify` は `Auto`＝cookie 抑止されない。∴ note を「cross-site 追跡は**原則** egress guard が抑止〔**AlwaysAllow 指定先は除く**〕／same-site は cookie 再付与」＝**宛先非依存で真になる文言**にし、断定して誤った安心を与える退行を防ぐ（policy を network_page へ渡さず開示で塞ぐ＝Major-1 と同じ原則）。
4. **host は drop/strip＋位置指定 drop に限定**: 任意値 Set 編集は text 入力を要し Android パネル依存（前 closure と同じ分界）。`DropParamAt` は link-only UI（絶対 index pidx）で表現でき privacy の主目的（重複トラッキング param の片側除去）を満たす。

## 3. 独立レビュー（2 段）

- **設計レビュー**（計画 implement/33）＝**APPROVE with minor**。Major（note が AlwaysAllow 先で虚偽）→ hedge 文言で回収。Minor-1（既存 4 呼出に `None` 追記必須）／Minor-2（tracking param strip テスト欠落）／Minor-3（caller 範囲ガード温存必須）→ 計画反映。Nit（baseline 435 実測・`EgressBlocked` 到達不能注記・`DropParamAt` 改名）→ 回収。
- **コードレビュー**（実装 feat `1074793`）＝**APPROVE**（Blocker/Major/Minor **0**・Nit 3）。全観点を実コードで裏取り（engine/hal/hal-android 差分空／httpmin fetch 経路無改変／`fetch_spec` blast radius は唯一の呼び手／enforce 正当〔hop0 verbatim・hop1+ strip・Stop 不発〕／bleed なし〔両経路が毎回 interactive 再設定〕／once 温存正当／borrow 非衝突／`egress=None` byte 同一／DropParamAt caller ガード温存／hedge honest／E2E は旧 `egress=None` なら落ちる退行検知）。**Nit-1**（once 非対称の doc）→ 回収済。**Nit-2**（`interactive=true` 誤配線の latent＝`debug_assert`）／**Nit-3**（bleed 回帰テスト）→ **据え置き**（follow-up 候補）。

## 4. 次のおすすめ順

1. **`policy-store-android`（実機・前々 handoff §4 ①）** — 実機接続後の最有力。⚠️実機要ゆえ user 方針下では保留継続。
2. **Android の cookie/egress/Network enforce 配線**（roadmap/06 §8） — hal-android を fetchmin 経由に（現状 `httpmin::fetch` 直呼び＝cookie/cache/egress/policy/再送/本 closure の enforce を通らない）。⚠️大物・実機検証込み。**各 closure の Android UI（about:network/about:cookies overlay・再送/エクスポート共有インテント）はこの後**。
3. **request-spec-forward の残 follow-up（host）**: (3) redirect 後続 hop の spec もログに残す（`RequestRecord` 多 hop 化＝net-inspector v1 制約解消・enforce の効果を警告でなく実データで見せる）／same-site 再付与の enforce（egress モデル拡張＝設計判断要）／`Edit::DropParamAt` の `debug_assert`（コード Nit-2）・resend→armed fetch の bleed 回帰テスト（Nit-3）。
4. **C ビューポート単位描画**（大物・設計から）／request-spec の POST・Referer 実送（roadmap/06 §6 フォーム＋hal::Net trait 変更＝engine 波及の大物）／doc-debt（architecture/02 の旧 ureq 記述回収・TestProfile の env 依存排除〔既知フレーク緩和〕・既存 clippy）。

⚠️user 方針＝**「実機なし、設計実装可能の限り進む」**（∴ ①②は保留・host 完結 closure を優先）。⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑・機能欠陥でない）。

## 5. ⚠️doc-debt / 既知

- **本 closure 由来の clippy ゼロ**を確認。**既存 doc-debt（未変更）**: `fetchmin/cookie.rs:536` nonminimal_bool／`shell-host/main.rs:1687` collapsible_match（キーボードハンドラ・本 closure で行番号シフト）／`httpmin/tests.rs` manual_repeat_n・bool_assert／`hal-host/net.rs` spawn_server type_complexity(test)／`layout`/`style`/`engine` の既存複数。いずれも触っていない。
- **honest scope（本 closure）**: **same-site cookie 再付与は据え置き**（egress モデル対象外・警告で開示）。redirect 後続 hop の spec ログは first-hop のみ〔(3) 繰り延べ・警告で開示〕。任意値 Set 編集・POST/フォーム・共有インテント・Referer 実送・再送結果描画・cross-subdomain 自動適用は範囲外。**Android の再送 UI と enforce 配線は後続**（roadmap/06 §8 前提）。
- **architecture 昇格予約**: `fetch_spec` の egress 導通契約／`Edit::DropParamAt` → `architecture/02`（Net/HTTP 状態層）へ検証後吸収。closure `request-spec-forward-enforce` は GLOSSARY へ追記済。
- `docs/reference/uBlock-master`（＋`.DS_Store`）はセッション開始前から在る参照物・untracked・本作業と無関係（`.DS_Store` は gitignore 済み確認）。

## 6. 作業教訓（本セッション）

- **privacy の「開示」は「enforce」へ格上げできる（ただし enforce の scope を honest に）**: request-spec-forward の Major-1 暫定回収（UI 警告）を、既存 egress guard を `interactive=false` で fetch_spec に導通するだけで cross-site について実 enforce 化した。trait 波及ゼロ（cookie 同様 additive オプション 1 つ＝`fetch_spec` の `egress` 引数）。ただし same-site 再付与と AlwaysAllow 例外は enforce できない残余ゆえ、警告文を**宛先非依存で真になる hedge** に更新して「誤った安心」を回避（前 closure「ユーザーに誤った安心を与えない」の継続）。
- **enforce の scope を UI が知らないなら、断定でなく disjunction で開示する**: network_page は宛先 policy/遷移種別を持たない。「原則抑止〔例外は除く〕／残余は再付与」の disjunction は全 policy 分岐で真ゆえ silently ineffective を作らない（設計レビュー Major の回収形）。
- **安全 no-op と caller ガードは役割が別**: `Edit::DropParamAt(範囲外)` は spec 不変で返す安全 no-op だが、caller の範囲ガードを外すと「範囲外→無編集で丸ごと再送」になり privacy leak（ユーザーは param 除去を要求）。**no-op は「編集が起きない」・caller ガードは「再送そのものを抑止」**＝両方要る（コードレビュー Minor-3）。
