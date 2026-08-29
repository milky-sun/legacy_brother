# handoff — android-http-state ＋ egress-consent-android（Android の HTTP 状態層と egress 同意・実機検証済）2026-08-29

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝[`2026-08-29_handoff_android_http_state.md`](2026-08-29_handoff_android_http_state.md)（本セッション前半の closure・§1-6 自己完結）。
> **実機接続中**＝**KYV43**（京セラ/au・Android 7.1.2・**API25**・arm64-v8a〔armeabi-v7a 互換〕）・serial `179609313184`。
> ⚠️ **user 確定（2026-08-29）**: **Android 4 機体は調達できなかった。手元の最低は Android 6（API23）**。∴ 下限 API19 の担保は「API19 clang ビルド＋bionic シンボル照合」のみで、**実機検証は API25 が下限**（正典＝[`roadmap/02` 冒頭](../design/roadmap/02_android_port.md)）。

## 0. このセッションの成果（2 closure・どちらも実機検証済）

| closure | commit | 一言 |
|---|---|---|
| `android-http-state` | `b211ea0` `c738fac` `1ccba7f` `960dda5` `a2e9ba9` | Android を fetchmin 経路へ（Cookie/キャッシュ/egress/永続層）。詳細は[前 handoff](2026-08-29_handoff_android_http_state.md) |
| `egress-consent-android` | `39e2856` `1d6138d` `3906604` `c14c926` `cd37cef` `ee5fda4` `1ae6060` `890622a` `5f60c88` `0eb62c7` | Android の egress 同意（top-level 対話 gate）＋**内部ページのリンクが消える欠陥の修理** |

`cargo test --workspace`（`--test-threads=1`）**496 緑**（セッション開始時 442）。armv7/API19 クロスビルド・署名済み APK・**本セッション由来 clippy ゼロ**（既存ブロッカー 1 件は解消）。

## 1. `egress-consent-android` で何をしたか（as-built）

**問題**: `android-http-state` は Android の egress を「常時非対話 silent strip」に固定していた（同意 UI が無いため）。リンク短縮・クリック計測経由の cross-site redirect で**セッション cookie が黙って落ち、回避手段が無い**（[`roadmap/21 §5`](../design/roadmap/21_site_policy.md) に platform 逸脱として起票済みだった）。

**着手前の実測でより深い欠陥を発見**（[`roadmap/24`](../design/roadmap/24_internal_pages.md) に起票）:
`urlmin::Url::parse` は `://` を要求するため `about:egress` は基底としてパース不能 → engine の link 収集が基底 `None` → `resolve_href` が `Url::parse(href)` しか試さない → `make_link` が**リンクごと落とす**。∴ **host の内部ページの決定リンクは元からクリック不能**だった（`about:egress` の 5 択・`about:network` の再送・`about:cookies` の per-host 可否）。到達手段はアドレスバー直打ちのみで、tap しか入力手段が無い Android では同意 UI が原理的に成立しない。

**as-built**:

- **engine（`3906604`）**: `make_link` の navigate 枝に「**基底がパース不能 かつ href が `about:` 前置**なら verbatim に通す」フォールバック。`about:` 限定なのは architecture/01 の「辿るのは http/https/file のみ」契約を壊さないため。`resolve_href` は無改変＝画像・動画の解決は挙動不変。これで **host の 3 ページのリンクも同時に生き返った**。
- **`crates/pagemin`（新 crate・no_std）**: 内部ページの HTML と決定リンクの解釈を 1 箇所へ。`egress_consent_page`・`source_label`・`error_page_html(url,msg,hint)`・`EGRESS_PREFIX`/`EGRESS_PAGE_URL`・`EgressDecision::parse_suffix`（未知は Cancel）・`HINT_DESKTOP`/`HINT_TOUCH`。**両 shell が同じページを描く**。
- **hal-android**: `AndroidNet` に URL アンカー方式の gate（`arm_egress_gate`／`take_pending_request`／`set_egress_once`／`set_egress_policy`＝**永続まで**）。`interactive` の決定と `once` のリセットは `AndroidNet::fetch`（唯一の choke point）。`Session` は `egress_shown`／`pending_top`／`pending_host` を持ち、`navigate`（外部起点＝傍受＋pending クリア）と `navigate_inner`（決定後の再ナビ＝クリアしない）に分割。**`rerender` も同意ページ表示中は `CODE_EGRESS_BLOCKED`**（回転で Java が currentUrl を塗り潰すのを防ぐ）。cancel と「揃わない」決定は `CODE_EGRESS_CANCELLED`（-12）。
- **Java（新規 UI ゼロ）**: 履歴 push を **`onNavigated` へ遅延**（gate で着地しなかったナビが幽霊エントリを残さない）。`pendingPush`/`savedScrollY`/`egressShown`/`restoreScroll`/`gatePush` は **BrowserApp（Application scope）**。code 分岐＝BLOCKED は URL 反映も push もせず false→true 遷移でだけ scrollY 退避、CANCELLED は gate 前 URL を push 無しで再取得し `scrollTo` で復元。BACK は同意ページで cancel と同義。

## 2. 実機検証（KYV43・12 項目）

gate 停止＋開示／**5 択がタップできる**／このまま行く（Cookie 付き到達）／外して行く（Cookie・`utm_source` 落ち）／やめる（gate 前ページ・再取得は `disp=cache-hit`）／常に許可（**force-stop 跨ぎで永続**）／同意ページで BACK＝やめる（さらに BACK で 1 つ前）／回転（再レイアウト＋回転後の cancel）／アドレスバーが gate 前 URL のまま／**再 gate**（2 段 chain で `once` 消費後に再停止）／**スクロール復元＝スクショが byte 同一**／履歴が 1 ナビ 1 エントリ。詳細は [`implement/35 §7.1`](../implement/35_egress_consent_android_plan.md)。

**実機でしか出なかった欠陥 2 件**（[`implement/35 §7.2`](../implement/35_egress_consent_android_plan.md)）: ①arm 解除が pending spec も消していて**同意ページが「確認対象がありません」＝決定リンク 0 本**（ホストテストは mock が常に spec を返していて取り逃がした）②回転でアドレスバーが `INITIAL_URL` に戻る。

## 3. 独立レビュー

- **設計レビュー 5 ラウンド**（すべて REQUEST_CHANGES→反映）。機構が毎回単純になった＝①リンクが消える欠陥の発見と修理方針 ②`prev`（Document 退避）廃止＝cancel は再取得（architecture/01 §8 の Android 契約と整合） ③履歴 push の遅延 ④scroll 退避点の是正 ⑤`egress_shown` を Session に置き `rerender` も BLOCKED を返す。
- **コードレビュー**＝**APPROVE with minor**→全件回収（`5f60c88`）。最重要 **MA-1＝`AndroidNet` の egress 配線が完全に無テスト**（機能を丸ごと殺す 3 ミューテーションが全緑のまま通った）→ 実 loopback の E2E テスト 3 本を追加し 3 件とも落ちることを実測。

## 4. 次のおすすめ順

1. **Android の診断/操作ページ（`about:network`・`about:cookies`）** — `pagemin` に `network_page`/`cookies_page` を移せば **Android は傍受を足すだけ**で出せる（engine 修理でリンクも押せる）。host 側の再送リンク・cookie 操作リンクも今回のエンジン修理で**押せるようになった**ので、まず host で dogfood してから Android へ。net ログの保持（現状 logcat 1 行）を格上げする reader がここで生まれる。
2. **Android shell 永続（ブックマーク・履歴・resource policy）** — `hal::Storage` スロットは埋まったが Java 側 reader が無い。⚠️`shell-host/src/resource_policy.rs`（370 行＋serde_json）を Java へ再実装しない＝**no_std core へ昇格＋狭い JNI 操作**（`setImageMode`/`isBlacklisted`）が根本。
3. **host follow-up**: net-inspector の後続 hop spec ログ化（strip の実データ表示）／same-site 再付与の enforce／内部ページの `#` アンカー（[`roadmap/24 §5`](../design/roadmap/24_internal_pages.md) の残余）／`navInFlight` の Application scope 化。
4. **C ビューポート描画**（大物・設計から）／POST・Referer（trait 変更＝engine 波及）。

## 5. ⚠️doc-debt / 既知

- **本セッション由来の clippy ゼロ**。**解消した既存ブロッカー**＝`hal-android` のテスト target が `E0716` で clippy から compile 不能だった。**残る既存 doc-debt**: `hal-android/net.rs` の `iter_cloned_collect`・`session.rs` の `video_rect_px` 未使用／`fetchmin/cookie.rs` nonminimal_bool／`shell-host/main.rs` collapsible_match／`httpmin/tests.rs` manual_repeat_n・bool_assert／`hal-host/net.rs` type_complexity(test)／`layout`/`style`/`engine` の既存複数。
- **honest scope（`egress-consent-android`）**: Android の `about:network`/`about:cookies` は未対応／cookie/resource policy の操作 UI は無い／`EgressPolicy` を `Prompt` へ戻す UI は host にも無い／**cancel で動画の再生状態は戻らない**（gate 時点で overlay が破壊的 rebuild される）／内部ページの `#` アンカーは依然落ちる。
- **architecture 昇格の準備**: roadmap/06 は **実3**、roadmap/24 も **実3**（昇格予約＝architecture/01 のリンク契約＋「辿るのは http/https/file のみ」条項の例外明記・architecture/00 の crate 一覧へ `fetchmin`/`storemin`/`pagemin`）。人間 ratify 待ち。
- 検証サーバ（`/set`・`/echo`・`/cached`・`/track`→`/land`・`/track2`→`/track3`→`/land`）はセッション scratchpad にのみ置いた。再現手順は [`implement/35 §4`](../implement/35_egress_consent_android_plan.md)。

## 6. 作業教訓（本セッション後半）

- **「押せる」と「描ける」は別**: 3 closure が「UI 導線あり」と称していたページのリンクは、engine のリンク解決契約の穴で**すべて消えていた**。ページ生成のテストは通っていたが、**render して hit テストする**テストが無かった。UI を主張するなら「押せる」を固定するテストを置く。
- **修理は「トラップを残さない側」を選ぶ**: 綴りを変える案（core 改変ゼロ）より engine 側の契約修正を採った。理由は「pagemin を経由しない将来の内部ページにも効く＝engine の契約として明文化できる」こと。**次の作者が同じ穴に落ちる修理は根本対策でない**。
- **状態は「事実の在処」に置く**: 「同意ページ表示中か」は文書の事実なので Java に複製せず `Session` に置き、`rerender` の戻りコードに載せた。∴ Activity が回転で作り直されても Java 側は**自動的に復元**される（複製した状態は必ずずれる）。
- **危険を導入したら回復手段を同じ closure に**（前半の cache↔reload と同型）: 対話 gate は「進めなくなる」危険を持つので、cancel が必ず脱出できること（初回 gate でも `INITIAL_URL` へ）を設計に入れた。
- **mock は「実装と同じ意味論」まで模す**: `take_pending_request` が常に Some を返す mock は、実機で見つけた欠陥（arm 解除が pending を消す）を**構造的に検知できない**。さらに**テストの呼び出し順序も実フローに合わせる**必要があった（fetch→arm 解除→spec 回収）。
- **配線そのものを通すテストが無いと、機能は丸ごと死んでも全緑**: `AndroidNet::fetch`/`arm_egress_gate` を通るテストが無く、「`interactive` を false 固定」「`once` を消さない」が全緑で通った。**connector を内製する型は実 loopback で端から端まで通す**（host が `HostNet` でやっている流儀）。
