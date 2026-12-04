# リソース・フィルタと Android ポリシー/診断 UI — per-site の種別ごと取得ゲート [2026-7-22-resource-filter]

> 状態: 実3 検証済＋未実装の残（P1 `resource-policy`〔種別既定・blacklist・wildcard 昇格の純ロジック・画像候補 manifest〕と P2 の overlay パネル・per-site「常に画像取得」を host と Android で実装・テスト・実機検証済。**残＝blacklist の作成 UI と「明示の全取得が blacklist を上書きする」非対称の再判断〔T-11〕**、§7 forward 6 件のうち実装済は net-inspector だけ。Repo 接地は T-14） · 最終更新: 2026-12-05 · SoT: このdoc（architecture 昇格は T-14）
> **核心**: [`architecture/02 §6.1`](../architecture/02_hal_contract.md) の「auto-fetch 軸（リソース種別単位）」を **Placeholder/All の二値から per-site リソース・フィルタへ拡張**する。ページの各サブリソース（画像・CSS・JS・iframe）を **engine が fetch せず manifest として列挙**し、**per-site ポリシー（種別ごと既定＋URL blacklist）と、開いた時にユーザーが候補から選ぶ opt-in ローダー**で取得を制御する。UI は Android の **app_icon → overlay パネル（背後のページは生きたまま）**。ポリシー**評価**は no_std 純ロジック・**状態/UI/blacklist は shell**・**crates/engine は原則無改変**（画像は既に遅延・shell 駆動＝[`architecture/01 §9`](../architecture/01_engine_pipeline.md)）。
> **便益**: (1) fetch-minimal（[`DEVELOPMENT §1.2①②`](../DEVELOPMENT.md)）の実用形＝text 先行、重リソースはユーザー/ポリシー主導で取得。(2) 広告・トラッカー・不都合 iframe を **per-site 恒久ブロック**（blacklist）＝コンテンツブロッカー相当を no-JS 軽量ブラウザに内蔵（[`roadmap/19 §3`](19_threat_hardening.md) の制御＋透明性）。(3) JS 導入時（[`roadmap/19 §7`](19_threat_hardening.md)）の「読み込みを止めて選ぶ」ステッパーの器を先に確立。
> **昇格先予約**: 設計確定・実装・検証後に [`architecture/00 §shell 層`](../architecture/00_overview.md)（Android UI・ポリシー plane）＋[`architecture/01 §engine API`](../architecture/01_engine_pipeline.md)（リソース manifest の列挙 API）へ吸収。closure（§7 の粒度で）を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`architecture/02 §6`](../architecture/02_hal_contract.md)（A3 ポリシー層＝本 doc は auto-fetch 軸の具体化・cookie/egress は 21 が SoT）・[`architecture/01 §9`](../architecture/01_engine_pipeline.md)（lazy 取得・placeholder パターン）・[`roadmap/19`](19_threat_hardening.md)（脅威・JS/CSS ゲスト・no-JS 免疫）・[`DEVELOPMENT §1.2`](../DEVELOPMENT.md)（fetch-minimal・細粒度制御・状態/リソース分離）。

## 1. 課題と現状（種別ごと・実コード裏取り済） [2026-7-22-resource-filter]

現状のリソース取得は種別で扱いがバラバラ。フィルタ化の距離を正直に整理する:

| 種別 | 現状（`crates/engine/src/lib.rs` 他） | フィルタ化の距離 |
|---|---|---|
| 画像/動画 | **遅延・ユーザー操作で取得**（`load_one:507`・placeholder＋`ImageArea`） | ✅ 近い。候補列挙＝既存 image nodes。`autofetch-policy`（実装済）の発展 |
| 外部 CSS | **eager**＝`load` 中に即 fetch（`collect_sheets:444`） | 中。ゲートするには CSS を遅延化する engine 改修（既定オフはレイアウト崩壊に注意） |
| **JS** | **完全に不活性**＝`<script>` 中身はトークナイズ時破棄（`html/tokenizer.rs:112`「実行も保持もしない」）・外部 `<script src>` は**一度も fetch されない**（net.fetch は `:154`ページ/`:444`CSS/`:507`画像のみ） | ⚠️ **今は選択対象が無い**（JS エンジン未実装）。roadmap/19 §7 で JS を入れる時に live 化 |
| **iframe** | **未実装**（engine に iframe 処理なし＝grep 0・fetch も描画もしない） | ⚠️ 今は既定ブロック済。placeholder+URL は安価だが、入れ子文書レンダリングは大機能 |

**鉄律の制約**（[`DEVELOPMENT §1.1/§1.2`](../DEVELOPMENT.md)）: engine は no_std 純粋計算・ナビ状態非保持。∴ リソース**列挙**と**取得実行**は engine（純ロジック＋既存 `Net`）、per-site **ポリシー状態・UI・blacklist 永続**は shell、という分界を保つ。`hal::Net::fetch(url)` は URL 以外の文脈を持たない（[`architecture/02 §6.1`](../architecture/02_hal_contract.md)）ので、種別・per-site 判断は**呼び出し元（engine のリソース列挙）と shell ポリシー**で行い、Net 実装層には持ち込まない。

## 2. UI — Android の overlay パネル [2026-7-22-resource-filter]

🔗依存: nav-shell（Android `BrowserActivity` の UI 構造）

- **topbar**: 現 `[アドレスバー][Go]`（`android/src/.../BrowserActivity.java:80` `buildUi`）を **`[app_icon][アドレスバー][menu_icon]`** に。**app_icon → この site の制御＋診断パネル**、**menu_icon → ブラウザ操作（ブックマーク/履歴/リロード/設定）**＝Android に現在無い導線を新設（現状はアドレスバー＋Go＋システム戻るのみ）。**Go ボタンは撤去し navigate はアドレスバーの IME action で発火**（既に配線済＝`:92` `IME_ACTION_GO`・`:97` `onEditorActionListener→go()`）——Go 消失で機能欠落は生じない（Nit 回収）。
- **パネル形式＝overlay**（ユーザー確定）: 背後のページは描画継続。**既存の `contentFrame`（FrameLayout・`:113`）の子 View として SurfaceView の上に重ねる**——動画オーバーレイ（`VideoOverlayManager(contentFrame):124`）と同じ配置機構で、新しい仕組みは不要。ボトムシート風（下からせり上がり・ドラッグで高さ調整）を推す（360×720 狭画面と両立）。
- **タブ**（overlay 内・横スワイプで切替。プルダウン＝更新 idiom は温存）: **Loading（リソース・フィルタ）**／~~**Cookies**~~／~~**Network**~~。
  ⚠️ **as-built（closure `android-diagnostics`・2026-08-29）**: Cookies／Network は**タブにしない**。
  **内部ページ**（`about:cookies`／`about:network`）として出し、パネルは**そこへの入口ボタン 2 つ**だけを持つ。
  理由＝タブにすると同じ表を Java でもう一度書くことになり host（shell-host）と drift する
  （共有 crate `pagemin` を作った理由そのもの＝[`architecture/00 §3.1`](../architecture/00_overview.md)）。
  「app_icon → この site の制御＋診断」という入口設計は保たれる。詳細＝[`implement/36 §1.6`](../../implement/36_android_diagnostics_plan.md)。
- **前向き設計（ユーザー指定）**: 将来 **パネルから DOM/リソース項目 → 生ページの表示要素へ飛ぶ**（inspect element 相当）。これは engine に **ノード→矩形（ページ座標）の read-only getter** が要る（座標→ノードの `hit_*` の逆）。取得後 shell が `scrollTo`（#anchor と同型・既存）＋ハイライト overlay。**engine getter 追加＝engine 無改変ではなくなる**ので後段（§7）。

## 3. リソース・フィルタのモデル — manifest 駆動 opt-in [2026-7-22-resource-filter]

lazy パターン（[`architecture/01 §9`](../architecture/01_engine_pipeline.md)）の全種別への一般化:

1. **pre-fetch manifest**: engine がパース済み DOM から **`{種別, 絶対URL, node}` の候補を fetch せず列挙**。画像は既に実現（image nodes）→ `<link rel=stylesheet>`・`<script src>`・`<iframe src>` の列挙へ拡張。**manifest 源は DOM ノードに限る（Minor 回収）**——CSS が参照するサブリソース（`background-image: url()`・`@import`・web-font）は DOM ノードでなく CSS パース後に定まるため対象外。現状これらは**一度も fetch されない**（net.fetch は `:154`/`:444`/`:507` の 3 箇所のみ）ので manifest 漏れは実害ゼロ。CSS 対応を background-image 等へ広げる際に manifest 源へ追加検討（§5 CSS 項）。
2. **per-resource ゲート**: per-site ポリシー（§4）を**純ロジックで評価**し、許可された候補だけを既存の取得経路（`load_image` の一般化）で fetch。既定拒否の候補は placeholder のまま（画像/iframe）or 不適用（JS＝そもそも未実行）。
3. **opt-in ローダー（"Pause して選ぶ"）**: **manifest はパース時に静的確定**——根拠は **no-JS（動的リソース要求が無い＝[`roadmap/19`](19_threat_hardening.md) no-JS 免疫）∧ CSS がサブリソースを引かない（現状 background-image/@import/font は fetch されない・§3.1）**の両方（Minor 回収＝no-JS 単独でなく正確化）。よって「パネルを開くと Pause・次を選ぶ」は、**そもそも自動取得せず manifest を per-site ポリシー/ユーザー操作で opt-in する**形で自然に成立する（止めるべき background loading が無い）。JS 導入後は**実行中の動的要求を queue して選ぶ真のステッパー**が必要になる（§7 forward・大）。

**鉄律の分界**: 列挙 API（manifest 生成）＋取得実行 API は engine（no_std・純ロジック＋既存 `Net`）。ポリシー評価は純ロジック（engine が述語/フラグを引数で受ける形 or `fetchmin::policy` 相当）。**per-site ポリシー状態・blacklist 永続・パネル UI・opt-in 操作は shell**。画像についてはこの分界が既に成立している（`autofetch-policy`）。

## 4. ポリシーのデータモデル [2026-7-22-resource-filter]

per-site ポリシー ＝ **`{ 種別ごと既定 } + { blacklist: Vec<Pattern> }`**。site キーは host 近似（[`architecture/02 §6.3`](../architecture/02_hal_contract.md)・PSL 不採用ゆえ）。

- **種別ごと既定**（ユーザー確定＝「種別ごとに変える」）:

  | 種別 | 既定 | 現行/forward | 根拠 |
  |---|---|---|---|
  | CSS | **許可** | 現行 | 既定オフはレイアウト崩壊。ただし honor する CSS は簡易ティアのみ（§5・別軸） |
  | 画像 | **placeholder**（タップ/許可で取得） | 現行（P1 で候補選択/blacklist を追加） | 現状維持（fetch-minimal・帯域/メモリ） |
  | iframe | **placeholder**（URL 表示・タップで navigate） | forward（P3・現状は未実装＝不活性） | 画像と同型（ユーザー指定） |
  | JS | **拒否** | forward（JS 実装後・現状は不活性） | JS エンジン未実装＝そもそも不活性。将来も既定拒否（ゲスト・roadmap/19 §7） |

  ※「現行」＝今アクティブな挙動。「forward」＝当該機能実装後の目標既定（§1 の ⚠️ と対応・表単体で「今効く挙動」と誤読しないこと）。per-site で上書き可（例：この site は画像も常に取得）。`autofetch-policy` の per-site「常に全取得」はこの上書きの一種。

- **blacklist**（ユーザー確定＝「リソース URL 単位、貯まったら wildcard 昇格提案」）: `Pattern = ExactUrl | Wildcard`。**ExactUrl 起点**で個別ブロック。共通パターン（同一 host・パス接頭辞）が閾値を超えたら **UI が wildcard 昇格を提案**（例 `ads.example.com/*`・`*.doubleclick.net`）。wildcard は **egress/cookie の third-party host 軸（[`architecture/02 §6.3`](../architecture/02_hal_contract.md)）と実体を共有**でき A3 全体で一貫。「今後選択不要」＝一度 blacklist 入りした候補は再訪時に候補リストから自動的に拒否側へ。

- 永続: shell の `hal::Storage`。**as-built（closure `shell-state-core`・2026-08-29）**: キーは
  `resource_policy_v1`、値は **serde_json をやめて行指向テキスト（`v1` ヘッダ＋1 行 1 事実）**
  ——共有する側（Android）が no_std だから／壊れ方を repo で 1 つに保つため（詳細＝
  [`implement/37 §1.2`](../../implement/37_shell_state_android_plan.md)）。旧キー `resource_policy`（JSON）
  からの移行は host shell の `legacy_state`（読み戻し確認後に旧キー撤去）。cookie/egress ポリシー（[`architecture/02 §6.1`](../architecture/02_hal_contract.md)・fetchmin `StateStore` `policy`）とは別 store（fetchmin 非依存で phasing 独立・後日統合余地）。
- **既存 `autofetch_sites` からの移行（Minor 回収）**: `autofetch-policy`（実装済）は per-site「常に全取得」を **`hal::Storage` キー `autofetch_sites`（host 集合）**に既に永続している（`shell-host/src/main.rs:223-232`）。P1 `resource-policy` はこれを silent に無視して喪失させず、**`resource_policy` が `autofetch_sites` を包含読みする（初回に one-shot 読み込み→種別=画像の per-site「常に取得」上書きへ写像し `resource_policy` へ書き戻す）**。移行後 `autofetch_sites` は撤去可。この方針を P1 の実装契約とする。
  **as-built**: 現在は `autofetch_sites`（JSON）→`resource_policy`（JSON）→`resource_policy_v1`（行指向）の
  鎖を `legacy_state` が 1 回で畳む（包含読み・blacklist 保持）。

## 5. 種別ごとの設計と依存（honest scope） [2026-7-22-resource-filter]

- **画像**（近い）: 候補＝既存 image nodes。placeholder（既定）→パネルの候補リストで per-item 許可 or 「常に」（`autofetch-policy` 上書き）or blacklist。engine ほぼ無改変（列挙 getter＋既存 `load_image`）。
- **CSS**（中）: ゲートには eager fetch（`collect_sheets:444`）を**遅延化**する engine 改修が要る。既定は許可（崩壊防止）ゆえ「フィルタで CSS を止める」は上級操作。**別軸＝CSS 対応プロパティのティア**（ユーザー指定「単純を優先許可・border-radius 等の重い計算は後回し/不対応・標準を精査」）は**レンダラの機能選定**であり本 doc のフェッチ・フィルタとは分離する（[`roadmap/19 §1.2③`](19_threat_hardening.md)「簡易 CSS レンダラ」・backlog「CSS 拡張」の別 roadmap）。本パネルは「未対応 CSS を N 件検出」の**表示**接点のみ持つ。
- **iframe**（placeholder は安価・取得は大）: placeholder に **URL 表示**（`ImageArea` と同型の `IframeArea`）。**タップ＝その URL へ navigate**（同一ビュー）。**新タブで開くのは tabs 機能（[`backlog`](04_backlog.md)「タブ」・未実装）依存**ゆえ near-term は同一ビュー navigate に限定。**入れ子文書としての inline レンダリングは大機能で本 doc 範囲外**（別途起票）。
  - **iframe-follow は egress イベント＝親注入の前提条件を選択的 pass-through（ユーザー指定）**: iframe の URL を辿るとき、親サイトが注入する「前提条件」——**iframe src に焼き込まれたクエリ/セッション param**・**その host 宛て third-party cookie**——が iframe 先へ運ばれる（**Referer/Origin は現状 httpmin が送らない**＝`httpmin/lib.rs:249-250` は `Host/Connection/Accept-Encoding/User-Agent`＋Cookie のみ。将来 Referer を足すならそれも対象）。∴ iframe-follow は [`architecture/02 §6.3`](../architecture/02_hal_contract.md) の **egress 同意（gate-and-return）経路を通し、運ばれる {クエリ param・cookie・将来 Referer} を提示して go / no-go / データを外して行く（strip）**をユーザーに選ばせる。iframe タップ＝egress-consent パネルに合流（本 doc の iframe と 21 §5 の egress が一本化）。
- **JS**（forward・JS 依存）: 今は不活性で選択対象が無い。JS 導入（[`roadmap/19 §7`](19_threat_hardening.md)）時に、外部/インライン script を manifest に載せ、既定拒否＋per-site/per-script 許可＋実行中要求のステッパー（§6）へ。本 doc は**枠の予約**に留める。

## 6. load ステッパー（"Pause して選ぶ"） [2026-7-22-resource-filter]

- **no-JS の現状**: §3 の通り manifest 静的確定ゆえ「Pause して選ぶ」は opt-in ローダーとして自明に成立（自動取得しない＝止まっている）。パネルの候補リストが実質「次に取得しうるもの」の全体で、ユーザーが選ぶ＝取得実行。
- **JS 導入後（forward・大）**: 実行中に動的リソース要求が発生するため、**要求を queue し、パネルが開いている間は保留、ユーザーが allow/deny を選んで進める**真のステッパー（native-debug 的）が要る。これは JS 実行モデル（[`roadmap/19 §7`](19_threat_hardening.md)）と一体で設計する。egress 同意（[`architecture/02 §6.3`](../architecture/02_hal_contract.md) gate-and-return）と同じ「止めて差し戻す」骨格を流用できる。

## 7. スコープと phasing（実装は次段） [2026-7-22-resource-filter]

本 closure は**設計＋独立設計レビュー APPROVE まで**。実装は独立性/リスク順に分割（各フルサイクル）:

1. **`resource-policy`（初手・小〜中）**: §4 のデータモデル（種別既定＋URL blacklist＋wildcard 昇格提案の純ロジック）＋画像候補 manifest の engine 列挙 getter＋**host 配線・ユニットテスト**。engine ほぼ無改変（画像 manifest は既存 nodes 列挙）。`autofetch-policy`（実装済）を「常に全部」から「候補から選ぶ＋blacklist」へ発展。host で決定的検証可。
2. **`policy-panel`（Android・中）**: §2 の overlay パネル＋topbar `app|URL|menu`＋Loading（画像）タブ。P1 のポリシーを Java UI に露出。JNI に画像 manifest getter＋許可/blacklist 呼び手（engine 無改変・getter パターン）。
   ⚠️ **as-built（closure `loading-panel`／`android-shell-state`）**: パネルと画像候補一覧は実装済。
   **per-site「常に画像取得」は決定リンクでなく狭い JNI 操作 2 つ**（`imageAlwaysState`/`toggleImageAlways`）で
   露出した——画像を見るための設定なのに、決定リンクだと押した瞬間ページから離れてしまうため
   （[`implement/37 §2.5`](../../implement/37_shell_state_android_plan.md)）。判定・掃除・blacklist 尊重は
   すべて no_std core（`shellmin`）で、Java は真偽 1 個を受け取るだけ。
   **残＝blacklist の作成 UI**（`add_blacklist_url`/`promotion_suggestions` の production 呼び手はまだ無い）と、
   「ユーザー明示の全取得が blacklist を上書きする」非対称の再判断（両 shell 対称・implement/37 §3）。
3. **forward（各々別 closure・依存明記）**:
   - **iframe placeholder+navigate**（`IframeArea`・engine に iframe 列挙/placeholder 追加＝engine 改変小・新タブは tabs 依存）。
   - **CSS 遅延ゲート**（`collect_sheets` の遅延化・engine 改変中）。
   - **`net-inspector`**（fetch ログを Net 実装に持たせ shell が getter で読む＝cookie/cache と同じ Net 実装内・[`architecture/02 §5`](../architecture/02_hal_contract.md) 同型・egress と相乗り）。**リクエストの明示・編集・再送・エクスポートは [`architecture/02 §6.4`](../architecture/02_hal_contract.md)（RequestSpec）が SoT**——net-inspector はその UI/ログ面。⚠️ **as-built**: 表示面は「Network タブ」でなく内部ページ `about:network`（§2 の as-built 注記）。host は closure `net-inspector`／`request-spec-forward`、Android は closure `android-diagnostics` で実装済。
   - **DOM→要素 getter**（`rect_of_node`・inspect element・§2）。
   - **JS ステッパー**（§6・JS 実行モデル依存・[`roadmap/19 §7`](19_threat_hardening.md)）。
   - **CSS プロパティ・ティア**（別軸・別 roadmap＝「CSS 拡張」）。**§5 の「未対応 CSS を N 件検出」表示は engine 側に未対応プロパティ数の getter が要る（現 CSS パーサは未対応数を追跡しない）＝この getter は CSS ティア roadmap 側で起票**（本 doc のパネルは表示接点のみ・Nit 回収）。

**範囲外**: cookie/egress の本体（[`architecture/02 §6`](../architecture/02_hal_contract.md) が SoT）・タブ機能（backlog）・iframe inline レンダリング・JS 実行。

## 8. 検証方針 [2026-7-22-resource-filter]

実装 closure ごとに（本 doc は設計のみ）:

1. **`resource-policy` 純ロジック単体（host）**: 種別既定の適用・URL blacklist の allow/deny・**wildcard 昇格提案のトリガ**（閾値・パターン抽出）・blacklist 済 URL の再訪自動拒否。画像 manifest 列挙が DOM の全 img/video を過不足なく拾うか。
2. **非回帰（最重要）**: ポリシー未設定（既定）で現挙動と一致＝画像は placeholder・CSS は取得・JS/iframe は不活性のまま。`cargo test --workspace` 全緑。
3. **host 視認**（`render_fixture`）: 候補から一部だけ許可→当該画像のみ描画・blacklist した URL は再 render で取得されないこと。
4. **Android**（`policy-panel`）: overlay パネル表示・背後ページ描画継続・app_icon 開閉・画像タブで per-item 許可→反映。実機は別途（handoff の実機方針）。
5. forward 各機能は着手時に検証設計。

## 9. 他 doc との整合 [2026-7-22-resource-filter]

🔗依存: site-policy（auto-fetch 軸の具体化）; lazy-resources（placeholder/取得パターン）

- 本 doc は [`architecture/02 §6.1`](../architecture/02_hal_contract.md) の **auto-fetch 軸を具体化・拡張**する（21 は「auto-fetch=Placeholder/All」と記述→本 doc のリソース・フィルタへ発展）。**cookie/egress は 21 が SoT**・本 doc は UI（Cookies タブ）で参照するのみ。21 §3 の該当記述に本 doc への pointer を張る。
- iframe の「新タブ」は [`backlog`](04_backlog.md)「タブ」に依存。CSS プロパティ・ティアは backlog「CSS 拡張」の別 roadmap。DOM→要素 getter・Network ログは本 doc §7 forward で起票予約。
- `autofetch-policy`（[`GLOSSARY`](../GLOSSARY.md)・実装済）は本 doc の画像フィルタの前身＝`resource-policy` がこれを発展的に置換/拡張する（統合時に GLOSSARY 更新）。

## 参考文献

- [`architecture/02 §6_site_policy.md`](../architecture/02_hal_contract.md)（A3 ポリシー層・auto-fetch 軸の SoT）
- [`architecture/01 §9`](../architecture/01_engine_pipeline.md)（lazy 取得・placeholder・`load_image`/`load_all_images`）
- [`roadmap/19_threat_hardening.md`](19_threat_hardening.md)（脅威・JS/CSS ゲスト・no-JS 免疫・§7 JS wiring）
- [`DEVELOPMENT.md §1.2`](../DEVELOPMENT.md)（fetch-minimal・細粒度制御・状態/リソース分離）
- 実装参照: `android/src/jp/legacybrother/shell/BrowserActivity.java`（UI 構造）・`crates/engine/src/lib.rs`（`load_one`/`collect_sheets`/`load_all_images`）
