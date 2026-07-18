# 19 取得の非同期化 — shell-host worker スレッド化 実装 Plan

> 設計正典: [`roadmap/10_async_fetch.md`](../design/roadmap/10_async_fetch.md)（設2→本 Plan で実装）。独立レビュー 2 Round APPROVE 済み（Blocker/Major 回収・Minor5 反映）。
> 対象: `crates/shell-host/src/main.rs` のみ（engine/hal/hal-host は無改変＝鉄律の実証）。

## 配線（コードアンカー）

- **メッセージ型**: `Request`（`Navigate/Reload/Back/Forward/Rerender{width,scale}`・`AddBookmark`）、`UserEvent`（`Rendered{frame,page_url,title,reset_scroll}`・`FontError{msg}`）。`UserEvent` は `Send`（`engine::Frame`＋String）。
- **worker**: 旧 `Browser` を `EngineWorker` に改名し UI フィールド（`address/frame/scroll/scale`）を除去。所有＝`engine/net/storage/clock/history:Vec<Entry>/pos/overlay`。
  - `make_rendered(width,scale,reset_scroll) -> Option<UserEvent>`: `display_doc()` を render し `Rendered` を組む（doc 無しは None）。借用分離は旧 `rerender`(`main.rs:183-192`) と同型（`overlay/history` の不変借用と `engine` の可変借用は別フィールドゆえ両立）。
  - `navigate/reload/back/forward/rerender -> Option<UserEvent>`・`add_bookmark()->()`。reset_scroll＝navigate/back/forward=true・reload/rerender=false。record_history/history push は従前ロジックを移設。
  - `run_worker(rx,proxy)`: `EngineWorker::new` 失敗で `FontError` 送出し return。以後 `rx.recv()` FIFO 処理し `proxy.send_event` の `Err(EventLoopClosed)` は break（握り潰し）。
- **UI(`App`)**: 所有＝`window/surface/chrome_engine(+Font)/to_worker:Sender/cursor/mods/initial_url/page_frame/scroll/address_input/address_dirty/page_url/title/loading/resize_inflight/resize_pending`。
  - `chrome_engine`: ツールバー専用 `engine::Engine`（UI が Font を別ロード）。`redraw` は `chrome_engine.parse_html→render` でツールバーを描き、`page_frame` を scroll スライス blit（合成順は現 `main.rs:519-577` 不変）。
  - 入力→依頼: Enter=`go()`（URL 正規化＋`Navigate`＋dirty=false）、char/Backspace=`address_input` 編集＋dirty=true、Alt+←→/Cmd+[]=`Back/Forward`、Cmd+r=`Reload`、Cmd+d=`AddBookmark`、Cmd+b/y=`Navigate(about:)`、リンククリック=`hit_link`(ローカル)→`Navigate`。ナビ依頼送出時に dirty=false。
  - `user_event`: `Rendered` で page_url/title stash・`!dirty` なら address_input=page_url・page_frame 差替・reset_scroll で 0/否なら新高で clamp・resize latch 解消。`FontError` で stderr+exit。
  - リサイズ coalescing: `resize_inflight` true 中は `resize_pending=true`、Rendered で inflight 解除＋pending あれば再送。
- **main**: `EventLoop::<UserEvent>::with_user_event().build()`→`create_proxy()`→`mpsc::channel`→`thread::spawn(run_worker)`→`App::new(tx)`。終了は `CloseRequested`→`el.exit()`（Sender drop で worker 収束・join せず detach）。

## 検証
- `cargo test -p shell-host`（worker ナビ実体の単体テスト＝about: ナビで history/pos/overlay/reset_scroll・既存 bookmark 永続テストを EngineWorker へ改名）＋`cargo test --workspace` 非回帰。
- 手動: `cargo run -p shell-host`＋遅延 mock で fetch 中の UI 応答（echo/scroll/再 navigate 受理）。
