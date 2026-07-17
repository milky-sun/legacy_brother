# handoff 2026-07-18 — Cookie＋HTTP キャッシュ（roadmap/06）設計確定→ホスト実装完了

> **これは何か**: fresh セッション再開用 pointer 集（前回=[`2026-07-17 深夜・Android 設計フェーズ完了版`](2026-07-17_handoff_android_design_complete.md)。環境の非自明ポイントは[`2026-07-17 昼の MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3 が正準——本 doc では繰り返さない）。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。
> **user 方針（2026-07-18 更新）**: ①**実機（テスト・確保）以外は進んで良い**（旧「設計のみ」方針は上書き） ②**次セッションも実機テストは保留のまま、設計と実装を引き続き詰める**（ホスト側は完結まで可・Android 側はビルドまで可） ③デモ段階特例=独立レビュー APPROVE＋ログ機構整備で人間 ratify 不要（正典 [`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。

## 1. 到達点（このセッション）

1. **[`roadmap/06_http_state.md`](../design/roadmap/06_http_state.md) を起票し設計確定（設3=実0）**——Cookie＋HTTP キャッシュ＝「HTTP 状態層」:
   - 置き場所=エンジン外・`hal::Net` 実装の内側（trait 面・エンジン無改変）。新 core crate **fetchmin**（no_std・cookie/cache/合成 fetch）＋httpmin 拡張（`fetch_with`: redirect hop ごとの `CookieJar` hook・初回 hop 限定ヘッダ）。
   - **hal-host の HTTP 経路を ureq→httpmin へ一本化**を前提スコープに内包（backlog の「経路一本化」「伸長後ガード」を吸収）。
   - HAL 変更は `Storage::remove` 追加のみ。意図的逸脱（PSL 不採用・SameSite 非判定・third-party 非区別）は §6 に根拠＋再訪期限（フォーム対応時）付きで明示し backlog 起票。
2. **独立レビュー Round1 APPROVE**（Blocker/Major 0・Minor 5）→ 全件反映 → 回収確認「全件回収・APPROVE 維持」＝デモ特例の条件成立。
3. 付随更新: backlog（吸収 4 行撤去・新規 4 行）・GLOSSARY（closure `http-state`）・roadmap README・roadmap/02 の httpmin テスト件数を実数 37 へ同期。
4. commit: f8a97e5（起票）→ a860d60（Minor 回収）→ a7ff563（設3=実0 bump）。working tree クリーン。

## 2. 到達点・続報（同日・user「実機以外は進んで良い」を受けて実装まで完了）

roadmap/06 の**ホスト側実装・検証・コードレビューまで完了**（実2b。詳細と検証記録＝[`implement/14`](../../docs/implement/14_http_state_plan.md)）:

1. **hal-host の HTTP 経路を httpmin へ一本化**（ureq 除去・rustls ring＋webpki-roots＝Android と同一部品・実サイト回帰 3 サイト済）——backlog の「経路一本化」「伸長後ガード」解消。
2. **httpmin 拡張**（`fetch_with`: redirect hop ごとの `CookieJar` 送受・`first_hop_headers`。既存 fetch 挙動保存＝42 件 green）。
3. **新 core crate `fetchmin`**（no_std。cookie/cache/合成 fetch・単体 31 件）。core 群 12 クレートに。
4. **配線**: `hal::Storage::remove` 追加（writer/reader 同時）・HostNet が状態層内包・shell-host リロード=ForceRevalidate・ローカルサーバ E2E（キャッシュヒット=接続数で機械証明・Cookie redirect 往復・304）。
5. **コードレビュー**: Round1 CONDITIONAL（Major1=Secure Cookie の平文上書き防止）→ 全件回収 → **APPROVE**。
6. commit 列: f8a97e5→a860d60→a7ff563→d49b921→76d57db→c68626c→e978f3b→abb16aa→80d8564→c1b4d73→8401063→302eebd→27699f9（以降＝本 handoff の確定 commit）。

## 3. 次の一手（候補・未選択）

1. **ナビゲーション系の設計→実装**: 戻るの Document キャッシュ（shell-host 契約との差の解消）・取得の非同期化（roadmap/04）
2. **レンダリング系 backlog**: テーブルレイアウト・style 属性・CSS 拡張・文字コード（Shift_JIS/EUC-JP）
3. **hal-android 本実装**（roadmap/02 設計済み。fetchmin 配線＝roadmap/06 §8 も込み。**実機を使わないビルドまでは解禁範囲**・実機スモークのみ保留）
4. **動画**（[`roadmap/03`](../design/roadmap/03_video.md)・設0 のまま）
5. （待ち）画像表示の実3 昇格 ratify（人間）・DNS 実測・4.4 実機確保（実機系は保留継続）
