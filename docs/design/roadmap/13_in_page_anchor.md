# ページ内リンク — 同一ページ `#anchor` へのスクロール [2026-7-21-anchor]

> 状態: 設計中（backlog「ページ内リンク」を起票）· 最終更新: 2026-07-21 · SoT: このdoc
> **昇格先予約**: 設計確定・実装・ホスト検証で [`architecture/01 §URL 解決`](../architecture/01_engine_pipeline.md)（リンク領域）＋[`§8 engine API`](../architecture/01_engine_pipeline.md)（`Frame`/`LinkArea`）へ吸収し、本 doc を撤去する。
> **前提**: [`architecture/01 §8`](../architecture/01_engine_pipeline.md)（`Frame`/`LinkArea`・同期二段 load/render）・[`§URL 解決`](../architecture/01_engine_pipeline.md)（`urlmin` は fragment を捨てる契約）。shell のスクロール（shell-host＝`App.scroll`・Android＝`EngineThread.scrollY`）。

## 1. 課題 [2026-7-21-anchor]

🔗依存: url-resolution（fragment 保持）; render-pipeline（`Frame.links`）

`urlmin` は fragment（`#...`）を parse/resolve の最初期で捨て、fragment のみの参照は `None`（[`urlmin`](../../../crates/urlmin/src/lib.rs) の契約）。ゆえに `<a href="#foo">` は `collect_links` で解決不能として**スキップされ、クリックしても何も起きない**。目次・「ページ先頭へ」等の同一ページ内ジャンプが効かない（レガシー/モダン両サイトで頻出）。

## 2. 方式＝engine が同一ページアンカーを分類し目標 Y を LinkArea に焼く [2026-7-21-anchor]

**`Frame` に別のアンカーマップは足さない**。engine が `collect_links` 時に、同一ページ `#foo` リンクの**目標スクロール Y** を解決して各 `LinkArea.anchor_y` に載せる。shell はヒットテストで得た `LinkArea` から `anchor_y` を読み、あればそこへ絶対スクロールする（無ければ従来どおり `href` へ navigate）。engine 純粋計算のまま・鉄律を保つ。

### 2.1 engine（`crates/engine`）

- **`LinkArea.anchor_y: Option<f32>` を追加**（`Some(y)`＝同一ページ内ジャンプ・ページ Y 物理 px／`None`＝従来の navigate）。
- **アンカー位置の収集（`collect_anchors`）**: `render` 内で layout `tree` が生きている間に DOM を走査し、`id` 属性を持つ要素（および `<a name>`）の arena index を集め、その index の Y を引いて `name → ページ Y（CSS px）` の対応を作る（同名は先勝ち）。Y の引き方（`box_y`）は 2 段:
  1. **box を持つ要素**: `BlockBox`/`ImageBox`/`VideoBox` の `node` が一致 → その矩形 Y（block=`border_rect.y`・置換=`rect.y`）。見出し `<h2 id>`・`<div id>`・`<img>`/`<video>` を確実にカバー。
  2. **`<a>` アンカー（内容あり）**: box が無ければ `tree.runs` の `link`（最近傍 `<a>` の arena index）が一致する**最初の run の `rect.y`**。`<a name="sec">目次</a>`・`<a id="x">text</a>` 等、**レガシー TOC で主流の内容つき `<a name>`** をカバー（Minor-1 回収）。
  - **意図的割り切り**: **空アンカー `<a name></a>`（内容ゼロ＝run も box も無い）と、非 `<a>` のインライン id（`<span id>` 等・run の `link` は最近傍 `<a>` を指し span を指さない）は未解決＝no-op**。次段の拡張余地は §5。
- **リンク分類（`collect_links` の `make_link` 化）**: 各リンクの生 href（`find_href`）を:
  - **`#` で始まる（pure fragment）** → 同一ページアンカー。`#` 以降の名前をアンカー対応から引く。**見つかれば** `LinkArea{ rect, href=現ページ URL（実際には未使用・下記）, anchor_y=Some(y) }`、**見つからない/bare `#`** は**スキップ**（no-op）。
  - **それ以外**（通常 URL・`path#foo`）→ 従来どおり `resolve_href`（fragment は `urlmin` が落とす）で絶対化し `anchor_y=None` で navigate。`path#foo` の**別ページアンカーはスクロールせず path へ navigate**（cross-page scroll は §5 のスコープ外）。
  - **アンカー LinkArea の `href` は未使用**（shell は `anchor_y` を読み、Android は `anchor_y.is_some()` で除外＝下記 2.3）。実装は `base.to_string()`（`doc.final_url` の正規化形）を素直に載せてよい（Android フィルタ判定と debug 可視性のため空文字にはしない）。
- **scale（観察-1 採用＝1 箇所集約）**: `collect_anchors`/`make_link` は `anchor_y` を **CSS px のまま**載せ、`render` の**既存 scale ループ**（`for l in &mut links` で `l.rect` を scale する箇所）で `if let Some(y) = &mut l.anchor_y { *y *= scale; }` と rect と同じ場所で physical 化する（scale 規約変更時の直し忘れを防ぐ）。

### 2.2 shell-host（`crates/shell-host`・ホスト完全検証）

- `hit_link(page_x, page_y)` の戻りを `Option<ClickAction>` に変更（`enum ClickAction { Navigate(String), Anchor(f32) }`）。ヒットした `LinkArea` の `anchor_y` で分岐。
- クリック処理: `Navigate(href)` → 従来 `nav_url`。`Anchor(y)` → `self.scroll = y.clamp(0.0, max_scroll)`（既存 `reset_scroll` と同じ絶対代入）→ `request_redraw`（再フェッチ無し・その場スクロール）。

### 2.3 hal-android（`crates/hal-android`・退行防止の最小変更）

- `Session::hit_link` は **`anchor_y.is_some()` のリンクをスキップ**し、navigate リンク（`anchor_y==None`）の href だけ返す。これにより Android で `#foo` クリックが「現ページ URL へ navigate＝**reload**」になる退行を防ぐ（現状の「アンカー＝no-op」を保つ）。
- **Android の実アンカースクロール UI（絶対 `setScrollY`＋onLink 分岐）は follow-up（device タスク）**。engine 側は共有ゆえ本 closure で載る。Android は実機必須の段で消化する（現在実機未接続）。

## 3. 実装差分 [2026-7-21-anchor]

- `crates/engine/src/lib.rs`: `LinkArea` に `anchor_y: Option<f32>`（CSS px で格納）。`collect_anchors(doc, tree) -> Vec<(String, f32)>`（DOM 走査＋`box_y`＝box→run link の 2 段）。`make_link(rect, raw_href, base, anchors) -> Option<LinkArea>`（§2.1 分類）。`collect_links` の 3 ループ（runs/images/videos）を `make_link` 経由に。`render` で `collect_anchors`→`collect_links` に渡し、**既存の scale ループ内で rect と anchor_y を一緒に scale**（観察-1）。
- `crates/shell-host/src/main.rs`: `ClickAction` 追加・`hit_link` 戻り値変更・クリック分岐でアンカー絶対スクロール。
- `crates/hal-android/src/session.rs`: `hit_link` に `anchor_y.is_none()` フィルタ。

## 4. 検証方針（engine/shell-host はホスト完全検証） [2026-7-21-anchor]

- **engine ユニット**（`crates/engine` の `mod tests`・MockNet）:
  - `<h2 id="sec">` があるページで `<a href="#sec">` が `anchor_y=Some(y)`（y は h2 のページ Y・block 矩形と一致）。scale=2 で `anchor_y` も 2 倍。
  - **内容つき `<a name="top">先頭</a>`** への `<a href="#top">` が run 経由で `anchor_y=Some(y)`（Minor-1 回収の実証）。
  - **空 `<a name="empty"></a>`** は run も box も無く未解決＝該当リンクは skip（観察-2・no-op を固定）。
  - `id` 無しの `#unknown` と bare `#` はリンクに載らない（skip）。既存 `<a href="#frag">`（id 無し）で `links.len()` 不変（非回帰）。
  - `path#foo` は `anchor_y=None`・href が path 解決先（cross-page＝navigate）。
- **shell-host**: `hit_link` が anchor リンク上で `ClickAction::Anchor(y)` を返すこと（テスト可能なら App の hit_link を単体で）。手動視覚（人間・要ディスプレイ）でクリック→スクロールは残（既存の描画確認と同じ扱い）。
- **hal-android ユニット**: anchor リンクを `hit_link` が返さない（navigate リンクのみ）ことを Session テストで。
- **非回帰**: `cargo test --workspace` 全緑。既存リンク/描画テスト不変。

## 5. スコープの割り切り [2026-7-21-anchor]

- **同一ページ pure `#foo` のみ**。`path#foo` の別ページアンカーはスクロールせず path へ navigate（cross-page scroll = fragment を navigation 跨ぎで保持する必要＝次段 target）。
- **解決対象は box を持つ id（block/img/video）＋内容つき `<a name>`/`<a id>`（run 経由）**。**空 `<a name></a>` と非 `<a>` インライン id（`<span id>` 等）は未対応（no-op）**——run/box のどちらも持たないため。完全対応は layout が run に要素 node index を持つ拡張が要る（次段）。
- **Android の実スクロール UI は follow-up**（device タスク）。engine 共有ぶんのみ本 closure。
- 未知アンカー・bare `#` は no-op（先頭へスクロールしない）。

## 参考文献

- WHATWG HTML「Navigating to a fragment」（fragment ナビゲーションの意味論・id/`<a name>` の対象）: <https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-the-fragment-identifier>
- 既存の同型: `Frame.links`/`LinkArea`（[`architecture/01 §8`](../architecture/01_engine_pipeline.md)）・`collect_links`（`crates/engine/src/lib.rs`）・shell のスクロール（`App.scroll`/`EngineThread.scrollY`）。
