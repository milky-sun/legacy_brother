# 取得の非同期化 — shell-host の worker スレッド化 [2026-7-18-async-fetch]

> 状態: 設2 設計議論中 · 最終更新: 2026-07-18 · SoT: このdoc
> **核心**: shell-host は現在 winit の単一 UI スレッドで同期 `engine.load`（各リソース timeout 15s・直列）を呼ぶため、遅いサーバで UI が固まる。これを **hal-android と同型の「worker スレッド＋同期 load/render＋結果を UI へ通知」モデル**で解消する。**engine API（同期二段 load/render）も `hal::Net`（同期 fetch）も無改変**——変更は shell 層に閉じる（鉄律に整合）。
> 昇格先予約: [`architecture/01 §8 engine API`](../architecture/01_engine_pipeline.md) に「UI を塞がない責務は shell 層（別スレッド駆動）」を 1 行追記＋**shell 層スレッド契約（host/android 共通モデル）** を [`architecture/02`](../architecture/02_hal_contract.md) の shell 契約節へ。関連 backlog（[`04`](04_backlog.md)）＝「取得の非同期化」（本 doc で消化）・「fetch の全体デッドライン」（キャンセル＝本 doc の割り切りの解消先）。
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

engine・net をブロックし得る一切を **worker スレッド**へ隔離し、UI スレッドはブロックしない操作だけを持つ。所有を跨ぐのは **`Frame`（RGBA＝`Send`）と軽量な依頼/結果メッセージのみ**——`Document`・`Engine`・`Net` は境界を越えない（∴ `Send`/`Sync` を要求しない。worker 内で生成し worker 内に留める。Android の `Session` が Send/Sync でないのと同じ不変条件）。

```mermaid
flowchart LR
    subgraph UI["UI スレッド（winit・単一）"]
        W["window / surface / softbuffer blit"]
        S["scroll・frame 保持・hit_link（ローカル）"]
        P["永続化: bookmarks/history/clock（HostStorage）"]
        A["address 入力バッファ"]
    end
    subgraph WK["worker スレッド（engine thread）"]
        E["Engine（Font 保持）"]
        N["HostNet（+ net_state Storage）"]
        H["history: Vec&lt;Document&gt; / pos / overlay / 現 Document"]
    end
    UI -->|"Request（mpsc）"| WK
    WK -->|"Rendered（EventLoopProxy user event）"| UI
```

- **worker が所有**: `Engine`（Font/グリフキャッシュ）、`HostNet`（＋Cookie/cache 用 `net_state` Storage——既に別インスタンスで分離済み `main.rs:97`）、**ナビゲーション実体**（履歴 `Vec<Document>`・`pos`・`overlay`・現 Document）。担う操作＝`Navigate`・`Reload`・`Back`・`Forward`・`Rerender`（＝リサイズ/スケール変更の再レイアウト）。これらは全て engine か net に触れる。
- **UI が所有**: window・surface・`softbuffer` blit（surface は UI スレッド専有）、`scroll` オフセット、直近 `Frame`（blit 用）、`scale`、`address` 入力バッファ、**永続化**（bookmarks/history log・`HostStorage`・`HostClock`）。担う操作＝入力処理・スクロール（現 Frame の blit オフセットのみ・ネット不要）・`hit_link`（現 Frame の links に対しローカル判定）・依頼の送出・結果適用。
- **なぜ engine を worker へ丸ごと**: `load` も `render`/`rerender` も `&mut Engine` を要り、リサイズ/back-forward の再レイアウトも engine を使う。engine を UI に残すと二重所有か再フェッチ経路の分裂を招く。丸ごと worker に置けば所有が一意で、Android の Session と構造が一致する。
- **永続化を UI に残す理由**: bookmarks/history は Document 全体を要さず `(url, title)` で足りる。worker は `Rendered` に `record: Option<(url,title)>`（成功 load のみ Some）を載せ、UI が `record_history`／`add_bookmark` を実行する。net_state Storage（Cookie/cache）だけは net と不可分ゆえ worker が持つ。

## 4. メッセージ契約 [2026-7-18-async-fetch]

**UI → worker（`std::sync::mpsc` の `Request`）**。render を伴う依頼は現在の `width`・`scale` を毎回同梱（HiDPI でモニタ跨ぎ時に scale が変わるため worker に状態を持たせず UI が真とする）:

- `Navigate { url: String, width: u32, scale: f32 }`
- `Reload { width, scale }`（worker 内で `set_force_revalidate` の on/off を閉包）
- `Back { width, scale }` / `Forward { width, scale }`
- `Rerender { width, scale }`（リサイズ・スケール変更＝再フェッチせず再レイアウト）

**worker → UI（`winit::EventLoopProxy<UserEvent>` の user event）**。winit 0.30 の `EventLoop::<UserEvent>::with_user_event()` で proxy を作り、`ApplicationHandler<UserEvent>::user_event` で受ける。`UserEvent` は `Send`（`Frame`＋String のみ）:

- `Rendered { frame: Frame, address: String, record: Option<(String, String)>, reset_scroll: bool }`
  - `address`＝表示ページの `final_url`（リダイレクト後）。`reset_scroll`＝`Navigate`/`Back`/`Forward` は true（先頭へ）・`Reload`/`Rerender` は false（現 scroll 維持——現行 `main.rs` の挙動に一致）。`record`＝成功 load のみ `Some`（about:・エラーページは None）。
  - エラー時も worker が内部でエラーページを Document 化・render して `Rendered` を返す（`record=None`）——「エラーもコンテンツ・Frame は常に有効」の既存契約（`01 §8`・Android `navigate` と同じ）。
- `FontError { msg: String }`（起動時フォント読込失敗——後述 §7）。

worker は起動時に `Engine::new`＋`ensure_font`＋`HostNet` を**自スレッド内で構築**する（∴ spawn 時に何も move-in せず `Send` 不要）。以後 `Request` を受信ループで**FIFO 処理**する。

## 5. In-flight・coalescing・キャンセルの割り切り [2026-7-18-async-fetch]

- **FIFO 処理**: worker は Request を到着順に 1 件ずつ処理する（Android の単一 HandlerThread と同じ）。ナビ系（Navigate/Reload/Back/Forward）は各々が明示的ユーザ意図ゆえ**間引かない**。∴ 15s 級の遅い load が先行すると後続がその分待つ。これは**意図的な割り切り**——真のキャンセルには進行中の同期ソケット read を中断する必要があり、それは `hal::Net` 面の変更（backlog「fetch の全体デッドライン」）。本 doc の範囲外とし、そこで解消する。
- **リサイズの coalescing**: winit の resize はドラッグ中に高頻度発火する。UI は **in-flight ラッチ**を持ち、`Rerender` を送るのは「前回の `Rerender` 結果が返るまで新規を送らない・返った時点で幅が変わっていれば 1 回だけ再送」に絞る（backlog を溜めない）。ナビ系にはラッチをかけない。
- **load 中の表示**: worker が忙しい間、UI は**直前の Frame を保持したまま blit し続ける**（scroll も現 Frame 上で効く）。UI は依頼送出時に `loading=true`、`Rendered` 受信で false にし、ツールバーに軽い読込中インジケータを出してよい（最小実装は現 Frame 据え置きのみでも可）。
- **結果の順序**: worker が単一スレッド FIFO で処理し proxy へ順に送るため、`Rendered` は依頼順に届く（並べ替え/世代番号は不要）。UI は届いた順に適用すればよい。

## 6. address 入力バッファの分離（async が生む新しい競合） [2026-7-18-async-fetch]

同期版では load 中 UI が固まるため「load 中にアドレスバーへ入力する」状態は起き得なかった。非同期化で初めて可能になり、`Rendered.address` で `address` を上書きすると**入力中の文字を破壊**し得る。

- **対策**: UI は「依頼送出後に `address` がユーザ編集されたか」のフラグを持ち、編集済みなら `Rendered.address` を**上書きしない**（未編集なら final_url を反映＝現行挙動を保存）。表示専用の「現ページ URL」と編集バッファを完全分離するのが本筋だが、まずはこのフラグで現行 UX（Enter 後にバーへ final_url を表示）を保ちつつ回帰を防ぐ。

## 7. 起動・エラー経路 [2026-7-18-async-fetch]

- **起動時フォント**: 現状 `Browser::new` が `HostFontProvider`＋`ensure_font` を実行し失敗で `App` 起動を止める（`main.rs:90-92`）。worker 化後はこれが worker 起動時へ移る。失敗時 worker は `FontError` を UI へ送り、UI はエラーダイアログ相当（最小＝stderr＋終了、または about: エラーページ）を出す。**ログ機構**＝host は既存の `eprintln!`/stderr（デモ特例 §5.1 の「デバッグ可能なログ機構」条件を満たす）。
- **初期表示**: `resumed` での初回 `navigate`（`main.rs:683`）は、UI が worker へ `Navigate` を送る形に置換。worker 構築完了前に依頼が来ても mpsc がバッファするので取りこぼさない。
- **終了**: `App` drop で `Request` チャネルを閉じ、worker は受信終了で `join`（進行中の load 完了を待つ・最大 15s）。ぶら下がりスレッドを残さない。

## 8. 検証方針 [2026-7-18-async-fetch]

- **ホスト決定的テスト**: worker のナビゲーション実体（履歴/pos/overlay 遷移・record 判定・reset_scroll 判定）を、mpsc をポンプする単体テストで検証（Frame の中身は既存 engine テストに委譲）。既存 `cargo test --workspace` を割らない。
- **手動視認**: 遅延サーバ（`file://` は即時ゆえ、遅い HTTPS または意図的に遅延させた mock）へ navigate し、fetch 中にスクロール・アドレスバー入力・別ページへの再 navigate が固まらないことを確認。`cargo run -p shell-host`。
- **非回帰**: 通常サイトの表示・戻る/進む（再フェッチしない契約）・リロード（force_revalidate）・リサイズ再レイアウト・リンククリック・ブックマーク/履歴が従前どおりであること。
- 独立レビュー（reviewer サブエージェント・[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)）を APPROVE まで回す（観点＝矛盾/他文書整合/既存実装整合/実装十分性・特にスレッド所有と `Send` 境界・address 競合）。

## 参考文献

- winit `EventLoopProxy` / user event（0.30 の `with_user_event`・`ApplicationHandler::user_event`）: <https://docs.rs/winit/0.30.13/winit/event_loop/struct.EventLoopProxy.html>
- 既存の同型設計（Android の engine thread）: [`roadmap/02_android_port.md`](02_android_port.md) §スレッド契約。
