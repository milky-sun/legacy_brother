# handoff — internal-pages-shared ＋ android-diagnostics（Android の診断/操作ページ・実機検証済）2026-08-29

> **現在の入口**。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝[`2026-08-29_handoff_egress_consent_android.md`](2026-08-29_handoff_egress_consent_android.md)（§1-6 自己完結）。
> **実機接続中**＝**KYV43**（京セラ/au・Android 7.1.2・**API25**・arm64-v8a〔armeabi-v7a 互換〕）・serial `179609313184`。
> ⚠️ **user 確定（2026-08-29）**: **Android 4 機体は調達できなかった。手元の最低は Android 6（API23）**。∴ 下限 API19 の担保は「API19 clang ビルド＋bionic シンボル照合」のみで、**実機検証は API25 が下限**（正典＝[`roadmap/02` 冒頭](../design/roadmap/02_android_port.md)）。

## 0. このセッションの成果（2 closure）

| closure | commit | 一言 |
|---|---|---|
| `internal-pages-shared` | `19bee26` | `about:network`／`about:cookies` の生成と決定リンクの解釈・適用を `pagemin` へ移設（host 完結・挙動保存を機械的に立証） |
| `android-diagnostics` | `1110678` ほか | Android で `about:network`（通信ログ＋再送）と `about:cookies`（per-host cookie 可否）を出す。**実機 11 項目検証済** |

`cargo test --workspace`（`--test-threads=1`）**521 緑**（セッション開始時 496）。APK ビルド成功・**本セッション由来 clippy ゼロ**。

## 1. `internal-pages-shared`（前段・host 完結）

**やったこと**: `shell-host/main.rs` にあった `network_page`／`cookies_page`／`ResendKind`＋`parse_resend`／
`cookie_policy_label`／`merge_policy_hosts` を `pagemin` へ移し、**ページ 1 つにつき 1 モジュール**
（`egress`／`network`／`cookies`）へ整理した。各モジュールが **URL 定数・HTML 生成・決定リンクのパース**を
一緒に持つ（生成と解釈が離れると片方だけ変わって silently ineffective になる）。
新規に切り出したもの＝`apply_resend`（再送編集の適用）・`parse_cookie_decision`・`policy_host`
（URL→操作キー）・`COOKIE_POLICY_CHOICES`・4 つの URL/prefix 定数。

**挙動保存の立証**（DEVELOPMENT §5.5）: 移設 5 関数を関数単位 diff で突合し、宣言した意図的変更
（可視性・型パス・prefix 定数化）を逆正規化して**残差ゼロ**。唯一の非機械的変更である
「cookie 決定リンクをリテラル列挙から `CookiePolicy::token()` ループへ」は、**移設前のリテラル出力との
byte 同一**をテストで固定した（`policy_link_row_is_byte_identical_to_literal_form`）。

## 2. `android-diagnostics`（as-built）

正典＝[`implement/36`](../implement/36_android_diagnostics_plan.md)（設計判断・検証計画・実機結果）。要点だけ:

- **`AndroidNet`** に host と対称な読み口＝`request_log()`／`cookie_views()`／`cookie_policy_list()`／
  `set_cookie_policy()`（**永続まで**）／`fetch_spec()`。`hal::Net` trait は無改変（inherent＋`SessionNet` 転送）。
  ログ上限は **host 256／Android 64** と**意図的に別値**（OS 依存の資源予算であって「壊れ方」ではない＝
  共有 crate で縛らない。両側の const に逆参照コメント）。logcat 出力は据え置き（観測窓が違う）。
- **`Session`**: `navigate_inner` の先頭で内部ページ分岐＝**net を経由しない**（`about:network` が自分自身を
  ログ汚染しない・gate も arm しない・`refresh_manifest` は必ず呼ぶ）。`about:cookie/`・`about:request/` の
  傍受は **pending クリアの後**（pending を必要とするのは同意決定の枝ただ 1 つ、を不変条件にする）。
  訪問 top-level host を in-memory で憶えて cookie マネージャの操作対象にする（上限 32・永続しない）。
- **Java は入口ボタン 2 つだけ**（`LoadingPanel` に「通信ログ」「Cookie 設定」・`Host.onOpenPage`）。
  **表は Java で書かない**＝`pagemin` のページを両 shell が描く。
- **roadmap/22 §2・§7.3 の「タブ」からの意図的逸脱**（タブ化は表の二重実装＝host と drift する）。両節を更新済。

## 3. 独立レビューが効いた点

**設計レビュー＝REQUEST_CHANGES**（Major 4・Minor 7・Nit 3）。最重要 **MA-1** は
「**同意ページ表示中にパネル経由で内部ページへ抜けると履歴から 1 ページ消え、BACK でアプリが終了する**」
という実在の遷移。従来の `onNavigated` は `wasGate ? gatePush : push` で**同意ページ中の着地をすべて**
gate 由来とみなしていたため、新設した入口がその穴を踏む。

**回収＝`gatePush` を着地側でなく発火側で消費する**（[`implement/36 §1.7`](../implement/36_android_diagnostics_plan.md)）:
`onLink` が同意ページ上のリンク（＝決定リンク＝中断中ナビの再開）に `gatePush` を引き継がせ、
`onNavigated` は**常にこのナビ自身の push 性**で積む。入口が増えても自動で正しく、
**再 gate 時に push 性が失われる先行 closure の潜在バグも同時に解消**した。

他の Major＝MA-2「`impl SessionNet for AndroidNet` の**転送そのもの**が無テスト」（trait 既定が
「空／`Err(Io)`」＝silently ineffective に倒れるので、inherent を呼ぶテストでは 1 行削除が全緑で通る）・
MA-3「Android の再送経路が Session 層で無テスト」・MA-4「cookie policy 永続のテストが計画に無い」。
Minor では「§1.4 の根拠が事実誤認（Android に永続層は**在る**。持たない理由は別）」「roadmap/22 は
§7.3 だけでなく **§2 が SoT**」「`about:network` は cookie 値と curl を平文表示する（`about:cookies` の
秘匿方針と非対称）」などを回収した。

### 3.1 コードレビューも REQUEST_CHANGES（Major 2）

- **MA-1（実機で再現）**: §1.7 の修正には**穴が残っていた**。同意ページ表示中の**回転・HOME 復帰**は
  `rerender` → `CODE_EGRESS_BLOCKED` で `onNavigated` に再入し、そこでは `pendingPush` が消費済みで
  `push=false`。∴ 無条件の `setGatePush(push)` が退避値を潰し、**§1.7 が塞いだのと同じ「1 ページ消える」**が
  回転を挟むと起きる。回収＝`onNavigated` 冒頭で `boolean fromNavigation = navInFlight;` を取り、
  **ナビ由来のときだけ** `setGatePush`（`rerender` は `loadUrl` を通らないので `navInFlight` を立てない）。
- **MA-2（実測）**: 「回収した」と宣言していた転送テストは `arm_egress_gate` を**呼ぶだけ**で効果を見て
  おらず、**egress 4 転送を丸ごと削除しても 79 本すべて緑**だった。壊れると Android の対話 egress gate が
  **常時 silent strip へ無音で回帰**する。回収＝`session_net_egress_forwarding_has_effect`（gate が実際に
  停止し spec が回収でき、`once`／`AlwaysAllow` で通ることまで assert）。
- Minor＝`net.rs` モジュール doc が「egress は常に非対話」と嘘のまま（先行 closure の取りこぼし）／
  内部ページ着地の `egress_shown=false` が無テスト／`fetch_spec` の `cap_log` が無テスト／
  移設で pagemin 側の assert が 3 件弱まっていた（挙動保存自体は独立に byte オラクルで再検証され成立）。

**教訓**: **戻り値の無い転送は「呼べた」では締まらない**。`request_log`（戻り値あり）の削除は落ちるのに、
`arm_egress_gate`（no-op 既定）の削除は落ちなかった。転送テストは**効果**まで assert する。

## 4. 実機検証（KYV43・11 項目・すべて ✅）

詳細は [`implement/36 §6`](../implement/36_android_diagnostics_plan.md)。判定は**サーバ側のリクエストログ**で行った
（画面だけ見ても「本当に wire が変わったか」は分からない）。

- 「cookie 無しで再送」→ **サーバ受信が `Cookie=None`**／「拒否」→ 再訪で `NO-COOKIE`／force-stop 跨ぎで永続。
- 内部ページを開いても**サーバのリクエスト数が増えない**（観測が観測対象を変えない）。
- **§1.7 の回帰**を `/flaky`（1 回目 200・2 回目以降 cross-site 追跡 redirect）で作った——
  gate した URL は `currentUrl` にならないので、「BACK で戻った先が gate する」状況は
  **一度は着地する endpoint** が無いと作れない。
- **修正の判別力も実測**: §1.7 の Java 変更だけを revert した APK では BACK が `/echo` を飛ばして
  `/page` を表示した（＝設計レビュー MA-1 を実機で再現）。
- **コードレビュー MA-1 の回帰（項目 11）は「回転を挟む」ことが本質**。同じ手順でも回転が無ければ
  通ってしまう＝項目 10 だけでは捕まえられなかった。

## 5. 次のおすすめ順

1. **Android shell 永続（ブックマーク・履歴・resource policy）** — `hal::Storage` スロットは埋まったが
   Java 側 reader が無い。⚠️`shell-host/src/resource_policy.rs`（370 行＋serde_json）を Java へ
   再実装しない＝**no_std core へ昇格＋狭い JNI 操作**が根本。履歴が永続すれば `about:cookies` の
   操作 host も host shell と同じ母集合になる（[`implement/36 §1.4`](../implement/36_android_diagnostics_plan.md)）。
2. **architecture 昇格**（roadmap/24 は実3・昇格予約が発火可能。roadmap/06・21・22・23 も検証済部分がある）。
   人間 ratify 待ちの束を一度に片付ける closure。
3. **host follow-up**: net-inspector の後続 hop spec ログ化（strip の実データ表示）／same-site 再付与の
   enforce／内部ページの `#` アンカー（[`roadmap/24 §5`](../design/roadmap/24_internal_pages.md)）／
   内部ページを履歴に積まない（置き換え）検討（[`implement/36 §5-1`](../implement/36_android_diagnostics_plan.md)）。
4. **C ビューポート描画**（大物・設計から）／POST・Referer（trait 変更＝engine 波及）。

## 6. ⚠️doc-debt / 既知

- **本セッション由来の clippy ゼロ**。**残る既存 doc-debt**: `hal-android/net.rs` の `iter_cloned_collect`・
  `session.rs` の `video_rect_px` 未使用／`fetchmin/cookie.rs` nonminimal_bool／`shell-host/main.rs`
  collapsible_match／`httpmin/tests.rs` manual_repeat_n・bool_assert／`hal-host/net.rs` type_complexity(test)／
  `layout`/`style`/`engine` の既存複数。
- **honest scope（`android-diagnostics`）**＝[`implement/36 §4`](../implement/36_android_diagnostics_plan.md):
  Android の履歴・ブックマーク永続は無い（訪問 host はプロセス内のみ）／`about:home`・`about:bookmarks`・
  `about:history` は Android に出さない／**両 shell で一覧の母集合が違う**（操作 host・ログの深さ）／
  **`about:network` は送出 cookie の値と curl を平文表示する**（`about:cookies` の秘匿方針と非対称・host から継承）／
  内部ページが戻るスタックに積まれる（host とパリティ）。
- ⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で
  失敗（`--test-threads=1` は常緑）。
- 検証サーバ（`/set`・`/echo`・`/page`・`/track`→`/land`・**`/flaky`**・`/log`）はセッション scratchpad にのみ置いた。
  再現手順は [`implement/36 §6`](../implement/36_android_diagnostics_plan.md)。

## 7. 作業教訓（本セッション）

- **共有 crate は「綴り」だけでなく「解釈と適用」まで一緒に置く**: `pagemin` に `parse_resend` だけ置いて
  `apply_resend` を各 shell に残すと、「片方だけ範囲ガードを外す」が起こる。**生成・解釈・適用を同じ
  モジュールに揃える**と、片方だけ変える改修が物理的に目に入る。
- **共有すべきは「正しさ」であって「資源予算」ではない**: ログ上限を共有 crate に 1 つ置きたくなるが、
  RAM 予算は OS 依存の量。DEVELOPMENT §4.1 の「壊れ方が OS に依らないなら共有 crate へ」は**述語**の話。
  別値にするなら**両側の const に逆参照コメント**を入れて「統一しよう」を防ぐ（次の作者への注記が対策）。
- **入口を増やす変更は、既存の「特別扱い」を必ず踏む**: `wasGate ? gatePush : push` は「同意ページ中の
  着地は決定由来しかない」という**当時は真だった前提**に立っていた。入口を 1 つ足すと前提が崩れる。
  → **状態を着地側で解釈せず、発火側で確定して渡す**形にすると、入口が増えても壊れない。
- **回帰試験は「作れる状況」から設計する**: 「BACK で戻った先が gate する」は、gate した URL が
  `currentUrl` にならない以上、**一度は着地してから性質が変わる endpoint** が無いと作れない。
  検証サーバ側に `/flaky` を足すのが正解で、アプリ側を弄って再現するのは試験の意味を壊す。
- **修正が no-op でないことを実機で示す**: 修正版が通っただけでは「元から通っていた」可能性が残る。
  変更だけを revert した APK で**同じ手順が落ちる**ことを確認して初めて、試験に判別力があると言える
  （ホスト側のミューテーション自己点検と同じ発想を実機へ持ち込む）。
- **戻り値の無い転送は「呼べた」では締まらない**: `request_log`（戻り値あり）の転送を削ると落ちるのに、
  `arm_egress_gate`（既定 no-op）の転送は削っても全緑だった。**既定が silently ineffective に倒れる
  trait メソッドは、効果まで assert しないとテストが存在しないのと同じ**。
- **穴を塞いだ形が、別の入口で同じ穴を作っていないか**: §1.7 は「入口が増えても正しい」形にしたが、
  `rerender` という**ナビでない通知**が同じ枝に再入することを見落としていた。「入口」を数えるとき、
  ユーザー操作だけでなく**システム由来の再入**（回転・復帰）も入口として数える。
- **判定はサーバ側のログで取る**: 「cookie を外して再送」が効いたかは画面では分からない。
  **受信側が何を受けたか**を出すエンドポイント（`/echo`）を用意すると、UI の見た目と enforce の実態を
  切り分けられる。
