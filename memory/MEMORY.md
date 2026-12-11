# memory index（薄い pointer のみ——教訓の正典は docs/design/DEVELOPMENT.md）

<!-- 注: reviewer 汎用教訓は ~/.claude/agent-memory/reviewer/ 側にも記録あり（degrade-path-needs-failed-resource 等） -->
<!-- 方針: タスクの状態は docs/Task.md、セッションの経緯は docs/sessions/ の handoff が持つ。ここに要約を重ねない（2026-12-12 に過去 handoff の要約を撤去）。 -->

## 入口

- **タスクの状態・おすすめ順の正本は `docs/Task.md`**（`order` 欄）。掃いた分は `docs/Task-Archive.md`。裁定待ちは `pending-decision/`。
- **セッション再開は `docs/sessions/` の日付が最新の handoff**（冒頭に「現在の入口」とある 1 本。2026-12-12 時点は `2026-12-05_handoff_conformance_viewport.md`）。古い handoff は各 §1-6 で自己完結した当時の記録。

## 作業の約束（user 指示）

- [聞かずに進め・裁定は pending-decision へ](autonomy-and-pending-decision.md) — 問題なければ続行。裁定が要る問いは pending-decision/T-nn-k.md＋Task.md の pending: 欄
- [commit したら都度 push](commit-and-push-each-time.md) — origin/main へ直接・認証は repo-clone-and-pat の渡し方
- [単純作業は Sonnet へ](delegate-simple-work-to-sonnet.md) — 実機タップ・スクショ往復などは model=sonnet のサブエージェントに任せる
- [デモ段階の ratify 特例](demo-phase-ratify-waiver.md) — レビュー APPROVE＋ログ機構で人間 ratify 不要（正典=DEVELOPMENT §5.1）。対象 OS 下限は Android 4.4+/API19 に user 確定（2026-07-17）
- [clone の位置と PAT の渡し方](repo-clone-and-pat.md) — この file は非公開（.git/info/exclude）。手元にだけある

## 環境

- [Android ビルドツールチェーン](android-build-toolchain.md) — NDK r25/JBR(javac)/build-tools の所在。Gradle 無し→APK は hand-roll。実機テストの型（screencap+pull・adb reverse・VIEW インテント）。**API19 機体は調達不可＝実機は API25（KYV43）が下限**

## 教訓（正典は DEVELOPMENT.md・ここは観点の pointer）

- [内部ページのリンクが消えていた欠陥](internal-pages-link-defect.md) — 「描ける」と「押せる」は別。内部ページにリンクを足したら render して Frame.links に載るテストを対で（正典=architecture/01 §7）
- [共有 crate に何を寄せるか](shared-crate-scope-lens.md) — 綴りだけでなく**解釈と適用**まで寄せる／**資源予算は寄せない**（OS 依存の量）
- [実機回帰の判別力](device-regression-discrimination.md) — 状況はサーバ側で作る／判定は受信側のログ／**修正だけ revert した APK で落ちる**まで確認
- [永続化 atomic 化のレビュー観点](atomic-persistence-review-lens.md) — crash consistency と durability の分離／再生成可能データに fsync を課さない／検出と fail-fast は別判断（正典=DEVELOPMENT §4.1）
- [永続形式の移行](serialization-format-migration.md) — 「未移行＝キー不在」で判定／全消去は remove でなく空 blob（正典=§4.1-5）
- [決定リンクの再入トラップ](decision-link-reentry-trap.md) — 傍受 prefix の下に着地先を置かない（無限再帰）／戻るは新しい訪問ではない（正典=§4.1-6/7）
- [移設のテスト集合 diff](refactor-test-set-diff.md) — 一括削除は隣接する回帰テストを巻き込む（正典=§5.5）

## 定点情報

- 正典: `docs/design/DEVELOPMENT.md`（鉄律=移植性最上位・レビュー規約・進め方）／設計入口: `docs/design/architecture/00_overview.md`
- 検証: `tools/check.sh`（テスト・clippy）／`tools/conformance.sh`（標準適合の下限・要ネット）／`cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]`（この端末はスクリーン収録権限なし）／実機用サーバ `tools/device_verify_server.py`（8099）
- プロジェクト目的: レガシー **OS**（Android 4 機体）サポート。閲覧対象はモダンサイトを含む（user 2026-07-16）
- roadmap に残る設計（2026-12-12）: 02 Android 移植・03 動画・10 非同期取得（device/視覚残ゆえ据え置き）、19 脅威耐性、22 の残り（T-11 ほか）、25 適合の計測、26 ビューポート描画（T-12 の実機確認後に architecture/01 §6・§8 へ）、27 フォーム・Referer（T-28）。06・20・21・23 は 2026-12-05 に architecture へ昇格済み（承認待ち＝T-14-1）
