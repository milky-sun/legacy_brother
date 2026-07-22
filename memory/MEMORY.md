# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

<!-- 注: reviewer 汎用教訓は ~/.claude/agent-memory/reviewer/ 側にも記録あり（degrade-path-needs-failed-resource 等） -->
<!-- 方針: 各 handoff は §1-6 で自己完結。ここは 1 handoff=1 行の薄い pointer に留める（肥大化させない）。 -->

- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）
- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。実機保留でもビルド検証可。§実機テストの型（screencap+pull）
- [永続化 atomic 化のレビュー観点](atomic-persistence-review-lens.md) — crash consistency と durability の分離／temp orphan の GC／std::fs::rename の Windows 置換（正典=DEVELOPMENT §4.1・出自=roadmap/16 レビュー 2026-07-21）

## 現在の入口

- **セッション再開はまず handoff**: `docs/sessions/2026-07-23_handoff_request_spec_forward.md`（**現在の入口・夜間=無人/自律実行想定**）＝**closure `request-spec-forward`（request-spec phasing ④・host 完結）完遂**（commit `4c3ca6c` ほか・implement/32・独立設計レビュー APPROVE with minor〔Major-1 ほか回収〕・独立コードレビュー APPROVE〔Minor 2 回収・Nit 2 据え置き〕・**434 緑**）。as-built＝net-inspector で読み取り専用だった `about:network` を actionable 化＝ログ済み `RequestSpec` を **drop/strip 編集して再送**。**engine/hal trait/hal-android 差分ゼロ（fetchmin/hal-host/shell＋httpmin additive で完結）**。レイヤ＝httpmin `FetchOptions.initial_spec`〔hop0 override・additive・None で既定不変・hop0 は jar cookie 算出 skip＝strip 復活させず〕／fetchmin `fetch_spec`〔cache 迂回・`Source::Conditional` 除去・成功時のみ persist〕／hal-host inherent `fetch_spec`〔trait 面不変〕＋`strip`/`apply_edit`/`Edit` 再エクスポート／shell `about:request/<action>/<idx>[/<paramidx>]` 傍受〔resend/nocookie/noparams/dropparam・純関数 `parse_resend`・不正形は安全 no-op〕＋network_page 再送リンク／**redirect 開示警告**。**設計 Major-1 回収の教訓＝privacy 制御は enforce が高コストなら「劣化を観測可能に」で塞ぐ**（strip 再送が redirect 後続 hop で cookie/param 再付与＝ログ spec は first-hop のみで見えない→UI 警告で開示・follow-up で egress guard 導通の enforce へ格上げ）。**次のおすすめ順＝①`policy-store-android`（実機接続後の最有力）②Android の cookie/egress/Network enforce 配線〔roadmap/06 §8＝hal-android を fetchmin 経由に・大物・各 closure の Android UI/再送共有インテントはこの後〕③request-spec-forward follow-up〔egress guard 導通で enforce 化・`Edit::DropParamAt`・後続 hop spec ログ〕④C ビューポート描画／POST・Referer（trait 変更＝engine 波及の大物）**。⚠️user 方針＝**「実機なし、設計実装可能の限り進む」**（∴ 実機必須の①は保留し host 完結 closure を優先してきた）。⚠️既知フレーク＝並列複数 crate 実行で稀に shell-host 既存永続テストが env ベース TestProfile 競合で失敗（`--test-threads=1` は常緑・機能欠陥でない）。

## 過去 handoff（新しい順・各 §1-6 自己完結・詳細は当該 doc）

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
