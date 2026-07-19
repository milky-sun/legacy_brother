# handoff 2026-07-18（続々々） — a-② 取得の非同期化 実装完了（実2b）→ 残=実装レビュー・手動視覚・次候補

> **これは何か**: fresh セッション再開用 pointer 集。前回=[`2026-07-18 hal-android 完了`](2026-07-18_handoff_hal_android_complete.md)（候補c 完了・次 3 択で「黙って続行なら a-②」）。本 doc は user 指示「handoff をおすすめ順で」に従い **a-②（取得の非同期化）を設計→2 Round 独立レビュー APPROVE→実装→ホスト検証まで完遂**した記録と残・次の一手。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。環境の非自明ポイントは [`2026-07-17 MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3。
> **user 方針（継続）**: 実機以外は解禁・実機保留のまま設計と実装を続行・「おすすめ順で候補を全部」。デモ特例＝独立レビュー APPROVE＋ログ機構で人間 ratify 不要（[`§5.1`](../design/DEVELOPMENT.md)）。

## 1. このセッションの到達点（a-② 取得の非同期化・実2b）

**shell-host を「worker スレッド＋同期 load/render＋EventLoopProxy で UI 通知」モデルに再構成し、遅い fetch でも UI が固まらない構造を実現**。core（engine）・hal・hal-host は**完全無改変**＝変更を shell 層に閉じた（鉄律の実証）。hal-android が既に採った engine thread 分離と**同型**のモデルに host/android が収束。

| フェーズ | commit | 内容 | 検証/レビュー |
|---|---|---|---|
| 設計起票 | af59bda | roadmap/10 起票（案 B=worker 採用・A/C 却下） | — |
| 設計レビュー回収 | 1be3ec8 | B1(chrome engine 分離)・M1(識別子分離・永続化を worker へ)・Minor7 | 独立レビュー REQUEST_CHANGES→回収 |
| 設計 Minor 回収 | 9bfc334 | Minor5（font 失敗 fatal・spawn 1 回・send_event Err・二重ロードコスト・detach blast） | **独立再レビュー APPROVE** |
| 実装 | d93b8c9 | main.rs 全面改修（EngineWorker/App 分割・Request/UserEvent・mpsc+proxy） | test 8・build・clippy・起動スモーク |
| 状態 bump | 8559ac2 | roadmap/10 設2→実2b・README | — |
| 実装レビュー回収 | 7694732 | dispatch 失敗ログ・Cmd+R guard・doc drift・backlog 起票・test+2 | **実装 独立レビュー APPROVE**（Minor4 回収）・test 10 |

- **設計正典**: [`roadmap/10_async_fetch.md`](../design/roadmap/10_async_fetch.md)（実2b・2 Round APPROVE 済）。**実装 Plan**: [`implement/19`](../implement/19_async_fetch_plan.md)。
- working tree クリーン・全 commit 済み。`cargo test -p shell-host`=8 passed・`--workspace` 非回帰・起動スモーク（perl alarm 5s）非 panic（exit 142=SIGALRM）。

## 2. 実装の要点（コードアンカー）

`crates/shell-host/src/main.rs`（全面改修・engine 側無改変）:
- **worker（`EngineWorker`）**: 旧 `Browser` を改名し UI フィールド除去。`engine/net/storage/clock/history:Vec<Entry>/pos/overlay` を所有。`navigate/reload/back/forward/rerender -> Option<UserEvent>`・`add_bookmark()`。`make_rendered(width,scale,reset_scroll)` が display_doc を render（借用分離は旧 rerender 同型）。`run_worker(rx,proxy)` が FIFO・`send_event` の `EventLoopClosed` は break。
- **UI（`App`）**: `chrome_engine`（ツールバー専用の第二 Engine＋Font 別ロード・load 中も echo）・`to_worker:Sender`・`page_frame/scroll/address_input/address_dirty/page_url/title/loading/resize_inflight/resize_pending`。`user_event` で `Rendered`（page_url/title stash・!dirty で address 反映・reset_scroll で 0 or 新高 clamp・latch 解消）と `FontError`（stderr+exit）を処理。
- **main**: `EventLoop::<UserEvent>::with_user_event().build()`→`create_proxy`→`mpsc::channel`→`thread::spawn(run_worker)`→`App::new(tx)`。終了は `el.exit()`→Sender drop で worker 収束（join せず detach）。
- **契約遵守**: reset_scroll＝navigate/back/forward=true・reload/rerender=false。address_dirty はナビ依頼送出時にクリア。永続化・about: ページ生成は全て worker 側。

## 3. self-audit の結論（独立レビュー未実施ゆえ暫定）

サブエージェント上限（後述）で実装の独立コードレビューが未実施。main が実コードで精査した結果（要独立再確認）:
- **データ競合なし**: 共有可変状態ゼロ（Arc/Mutex 不使用）。通信は channel のみ。
- **resize latch は self-heal**: `resumed` が必ず Navigate を先に送るため後続 Rerender は必ず doc を得て Rendered を返し inflight 解除。初回 Navigate も必ず Rendered（make_rendered が push/overlay 後 Some）→ stuck しない。
- **Send 境界**: move は `Receiver<Request>`＋`EventLoopProxy<UserEvent>` のみ・他は worker 内生成。build 成功が Send 充足の証明。

## 4. 残タスク（明示）

- ~~実装の独立コードレビュー~~ **完了（APPROVE・commit 7694732）**: 上限解除後に実施し §3 self-audit を裏取り確認（データ競合なし・latch self-heal・Send 境界いずれも当を得ている）。Minor4 件（dispatch 失敗ログ・Cmd+R guard・doc drift・エラー overlay reload の履歴破壊 backlog）を回収済。
- **手動視覚確認（人間・要ディスプレイ）**: この端末はスクリーン収録権限なし＋GUI 視認不可。`cargo run -p shell-host`＋遅い HTTPS or 遅延 mock で「fetch 中にアドレスバー echo・スクロール・別ページ再 navigate 受理が固まらない」を確認。ただし新ページ表示は先行 load 完了まで最大 15s 待つ（FIFO・キャンセル無し＝意図的割り切り）。
- **architecture 昇格 ratify**（人間・検証後）: [`architecture/01 §8`](../design/architecture/01_engine_pipeline.md) に「UI 非停止は shell 層の責務（別スレッド駆動）」1 行＋shell 層スレッド契約（host/android 共通）を [`architecture/02`](../design/architecture/02_hal_contract.md) へ（roadmap/10 冒頭の昇格先予約）。
- **backlog 派生**: [`04`](../design/roadmap/04_backlog.md) に「fetch 全体デッドライン（キャンセル）」「HostStorage の atomic 書込」を起票済（本設計の割り切りの解消先）。

## 5. 次の一手（おすすめ順の続き・user 方針＝全部）

a-② はレビュー完了。次候補（設計から独立レビューで進める）:
1. **d 動画**（[`roadmap/03`](../design/roadmap/03_video.md)・設0・最重量）: 設計から。プラットフォームオーバーレイ矩形の借用（[`architecture/02`](../design/architecture/02_hal_contract.md)）。
2. **実機スモーク準備**（hal-android の検証項目整備・実行は人間）。

## 6. 検証の型（本セッションで使用）

- ホスト決定的テスト（`cargo test -p shell-host`＝worker ナビ実体を about: ナビで検証・network 不要）。`export PATH="$HOME/.cargo/bin:$PATH"` 必須。
- engine 経路の無改変確認＝`cargo run -p shell-host --example render_fixture -- <file://…> <out.png> [幅]`。
- GUI 起動スモーク＝`timeout` 不在ゆえ `perl -e 'alarm N; exec @ARGV' ./target/debug/shell-host <url>`（exit 142=SIGALRM 到達＝N 秒非 panic・134=abort）。
- 独立レビューは reviewer サブエージェント（**セッション上限中は不可**・[`§5.4`](../design/DEVELOPMENT.md)）。
