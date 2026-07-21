# 遅延リソース読込 — img/video を placeholder→クリック取得 [2026-7-22-lazy-resources]

> 状態: 設3=実0（設計確定・独立設計レビュー 2R APPROVE with minor→回収済・コード未着手。デモ特例 §5.1） · 最終更新: 2026-07-22 · SoT: このdoc
> **核心**: DEVELOPMENT §1.2①「取得も保持も最小限（fetch-minimal）」の最初の実装。`<img>` を **load 時に一括取得せず**、既定で **placeholder＋caption（alt）** を描き、**ユーザーがクリックした画像だけ**を取得・デコードする（全自動取得は許可時のみ）。レガシー端末（RAM 512MB 級）の帯域・メモリを既定で守り、敵対的 bloat の取得コストを発生させない。**既存の動画 第1 closure（engine は復号せず placeholder＋`VideoArea` 矩形・再生は shell＝[`roadmap/03`](03_video.md)）の一般化**——画像も「engine は既定で取得せず placeholder、取得はユーザー操作で」に揃える。
> **便益（正確な framing・独立レビュー M1 の訂正）**: 既定でネットワーク/メモリを最小化する——①**帯域**（未閲覧画像を取得しない）②**前払いメモリの回避**（load 時に未閲覧分まで最大 64MiB の RGBA を抱えない）③**§1.2① 準拠**。※画像の集約 RGBA は**既に `MAX_DECODED_IMAGE_BYTES=64MiB` でページ総量が有界**（`collect_images` の `total` 累積・`engine/src/lib.rs:409,445-452`）——遅延化は**上限を変えず「前払いを避ける」便益**であって「無限穴を塞ぐ」ものではない（当初 doc の「集約穴を構造的に解消」は事実誤り＝訂正済・姉妹 doc roadmap/19 §2 も訂正）。
> 昇格先予約: [`architecture/01 §engine API`](../architecture/01_engine_pipeline.md)（load の遅延契約・オンデマンド取得 API・Frame の placeholder 領域）＋[`§描画`](../architecture/01_engine_pipeline.md)（placeholder 描画）＋[`§レイアウト`](../architecture/01_engine_pipeline.md)（placeholder ボックスの寸法予約）。closure `lazy-resources` を GLOSSARY へ。
> 前提: [`architecture/01 §8 engine API`](../architecture/01_engine_pipeline.md)（load/render 二段・Document/Frame）・[`§レイアウト`](../architecture/01_engine_pipeline.md)（img 置換インライン・ImageRef）・[`roadmap/03`](03_video.md)（VideoArea の placeholder/hit-test パターン）・[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)（fetch-minimal・状態/リソース分離）。

## 1. 課題と現状 [2026-7-22-lazy-resources]

現状（`crates/engine/src/lib.rs`）は `load` が `collect_images` で **Document 内の全 `<img src>`・`<video poster>` を即時 fetch+decode** し、`Document.images`（RGBA 本体）＋`image_refs`（arena index→寸法付き参照）に格納する（`:393`）。ガードは `MAX_IMAGE_FETCHES=32`・`MAX_DECODED_IMAGE_BYTES=64MiB`（`:24-27`）。

**問題**（レガシー端末視点）:
- **帯域**: 閲覧に不要な画像まで全取得する（記事の本文だけ読みたい場面で広告バナー・装飾画像も落とす）。
- **メモリ**: 一括デコードで load 時に RGBA を最大 64MiB／ページ**前払い**する（`MAX_DECODED_IMAGE_BYTES` で集約は有界だが、未閲覧画像分まで前払いするのが無駄）。
- **DEVELOPMENT §1.2① 違反**: 「取得も保持も最小限」の原則に反し、既定で最大取得している。

**動画は既に正しい形**: engine は動画を復号せず placeholder＋`VideoArea` 矩形を出すだけ（再生は shell）。画像も同型へ揃える。

## 2. 方式 — engine 遅延・取得はユーザー操作 [2026-7-22-lazy-resources]

| 案 | 内容 | 判定 |
|---|---|---|
| A. 現状維持（eager） | load 時に全取得 | 不可（§1.2① 違反・未閲覧分まで前払い取得/デコード） |
| B. load 時 ref のみ・取得はオンデマンド | load は img の URL＋宣言寸法を記録するのみ・取得は shell のクリックで engine の専用 API を呼ぶ | **採用**。動画 placeholder と同型・engine 純粋計算維持・鉄律整合 |
| C. スクロール域だけ自動取得 | ビューポート内の img を自動取得 | C（ビューポート描画）に統合（本 closure 範囲外・§6） |

**案 B を採用**。engine は「既定で取得しない・placeholder を出す・取得はユーザー操作で専用 API 経由」＝動画 shell 責務パターンの画像版。**新規 HAL trait 不要**（既存 `Net` を使う）・engine は no_std 純粋計算のまま（鉄律）。

## 3. engine API の変更 [2026-7-22-lazy-resources]

- **`load` の遅延化**: `collect_images` を「fetch+decode」から **「ref 収集のみ（fetch しない）」** へ。Document に各 img の **絶対 URL＋宣言寸法（`width`/`height` 属性）＋alt** を記録する新テーブル（`image_reqs`: arena index→{abs_url, decl_w, decl_h, alt}）を持たせる。`images`（RGBA）・`image_refs` は**初期空**。
- **オンデマンド取得**: `Engine::load_image(doc: &mut Document, node_index: usize, net) -> bool`——指定 img を fetch+decode し `doc.images` へ push・`doc.image_refs` に寸法付き ref を張る（既存 `collect_images` のデコード経路を単体化して再利用）。既存ガード（`MAX_IMAGE_FETCHES`・`MAX_DECODED_IMAGE_BYTES`）は**オンデマンドの累積**に適用（クリックの積み重ねで上限）。
- **Document の永続会計（M2 回収）**: 現 `collect_images` は `by_url`（絶対 URL→store index の dedup）と `total`（集約バイト）を **load 内ローカル**に持ち load 後破棄する。ノード単位のオンデマンド方式ではこれらを **Document に永続化**する必要がある——(a) 複数ノードが同一 URL を指すときの再 fetch/再 decode 回避、(b) クリックを跨ぐ `MAX_DECODED_IMAGE_BYTES`（集約）と `MAX_IMAGE_FETCHES`（ユニーク URL 数）の正しい累積。∴ Document に `loaded_by_url: BTreeMap<String, Option<usize>>`（URL→store index。**`None`＝取得失敗を記録して再試行を抑止**＝現 `by_url` と同型）と `decoded_bytes: usize` を持たせる。`load_image` はまず `image_reqs[node].abs_url` を引き、`loaded_by_url` に**エントリが有れば** `Some`→ref を張り直すのみ（再 fetch なし）・`None`→skip、無ければ**試行上限 `loaded_by_url.len() < MAX_IMAGE_FETCHES` を判定**してから fetch+decode し**成否を `loaded_by_url` に記録**（成功は `decoded_bytes` 加算→`MAX_DECODED_IMAGE_BYTES` 判定→store push）。**`load_all_images` も同じ会計を通す**——失敗も試行数に計上することで、大量失敗 URL ページでの帯域濫用を `MAX_IMAGE_FETCHES` が塞ぐ（**Minor 1 回収**＝成功のみ記録だとこの上限が抜ける）。`load` 段の即時 dedup（`by_url`）はこの永続会計へ統合し、`load` は「fetch せず req 収集のみ」に純化。
- **一括取得（許可時）**: `Engine::load_all_images(doc, net)`——「この サイト/セッションは全部読む」許可時に全 req を取得（per-site 許可の記憶は A3 ポリシー層・本 closure は shell の単純トグルで可）。
- **`render` の placeholder**: `image_refs` にある img は従来どおり blit、無い img は **placeholder ボックス**（宣言寸法で領域予約＋枠＋alt caption）を描く。Frame に **`Vec<ImageArea>`**（rect＋node_index＋abs_url＋alt＝未取得 placeholder の hit 領域）を追加（`VideoArea` と同型）。取得済み img は ImageArea に出さない（クリック対象は未取得のみ）。
- **状態/リソース分離（§1.2③）**: 「どの img を取得済みか」は Document の状態（小・`image_refs`/`images` の有無）、RGBA は resource（`doc.images`・後日 C で drop→再取得可能に）。

## 4. shell の配線 [2026-7-22-lazy-resources]

- **クリックで取得**: shell はヒットテストを links→videos→**image placeholders** の順で行い、placeholder ヒット時に `load_image(doc, node_index, net)`→成功なら **再 render**。worker スレッド経由＝[`roadmap/10`](10_async_fetch.md) の `enum Request`（`main.rs:67`・Navigate/Reload/Back/Forward/Rerender/AddBookmark）に `LoadImage{node_index}` を追加（`Navigate(String)` の ClickAction と混同しない）。**host の注記（M4 回収）**: host では動画 placeholder は paint が RGBA に焼くのみでクリック対象でない（再生は Android・現 `hit_link` は links のみ走査＝`main.rs:613`）ため、host の実質順序は **links→image placeholders**。videos を挟むのは Android/一般パターン（roadmap/03 §9 tap）との統一のため。
- **リンク内 img**（`<a><img></a>`）: 現状どおり **クリックは遷移**（LinkArea が優先）。裸 img（リンク外）のクリックだけが取得トリガ（動画の裸/link 判別＝roadmap/03 §9 と同型）。
- **全取得トグル**: shell の簡易トグル（既定 OFF＝placeholder）。ON で `load_all_images`→再 render。per-site 記憶は A3。
- **Android**: 同型（JNI に `loadImage(nodeIndex)` を足す・engine 無改変で getter/呼び手のみ）。本 closure はホスト検証優先・Android 配線は follow-up。

## 5. placeholder の描画・寸法予約 [2026-7-22-lazy-resources]

- **寸法予約**: layout は placeholder に**宣言寸法**を使う（取得後の reflow を最小化）。優先度（M5 回収）＝**CSS `width`/`height`（style が既に解釈・`style/src/value.rs`）＞ HTML `width`/`height` 属性 ＞ 既定 placeholder ボックス**（小さめ固定＝アイコン＋caption が収まる程度）。**取得後は画像の intrinsic 寸法へ置換**する（現 img の寸法決定経路＝`ImageRef.width/height`・`layout/src/lib.rs:67`）ため、placeholder が宣言寸法で予約しても intrinsic と異なれば取得時に reflow が残る——**reflow は最小化するが完全一致は保証しない**（Minor 2 回収＝「取得済みと同一規則」は過剰主張だった）。実装時に inline 置換 img への CSS `width` 適用可否を確認し、適用されないなら placeholder の寸法源を宣言寸法（attr）のみに揃える。現状 layout の「ImageRef 無し img＝alt/0×0 寛容扱い」（[`architecture/01 §4`](../architecture/01_engine_pipeline.md)・`layout/src/lib.rs` の `img_alt_flows_inline`）を**寸法予約＋caption 付き placeholder へ拡張**する（既存 `ImageBox` を流用）。
- **描画**: placeholder は枠＋「画像アイコン」or alt テキストを caption として描く（§1.2① の「caption 表示」）。paint は動画 placeholder と同じ命令系で描ける（新 DisplayItem 不要か最小追加）。
- **CJK**: alt が CJK でも既存テキスト描画で豆腐なく出る（§1.2 CJK 一級市民）。

## 6. スコープと follow-up [2026-7-22-lazy-resources]

- **本 closure**: `<img>` の遅延化（load 遅延・オンデマンド取得 API・placeholder＋caption・shell クリック配線・全取得トグル）。ホスト完全検証。
- **`<video poster>`（決定＝本 closure に含める・M3 回収）**: poster も画像ゆえ同経路で遅延化する。動画は既に placeholder を出すため、poster を req 化して遅延取得すれば経路が一貫し M1 の便益（前払い回避）も poster に及ぶ。∴ `collect_images` の poster 取得も req 収集のみへ変え、`load_image` で取得（`video_poster_fetched_via_collect_images` テストは遅延契約へ更新＝§7）。
- **範囲外**: (a) スクロール域の自動取得＝C（ビューポート描画）。(b) 取得済み画像の drop→スクロールバック再取得（状態/リソース分離の完全形）＝C。(c) per-site 許可の記憶＝A3 ポリシー層。(d) Android 実配線＝follow-up。

## 7. 検証方針 [2026-7-22-lazy-resources]

- **ホスト決定的テスト**: (a) `load` が img を fetch しない（MockNet の log に画像 URL が無い・`image_reqs` に URL/寸法が載る）、(b) `render` が未取得 img に placeholder＋`ImageArea` を出す（宣言寸法で領域予約）、(c) `load_image(node)` で当該 img だけ取得され `image_refs` が張られ再 render で blit される、(d) リンク内 img はクリックが遷移（ImageArea に出ない）、(e) `load_all_images` で全取得、(f) 集約ガード（`MAX_DECODED_IMAGE_BYTES`）がオンデマンド累積に効く。`cargo test -p engine`。
- **ホスト視覚**: `render_fixture` で placeholder＋caption 表示、（擬似的に load_image 後の）blit を PNG で Read 視認。
- **非回帰**: `cargo test --workspace`。既存の eager 前提テストを**遅延契約へ更新**（load 時は取得せず・明示 load_image で取得）＝`load_fetches_decodes_and_dedups_images`（`:963`）・`image_link_area_collected`（`:1019`）・`video_poster_fetched_via_collect_images`（`:1044`＝poster も遅延）・`render_video_poster_absolute`（poster ref 前提）。data:/javascript: を resolve 前に弾く既存挙動（`:425-431`）は遅延経路でも維持する。
- **独立設計レビュー→（回収後）実装→独立コードレビュー**（[`DEVELOPMENT §5.4`](../DEVELOPMENT.md)・デモ特例 §5.1）。観点＝engine API 変更の妥当性・placeholder 寸法予約の reflow・shell 配線（クリック判別・worker Request）・鉄律（engine 純粋計算/新 HAL trait なし）・§1.2①③ との整合・前払いメモリ/帯域の削減（集約 RGBA は既存 64MiB cap で有界＝穴ではない点の正確な扱い）。

## 参考文献

- 動画 placeholder/hit-test の先例: [`roadmap/03_video.md`](03_video.md)（VideoArea・shell 責務・裸/link 判別）。
- 取得の非同期化（worker Request 追加先）: [`roadmap/10_async_fetch.md`](10_async_fetch.md)。
- 原則: [`DEVELOPMENT §1.2`](../DEVELOPMENT.md)（fetch-minimal・状態/リソース分離）。
</content>
