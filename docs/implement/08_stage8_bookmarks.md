# Stage 8 実装 Plan — ブックマーク・履歴 [2026-7-16-nav-shell]

> 状態: 実3 検証済 · 最終更新: 2026-07-17 · SoT: このdoc（契約は [`architecture/02 §trait 契約`](../design/architecture/02_hal_contract.md)——Storage/Clock の呼び手は shell・値は shell が JSON 化）
> 検証結果: shell-host 5 テスト通過（日時整形・HTML エスケープ・新しい順・Browser 再構築＝再起動相当のブックマーク永続化・重複は title 更新）。**ウィンドウでの対話操作も人間検証 OK（2026-07-17 user）**。総合記録は [`09_mvp_verification.md`](09_mvp_verification.md)
> スコープ: roadmap/01 Stage 8 ＝ hal::Storage 経由の JSON 永続化・about:bookmarks / about:history 内部ページ。

## 設計（アンカー: `crates/shell-host/src/main.rs:Browser`）

- 記録型: `Bookmark { url, title }` / `HistoryRecord { url, title, ts }`（serde+serde_json。std 側の vetted 委譲）。
- Storage キー: `bookmarks` / `history`（HostStorage＝プロファイルディレクトリのファイル）。壊れた JSON は空扱い（寛容）。
- **履歴は成功 load 時のみ追記**（about: 内部ページ・エラーページは記録しない）。上限 500 件・古い順に破棄。ts は hal::Clock（UNIX ms）。
- **内部ページも自前エンジンで描画**（dogfooding）: `about:bookmarks`＝リンク一覧・`about:history`＝新しい順＋UTC 日時。生成 HTML は `engine::escape_html` で必ずエスケープ（URL 内 `&` 等）。
- 日時整形は civil_from_days（Hinnant のアルゴリズム）で自前実装（chrono 依存を避ける。UTC 表記）。
- キー操作: Cmd+D=現在ページをブックマーク（URL 重複は title 更新）/ Cmd+B=about:bookmarks / Cmd+Y=about:history。

## テスト

bookmarks roundtrip（temp プロファイル）/ 履歴上限 / 内部ページの HTML エスケープ / fmt_ts の既知値（epoch）。

## 検証

`bash tools/check.sh` 全通過＋再起動後の永続化を実挙動で確認（MVP チェックリスト 6 に対応）。
