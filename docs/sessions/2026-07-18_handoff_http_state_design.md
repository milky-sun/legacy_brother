# handoff 2026-07-18 — Cookie＋HTTP キャッシュ（roadmap/06）設計確定

> **これは何か**: fresh セッション再開用 pointer 集（前回=[`2026-07-17 深夜・Android 設計フェーズ完了版`](2026-07-17_handoff_android_design_complete.md)。環境の非自明ポイントは[`2026-07-17 昼の MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3 が正準——本 doc では繰り返さない）。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。
> **user 方針（2026-07-17・継続中）**: ①実機テスト・hal-android 本実装はせず**設計を詰め続ける** ②デモ段階特例=独立レビュー APPROVE＋ログ機構整備で人間 ratify 不要（正典 [`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。

## 1. 到達点（このセッション）

1. **[`roadmap/06_http_state.md`](../design/roadmap/06_http_state.md) を起票し設計確定（設3=実0）**——Cookie＋HTTP キャッシュ＝「HTTP 状態層」:
   - 置き場所=エンジン外・`hal::Net` 実装の内側（trait 面・エンジン無改変）。新 core crate **fetchmin**（no_std・cookie/cache/合成 fetch）＋httpmin 拡張（`fetch_with`: redirect hop ごとの `CookieJar` hook・初回 hop 限定ヘッダ）。
   - **hal-host の HTTP 経路を ureq→httpmin へ一本化**を前提スコープに内包（backlog の「経路一本化」「伸長後ガード」を吸収）。
   - HAL 変更は `Storage::remove` 追加のみ。意図的逸脱（PSL 不採用・SameSite 非判定・third-party 非区別）は §6 に根拠＋再訪期限（フォーム対応時）付きで明示し backlog 起票。
2. **独立レビュー Round1 APPROVE**（Blocker/Major 0・Minor 5）→ 全件反映 → 回収確認「全件回収・APPROVE 維持」＝デモ特例の条件成立。
3. 付随更新: backlog（吸収 4 行撤去・新規 4 行）・GLOSSARY（closure `http-state`）・roadmap README・roadmap/02 の httpmin テスト件数を実数 37 へ同期。
4. commit: f8a97e5（起票）→ a860d60（Minor 回収）→ a7ff563（設3=実0 bump）。working tree クリーン。

## 2. 次の一手（候補・未選択）

1. **fetchmin＋hal-host 一本化のホスト実装**（roadmap/06 は特例条件成立済み・実機不要でホスト完結。ただし user 方針「設計続行」との優先順位は user 判断——実装するなら §3 の順序どおり一本化→回帰→状態層）
2. **ナビゲーション系の設計**: 戻るの Document キャッシュ（shell-host 契約との差の解消）・取得の非同期化
3. **レンダリング系 backlog の設計**: テーブルレイアウト・style 属性・CSS 拡張・文字コード（Shift_JIS/EUC-JP）
4. **動画**（[`roadmap/03`](../design/roadmap/03_video.md)・設0 のまま）
5. （待ち）画像表示の実3 昇格 ratify（人間）・hal-android 本実装/実機（user 保留）・DNS 実測・4.4 実機確保
