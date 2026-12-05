# handoff — shell-state-core ＋ android-shell-state（ブックマーク・履歴・リソースポリシーの共有と Android 永続）2026-08-29

> **旧入口**（現在の入口＝[`2026-12-05_handoff_conformance_viewport.md`](2026-12-05_handoff_conformance_viewport.md)）。実装フェーズ・夜間=無人/自律実行想定。前 handoff＝[`2026-08-29_handoff_android_diagnostics.md`](2026-08-29_handoff_android_diagnostics.md)（§1-6 自己完結）。
> 実機＝**KYV43**（京セラ/au・Android 7.1.2・**API25**・arm64-v8a〔armeabi-v7a 互換〕）・serial `179609313184`。
> ⚠️ **user 確定（2026-08-29）**: Android 4 機体は調達不可・手元最低は Android 6（API23）。∴ 下限 API19 の担保は「API19 clang ビルド＋bionic シンボル照合」のみ、**実機検証は API25 が下限**（正典＝[`roadmap/02` 冒頭](../design/roadmap/02_android_port.md)）。
> ⚠️ **セッション終盤に端末が USB から切断された**（無人のため再接続不可）。§5-1 が次の一手。

## 0. このセッションの成果（2 closure＋レビュー回収）

| closure | commit | 一言 |
|---|---|---|
| `shell-state-core` | `74a3aa5` | shell 永続状態（ブックマーク・履歴・リソースポリシー）を **no_std core crate `shellmin`** へ昇格（host 完結・直列化を JSON→行指向へ移行） |
| `android-shell-state` | `2b5f10a` | Android に永続を配線（内部ページ・決定リンク・狭い JNI トグル・**実機 8 項目検証済**） |
| （doc/memory） | `8855db1` | as-built・教訓 3 件を DEVELOPMENT へ正典化・GLOSSARY 更新 |
| （レビュー回収） | `7df55fc` | 独立コードレビュー REQUEST_CHANGES（Major 3）を全件回収 |

`cargo test --workspace`（`--test-threads=1`）**578 緑**（セッション開始時 521）。APK ビルド成功・本セッション由来の clippy ゼロ。

## 1. `shell-state-core`（前段・host 完結）

**やったこと**: `shell-host/src/resource_policy.rs`（370 行）・`Bookmark`／`HistoryRecord`／`HISTORY_CAP`／
`site_key`／`fetch_images_for` を新 crate **`shellmin`**（no_std＋alloc・依存＝urlmin/storemin/engine/hal）へ移設し、
ページ（`bookmarks_page`／`history_page`／`fmt_ts`）は `pagemin` へ。**Java へ再実装しない**のが目的
（判定・掃除・昇格提案は OS 依存の無い純粋計算で、2 実装に割ると必ず片方だけ直る）。

- **直列化を serde_json → 行指向テキスト（`v1` ヘッダ・寛容回復）へ**。理由＝共有する側（Android）が
  no_std／壊れ方を repo で 1 つに保つ（行の破損は当該行だけ skip）／APK に serde_json を持ち込まない。
- **escape は新設せず `fetchmin::cookie` の実装を `storemin::escape_field` へ昇格**（percent 方式・`\r` 込み）。
- **移行**（`shell-host/src/legacy_state.rs`・serde はここだけ）: **未移行＝キー不在**で判定／削除は
  `remove` でなく空 blob の put／読み戻し確認後に旧キー撤去／新キーが在れば毎起動で旧キー掃除
  （ただし**読める blob だけ**撤去＝壊れた blob は復旧余地として残す）。
- 挙動保存は**旧実装と新実装が同居する 1 commit で byte 同一を実測**してから旧実装を削除。

## 2. `android-shell-state`（後段・as-built）

正典＝[`implement/37`](../implement/37_shell_state_android_plan.md)（設計判断・回収表 2 つ・実機結果）。要点:

- `Session::new` に `Box<dyn hal::Storage>`＋`Box<dyn hal::Clock>`（`AndroidClock` は既存 `libc::time` を
  ms 化＝**新しい bionic シンボルを増やさない**）。テストは no-op 既定を作らず明示 fake。
- **記録点＝新しい訪問だけ**。`navigate`／`navigate_restore`（BACK・復帰）／`navigate_reload`（⟳）／
  内部再ナビを分け、記録可否は **push 性を知っている発火側（Java）で確定**して渡す。
  加えて `shellmin::HistoryLog::record` が**連続同一 URL を畳む**。
- 内部ページ `about:bookmarks`／`about:history`＋確認ページ `about:history-clear`、決定リンク
  `about:bookmark/add`・`about:bookmark/remove/<idx>`・`about:history/clear` を**両 shell**で傍受。
  ⚠️ **確認ページを決定 prefix の下に置かない**（自己再ナビで無限再帰＝実装中に stack overflow で検出）。
- 画像ポリシーは着地時に `apply_image_policy`（blacklist 尊重）、トグルは**狭い JNI 操作 2 つ**。
- `about:cookies` の操作 host が**永続履歴由来**になり、両 shell で母集合が揃った（表示予算 32 は別 const）。
- Java の追加は**入口 4 つだけ**（このページを追加／ブックマーク／履歴／常に画像取得）。

## 3. レビューが効いた点

**設計レビュー＝REQUEST_CHANGES**（Blocker 1・Major 5）。最重要は **Blocker＝「Android にブックマークを
追加する入口が無い」**（一覧ページ上で押しても対象が `about:` で no-op＝機能が丸ごと不達）。
他に「移行ガードが『中身が空か』だと全消去が旧 JSON から復活する」「記録点を素直に置くと ⟳ と cancel で
履歴が増える」「`MAX_VISITED_HOSTS` の撤去は表示予算の放棄」など。

**コードレビュー＝REQUEST_CHANGES**（Major 3・[`implement/37 §9`](../implement/37_shell_state_android_plan.md)）:

- **⟳ が履歴に記録していた**（宣言した不変条件が未実装）。既存テストが緑だったのは**畳み込みが
  偶然マスクしていた**だけ＝「守っているつもりの不変条件」がテストで守られていなかった。
- **gate 決定後の再ナビが `record` を捨てていた**（Java は正しく引き継いでいたのに Rust が落とす）。
- **トグル経路の blacklist 尊重が無テスト**（適用を `load_all_images` に置換しても両 shell 全緑）。

## 4. 実機検証（KYV43・8 項目・すべて ✅／回収前 APK）

詳細＝[`implement/37 §8.3`](../implement/37_shell_state_android_plan.md)。判定はサーバ受信ログと画面の両方。
force-stop 跨ぎのブックマーク・履歴・画像ポリシー（**サーバが画像 2 枚を受信**）／履歴の 2 段消去が
再起動後も空／内部ページでサーバのリクエストが増えない（7→7）／回転を挟んでも BACK が壊れない／
**BACK で履歴が増えない修正だけを revert した APK で 3 行に戻る**（試験の判別力）。

## 5. 次のおすすめ順

1. **⚠️実機で回収分を再確認**（最優先・端末を繋いだら最初に）: ①A→B→BACK→**⟳** で履歴が 2 行のまま
   ②BACK 由来のナビが gate されて「今回だけ許可」を押しても履歴が増えない ③「常に画像取得」トグル ON で
   blacklist 済み URL がサーバに来ない。再現手順は [`implement/37 §8.3`](../implement/37_shell_state_android_plan.md)
   の検証サーバ（`/`・`/second`・`/two`・`/img/*`・`/log`＋`adb reverse tcp:8099`）。
2. **architecture 昇格**（roadmap/24 は実3・06/21/22/23 も検証済部分あり・`pagemin`/`storemin`/`shellmin` の
   crate 一覧記載を含む）。人間 ratify 待ちの束を一度に片付ける closure。
3. **host follow-up**: 後続 hop spec のログ化／same-site 再付与の enforce／内部ページの `#` アンカー／
   内部ページを履歴（戻るスタック）に積まない検討。
4. **blacklist の作成 UI**（P2 `policy-panel` の残＝`add_blacklist_url`/`promotion_suggestions` に production の
   呼び手が無い）。あわせて「ユーザー明示の全取得が blacklist を上書きする」非対称を再判断。
5. **C ビューポート描画**（大物・設計から）／POST・Referer（trait 変更＝engine 波及）。

## 6. ⚠️doc-debt / 既知

- **本セッション由来の clippy ゼロ**。既存 doc-debt は前 handoff と同じ（`hal-android/net.rs` の
  `iter_cloned_collect`・`session.rs` の `video_rect_px` 未使用／`fetchmin/cookie.rs` nonminimal_bool／
  `shell-host/main.rs` collapsible_match／`httpmin/tests.rs`／`layout`/`style`/`engine` の既存複数）。
- **honest scope**: 履歴の書き込みコストは**未実測**（1 ナビゲーションで最大 500 行を fsync 込みで
  書き直す）。`adb shell run-as` での state ファイル目視も未実施（`debuggable` を立てていない）。
  ブックマークの並べ替え・フォルダ・履歴の検索/期間削除は範囲外。**ユーザー明示の「全取得」は
  blacklist を上書きする**（両 shell 対称・§5-4 で再判断）。
- ⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で
  失敗（`--test-threads=1` は常緑）。
- 検証サーバはセッション scratchpad にのみ置いた（再現手順は implement/37 §8.3）。

## 7. 作業教訓（本セッション・正典は [`DEVELOPMENT §4.1`](../design/DEVELOPMENT.md)）

- **永続形式の移行は「未移行＝キー不在」で判定する**（§4.1-5）。「中身が空か」で判定すると
  **ユーザーが全消去した直後に旧データが復活**する。∴ 全消去は `remove` でなく空 blob の put。
- **傍受 prefix の下に「ハンドラ自身の着地先」を置かない**（§4.1-6）。2 段確認をすべて決定リンクで
  作ると自己再ナビで無限再帰する。1 段目はページ遷移・2 段目だけ決定。
- **「戻る」は新しい訪問ではない**（§4.1-7）。記録可否は着地側で推測せず**発火側で確定して渡す**。
- **一括削除は隣接する回帰テストを巻き込む**（§5.5）。移設の前後で**テスト関数名の集合を diff** する
  （実際に前セッションの「押せる」回帰ネットを巻き込みかけた）。
- **畳み込み・既定値が不変条件を偶然マスクする**: 「⟳ で履歴が増えない」テストは緑だったが、
  それは連続重複の畳み込みが効いていただけだった。**不変条件は、それ以外の仕組みが働かない
  並びで固定する**（BACK→⟳ のように）。
- **UI の入口は「見えるか」まで実機で確かめる**: 横 1 行に 4 ボタンを並べたら 4 つ目が画面外へ出て
  「押せないボタン」になっていた（ユニットテストでは決して出ない）。
