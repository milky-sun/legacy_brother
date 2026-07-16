# handoff 2026-07-17 — MVP 完成時点

> **これは何か**: fresh セッション（memory・文脈なし）がここから再開するための pointer 集。設計・教訓の中身は正準 doc にあり、ここには複製しない（[`DEVELOPMENT §2.1`](../design/DEVELOPMENT.md)）。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（規約の正典）→ [`architecture/00_overview.md`](../design/architecture/00_overview.md)（全体像）→ 本 doc。

## 1. 到達点（このセッションで完了したこと）

- **MVP 完成・検証済（2026-07-17）**。architecture/00〜02 すべて `実3`。検証記録＝[`implement/09_mvp_verification.md`](../implement/09_mvp_verification.md)（全 11 項目・人間検証含む）。
- 経緯: 文書体系構築（kagemusha 規約移植）→ 設計 ratify → 多観点レビュー 2 Round（APPROVE）→ Stage 1〜8 実装（各 Stage: Plan 起票→実装→check.sh→commit）→ 人間検証 → 昇格。
- 実装規模: 11 クレート・約 5,200 行・単体テスト 79 件・全 17+ commits（git log が機械的真実源）。
- 動くもの: 実 HTTPS 閲覧（rustls）・日本語豆腐なし・CJK 文字折り返し・スクロール・リンク遷移・戻る/進む・リロード・ブックマーク/履歴永続化・about: 内部ページ・HiDPI（CSS px レイアウト×物理 px ラスタライズ）。

## 2. 正準 doc の地図

| 知りたいこと | 場所 |
|---|---|
| 開発規約・鉄律（移植性最上位）・レビュー手順 | [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) |
| 三層構造・クレート構成・自作/委譲の線引き | [`architecture/00`](../design/architecture/00_overview.md) |
| パイプライン契約（load/render・engine API） | [`architecture/01`](../design/architecture/01_engine_pipeline.md) |
| HAL trait 契約（Net/Storage/Clock/FontProvider） | [`architecture/02`](../design/architecture/02_hal_contract.md) |
| 未実装テーマ | [`roadmap/`](../design/roadmap/README.md)（02=Android 移植・03=動画・04=backlog） |
| 各 Stage の実装 Plan・検証記録 | [`implement/`](../implement/README.md)（01〜09） |
| 用語・closure 名 | [`design/GLOSSARY.md`](../design/GLOSSARY.md) |
| 却下した設計案（再検討の重複防止） | [`design/却下案.md`](../design/却下案.md) |
| build/run/操作方法 | [`user_guide/`](../user_guide/README.md) |

## 3. 環境の非自明ポイント（fresh セッションがハマる所）

- **cargo は user の PATH に無い**: `~/.cargo/bin/cargo` をフルパスで、または `source ~/.cargo/env`。Rust 1.95 stable・`rust-toolchain.toml` が pin。
- **検査は `bash tools/check.sh`**（build＋test＋**no_std 純度＝thumbv7em-none-eabihf ベアメタルビルド**の 3 段。鉄律の機械的担保なので必ず回す）。
- **この端末は screencapture 不可**（スクリーン収録権限なし）。描画の目視検証は
  `cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale]` で PNG 化 → Read。
- ウィンドウの対話検証は user 実行が必要（`! ~/.cargo/bin/cargo run -p shell-host -- <URL>` を案内）。
- プロファイル＝`~/.legacy_brother/`（`LB_PROFILE_DIR`）・フォント上書き＝`LB_FONT_PATH`。フィクスチャ＝`tests/{basic,japanese,long}.html`。
- **git remote 未設定**（ローカルのみ。GitHub 連携は ClaudeWork ポリシー: git のみ・gh 禁止・identity は includeIf 自動適用）。
- レビュー FB 回収は `bash tools/review_fb.sh`。

## 4. 次の一手（候補・user 未選択）

1. **Android 4 移植の blocker 実測**（[`roadmap/02`](../design/roadmap/02_android_port.md)・設1）——hello-JNI の no_std cdylib を API19 向けにビルドできるかの実証。**暗号 provider（aws-lc-rs/ring は C/asm）が最大リスク**。設計確定前に「go/no-go は理屈で・build 規模は実測で」。
2. **画像表示**（`<img>`+png/jpeg。[`roadmap/04`](../design/roadmap/04_backlog.md)）——実用性向上の第一候補。
3. backlog 各テーマ（タブ・Shift_JIS・テーブルレイアウト・IME・非同期取得等）——着手時に個別 doc 起票＋昇格先予約（規約）。

## 5. 進め方のリマインダ（規約の要点。正典は DEVELOPMENT）

- Stage/テーマ着手＝implement/ に Plan 起票（実1）→ 実装 → check.sh → docs 状態更新 → 明示 add で commit（`git add -A` 禁止・日本語メッセージ）。
- 契約 doc（architecture）を変えたくなったら「実装が変わるか/設計が要るか」で仕分け——要るなら roadmap 起票、文言のみは直接修正。
- closure 完成時は多観点レビューを APPROVE まで（独立 Agent 可）。
