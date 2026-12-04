# implement/26 — resource-policy（roadmap/22 P1・host 実装計画）

> 設計正典: [`roadmap/22 §3・§4・§7`](../design/roadmap/22_resource_filter.md)（closure `resource-filter` の phasing ①`resource-policy`）・前身 [`architecture/02 §6.5`](../design/architecture/02_hal_contract.md)（`autofetch-policy`）。本 plan は **host（shell-host）実装**を対象。**Android overlay パネル UI は P2 `policy-panel`（follow-up）**。
> 鉄律: **crates/engine は read-only getter を 1 本 additive するのみ**（`image_manifest`・既存 fetch 経路は無改変）・**fetchmin 非依存**（resource_policy store は cookie/egress の fetchmin `StateStore` とは別・roadmap/22 §4）・hal trait 無改変。状態/永続/評価呼びは shell-host に閉じる。
> 前例に乗る: 純ロジックを shell-host に関数/型で置きユニットテストする形は `autofetch-policy`（`site_key`/`toggle_autofetch`・`shell-host/src/main.rs:128-155`）の踏襲。Android 再利用（P2）が要れば別 crate へ抽出する（本 plan では抽出しない＝blast radius 最小）。

## 1. 目的

`autofetch-policy`（実装済・per-site「常に全取得 or placeholder」の二値）を、[`roadmap/22 §4`](../design/roadmap/22_resource_filter.md) の **per-site リソース・フィルタ**へ発展させる。P1 の範囲:

1. **データモデル**（純ロジック＋serde）: per-site の {画像モード（既定 placeholder／常に）＋URL blacklist（`Pattern`）}、blacklist 判定、**wildcard 昇格提案**の純ロジック。
2. **画像候補 manifest**: engine の read-only getter で、パース済み DOM から fetch せず画像候補 `{node, 絶対 URL}` を列挙。
3. **wiring**: 「常に全取得」site の auto-fetch が **blacklist を尊重**する（blacklist 該当 URL は取得しない）。blacklist 空なら現行 `load_all_images` の高速路で **byte 一致**（非回帰）。
4. **移行（実装契約・§4 Minor 回収）**: 旧 `autofetch_sites`（host 集合）を **包含読み**で `resource_policy`（画像モード=常に）へ写像し、書き戻して旧キーを撤去。データ喪失ゼロ。

**範囲外（P2 以降）**: overlay パネル UI・per-item 選択 UI・Cookies/Network タブ・iframe/CSS/JS・DOM→要素 getter（[`roadmap/22 §7`](../design/roadmap/22_resource_filter.md)）。P1 は host のモデル＋wiring＋テストで完結し、対話的な blacklist 追加 UI は P2 の overlay パネルで露出する。

## 2. engine の変更（read-only getter 1 本・additive）

`crates/engine/src/lib.rs`:

- `pub enum ResourceKind { Image }`（forward で Css/Iframe/Script を足す枠・[`roadmap/22 §3`](../design/roadmap/22_resource_filter.md)）。
- `pub struct ResourceCandidate { pub kind: ResourceKind, pub node: usize, pub url: String }`（`url` は `doc.final_url` を基底に解決済み絶対 URL）。
- `pub fn image_manifest(&self, doc: &Document) -> Vec<ResourceCandidate>`:
  - 既存 `collect_image_nodes`（`:574`）で文書順に img/video ノードを走査。
  - 各ノードで `img_raw_source`（`:543`・data:/javascript:/空/src 無しを None にする既存の可否判定を共有）→ `Url::parse(final_url).resolve(raw)` で絶対化。解決できた候補のみ列挙。
  - **取得しない・Document を変更しない**（`load_one` を呼ばない read-only）。`load_all_images` の走査対象と同一集合の「fetch 可能・URL 解決可能」部分集合を返す。

これにより shell は候補ごとに blacklist 判定し、許可された `node` だけ既存 `load_image`（`:315`）で取得できる（[`roadmap/22 §3.2`](../design/roadmap/22_resource_filter.md) 「許可された候補だけを既存経路で fetch」）。engine は列挙のみ・状態/ポリシーは持たない（鉄律の分界）。

## 3. shell-host の変更

### 3.1 `resource_policy` モジュール（新規 `crates/shell-host/src/resource_policy.rs`・純ロジック＋serde）

- `enum ImageMode { Placeholder(既定), Always }`（§4 種別既定表の「画像」軸。`Always`＝旧 autofetch の「常に全取得」）。
- `enum Pattern`（blacklist の要素・§4）:
  - `Exact(String)`＝絶対 URL 完全一致。
  - `HostSuffix(String)`＝host が s と一致 or `*.s`（例 `*.doubleclick.net`）。
  - `PathPrefix { host, prefix }`＝host 完全一致かつ path が prefix で始まる（例 `ads.example.com/banner*`）。
  - `fn matches(&self, url: &urlmin::Url) -> bool`（純関数）。
- `struct SitePolicy { image: ImageMode, blacklist: Vec<Pattern> }`。
- `struct ResourcePolicy { sites: BTreeMap<String, SitePolicy> }`:
  - `image_mode(host) -> ImageMode` / `set_image_mode` / `toggle_image_always(host) -> bool`（Always⇄Placeholder トグル・now Always? を返す＝旧 `toggle_autofetch` 相当）。
  - `is_blacklisted(host, url: &str) -> bool`（url を parse し当該 site の blacklist を評価。parse 不能は false=許可側に倒さず**安全側**は blacklist 目的では取得抑止だが、blacklist は「ブロック指定」ゆえ不一致=非ブロック=取得可でよい。誤ブロック回避）。
  - `add_blacklist(host, Pattern)` / `promotion_suggestions(host) -> Vec<Pattern>`（当該 site の blacklist の `Exact` を host でグルーピングし、同一 host が閾値 `PROMOTE_THRESHOLD`（=3）以上なら `HostSuffix(host)` を提案。既存 wildcard に包含される host は提案しない＝冪等）。
  - `merge_autofetch(&mut self, hosts: &[String])`（移行・包含読み: 各 host の `image` を `Always` にする。既存 SitePolicy の blacklist は保持＝上書きしない）。
- **serde**: 全型に `Serialize/Deserialize` derive（shell は std ゆえ serde 可）。`#[serde(default)]` でフィールド追加時の後方互換。値の JSON 化は shell 責務（architecture/02 契約）を維持。

### 3.2 `EngineWorker`（永続・wiring）

- 永続: `load_resource_policy() -> ResourcePolicy` / `save_resource_policy(&ResourcePolicy)`（`hal::Storage` キー **`resource_policy`**・`serde_json`・壊れ JSON は default 扱い・bookmarks と同型）。
- **移行**: `load_resource_policy` 内で旧 `autofetch_sites`（`load_autofetch_sites`）を読み、非空なら `p.merge_autofetch(&legacy)` → `save_resource_policy(&p)` → `storage.remove("autofetch_sites")`（冪等・以降は空ゆえ no-op）。
- `maybe_autofetch(doc)`（差し替え）:
  ```
  host = site_key(doc.final_url)?             // 既存
  p = self.load_resource_policy()
  if p.image_mode(&host) != Always { return }
  if p.site_blacklist_empty(&host) {
      self.engine.load_all_images(doc, &self.net)   // 高速路＝現行と byte 一致（非回帰）
  } else {
      for c in self.engine.image_manifest(doc) {
          if !p.is_blacklisted(&host, &c.url) {
              self.engine.load_image(doc, c.node, &self.net);
          }
      }
  }
  ```
- `toggle_autofetch_site`（差し替え）: `toggle_autofetch`（旧・Vec）→ `ResourcePolicy::toggle_image_always(host)`。ON 化時は `maybe_autofetch` と同じ経路で load（blacklist 尊重）。save は `save_resource_policy`。
- 旧 `load_autofetch_sites`/`save_autofetch_sites` は移行読みのため残す（`save` は移行後は不要＝削除。`load` は移行で使用）。旧純関数 `autofetch_enabled`/`toggle_autofetch`（Vec 版）は `resource_policy` へ置換され不要になれば削除。

### 3.3 UI（キーバインド）

- `Cmd+I`（今回だけ全取得）＝現状維持（`LoadAllImages`→`load_all_now`）。**今回だけは blacklist 非適用**（ユーザーの明示的一発操作・§6 の opt-in と整合）か適用かは設計判断 → **適用しない**（「今回だけ全部」は文字通り全部・per-site 恒久 blacklist とは別操作）。現状の `load_all_now` を変えない。
- `Cmd+Shift+I`（この site を常に）＝`ToggleAutofetchSite`→`toggle_autofetch_site`（中身が resource_policy 参照へ）。挙動不変（トグル＋ON 化で load）。
- `about:home` ヘルプ文言は不変（Cmd+I/Cmd+Shift+I の説明は既存のまま）。

## 4. 検証方針

1. **engine `image_manifest` 単体**（`crates/engine`）: img/video 混在・data:/空 src 除外・相対 src の絶対化・load 済/未取得に依らず列挙。取得しない（`doc.images` が空のまま・非破壊）ことを確認。
2. **`resource_policy` 単体**（shell-host `#[cfg(test)]`）: `ImageMode` トグル遷移／`Pattern::matches`（Exact/HostSuffix の `*.` 一致/PathPrefix）／`is_blacklisted`／`promotion_suggestions`（閾値未満は空・閾値到達で `HostSuffix` 提案・既存 wildcard 冪等）／`merge_autofetch`（包含読み＝既存 blacklist 保持）。
3. **移行**（shell-host worker）: `autofetch_sites` を put した Storage で worker を作り、`load_resource_policy` 後に (a) 当該 host が `Always`、(b) `autofetch_sites` キーが除去、(c) 既存 `resource_policy` の blacklist を壊さない。
4. **非回帰（最重要）**: policy 未設定（既定）で navigate/reload が現挙動と一致＝画像 placeholder・auto-fetch 発火せず。blacklist 空の Always は `load_all_images` 高速路。`cargo test --workspace` 全緑（現 323）。
5. **host 視認**（`render_fixture`）: 既定は placeholder のまま（非回帰）。blacklist を仕込んだ Always パスで当該 URL 画像が取得されないことは worker テストで担保（対話的 blacklist UI は P2）。

## 5. commit 方針（DEVELOPMENT §5.5）

日本語・細粒度・`git add -A` 禁止。分割案:
1. engine `image_manifest` getter（＋テスト）。
2. shell-host `resource_policy` モジュール（＋テスト）。
3. shell-host wiring＋`autofetch_sites` 移行（＋テスト）。

各 commit で `cargo test --workspace` 緑を確認。実装後に独立 `reviewer` サブエージェントでコードレビュー→回収→デモ特例 §5.1（独立 APPROVE＋ログで人間 ratify 相当）。
