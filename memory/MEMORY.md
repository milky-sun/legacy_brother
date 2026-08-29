# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

<!-- 注: reviewer 汎用教訓は ~/.claude/agent-memory/reviewer/ 側にも記録あり（degrade-path-needs-failed-resource 等） -->
<!-- 方針: 各 handoff は §1-6 で自己完結。ここは 1 handoff=1 行の薄い pointer に留める（肥大化させない）。 -->

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）
- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。§実機テストの型（screencap+pull・adb reverse）。**§API19 機体は調達不可確定（2026-08-29）＝実機は API25 が下限**。**§実機駆動は VIEW インテント**（`am start -a VIEW -d <url>`・IME 入力に頼らない）＋受信ヘッダを echo する自作サーバ
- [内部ページのリンクが消えていた欠陥](internal-pages-link-defect.md) — about: ページの決定リンクは engine で落ちていた（3 closure の UI 導線が元から押せない）。修理＝make_link の about: 限定素通し／再発防止＝「押せる」テスト（正典=roadmap/24）
- [共有 crate に何を寄せるか](shared-crate-scope-lens.md) — 綴りだけでなく**解釈と適用**まで一緒に寄せる（片方だけ変える改修を目に入れる）／**資源予算（ログ上限等）は寄せない**＝OS 依存の量。別値なら両側 const に逆参照コメント（出自=internal-pages-shared/android-diagnostics 2026-08-29）
- [実機回帰の判別力](device-regression-discrimination.md) — 試験できる状況はサーバ側で作る／判定は**受信側のログ**で取る／**修正だけ revert した APK で落ちる**ことまで確認して初めて判別力がある（出自=android-diagnostics 2026-08-29）
- [永続化 atomic 化のレビュー観点](atomic-persistence-review-lens.md) — crash consistency と durability の分離／**再生成可能データに fsync を課さない**／**検出と fail-fast は別判断**／**壊れ方が OS に依らないなら共有 crate へ**／temp orphan の GC（正典=DEVELOPMENT §4.1・出自=roadmap/16 レビュー 2026-07-21＋closure android-http-state 2026-08-29）
- [永続形式の移行](serialization-format-migration.md) — 「未移行＝キー不在」で判定／全消去は remove でなく空 blob（正典=DEVELOPMENT §4.1-5）
- [決定リンクの再入トラップ](decision-link-reentry-trap.md) — 傍受 prefix の下に着地先を置かない（無限再帰）／戻るは新しい訪問ではない（正典=§4.1-6/7）
- [移設のテスト集合 diff](refactor-test-set-diff.md) — 一括削除は隣接する回帰テストを巻き込む（正典=§5.5）

## 現在の入口

- **セッション再開はまず handoff**: `docs/sessions/2026-08-29_handoff_android_diagnostics.md`（**現在の入口・夜間=無人/自律実行想定**）＝本セッションで **2 closure 完遂**（`internal-pages-shared`＋`android-diagnostics`・**521 緑**・セッション開始時 496・後者は**実機 11 項目検証済**）。
  - **⚠️user 確定（2026-08-29）＝Android 4 機体は調達不可・手元最低は Android 6（API23）・実機は KYV43/Android 7.1.2/API25**。∴ 下限 API19 の担保はビルド＋bionic シンボル照合のみ、**実機検証は API25 が下限**（正典＝roadmap/02 冒頭・[[android-build-toolchain]]）。
  - **`internal-pages-shared`（前段・host 完結）**: `about:network`／`about:cookies` の生成と**決定リンクの解釈・適用**を `pagemin` へ移設し、ページ 1 つ 1 モジュール（egress/network/cookies）へ整理（[[shared-crate-scope-lens]]）。挙動保存＝関数単位 diff で残差ゼロ＋唯一の非機械的変更は byte 同一テストで固定。
  - **`android-diagnostics`**: Android で `about:network`（通信ログ＋再送）と `about:cookies`（per-host cookie 可否）が出る。`AndroidNet` に host と対称な読み口（log/cookie/`fetch_spec`）・`Session` に **net を経由しない内部ページ経路**と 2 傍受・Java は**入口ボタン 2 つだけ**（表は Java で書かない）。**roadmap/22 §2・§7.3 の「タブ」からの意図的逸脱**。
  - **設計レビュー最重要 MA-1**＝同意ページからパネル経由で抜けると**履歴が 1 ページ消え BACK でアプリ終了**。回収＝`gatePush` を着地側でなく**発火側で消費**（`onLink` が決定リンクへ引き継ぐ）＝入口が増えても壊れず、再 gate 時の push 性喪失（先行 closure の潜在バグ）も解消。実機で**修正前の欠陥再現まで実測**（[[device-regression-discrimination]]）。**コードレビューはさらに 2 Major**＝①その修正にも穴（同意ページ中の**回転**は `rerender`→BLOCKED 再入で `gatePush` を潰す）→ナビ由来のときだけ書く ②**戻り値の無い転送は「呼べた」では締まらない**（egress 4 転送を全削除しても全緑だった）。
  - **次のおすすめ順＝①Android shell 永続（⚠️`shell-host/src/resource_policy.rs` 370 行を Java へ再実装しない＝no_std core へ昇格＋狭い JNI 操作）②architecture 昇格（roadmap/24 は実3・06/21/22/23 も検証済部分あり）③host follow-up（後続 hop spec ログ化・same-site 再付与の enforce・内部ページの `#` アンカー・内部ページを履歴に積まない検討）④C ビューポート描画／POST・Referer**。
  - ⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑）。

## 過去 handoff（新しい順・各 §1-6 自己完結・詳細は当該 doc）

- `2026-08-29_handoff_egress_consent_android.md`＝closure `android-http-state`＋`egress-consent-android` 完遂（496 緑・どちらも実機検証済）。Android の egress を top-level 対話 gate へ（Java の新規 UI ゼロ＋共有 crate `pagemin`）。⚠️着手前の実測で **`about:` 内部ページのリンクが engine で消える欠陥**を発見（[[internal-pages-link-defect]]）——host の同意 5 択・再送・cookie 操作リンクは**元からクリック不能**だった。engine の `make_link` を `about:` 限定で素通しする修理。教訓＝「押せる」と「描ける」は別／修理はトラップを残さない側／状態は事実の在処に置く／mock は実装と同じ意味論まで模す／配線そのものを通すテストが無いと機能は丸ごと死んでも全緑。
- `2026-08-29_handoff_android_http_state.md`＝closure `android-http-state`（roadmap/06 §8 の残）完遂・実機検証済（commit `b211ea0`/`c738fac`/`1ccba7f`/`960dda5`/`a2e9ba9`・implement/34・474 緑）。Android を fetchmin 経路へ載せ **Cookie/HTTP キャッシュ/egress enforce/永続層**を有効化。根本対策＝Java(SharedPreferences) 永続層案を捨て `hal::Storage` を libc で 1 つ実装（判定ロジックは既に no_std 純粋計算＝移植すべきは byte 読み書きだけ）＋新 core crate **`storemin`**（キー字種・temp+rename・durability・GC を集約）。リロード ⟳ と VIEW インテントも同 closure。教訓＝壊れ方が OS に依らないなら正しさは共有 crate へ／durability はデータ種別 × 3 段／検出と fail-fast は別判断／enforce には観測点を同時に作る。
- `2026-07-23_handoff_request_spec_forward_enforce.md`＝closure `request-spec-forward-enforce`（host 完結）完遂（commit `1074793`/`7299a56`・implement/33・442 緑）。strip 再送の cross-site 再付与を開示から **enforce** へ格上げ（fetchmin `fetch_spec` に `egress` 引数→`interactive=false` で cross-site 追跡 hop の cookie/tracking を実 Strip）＋`Edit::DropParamAt`。教訓＝privacy の「開示」は既存 gate を導通するだけで enforce へ格上げできるが、enforce の scope が UI から見えないなら**宛先非依存で真になる disjunction で開示する**（same-site 再付与・AlwaysAllow 例外は残余）。

- `2026-07-23_handoff_request_spec_forward.md`＝closure `request-spec-forward`（request-spec phasing ④・host 完結）完遂（commit `4c3ca6c` ほか・implement/32・434 緑）。net-inspector で読み取り専用だった `about:network` を actionable 化＝ログ済み `RequestSpec` を drop/strip 編集して再送。engine/hal trait/hal-android 差分ゼロ（httpmin `FetchOptions.initial_spec`〔hop0 override・additive・None で既定不変・hop0 は jar cookie 算出 skip〕＋fetchmin `fetch_spec`〔cache 迂回・Conditional 除去〕＋HostNet inherent `fetch_spec`＋shell `about:request/<action>/<idx>[/<paramidx>]` 傍受〔純関数 `parse_resend`〕＋network_page 再送リンク／redirect 開示警告）。設計 Major-1＝strip 再送が redirect 後続 hop で cookie/param 再付与＝ログ spec は first-hop のみで見えない→UI 警告で開示（follow-up `request-spec-forward-enforce` で cross-site を enforce 化＝上記現在の入口）。
- `2026-07-22_handoff_cookie_policy.md`＝closure `cookie-policy`（site-policy phasing ②・host 完結）完遂（commit `a644379`/`ca2bdf5`・422 緑）。per-site cookie 可否（Allow/Deny/SessionOnly）を `fetchmin::Jar` の `cookie_header`/`store` hook 前段で gate。engine 差分ゼロ・hal::Net trait 無改変（`NetError` 不変＝cookie は Copy シグナル不要＝fetchmin/hal-host/shell の 3 crate 完結）。fetchmin::policy `CookiePolicy`／Jar 内 `policies:BTreeMap<host,CookiePolicy>`〔host 完全一致・Deny=送受せず・SessionOnly=将来失効のみ降格〕＋`COOKIE_POLICY_KEY`／shell `about:cookies`（`about:cookie/<policy>/<host>` 傍受・Cmd+K）。教訓＝**UI の表示キーと enforce キーは同一キー空間でなければ silently ineffective**（操作キーを cookie domain でなく request host に統一・`merge_policy_hosts` 純関数）。

- `2026-07-22_handoff_egress_consent.md`＝closure `egress-consent`（site-policy phasing ③・設計正典で「大・最難」）完遂（commit `fc848c1`/`02cc3b3`/`6b5ec59`・406 緑）。redirect が cross-site へ追跡データを運ぶとき top-level は停止提示・サブリソースは silent strip。engine 差分ゼロ・`NetError::EgressBlocked` 1 variant のみ。設計判断＝httpmin 戻り契約 2 値化を採らず side-channel hook（`EgressHook::on_gate`＋`FetchError::EgressBlocked` Copy シグナル）。Major-1 回収＝全決定を元 top_url へ再ナビ＋once で gate hop verdict 制御（cookie 抑止を対称化）。PSL 不採用デグレード＝誤分類は必ず Gate 側（ドット境界ガード）。
- `2026-07-22_handoff_net_inspector.md`＝closure `net-inspector`（request-spec phasing ②）完遂（commit `1afbf78` 他・379 緑）。各 fetch の RequestSpec＋応答サマリを Net 実装内ログに残し shell が getter で読む。engine/hal/hal-android 差分ゼロ（httpmin `SpecObserver` additive＋fetchmin `RequestRecord`＋hal-host `request_log`＋shell `about:network` dogfood）。Minor-1 回収＝redirect 判定を `normalize_url` で記録側確定（`redirected:bool`）。
- `2026-07-22_handoff_loading_panel.md`＝closure `loading-panel`（policy-panel 第1増分・実機 KYV43 検証済）完遂（commit `b3eaa4c` 他・362 緑）。engine 無改変・Session manifest キャッシュ＋JNI＋Java `LoadingPanel`（overlay）。⚠️Android に永続層皆無と判明→永続は follow-up `policy-store-android` に分割。⚠️ADB 日本語 IME 下の GO はリトライ前提。
- `2026-07-22_handoff_night_impl_start.md`＝`resource-policy`（roadmap/22 P1・per-site ImageMode＋blacklist・engine read-only getter `image_manifest` のみ）＋`request-spec-core`（roadmap/23 P1・httpmin を build_spec→to_wire の 2 段化・未編集 byte 一致で等価証明）完遂。旧 `autofetch_sites`→`resource_policy` 移行済（読み戻し確認後に旧キー撤去＝[[atomic-persistence-review-lens]]）。
- `2026-07-22_handoff_night_a3_design.md`＝**A3 細粒度ポリシー層の設計群を起票**＝`roadmap/21`（site-policy＝cookie/egress/autofetch の per-site 制御・fuchrome T-08/T-11 を塞ぐ）／`roadmap/22`（resource-filter）／`roadmap/23`（request-spec）を各々独立設計レビュー APPROVE＋phasing 初手 `autofetch-policy` を host 実装。設計の型＝enforce 点は既存 choke point に load・純ロジックは no_std core・状態/UI/永続は shell・engine 無改変・trait 面 additive 最小。
- `2026-07-22_handoff_night_device_done.md`＝実機 2 closure（A2 Android tap-to-load `5da5931`・#anchor Android UI `ddbcae8`・KYV43 検証済）。以前＝`_night_device.md`（A2 engine）・`_threat_hardening.md`（脅威耐性・設計原則正典化）。
- `2026-07-21_handoff_backlog_quality.md`＝backlog/品質 4 closure＋rowspan（nav-shell reload 履歴破壊修正／HostStorage atomic put〔[[atomic-persistence-review-lens]]〕／table-borders／temp 残骸 GC／rowspan 昇格・303 緑）。
- `2026-07-21_handoff_multi_closure.md`＝5 closure（tap play/pause＋禁則＋URL衛生＋#anchor＋動画unmute・268 緑）。**architecture 昇格 2026-07-21 実施済**（05/07/08/09/11/12/13〔engine部〕を architecture/01・00 へ吸収・roadmap 7 本撤去）。⚠️教訓＝Edit は稀に未実行→編集後は grep/build で裏取る。
- `2026-07-21_handoff_video_playback.md`＝d 動画 第2 closure（Android 再生＝TextureView＋MediaPlayer・engine 無改変・KYV43 で H.264 再生/追従/複数同時/リンク透過検証）。以前＝`_device_smoke.md`（実機初スモーク・GestureDetector `onDown` 欠落バグ修正 `2a41ec2`）・`_video.md`（第1 closure＝矩形＋プレースホルダ・VideoSurface は shell 層責務）。
- `2026-07-18` 群＝a-② 非同期化（worker スレッド化・core 無改変）／hal-android 増分1〜5（インストール可能 APK 1.3MB・armv7/API19）／候補b レンダリング 3 closure（charset/inline-style/table）。環境の非自明ポイントは `2026-07-17_handoff_mvp_completion.md` §3。

## 定点情報

- 正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）／設計入口: `docs/design/architecture/00_overview.md`（実3＝MVP 完成 2026-07-17）／MVP 検証: `docs/implement/09_mvp_verification.md`
- 検証ツール: `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし）
- プロジェクト目的: レガシー **OS**（Android 4 機体）サポート。閲覧対象はモダンサイトを含む（user 2026-07-16）
- 残 architecture 昇格: 02/03/06/10（device/視覚残ゆえ据え置き）。site-policy 系（21/22/23）は検証後に architecture/00・02 へ吸収予定
