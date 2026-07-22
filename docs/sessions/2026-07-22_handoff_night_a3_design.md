# handoff 2026-07-22（夜間・続き2）— A3 設計＋autofetch-policy host 実装＋リソース・フィルタ/Android UI 設計（次は resource-policy 実装 or C）

> **これは何か**: fresh セッション再開用 pointer 集＝**現在の入口**。前入口 [`2026-07-22_handoff_night_device_done.md`](2026-07-22_handoff_night_device_done.md)（実機 2 closure 完遂→次は A3 or C）の続きとして、本セッションで **①A3 細粒度ポリシー層を「設計＋独立設計レビュー APPROVE」まで**（commit `235c47d`）、**②phasing 初手 `autofetch-policy` を host 実装＋独立コードレビュー APPROVE**（commit `8d3c48d`）、**③user との UI 討議から `roadmap/22` リソース・フィルタ＋Android ポリシー/診断 UI を設計起票＋独立設計レビュー APPROVE**（commit `d676e13`）まで完遂。tree クリーン・`cargo test --workspace` **323 緑**。
>
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md)（**§1.2 設計原則＝法律**・§5.1 デモ特例・§5.4 レビュー規約・§5.5 commit） → [`architecture/00`](../design/architecture/00_overview.md)・[`01`](../design/architecture/01_engine_pipeline.md)・[`02`](../design/architecture/02_hal_contract.md) → 着手する closure の doc → 本 doc §3（環境・作業の型）。

## 1. 本セッションで完遂した項目（working tree クリーン）

- **A3 細粒度ポリシー層＝設計起票＋独立設計レビュー APPROVE** — commit `235c47d`（doc-only 4 ファイル）。新規 [`roadmap/21_site_policy.md`](../design/roadmap/21_site_policy.md)（closure `site-policy`）。GLOSSARY へ `site-policy` 追記・backlog「細粒度ポリシー層」を起票済に・roadmap/README に行追加。
  - **設計の核心**: shell に per-site ポリシー plane（Status として永続）。enforce 点＝**fetchmin の cookie jar hook**（cookie 可否）／**httpmin の redirect hop**（egress）／**engine `load_all_images`**（自動取得・呼び手 shell）。ポリシー**評価**は no_std 純ロジック（`fetchmin::policy`）、ポリシー**状態・UI・永続・同意ダイアログ**は shell、**crates/engine は無改変**。
  - **egress 同意（T-08）＝gate-and-return ラウンドトリップ**（[`roadmap/20`](../design/roadmap/20_lazy_resources.md) の lazy 取得と同型・fetch 内対話ブロックを避け Android ANR 回避）。良性 redirect は自動追従、gate 該当 hop で httpmin が停止し context を Net 実装へ記録→`NetError::EgressBlocked` を返す→shell が inherent getter `take_pending_egress()` で回収→ダイアログ（go/no-go/データ除去）→per-site ポリシー反映して再ナビ。**hal::Net trait 変更は `NetError::EgressBlocked` の 1 variant additive のみ**（engine は NetError を opaque wrap＝`engine/src/lib.rs:154` ゆえ無改変・recompile のみ）。前例＝`HostNet::set_force_revalidate`（shell が Net 内状態を setter 駆動・trait 面不変＝`hal-host/src/net.rs:43`）。
  - **cookie（T-11 の cookie 追跡分）**: jar の `cookie_header(&Url)`/`store` に per-origin allow/deny/session gate（URL 引数が文脈＝trait 面不変）。third-party 制限は first-party 文脈が要る＝[`roadmap/06 §6`](../design/roadmap/06_http_state.md) と同じく POST 対応時へ送る。
  - **PSL 不採用のデグレード**（roadmap/06 §6 引き継ぎ）: 「同一登録ドメイン」を正確計算できないが、**誤分類は必ず Gate=安全側（停止して尋ねる）に倒す**＝cross-site を同一と誤って黙って通す経路は作らない。PSL 縮約版同梱は「尋ねる回数を減らす UX」で安全性の前提ではない。
  - **実装 phasing（§7・独立性/リスク順の 3 closure・各フルサイクル）**: ①**`autofetch-policy`（小・初手推奨）**＝A2 全取得の per-site 記憶。shell+`hal::Storage` のみ・engine/trait/fetchmin 無改変・**host/Android 両方で即動く（roadmap/06 の Android 配線に非依存）**。⚠️**トグル UI は未実装ゆえ新規作成**（`load_all_images` は engine API 既存だが shell から未呼び出し＝`main.rs:67` の Request enum に無し・非 test 呼び出しは `render_fixture.rs:41` のみ）。②**`cookie-policy`（中）**＝per-origin cookie 可否。`fetchmin::policy`＋jar gate＋shell UI。host 先行・Android は [`roadmap/06 §8`](../design/roadmap/06_http_state.md) の hal-android fetchmin 配線が前提（現状 bare httpmin＝jar 無し）。③**`egress-consent`（大・最難）**＝redirect gate。httpmin 戻り契約 2 値化（`FetchError`/`NetError` は Copy ゆえエラー enum にデータ載せられない→`Outcome::{Response,EgressGate}` or out-param）＋`NetError::EgressBlocked`＋Net 実装 inherent＋shell ダイアログ。**注＝`NetError` variant 追加で `hal-android/src/session.rs:191-202`（`load_error_code`・wildcard 無し 8 腕）がコンパイル不能→1 腕追加が workspace green のため必須（enforce 配線とは別件）**。
  - 独立設計レビュー: REQUEST_CHANGES（Major 2・Minor 3・Nit 1）→SendMessage で同一 reviewer 回収→**APPROVE with minor→minor 回収済**（デモ特例 §5.1＝独立 APPROVE＋ログで人間 ratify 相当）。核心の 7 主張は reviewer が実コードで CONFIRMED。Major-1（全取得トグル実装済みは誤り）・Major-2（egress arm を fail-open な位置 one-shot から **URL アンカー方式**へ）は私も grep/実コードで裏取りして訂正。

- **② phasing 初手 `autofetch-policy` を host 実装** — commit `8d3c48d`（closure `autofetch-policy`・[`implement/25`](../implement/25_autofetch_policy_plan.md)）。「この site は常に全画像取得」を per-site 記憶し navigate/reload 時に自動発火＋トグル UI。
  - **engine 無改変**（鉄律・git diff で確認）＝既存 API `Engine::load_all_images`（`engine/src/lib.rs:326`）を呼ぶのみ・fetchmin 非依存・hal trait 無改変で変更は `shell-host` に内包。`shell-host` に `autofetch_sites`（host 集合）を `hal::Storage` へ永続（bookmarks/history と同型・キー衝突なし）。自由関数 `site_key`/`autofetch_enabled`/`toggle_autofetch` を切り出しユニットテスト。`navigate()`/`reload()` 成功パスに `maybe_autofetch`（`Ok(mut doc)`・push 前に load）。back/forward は再フェッチしない契約ゆえ非対象。`Request::LoadAllImages`（今回だけ・`Cmd+I`）/`ToggleAutofetchSite`（この site を常に・`Cmd+Shift+I`）。
  - **site キー＝host 近似**（`urlmin::Url::parse().host`・`about:`/`file://`/不正は除外）。auto-fetch は利便性の選択ゆえ host 近似で足りる（登録ドメイン厳密性は cookie/egress の課題）。
  - 検証: `cargo test --workspace` **323 緑（+2）・警告ゼロ**。`render_fixture`（file://）で placeholder（`image_areas=6`）→`all` で全取得（`=0`）＋broken→alt を PNG 視認。独立コードレビュー **APPROVE**（engine 無改変を git diff で確認・非回帰〔空集合で load しない〕・borrow 健全・キー非衝突を実測・Nit 3 は任意）。
  - **Android UI は follow-up**（JNI `loadAllImages`＋per-site 記憶・A2 と同順）。

- **③ `roadmap/22` リソース・フィルタ＋Android ポリシー/診断 UI を設計起票** — commit `d676e13`（doc-only・closure `resource-filter`）。user との UI 討議から。
  - **核心**: **app_icon → overlay パネル（背後ページ生存＝既存 `contentFrame` FrameLayout に動画 overlay と同機構で重ねる）**。topbar `[app_icon][URL][menu_icon]`（menu＝ブックマーク/履歴/リロード/設定＝Android に今無い導線・Go は IME action へ）。roadmap/21 の auto-fetch 軸を **Placeholder/All 二値→per-site の種別ごとリソース取得ゲート**へ拡張＝**候補 manifest（engine が fetch せず列挙）＋種別ごと既定＋URL blacklist（wildcard 昇格提案）**。
  - **鉄律の分界**: 列挙/取得は engine 純ロジック＋getter・ポリシー状態/UI/blacklist は shell・crates/engine 原則無改変（画像は既に遅延・shell 駆動）。
  - **no-JS ∧ CSS 非引き**で manifest 静的確定→「Pause して選ぶ」は opt-in ローダーとして自明成立。**iframe-follow は egress イベント**として [`roadmap/21 §5`](../design/roadmap/21_site_policy.md) の gate-and-return へ一本化＝親注入の前提条件（iframe src のクエリ param・third-party cookie・将来 Referer〔現状 httpmin 未送出〕）を選択的 pass-through（strip）。
  - **honest scope**: JS/iframe は未実装＝前向き枠・iframe 新タブは tabs 依存・iframe inline レンダリングは範囲外・CSS プロパティ・ティアは別軸（別 roadmap）。**phasing＝P1 `resource-policy`（host・データモデル＋画像候補 manifest getter＋既存 `autofetch_sites`→`resource_policy` 移行）／P2 `policy-panel`（Android overlay パネル＋画像タブ）／P3 forward（iframe/CSS ゲート/Network=net-inspector/DOM→要素 getter/JS ステッパー）**。
  - 独立設計レビュー **APPROVE with minor→回収済**（Minor 2＝移行データ損失回避・manifest 源を DOM ノード限定/静的確定性精緻化。Nit 3＝既定表の現行/forward 標記・Go→IME・未対応 CSS getter は CSS ティア roadmap）。現状事実（画像遅延/CSS eager/JS 不活性/iframe・tab 未実装）は reviewer が実コードで CONFIRMED。

- 検証: `cargo test --workspace` **323 緑・警告ゼロ**（③は doc-only）。tree クリーン。

## 2. 次の一手（おすすめ順）

> **進め方（無人）**: closure は必ずフルサイクル（設計→独立設計レビュー→回収→実装→検証→独立コードレビュー→回収→commit・[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）。**デモ特例 §5.1** で独立 APPROVE＋ログ＝人間 ratify 相当。REQUEST_CHANGES は `SendMessage` で同一 reviewer を context 保持のまま再開して回収（本セッションで有効）。commit は日本語・`git add -A` 禁止。

0. **`resource-policy`（roadmap/22 P1・初手・host・最も連続的）**（[`roadmap/22 §7`](../design/roadmap/22_resource_filter.md)）: `autofetch-policy`（実装済）を「常に全部」から**「候補から選ぶ＋URL blacklist（wildcard 昇格提案）」**へ発展。ポリシー・データモデル（§4）＋画像候補 manifest の engine 列挙 getter（既存 `collect_image_nodes:571` が下地）＋**既存 `autofetch_sites`→`resource_policy` 移行（包含読み・データ損失回避・レビュー Minor 回収）**＋host 配線・ユニットテスト。engine ほぼ無改変・host で決定的検証可＝**夜間 1 セッション向き**。
1. **`policy-panel`（roadmap/22 P2・Android・可視の payoff）**（[`roadmap/22 §2`](../design/roadmap/22_resource_filter.md)）: overlay パネル（`contentFrame` に動画 overlay と同機構）＋topbar `[app_icon][URL][menu_icon]`（Go は IME action へ）＋Loading（画像）タブ。JNI に画像 manifest getter＋許可/blacklist 呼び手（engine 無改変・getter パターン）。P0 の後。実機 KYV43。
2. **C ビューポート単位描画＋状態/リソース分離**（**大物・設計から**・[`roadmap/04 backlog`](../design/roadmap/04_backlog.md)・[`roadmap/19 §7`](../design/roadmap/19_threat_hardening.md)）: 全ページ RGBA から脱却しスクロール時に必要域だけ再描画。A2 で分離した `image_refs`/`images`/`loaded_by_url` を drop→再取得可能にする土台は済。昇格先＝architecture/01 §描画。**夜間は設計＋設計レビューまでが現実的**。
3. **A3 続き `cookie-policy`（中・host 先行）**（[`roadmap/21 §4・§7`](../design/roadmap/21_site_policy.md)）: per-origin cookie 可否。`fetchmin::policy`＋jar hook gate＋shell UI（roadmap/22 の Cookies タブが器）。**Android は doc-debt/roadmap/06 §8 配線が前提**。既定 allow＝非回帰。
4. **doc-debt 回収（小・任意・cookie-policy の前提整備）**: [`architecture/02 §ホスト実装`](../design/architecture/02_hal_contract.md) が旧 `ureq` 記述のまま＝[`roadmap/06 §昇格予約`](../design/roadmap/06_http_state.md) 未回収。cookie-policy 着手前に回収すると enforce 点契約を正確な architecture 上に足せる。
5. **`egress-consent`（大・最難・A3 最終段）**（[`roadmap/21 §5`](../design/roadmap/21_site_policy.md)）: redirect gate-and-return。httpmin 戻り契約 2 値化＋`NetError::EgressBlocked`＋`hal-android/session.rs:191-202` の網羅 match に 1 腕追加必須。**roadmap/22 の iframe-follow もこの経路に合流**。cookie-policy の後が自然。
6. **他 backlog**（device 非依存・host-only 安全）: テーブル `<caption>`/`<colgroup>`・cross-page `path#foo` 遷移後スクロール・フォーム部品オーバーレイ等。**API19 実機スモーク＝別機体待ち**（KYV43=API25）。B 分離禁則＝降格済。

## 3. 環境・検証・作業の型

- **ホスト検証**: `cargo test --workspace`（321 緑・`source "$HOME/.cargo/env"`）。`jni.rs` は android-only ゆえホスト test 未コンパイル＝APK ビルドで検証。`cargo run -q -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale] [all]`（PNG を Read 視認）。一時 PNG は**セッション scratchpad**へ。**shell-host のテストは稀に 1 件 flaky**（永続化/tmp レース・単独再実行で緑）。
- **実機**（実機タスク着手時のみ）: KYV43／API25／arm64／シリアル `179609313184`。sleep で真っ黒→`adb shell input keyevent 224`+`82`。`export ANDROID_SERIAL=179609313184`。詳細は前 handoff [`2026-07-22_handoff_night_device_done.md §3`](2026-07-22_handoff_night_device_done.md)。**A3 の initial 実装候補（autofetch-policy）は host 検証で完結可・Android UI は follow-up**。
- **レビュー規約**（[`DEVELOPMENT §5.4`](../design/DEVELOPMENT.md)）: 独立 `reviewer` サブエージェント・blocker/Major/Minor＋CONFIRMED/PLAUSIBLE・**主張は自分の cargo test/grep で裏取り**。デモ特例 §5.1＝独立 APPROVE＋ログで人間 ratify 相当。
- **⚠️ 作業教訓（本セッションで再実証）**: **① 権威 doc を精読してから設計**（roadmap/06 §6 の意図的逸脱＝first-party 文脈は Net::fetch trait 面変更＝が A3 の中心制約だと精読で把握）。**② 主張・伝聞は grep/実コードで裏取る**（reviewer の Major-1「全取得トグルは実装されていない」を自分でも `grep load_all_images` で確認＝`render_fixture.rs:41`＋engine test のみ・shell から未呼び出し。設計 doc の「実装済み」という思い込みを覆した）。**③ 設計レビューは fail-open を突く**（Major-2＝「最初の fetch=top-level」は engine の emergent property で明示契約でなく、破れると egress が無 gate 素通り＝安全性 fail-open→URL アンカー方式へ変更）。**④ 鉄律の型（設計版）＝enforce 点は既存 choke point（jar hook/redirect hop/engine API）に load、純ロジックは no_std core（fetchmin）、状態/UI/永続は shell、crates/engine は無改変、trait 面変更は additive 最小（NetError 1 variant）。前例に乗る（set_force_revalidate の setter 駆動）**。

## 4. 現在の到達点（要点）

- **候補 A（脅威耐性・資源姿勢）**: A1 資源バジェット済・A2 遅延読込（engine＋Android 配線）済・**A3 細粒度ポリシー層＝設計＋独立レビュー APPROVE 済＋phasing ①`autofetch-policy` host 実装済（本セッション）**。**リソース・フィルタ＋Android UI（`roadmap/22`）＝設計＋独立レビュー APPROVE 済（本セッション）・実装 phasing 未着手（P1 `resource-policy`→P2 `policy-panel`→forward）**。残＝`cookie-policy`／`egress-consent`（21）／roadmap/22 実装。
- **候補 b レンダリング**: 文字コード/インラインスタイル/テーブル/罫線/rowspan/UTF-16 等＝実装・architecture 昇格済。分離禁則は主眼充足済（降格）。
- **候補 c Android 移植**: hal-android 増分 1〜5＝APK 到達・実機スモーク済・動画（全段）device 検証済・A2 Android 配線・#anchor Android UI 完遂。API19 スモーク＝別機体待ち。
- **C ビューポート描画＝未着手（次の大物・設計から）**。
- 設計正典＝[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)・脅威モデル＝[`roadmap/19`](../design/roadmap/19_threat_hardening.md)。
