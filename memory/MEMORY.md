# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

<!-- 注: reviewer 汎用教訓は ~/.claude/agent-memory/reviewer/ 側にも記録あり（degrade-path-needs-failed-resource 等） -->
<!-- 方針: 各 handoff は §1-6 で自己完結。ここは 1 handoff=1 行の薄い pointer に留める（肥大化させない）。 -->

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）
- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。§実機テストの型（screencap+pull・adb reverse）。**§API19 機体は調達不可確定（2026-08-29）＝実機は API25 が下限**。**§実機駆動は VIEW インテント**（`am start -a VIEW -d <url>`・IME 入力に頼らない）＋受信ヘッダを echo する自作サーバ
- [内部ページのリンクが消えていた欠陥](internal-pages-link-defect.md) — about: ページの決定リンクは engine で落ちていた（3 closure の UI 導線が元から押せない）。修理＝make_link の about: 限定素通し／再発防止＝「押せる」テスト（正典=roadmap/24）
- [永続化 atomic 化のレビュー観点](atomic-persistence-review-lens.md) — crash consistency と durability の分離／**再生成可能データに fsync を課さない**／**検出と fail-fast は別判断**／**壊れ方が OS に依らないなら共有 crate へ**／temp orphan の GC（正典=DEVELOPMENT §4.1・出自=roadmap/16 レビュー 2026-07-21＋closure android-http-state 2026-08-29）

## 現在の入口

- **セッション再開はまず handoff**: `docs/sessions/2026-08-29_handoff_egress_consent_android.md`（**現在の入口・夜間=無人/自律実行想定**）＝本セッションで **2 closure 完遂・どちらも実機検証済**（`android-http-state`＋`egress-consent-android`・**496 緑**・セッション開始時 442）。
  - **⚠️user 確定（2026-08-29）＝Android 4 機体は調達不可・手元最低は Android 6（API23）・実機は KYV43/Android 7.1.2/API25**。∴ 下限 API19 の担保はビルド＋bionic シンボル照合のみ、**実機検証は API25 が下限**（正典＝roadmap/02 冒頭・[[android-build-toolchain]]）。
  - **`egress-consent-android`（後半）**: Android の egress を top-level 対話 gate へ（「今回だけ許可／常に許可」が選べるようになった）。⚠️着手前の実測で **`about:` 内部ページのリンクが engine で消える欠陥**を発見——host の同意 5 択・`about:network` の再送・`about:cookies` の操作リンクは**元からクリック不能**だった（[[internal-pages-link-defect]]）。engine の `make_link` を `about:` 限定で素通しする修理（commit `3906604`）＋新 crate **`pagemin`**（内部ページの HTML と決定の綴りを両 shell で 1 箇所に）＋hal-android の状態機械（`egress_shown`／`navigate`・`navigate_inner` 分割／`rerender` も BLOCKED を返す）＋Java は**新規 UI ゼロ**（履歴 push を着地後へ遅延・code で分岐）。実機 12 項目（5 択タップ・policy 永続・BACK＝cancel・回転・再 gate・**スクロール復元はスクショ byte 同一**）。
  - **独立レビュー**＝設計 5 ラウンド（毎回 REQUEST_CHANGES→機構が単純化）＋コードレビュー APPROVE with minor→全件回収。**最重要指摘＝`AndroidNet` の egress 配線が完全に無テスト**（機能を丸ごと殺す 3 ミューテーションが全緑のまま通った）→ 実 loopback の E2E 3 本を追加。
  - **次のおすすめ順＝①Android の `about:network`/`about:cookies`（`pagemin` に移せば傍受を足すだけ・host 側も今回の engine 修理で押せるようになったのでまず host で dogfood）②Android shell 永続（⚠️`shell-host/src/resource_policy.rs` 370 行を Java へ再実装しない＝no_std core へ昇格＋狭い JNI 操作）③host follow-up（net-inspector の後続 hop spec ログ化・same-site 再付与の enforce・内部ページの `#` アンカー）④C ビューポート描画／POST・Referer**。
  - ⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑）。

## 過去 handoff（新しい順・各 §1-6 自己完結・詳細は当該 doc）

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
