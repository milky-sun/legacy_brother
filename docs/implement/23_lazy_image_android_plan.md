

## 付録 B. 遅延リソースの検証方針と as-built（旧 roadmap/20 §7・§8・2026-12-05 移設）

設計は [`architecture/01 §9`](../design/architecture/01_engine_pipeline.md)（契約は §4・§6・§8 にも反映）へ昇格した（T-14）。設計時の検証方針と、設計に対する実装上の差分の記録をここに残す。旧 roadmap/20 の §3〜§6 の設計案は as-built（B.2）と architecture/01 §9 が置き換えた。

### B.1 検証方針

- **ホスト決定的テスト**: (a) `load` が img を fetch しない（MockNet の log に画像 URL が無い・`image_reqs` に URL/寸法が載る）、(b) `render` が未取得 img に placeholder＋`ImageArea` を出す（宣言寸法で領域予約）、(c) `load_image(node)` で当該 img だけ取得され `image_refs` が張られ再 render で blit される、(d) リンク内 img はクリックが遷移（ImageArea に出ない）、(e) `load_all_images` で全取得、(f) 集約ガード（`MAX_DECODED_IMAGE_BYTES`）がオンデマンド累積に効く。`cargo test -p engine`。
- **ホスト視覚**: `render_fixture` で placeholder＋caption 表示、（擬似的に load_image 後の）blit を PNG で Read 視認。
- **非回帰**: `cargo test --workspace`。既存の eager 前提テストを**遅延契約へ更新**（load 時は取得せず・明示 load_image で取得）＝`load_fetches_decodes_and_dedups_images`（`:963`）・`image_link_area_collected`（`:1019`）・`video_poster_fetched_via_collect_images`（`:1044`＝poster も遅延）・`render_video_poster_absolute`（poster ref 前提）。data:/javascript: を resolve 前に弾く既存挙動（`:425-431`）は遅延経路でも維持する。
- **独立設計レビュー→（回収後）実装→独立コードレビュー**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)・デモ特例 §5.1）。観点＝engine API 変更の妥当性・placeholder 寸法予約の reflow・shell 配線（クリック判別・worker Request）・鉄律（engine 純粋計算/新 HAL trait なし）・§1.2①③ との整合・前払いメモリ/帯域の削減（集約 RGBA は既存 64MiB cap で有界＝穴ではない点の正確な扱い）。

### B.2 実装ノート（as-built・2026-07-22）

確定設計（§3–§7）に対する実装上の差分を正直に記録する（SoT・独立コードレビューの判断対象）。

- **URL 単位 dedup は設計どおり実装**（M2）: `Document.loaded_by_url: BTreeMap<String, Option<usize>>`（`Some(store)`=既取得・`None`=既失敗）＋`decoded_bytes`。`load_one` は URL を引き、既試行なら再 fetch せず store 共有／`MAX_IMAGE_FETCHES` はユニーク URL 数。テスト＝`load_is_lazy_then_load_all_dedups_by_url`・`load_image_reuses_store_for_same_url_no_refetch`。
- **`image_reqs` 事前表は作らない（簡素化）**: 設計 §3 は per-node `{abs_url, decl_w, decl_h, alt}` を load 時に構築する案。実装は **DOM を SoT** とし、URL は `img_raw_source`（node→生 src/poster を取得・`load_one` 内で絶対化）、寸法は layout が属性を都度読む。冗長表を持たず整合が崩れないが、`load_image`/layout で軽い DOM 走査が入る（低速機でも 1 ノード走査ゆえ実害なし）。
- **placeholder caption は汎用「画像」**（設計 §5 は alt 案からの差分・Minor）: 未取得 placeholder の caption は固定文字列「画像」。alt を caption に載せるには `UnitKind`（`Copy` 導出）に `String` を持たせられず inline 整形へ alt 文字列を通す配管が要る＝コスト大ゆえ見送り。**follow-up**＝alt を caption に出す（`ImageBox`/`Placed` へ alt を運ぶ設計）。
- **取得失敗は alt インライン・フォールバック**（設計 §5 は「失敗も placeholder 継続」だが**旧 eager 契約を保存**＝強化）: `render` が `img_load` の `Failed` ノード集合 `layout::FailedImages` を layout に渡し、失敗 img は placeholder でなく **alt テキストをインライン化**（`tests/images.html`「壊れた参照は alt フォールバック」を維持）。未取得（未試行）は従来どおり placeholder。テスト＝`failed_img_falls_back_to_alt_not_placeholder`（layout）・`failed_image_renders_alt_not_placeholder_area`（engine）。**fetch 可否判定の同期（レビュー Minor-2 回収）**: layout の placeholder 化条件（`is_lazy_img_src`）と engine の fetch 可否（`img_raw_source`）を**同一判定として明示・相互参照コメント化**し、さらに **URL 解決不能**（`base.resolve` が None）な img も `load_one` が `Failed` 記録→alt へ落とす（無反応 placeholder への固着を回避）。
- **`ImageArea` は (rect, node) のみ**（設計 §3 の abs_url/alt は省略）: shell は node だけで `load_image` を呼べるため。abs_url/alt を UI で使う必要が出たら拡張。
- **`<video poster>` の遅延は `load_all_images` 経由のみ**: 動画は既に placeholder（暗箱＋マーカー）を出すため、裸 video のクリックは再生（roadmap/03 §9）を優先し poster クリック取得の hit 領域（`image_areas`）は **`<img>` のみ**に張る。poster は「全取得」時に load_one で取得（video タップ再生の device 実証済み挙動を乱さない）。
- **CSS width は placeholder 寸法に非適用**（M5 の実装時確認の結論）: 取得後の `img_display_size` が属性/intrinsic のみを見る（CSS width 未対応）ため、placeholder だけ CSS width を効かせるとロード時にレイアウトが跳ねる。∴ placeholder 寸法源は **属性＞既定（120×90）** に統一。**両属性指定時のみロード前後で不動**（片側属性は取得後 intrinsic 比で高さ再計算＝軽微 reflow・レビュー Minor-1 で記述正確化）。CSS width 対応は置換要素の別 closure。

- **Android 配線（tap-to-load image）＝実装済み（2026-07-22・follow-up・[`implement/23`](23_lazy_image_android_plan.md)）**: engine/layout/paint は無改変。追加は hal-android の `session.rs`（`hit_image`/`load_image` 純ロジック＋host テスト 4）・`jni.rs`（`hitImage`→node/-1・`loadImage`→エラーコード）と Java shell（`NativeEngine` 宣言・`EngineThread` の onLink 拡張〔hitLink と同一 pageX/pageY で hitImage も 1 往復 pull しエコーバック〕＋`loadImage`〔scrollY 保持・非破壊 `notifyVideoRects`〕・`BrowserActivity` の順序分岐 **link→video→image**・`VideoOverlayManager` の `togglePlaybackAt` boolean 化＋**非破壊 `updateRects`**）。**Major 回収**＝画像タップ後の動画追従を rebuild（`setVideos`→`clear()`＝再生/音声/pause 状態破壊）でなく、構造同一時に `Overlay.info` 差し替え＋`reposition` のみの非破壊経路にした（navigate/rerender の rebuild 経路は無改変＝device 検証済み挙動を保存）。独立設計レビュー REQUEST_CHANGES→回収→APPROVE・実機 KYV43 で 4 ケース検証。**鉄律実証＝engine crate 無改変・新 HAL trait ゼロ・native は engine thread のみ**。残 follow-up＝リンク内 placeholder の取得手段（`<a><img>` は遷移優先ゆえ hit が dead・長押し等）・全取得トグルの Android UI（A3 併せ）・動画同居 device スポット確認。

#### follow-up（backlog）
- **placeholder caption に alt を出す**（設計 §5 の本来案・上記(b)）: `UnitKind`/`ImageBox` へ alt を運ぶ配管が要る。
- **上限到達 placeholder の視覚差別化**（レビュー Minor-3）: `MAX_IMAGE_FETCHES`/総量超過で取得不能になった placeholder は click しても無反応。caption 変更等でユーザーに区別を示す。
- **リンク内 placeholder 画像の取得手段**（レビュー Minor-4）: `<a><img></a>` は click が遷移優先ゆえ placeholder の hit 領域が事実上 dead（load_all のみで解決）。長押し等の別ジェスチャは将来検討。
- URL 単位 dedup 済（本 closure で実装）／キャッシュ層（LRU 破棄）は別 closure。

