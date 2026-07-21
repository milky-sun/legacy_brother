# エラー overlay からの reload の履歴破壊（バグ修正）

> **これは何か**: エラーページ（`overlay`）表示中にリロードして成功すると、現在の履歴エントリを**別 URL の内容で上書き**してしまい、直前に見ていたページが履歴から消えるデータ損失バグ。shell 層のナビ状態（`nav-shell` closure）の実バグ。
> **昇格先**: [`architecture/01 §エラーの契約`](../architecture/01_engine_pipeline.md)（既に「エラー表示は履歴に積まない」を持つ shell↔engine 境界契約の場所へ 1 文追記）。
> **closure**: `nav-shell`（既存・[`GLOSSARY`](../GLOSSARY.md)）。新設しない。
> **状態**: 設3=実0 設計確定（独立設計レビュー APPROVE・2026-07-21・デモ特例 §5.1） · 最終更新: 2026-07-21 · SoT: このdoc（昇格までの一時 SoT。昇格後は architecture/01）

## 1. バグの機構 [2026-7-21-nav-shell]

worker（`crates/shell-host/src/main.rs` の `EngineWorker`）は 3 つのナビ状態を持つ:

- `history: Vec<Entry>` — 成功ページの履歴スタック（Document を保持）
- `pos: usize` — 現在位置
- `overlay: Option<Document>` — **履歴に積まない一時表示**（エラーページ等）。`display_doc()` は overlay を最優先で返す

再現シナリオ（データ損失）:

1. ページ **A** を表示中。`history=[A]`, `pos=0`, `overlay=None`。
2. **B** へ navigate が失敗（DNS/接続/timeout 等）。`navigate()` の Err パスでエラーページを生成し `overlay=Some(error(B))` を置く。**このエラー doc の `final_url` は B**。`history=[A]`・`pos=0` は不変（＝正しい。エラーは積まない契約）。
3. ユーザがエラーページの「Cmd+R で再試行」導線に従いリロード。`reload()` は `url = display_doc().final_url` ＝ **B** を load する。
4. B が今度は成功すると、`reload()` の成功パスは「履歴位置を保って差し替え」＝ `history[pos] = Entry{B}` を実行。**`history[0]` の A が B で上書きされ、A が履歴から消える**。

`reload()` は「同じページの再取得」を前提に `history[pos]` を in-place 置換する設計だが、overlay 表示中は `display_doc()` が返す URL が**現在の履歴エントリ（A）ではなく overlay（B）**なので、置換対象を取り違える。エラーページの「再試行」導線が主要な踏み口。

なお `history` が**空**のケース（初回 navigate 失敗→reload 成功）は現行コードの `is_empty()` 分岐で push されるため既に正常。バグは「**history 非空 × overlay あり**」の reload 成功時に限る。

## 2. 修正方針 [2026-7-21-nav-shell]

**reload 成功時に overlay の有無で分岐する**:

- **overlay あり**（＝エラー表示からの reload）で成功 → **navigate 扱い**にする。`navigate()` の成功パスと同じく、forward 履歴を切り捨て → `history.push` → `pos` を末尾へ進める → 閲覧履歴ログに記録（`record_history`）→ scroll をリセット（`reset_scroll=true`）。overlay を解消。
- **overlay なし**（＝通常ページの reload）で成功 → **従来どおり in-place 置換**（`history[pos]` を差し替え、`history` 空なら push、scroll は維持 `reset_scroll=false`）。挙動不変。

> **実装順序の注意**: 現行成功パスは冒頭で `self.overlay = None` を実行する。分岐判定に使う overlay 有無は**この解消より前に捕える**（例 `let from_overlay = self.overlay.is_some();` を `load_or_internal` 呼び出し前後・かつ overlay クリア前に取る）。クリア後に判定すると常に in-place 経路へ落ち、修正が無効化される。

失敗時は従来どおり overlay にエラーページを再セットし、`history`/`pos` は不変。

### なぜ navigate 扱いが正しいか

overlay は「履歴外の別 URL の一時表示」であって「現在の履歴エントリの上書き対象」ではない。エラー表示が解消して目的ページ B に初めて到達した瞬間は、意味論上 **B への navigate が成功したのと等価**。したがって B は新規エントリとして積み、A は履歴に残って「戻る」で到達可能であるべき。

実ブラウザの挙動と一致する: A にいて B へ移動失敗（アドレスバーは B・エラーページ表示）→ 再読み込みで B が成功すると、B は履歴に追加され「戻る」で A に戻れる（WHATWG HTML の navigation 意味論——失敗した navigation の後に成功した navigation が通常の session history entry を作る）。in-place 置換は「reload＝同一ドキュメントの置き換え（`reload` は既存エントリを replace）」という前提が overlay 経路で崩れることによる取り違えである。

## 3. エッジケースと不変条件 [2026-7-21-nav-shell]

| 状況 | 修正後の挙動 |
|---|---|
| overlay なし・history 非空・reload 成功 | in-place 置換（`len`/`pos` 不変・scroll 維持）＝**従来と同一** |
| overlay なし・history 空・reload 成功 | push・`pos=0`（現行の `is_empty` 分岐と同じ・到達は display_doc が None を返さない限り無いが防御的に維持） |
| overlay あり・history 非空・reload 成功 | **push（A 生存）・`pos` 末尾・record_history・scroll リセット**＝**修正の核心** |
| overlay あり・history 空・reload 成功 | push・`pos=0`・record_history（初回 navigate 失敗→reload 成功。従来は push するが記録漏れ→**記録するよう改善**） |
| reload 失敗（overlay 有無問わず） | overlay にエラー再セット・`history`/`pos` 不変＝**従来と同一** |

## 4. 検証（ホスト完全検証）[2026-7-21-nav-shell]

`crates/shell-host/src/main.rs` の `#[cfg(test)]` に回帰テストを追加する（`parse_html(bytes, base_url)` が `final_url=base_url` を焼くことを利用し、overlay を手で仕込んで about: ページの reload 成功を検証——ネット不要）:

- **新規** `worker_error_overlay_reload_pushes_not_replaces`: `navigate(about:home)` で `history=[home]`/`pos=0` → `final_url=about:bookmarks` のエラー doc を `overlay` に仕込む → `reload()` 成功で `history.len()==2`・`pos==1`・`history[0].final_url=="about:home"`（A 生存）・`overlay` 解消・`reset_scroll==true` を確認。
- **既存不変** `worker_reload_replaces_in_place`（overlay なしの in-place 置換）・`worker_navigate_failure_sets_overlay_not_history`・back/forward 系は変更なしで緑を維持。

> **テスト範囲の明示（過剰主張回避）**: 上記テストは overlay URL に `about:bookmarks` を使うため、`record_history` は about: を skip（実装 206-208 行）し**永続履歴ログには載らない**。したがって本テストが検証するのは**中核のデータ損失修正（置換でなく push・A 生存）**であって、§3 表 row4 の「record_history するようになった」副次改善はここでは観測対象外（storage 分離を要し parallel test で env 競合するため補助テストは足さない）。副次改善は `navigate()` 成功パスの逐語流用で担保する。

`cargo test --workspace` 全緑を確認する。engine/hal/paint など core は無改変（shell-host 内で完結＝鉄律実証）。

## 5. 昇格先の予約 [2026-7-21-nav-shell]

検証完了後、[`architecture/01 §エラーの契約`](../architecture/01_engine_pipeline.md) に次の 1 文を追記して昇格し、本 doc と [`backlog`](04_backlog.md) の該当行を撤去する:

> エラー表示（overlay）からのリロードで load が成功した場合は、現在の履歴エントリを置換せず**新規エントリとして積む（navigate 扱い）**——overlay は履歴外の別 URL の一時表示であり、置換対象ではないため。
