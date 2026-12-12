# 取得の非同期化 — shell-host の worker スレッド化 [2026-7-18-async-fetch]

> 状態: 実2b 実装済・検証要 · 最終更新: 2026-07-18 · SoT: このdoc
> 実装＝`crates/shell-host/src/main.rs`（worker/UI 分割・Request/UserEvent・mpsc+EventLoopProxy）。`cargo test -p shell-host`=10 passed・`--workspace` 非回帰・build/clippy 通過・起動スモーク 5s 非 panic。engine/hal/hal-host 無改変。**設計 2 Round＋実装 1 Round の独立レビュー APPROVE 済**（Minor 回収済）。**残＝手動視覚確認（人間・要ディスプレイ：遅延 fetch 中の echo/scroll/再 navigate 非停止）・architecture 昇格 ratify（人間・検証後）**。
> **核心**: shell-host は現在 winit の単一 UI スレッドで同期 `engine.load`（各リソース timeout 15s・直列）を呼ぶため、遅いサーバで UI が固まる。これを **hal-android と同型の「worker スレッド＋同期 load/render＋結果を UI へ通知」モデル**で解消する。**engine API（同期二段 load/render）も `hal::Net`（同期 fetch）も無改変**——変更は shell 層に閉じる（鉄律に整合）。
> 昇格先予約: [`architecture/01 §8 engine API`](../architecture/01_engine_pipeline.md) に「UI を塞がない責務は shell 層（別スレッド駆動）」を 1 行追記＋**shell 層スレッド契約（host/android 共通モデル）** を [`architecture/02`](../architecture/02_hal_contract.md) の shell 契約節へ。関連 backlog（[`04`](04_backlog.md)）＝「取得の非同期化」（本 doc で消化）・「fetch の全体デッドライン」（キャンセル＝本 doc の割り切りの解消先）・「HostStorage の atomic 書き込み」（本 doc §7 で起票）。
> 前提: [`architecture/00 §三層`](../architecture/00_overview.md)・[`01 §8`](../architecture/01_engine_pipeline.md)・[`roadmap/02 §スレッド契約`](02_android_port.md)（Android の既存モデル＝本設計の下敷き）。

## 1. 課題と制約 [2026-7-18-async-fetch]

現状（`crates/shell-host/src/main.rs`）は winit/UI スレッド単一で回り、`Browser::navigate`／`reload` が同期で `engine.load(url, &net)` を呼ぶ（`main.rs:226`）。`load` は HTML 本体に加え外部 CSS・画像を**直列同期取得**するため、遅い/無応答サーバでは最大 15s×リソース数だけイベントループがブロックし、スクロール・入力・再描画すべてが固まる。

**制約（鉄律の帰結）**:
- **engine API を変えない**: `load(url, hal) -> Result<Document>` と `render(document, 幅, scale) -> Frame` の同期二段（[`01 §8`](../architecture/01_engine_pipeline.md)）は core・no_std の純粋計算契約。ここを async 化すると core に executor/futures が漏れ、Android・no_std 移植性を壊す。
- **`hal::Net::fetch` を変えない**: 同期 trait（`crates/hal/src/lib.rs`）。async trait 化は全 HAL 実装（hal-host・hal-android）と core に波及する面変更。
- ゆえに**非同期化は shell 層の責務**として実装する。これは既に [`01 §8`](../architecture/01_engine_pipeline.md) が「ナビ状態は shell の責務・engine は純粋計算」と規定した線に沿う。

## 2. 方式選定 [2026-7-18-async-fetch]

| 案 | 内容 | 判定 |
|---|---|---|
| A. async trait 化 | `hal::Net::fetch` を async・engine を async 化 | **不可**。core に executor が漏れ no_std/移植性を破壊（鉄律違反）。 |
| B. worker スレッド | engine+net を専用スレッドへ隔離し、UI は依頼を投げて結果を受ける | **採用**。trait/engine 無改変・同期のまま UI 無停止。 |
| C. UI 内でノンブロッキング fetch | `load` の内部を分解して部分取得 | 不可。`load` は fetch↔パース↔サブリソース取得が絡み分離不能。engine 面変更が要る。 |

**案 B を採用**。これは hal-android が既に採った設計と**同型**である（[`roadmap/02 §スレッド契約`](02_android_port.md):134-140）: Android は Java の単一 HandlerThread（engine thread）へ UI から `post` し、worker が同期 `NativeEngine.navigate` を呼ぶ）。Android 設計で「executor を持ち込むのは過剰装備」として async を却下した判断（`02_android_port.md`:38）を host にも継承する。**両 shell が同一のスレッドモデルに収束する**ことは、鉄律（移植性・同型性）の裏書きになる。

## 3. スレッド所有モデル [2026-7-18-async-fetch]

engine・net・**永続化**をブロックし得る／状態を持つ一切を **worker スレッド**へ隔離し、UI スレッドはブロックしない操作だけを持つ。所有を跨ぐのは **`Frame`（RGBA＝`Send`）と軽量な依頼／結果メッセージのみ**——`Document`・`Engine`・`Net`・`Storage` は境界を越えない（∴ `Send`/`Sync` を要求しない。worker 内で生成し worker 内に留める。Android の `Session` が Send/Sync でないのと同じ不変条件）。

```mermaid
flowchart LR
    subgraph UI["UI スレッド（winit・単一）"]
        W["window / surface / softbuffer blit"]
        C["chrome_engine（ツールバー専用 Engine＋Font）"]
        S["scroll・page Frame 保持・hit_link（ローカル）"]
        A["address_input / dirty・page_url/title stash"]
    end
    subgraph WK["worker スレッド（engine thread）"]
        E["Engine（ページ用・Font 保持）"]
        N["HostNet（+ net_state Storage）"]
        ST["HostStorage 全部（bookmarks/history/cookies/cache）+ HostClock"]
        H["history: Vec&lt;Document&gt; / pos / overlay / 現 Document"]
    end
    UI -->|"Request（mpsc）"| WK
    WK -->|"Rendered（EventLoopProxy user event）"| UI
```

- **worker が所有**: `Engine`（ページ用・Font/グリフキャッシュ）、`HostNet`（＋Cookie/cache 用 `net_state` Storage）、**全 `HostStorage`（bookmarks/history/cookies/cache）＋`HostClock`**、**ナビゲーション実体**（履歴 `Vec<Document>`・`pos`・`overlay`・現 Document）。担う操作＝`Navigate`・`Reload`・`Back`・`Forward`・`Rerender`・`AddBookmark`。
- **永続化を worker へ寄せる理由（レビュー B1/M1 を受けた再設計）**: 全ての永続操作が worker 側状態に結びつく——(a) `record_history` は「成功 load」判定（worker のみが知る）で書く、(b) `add_bookmark` は現ページ `(final_url, title)`（＝worker の `display_doc`）を要る、(c) `about:bookmarks`／`about:history` は**ページコンテンツ**として bookmarks/history を読んで描く（worker の `internal_page_html`→load 経路）。∴ storage を worker に置くと全経路が単一スレッド内で閉じ、UI ⇄ storage の分割競合が消える（当初案の「永続化を UI に残す」は about: ページ・record・add_bookmark が UI から Document/成功判定を要求して破綻するため撤回）。
- **UI が所有**: window・surface・`softbuffer` blit、**chrome 描画用の第二 `Engine`（`chrome_engine`）＋その Font**（§3.1）、`scroll`、直近ページ `Frame`（blit・`max_scroll`・`hit_link` 用）、`scale`、cursor/mods、`address_input`（編集バッファ）＋`address_dirty`、`page_url`／`title`（worker から来た現ページ identity の stash＝アドレスバー表示・ウィンドウタイトル用）。担う操作＝入力処理、スクロール（現 Frame の blit オフセットのみ・ネット不要）、`hit_link`（現 Frame の links にローカル判定）、URL 正規化（現 `go()` 相当）、依頼送出、結果適用。

### 3.1 chrome（ツールバー）描画の分離 [2026-7-18-async-fetch]

現 shell-host はツールバーを**ページと同じ engine で毎 redraw 描画**する（dogfooding。`main.rs:519-533` が `toolbar_html`→`parse_html`→`render`、`main.rs:552-561` で帯＋frame＋区切り線を合成）。engine を worker 専有にすると UI はツールバーを描けず、しかも worker が 15s 級 load でブロック中はその engine が塞がり**「load 中にアドレスバーへ打っても echo できない」**——本設計が守るべき中心 UX（load 中も UI 応答）を崩す。

- **決定**: UI スレッドが **chrome 専用の第二 `Engine`（`chrome_engine`）を独立に保持**する（自前の Font を持つ）。ツールバーは従来どおり `toolbar_html`→`chrome_engine.parse_html`→`render` で毎 redraw 描く。chrome_engine はネットに触れないため**worker の load 中も常に応答**し、アドレスバー echo が保たれる。
- **Font 二重ロードの許容**: chrome_engine は Font を worker のページ engine と別に読む（`HostFontProvider::new` を 2 回呼ぶだけで成立）。主コストは**フォントバイト列（TTF 本体・システムフォントは数十 MB 級）の二重保持**であって、グリフキャッシュ増ではない（chrome は ASCII ツールバーのみ描くのでキャッシュ増は極小）。**FontCtx をスレッド跨ぎ共有しない**理由: 共有には Mutex が要り、worker が load 中に FontCtx を握れば UI 描画が待たされ、非同期化の目的を自壊させる。スレッド毎に独立 FontCtx を持つのが正しい（ホストのメモリ余裕で二重ロードを許容。Android は engine thread が UI と別なだけでこの二重化は不要＝shell-host 固有の事情）。任意最適化＝フォントバイト列だけ `Arc<[u8]>` で共有し FontCtx/cache はスレッド別、も可（本 closure では二重ロードで足りる）。
- **却下案**: 「worker にツールバーも合成させる」は、キー入力ごとに worker 往復が要り load 中は echo 不能＝むしろ悪化するため不可。

## 4. メッセージ契約 [2026-7-18-async-fetch]

**UI → worker（`std::sync::mpsc` の `Request`）**。render を伴う依頼は現在の `width`・`scale` を毎回同梱（HiDPI でモニタ跨ぎ時に scale が変わるため worker に状態を持たせず UI が真とする）:

- `Navigate { url: String, width: u32, scale: f32 }` — url は **UI が正規化済みの確定 URL**（scheme 補完・trim＝現 `go()`(`main.rs:301-314`) の処理を UI 側で行う）。`about:`／`file://`／`https://` 補完を含む。リンククリック・Cmd+B/Y もこの依頼に集約。
- `Reload { width, scale }` — worker が現 `display_doc().final_url` を URL 源にし（`self.address` fallback は不要）、`set_force_revalidate` を on→load→off で閉包。**履歴ログには記録しない**（現挙動）。
- `Back { width, scale }` / `Forward { width, scale }`
- `Rerender { width, scale }` — 再フェッチせず再レイアウト（リサイズ・スケール変更）。
- `AddBookmark` — worker が現ページ `(final_url, title)` を bookmarks へ（`about:` は現 `add_bookmark` 同様スキップ）。render 結果を返さない fire-and-forget。

**worker → UI（`winit::EventLoopProxy<UserEvent>` の user event）**。winit 0.30 の `EventLoop::<UserEvent>::with_user_event().build()` で proxy を作り、`ApplicationHandler<UserEvent>::user_event` で受ける。`UserEvent` は `Send`（`Frame`＋String のみ）:

- `Rendered { frame: Frame, page_url: String, title: String, reset_scroll: bool }`
  - `page_url`／`title`＝**常に**現表示ページの identity（条件付き `record` でなく毎回）。UI はこれを stash し、ウィンドウタイトル（`set_title`）とアドレスバー表示（`!address_dirty` 時）に使う。back/forward/reload/`about:`/エラーページでも正しく運ぶ（**M1 の解消**）。
  - `reset_scroll`＝`Navigate`/`Back`/`Forward` は true（先頭へ）・`Reload`/`Rerender` は false（現 scroll 維持）。false のとき UI は**新 `frame.height` で `scroll` を再クランプ**（現 `Resized`(`main.rs:696-702`) の挙動を保存・**m3 の解消**）。
  - **履歴ログ永続は worker が内部で行う**（成功 load のみ `record_history`）。∴ Rendered に記録シグナルは載せない（当初案の `record` フィールドは廃止）。
  - **エラー時も** worker がエラーページを Document 化・render して Rendered を返す（`page_url`=対象 URL・`title`=エラーページ title・reset_scroll=true）。「エラーもコンテンツ・Frame は常に有効」の既存契約（`01 §8`・Android `navigate` と同じ）。
- `FontError { msg: String }`（起動時のページ engine 側フォント読込失敗——§7）。

worker は起動時に `Engine`・Font・`HostNet`・全 `HostStorage`・`HostClock` を**自スレッド内で構築**する（∴ spawn 時に move-in するのは `Receiver<Request>` と `EventLoopProxy<UserEvent>` のみ＝ともに `Send`。`Engine`/`Net`/`Storage`/`Document` は `Send` 不要）。以後 `Request` を受信ループで**FIFO 処理**する。`proxy.send_event` が `Err(EventLoopClosed)` を返す（窓を閉じた直後の競合）場合は**握り潰す**——次の `recv` が Err になりループ終了へ収束する（unwrap/panic しない）。

## 5. In-flight・coalescing・キャンセルの割り切り [2026-7-18-async-fetch]

- **FIFO 処理**: worker は Request を到着順に 1 件ずつ処理する（Android の単一 HandlerThread と同じ）。ナビ系（Navigate/Reload/Back/Forward）は各々が明示的ユーザ意図ゆえ**間引かない**。∴ 15s 級の遅い load が先行すると後続がその分待つ。これは**意図的な割り切り**——真のキャンセルには進行中の同期ソケット read を中断する必要があり、それは `hal::Net` 面の変更（backlog「fetch の全体デッドライン」）。本 doc の範囲外とし、そこで解消する。→ 2026-12-12（T-36）: 全体の期限 60 秒で、遅い load が後続を待たせる長さに上限が付いた（キャンセルそのものは無い）。
- **リサイズの coalescing**: winit の resize はドラッグ中に高頻度発火する。UI は **in-flight ラッチ**を持ち、`Rerender` を送るのは「前回の `Rerender` 結果が返るまで新規を送らない・返った時点で幅が変わっていれば 1 回だけ再送」に絞る（backlog を溜めない）。ナビ系にはラッチをかけない。
- **load 中の表示**: worker ビジー中、UI は**直前のページ Frame を保持したまま blit し続ける**（scroll も現 Frame 上で効く）。**アドレスバーは chrome_engine で live に echo される**（§3.1）。UI は依頼送出時に `loading=true`、`Rendered` 受信で false にし、ツールバーに軽い読込中ヒントを出してよい（最小実装は現 Frame 据え置きのみでも可）。
- **結果の順序**: worker が単一スレッド FIFO で処理し proxy へ順に送るため、`Rendered` は依頼順に届く（並べ替え／世代番号は不要）。UI は届いた順に適用すればよい。

## 6. address 入力バッファと現ページ identity の分離 [2026-7-18-async-fetch]

同期版では load 中 UI が固まるため「load 中にアドレスバーへ入力する」状態は起き得なかった。非同期化で初めて可能になり、`Rendered.page_url` で編集中バッファを上書きすると**入力中の文字を破壊**し得る。当初案（§旧6 の暫定フラグ）を、identity 分離として恒久化する:

- `address_input: String`（編集バッファ・アドレスバー表示元）と `page_url: String`（現表示ページの final_url＝`Rendered` stash）を**分離**する。
- `address_dirty: bool`: ユーザがバーを編集（文字 push／Backspace）したら true。**ナビゲーション依頼を送るたび**（Enter/`go`・Back・Forward・Reload・Cmd+B/Y・リンククリック）false にクリアする（＝クリアの時点を一意に定義。**m6 の解消**）。
- `Rendered` 受信時: `page_url`／`title` を stash、`!address_dirty` なら `address_input = page_url`（現 UX＝現ページ URL 表示を保存）、dirty 中は上書きしない（打鍵を破壊しない）。
- `add_bookmark` は入力バッファでなく worker の現ページ `(final_url, title)` を使う（`AddBookmark` 依頼で worker 側完結。UI が古い identity を持つ危険を排除）。

## 7. 起動・spawn・エラー・終了 [2026-7-18-async-fetch]

- **spawn と保持**: worker の `std::thread::spawn` は **`main` で 1 回だけ**行う（`resumed` は winit で複数回呼ばれ得る＋`mpsc::Receiver` は非 Clone ゆえ `resumed` 内 spawn は二重 spawn/受信器分裂で破綻する——spawn を event loop 開始前の `main` に固定して回避）。`main` は `EventLoop::<UserEvent>::with_user_event().build()`→`event_loop.create_proxy()`→`mpsc::channel()` を作り、`thread::spawn(move || run_worker(rx, proxy))` してから `App::new(tx)`（`App` は `to_worker: Sender<Request>` を保持）。`App` は `impl ApplicationHandler<UserEvent>` として `user_event(&mut self, el, ev: UserEvent)` を追加実装する。
- **初回描画**: `resumed` で `Navigate { url: initial_url, .. }` を送出（現 `main.rs:683` の初回 navigate 置換）。初回 `Rendered` 到着前は page Frame=None → ツールバー（空 address）＋ページ域は背景色で blit。worker 構築前に依頼が来ても mpsc がバッファするので取りこぼさない。
- **起動時フォント**: フォント読込失敗は**ページ engine・chrome_engine とも fatal に一本化**する。`render()` はフォント未設定で panic する（`engine/src/lib.rs:177` の `ensure_font` 前提 expect）ため、「失敗フォントを要するエラーページを render して表示」は実行不能（＝about: エラーページ案は採らない）。ページ engine 失敗は worker が `FontError` を送り UI は stderr＋`exit`、chrome_engine 失敗は UI 起動時（`App` 構築）に stderr＋終了（現 `Browser::new` の失敗即終了 `main.rs:88-92` に相当）。両者は同一 TTF を数百 ms 差で読むため、片方成功で他方失敗は稀ケース。**ログ機構**＝host は既存の `eprintln!`／stderr（デモ特例 [`§5.1`](../DEVELOPMENT.md) の「デバッグ可能なログ機構」条件を満たす）。
- **終了**: window `CloseRequested` で `to_worker`（Sender）を drop → worker は `recv` が Err になり現操作完了後にループ終了。UI は **worker を join せず detach**（`JoinHandle` を保持しない）してプロセス終了に委ねる。**理由**: (a) join は進行中 load が最大 15s 残ると**ウィンドウを閉じても 15s ハング**する悪 UX、(b) storage 読取は壊れ JSON を空扱いする寛容設計（`load_*` の `unwrap_or_default`＝`main.rs:120,133`）ゆえ、万一 detach が `put` を中断してもプロセスは panic せず次回起動で空リセットに留まる。
- **付記（backlog 起票）**: 現 `HostStorage::put` は `std::fs::write`（`hal-host/src/storage.rs`）で**非 atomic**。detach 中断で部分書きが起きると、**単一キーファイル＝当該カテゴリ全体**を失い得る（`record_history` は毎回 history 全ログを 1 キーへ再直列化するため `main.rs:161-173`、最悪で履歴 500 件全損）。寛容読取で panic はしないが blast radius は 1 entry でなくカテゴリ全体。**temp 書き＋rename の atomic 化**を backlog へ起票（本 doc の範囲は非同期化に絞り、storage 堅牢化は別 closure）。

## 8. 検証方針 [2026-7-18-async-fetch]

- **ホスト決定的テスト**: worker のナビゲーション実体（履歴/pos/overlay 遷移・`reset_scroll` 判定・`record_history`／`add_bookmark` の storage 反映・`about:` ページ生成）を、mpsc をポンプする単体テストで検証（Frame の中身は既存 engine テストに委譲）。既存 `cargo test --workspace` を割らない。
- **手動視認**: 遅延サーバ（`file://` は即時ゆえ、遅い HTTPS または意図的に遅延させた mock）へ navigate し、fetch 中に「スクロール・アドレスバー入力（echo される）・別ページへの再 navigate 依頼」で **UI が固まらない**ことを確認。ただし**新ページの表示は先行 load 完了まで最大 15s 待つ**（FIFO・キャンセル無し）＝見るのは **UI 応答性であり表示即時性ではない**（§5・**m7 の明確化**）。`cargo run -p shell-host`。
- **非回帰**: 通常サイトの表示・戻る/進む（再フェッチしない契約）・リロード（force_revalidate）・リサイズ再レイアウト＋scroll 再クランプ・リンククリック・ブックマーク/履歴・`about:` ページ・ウィンドウタイトル更新が従前どおりであること。
- 独立コードレビュー（reviewer サブエージェント・[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)）を APPROVE まで回す（観点＝矛盾/他文書整合/既存実装整合/実装十分性・特にスレッド所有と `Send` 境界・chrome_engine 分離・address 競合・detach）。

## 参考文献

- winit `EventLoopProxy` / user event（0.30 の `with_user_event`・`ApplicationHandler::user_event`）: <https://docs.rs/winit/0.30.13/winit/event_loop/struct.EventLoopProxy.html>
- 既存の同型設計（Android の engine thread）: [`roadmap/02_android_port.md`](02_android_port.md) §スレッド契約。
