# implement/37 — shell 永続状態の共有化と Android 配線（ブックマーク・履歴・リソースポリシー）

> 状態: 実3 検証済（実機 KYV43・2026-08-29。独立設計レビュー REQUEST_CHANGES→Blocker 1・Major 5・Minor 11・Nit 5＝§7／独立コードレビュー REQUEST_CHANGES→Major 3・Minor 4・Nit 4＝§9 を全件回収。as-built は §8） · 最終更新: 2026-08-29 · SoT: [`architecture/00 §3.1`](../design/architecture/00_overview.md)（旧 roadmap/24 §3）（内部ページ crate の「残＝shell 固有型に依存するページの置き場」）＋[`roadmap/22 §4・§7.2`](../design/roadmap/22_resource_filter.md)（リソースポリシーのデータモデルと Android 配線）＋[`architecture/02 §5.7`](../design/architecture/02_hal_contract.md)（永続の共有機構）。本 doc は実装 Plan＋as-built（§8）。
> **これは何か**: closure **`shell-state-core`**（前段・host 完結）と **`android-shell-state`**（後段・Android 配線＋実機検証）の実装計画。host にしか無い **shell 永続状態**——ブックマーク・閲覧履歴・per-site リソースポリシー——を **no_std core crate へ昇格**し、Android の shell（`hal-android`）が同じモデル・同じページ・同じ enforce で動くようにする。
> **禁じ手（先に宣言）**: `crates/shell-host/src/resource_policy.rs`（370 行）を **Java へ再実装しない**。ポリシーの評価・掃除・昇格提案は no_std 純粋計算であって OS 依存が無く、2 実装に割ると「片方だけ直る」バグ族（[`DEVELOPMENT §4.1-4`](../design/DEVELOPMENT.md)）に必ず落ちる。Java に置くのは**入口のボタン**だけ。
> **進め方**: [`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md) のデモ段階特例（独立レビュー APPROVE＋ログ機構）に従う。
> 実機＝KYV43 / Android 7.1.2 / API25（serial `179609313184`）。

## 0. 何が足りないか（Repo 接地・着手前の実測）

| 要素 | host（`shell-host`） | Android（`hal-android`・着手前） |
|---|---|---|
| ブックマーク | `Bookmark`＋`load/save_bookmarks`（`crates/shell-host/src/main.rs:114`・キー `bookmarks`・serde_json） | **無い**（追加も一覧も導線ゼロ） |
| 閲覧履歴（永続ログ） | `HistoryRecord`＋`record_history`（`main.rs:337`・キー `history`・上限 500） | **無い**——戻るスタックは Java の in-memory のみ |
| per-site リソースポリシー | `resource_policy.rs`（画像モード＋blacklist＋昇格提案・キー `resource_policy`・serde_json） | **無い**——`Session` にポリシーの概念が無い（パネルの「全取得」は**その場限り**） |
| `about:bookmarks` / `about:history` | `bookmarks_page`/`history_page`（`main.rs:769`/`:789`・**shell-host 内**） | **無い** |
| `about:cookies` の操作 host 母集合 | 永続履歴 ∪ 設定済み policy host | **プロセス内の訪問 host**（上限 32）∪ policy host（[`implement/36 §1.4`](36_android_diagnostics_plan.md)） |
| 永続層そのもの | `HostStorage`（`std::fs`＋`storemin`） | **`AndroidStorage` は在る**（libc＋`storemin`・`<filesDir>/state`）。**shell 状態の読み手が無いだけ** |

∴ 不足は「永続層」ではなく **①モデルの置き場（両 shell が共有できる場所） ②Android 側の読み書きと入口**。

## 1. 設計判断（前段 `shell-state-core`）

### 1.1 置き場＝新 no_std crate `shellmin`

`Bookmark`・`HistoryRecord`・`ResourcePolicy` は **shell が持つ永続状態のモデル**で、engine のパイプラインにも
net の状態層にも属さない。既存 crate のどれに置いても意味が濁る:

- `pagemin` は**内部ページ（HTML と決定リンク）**の crate。モデルを入れると「ページを描かない型」が住み着く。
- `fetchmin` は **net の状態層**（Cookie/キャッシュ/egress・`StateStore`）。リソースポリシーは fetchmin 非依存
  （`resource_policy.rs` 冒頭の宣言）で、混ぜると「cookie の store とリソースの store」が同じ名前空間に見える。
- `storemin` は **byte とファイル名の正しさ**（キー字種・temp+rename・GC）。値の意味を知らないのが取り柄。

∴ 新 crate **`shellmin`**（`#![no_std]`＋alloc）を切る。依存は `urlmin`（host キー抽出）・`storemin`
（フィールドのエスケープ＝§1.2）・`engine`＋`hal`（ポリシーの**適用**＝画像取得のゲート・§1.6）。
`pagemin → shellmin` の辺を 1 本足す（逆流・循環なし）。

**なぜ「解釈」だけでなく「適用」も入れるか**: 先行 closure の教訓（[`architecture/00 §3.1`](../design/architecture/00_overview.md)・
`parse_resend` と `apply_resend` を分けると片方だけ範囲ガードが外れる）。ポリシー判定（`is_blacklisted`）と
その適用（どの画像を取るか）が別 crate に散ると、「Android だけ blacklist を無視して全部取る」が
テスト全緑のまま起こる。

### 1.2 直列化＝serde を core へ持ち込まず、行指向テキスト（`v1` ヘッダ付き）

`resource_policy` は現在 serde_json。しかし**共有する側（Android）は no_std** で、
永続の既存形式は**行指向テキスト＋寛容回復**に揃っている——`fetchmin::Jar::serialize`（`v1` ヘッダ＋TSV 11 列）・
`cache::encode_index`（`v1` ヘッダ）・`Jar::serialize_policies`／`EgressGuard::serialize`（**ヘッダ無し**の
`host\ttoken` 形）。∴ shellmin も同流儀にし、**新形式には `v1` ヘッダを付ける**（3 キーとも将来の書式変更に
備える／ヘッダ無しの既存 2 つは据え置き）。判断根拠:

1. **形式が 2 つあると壊れ方も 2 つ**（JSON の壊れ＝全滅／行指向の壊れ＝当該行だけ skip）。
2. **APK に serde_json を持ち込まない**（レガシー端末の資源姿勢＝[`DEVELOPMENT §1.2`](../design/DEVELOPMENT.md)）。
   `serde_json` は no_std+alloc で動くが、**依存を増やす理由が「既存 3 行の据え置き」しかない**。
3. blacklist の `Pattern` は 3 種の tagged 値で、**1 行 1 パターン**にできる（壊れの影響が局所化する）。

**書式**（各キー先頭行 `v1`・フィールド区切り `\t`・レコード区切り `\n`・未知の行/種別は skip して継続）:

| キー | 行の形 |
|---|---|
| `bookmarks_v1` | `<url>\t<title>` |
| `history_v1` | `<ts_ms>\t<url>\t<title>`（古い順・上限 500 は書き込み時と読み出し時の両方で適用） |
| `resource_policy_v1` | `<host>\timage\talways` ／ `<host>\tblock\texact\t<url>` ／ `<host>\tblock\thostsuffix\t<suffix>` ／ `<host>\tblock\tpathprefix\t<host2>\t<prefix>` |

**エスケープは新設しない（レビュー MA-1 回収）**: `fetchmin::cookie` の実装は**バックスラッシュ方式ではなく
percent 方式**（`\t` `\r` `\n` `%` の 4 種を `%XX` 化・`crates/fetchmin/src/cookie.rs:713`/`:730`）。
同じ述語を 3 箇所に散らさないため、**`escape`/`unescape` を `storemin` へ昇格**して
（`escape_field`/`unescape_field`）fetchmin と shellmin が同じ 1 実装を呼ぶ。
`\r` を含むことが重要——`str::lines()` は行末 CR を落とすので、CR を素通しすると値が無言で変わる。
URL も title と同じ関数を通す（「URL は安全」という**他モジュール由来の偶然の不変条件**に直列化を依存させない）。
**既定値は書かない**（`ImageMode::Placeholder` の site 行を出さない＝`serialize_policies` が Allow を落とすのと同型）。

### 1.3 旧キーからの移行（データを失わない・削除を復活させない・リトライ可能）

host には実データ（`bookmarks`・`history`・`resource_policy` の JSON）がある。
[`DEVELOPMENT §4.1-4`](../design/DEVELOPMENT.md) と先行実装（`autofetch_sites`→`resource_policy`）に従うが、
レビュー MA-2 の穴（削除したデータが旧 JSON から復活する）を塞ぐため**移行の判定を「キーの存在」に固定**する:

1. **「新キーが空」＝`Storage::get(新キー)` が `None`（キー不在）**。`Some(空 blob)` は「移行済みで中身が空」
   であって未移行ではない。
2. **削除操作は `remove` でなく「空の `v1` blob を `put`」**（§2.4 の全消去も）。キーの存在＝移行済みの証拠を消さない。
3. 移行は **旧 JSON 読み → 新キーへ put → 読み戻して一致確認 → 旧キー `remove`** の順。確認できなければ
   旧キーを残す（`Storage::put` は成否を返さない）。
4. **新キーが存在するなら、毎起動で旧キーを `remove` する**（内容に依らず・`remove` は冪等）。
   put 成功〜remove 前のプロセス死で旧キーが残っても、次回起動で回収される（＝旧キーが永久に居座らない）。
5. `autofetch_sites`（さらに古い）→`resource_policy`(JSON) の既存移行は**先に**走らせ、鎖を保つ。
6. **移行は自由関数**（`&mut dyn hal::Storage` を取る）に切り出す（レビュー MI-9）。`EngineWorker` メソッドの
   ままでは env（`LB_PROFILE_DIR`）依存のテストになり、既知フレーク（`TestProfile` 競合）を増やす。
7. 旧 JSON の読み手（serde 構造体）は **shell-host にだけ**置く。`shellmin` は旧形式を知らない。
   Android は旧キーを持ったことが無いので移行コードも走らない（新キー不在＝素の初期状態）。

### 1.4 host キー抽出の重複を潰す（`site_key` と `policy_host`）

`shell-host::site_key`（`main.rs:135`）と `pagemin::policy_host`（`cookies.rs:36`）は**同一実装の別綴り**
（URL→非空 host・`about:`/`file://` は None）。∴ `shellmin::site_key` に一本化し、`pagemin::policy_host` は
撤去して呼び手を更新する。

⚠️ **「仕様として同一」とは焼き込まない（レビュー MI-2 回収）**: `resource_policy.rs:9-10` が明記するとおり
auto-fetch は**利便性**の選択で host 近似で足り、cookie/egress は**安全性**の選択で登録ドメイン厳密性が課題
（[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)）。**現時点で同一の近似を採っているだけ**で、
PSL を採る時は呼び出し点ごとに再判断する——この注記を `shellmin::site_key` の doc に置く。

### 1.5 ページは `pagemin` へ（ページ 1 つ 1 モジュール）＋文言の hint 化

`bookmarks_page`・`history_page`・時刻整形（`fmt_ts`/`civil_from_days`）を `pagemin::bookmarks`／
`pagemin::history` へ移す。**移設の挙動保存は byte 同一テストで固定**（移設前のリテラル出力と突合）。

⚠️ **空表示の文言が host 前提（レビュー MI-7 回収）**: `bookmarks_page` の空文言は「まだありません。**Cmd+D** で
現在のページを追加。」。そのまま Android に出すとキーボード操作を案内することになる。`error_page_html` が
既に採っている形（`HINT_DESKTOP`/`HINT_TOUCH` を引数で渡す）に揃え、**hint を引数化**する。
byte 同一の立証は「host が既存文字列を渡す」ことで保たれる。

### 1.6 ポリシーの適用（画像取得のゲート）も共有する

`shell-host::fetch_images_for`（`main.rs:286`）——blacklist が空なら `load_all_images`（既存の byte 一致経路）、
在れば manifest を per-item ゲート——を `shellmin::apply_image_policy` として移す。
engine の API は全て `&dyn Net` を受けるので、`shellmin → engine, hal` の依存で両 shell から呼べる。
「解決不能 src の見え方が 2 経路で違う」既知の内部差（`main.rs` の注記）も注記ごと移す。

### 1.7 移行のための受け入れ API を足す（レビュー MI-8 回収）

`ResourcePolicy` の公開 API は `toggle_image_always`／`add_blacklist_url`（`Exact` のみ）／`merge_autofetch` で、
`sites` は private（既存テストは同一モジュール特権で触っている）。旧 JSON の `HostSuffix`/`PathPrefix` を
移せない＝「データを失わない」と宣言できない。∴ `insert_blacklist_pattern(host, Pattern)` を足し、
**TSV パーサ・移行・テストがすべて公開 API 経由**になるようにする（テストの特権アクセスも解消）。

## 2. 設計判断（後段 `android-shell-state`）

### 2.1 `Session` に永続と時計を注入する（trait 面は既存スロットのみ）

`Session::new` に `store: Box<dyn hal::Storage>` と `clock: Box<dyn hal::Clock>` を足す
（呼び手 23 箇所・うち 21 はテスト。**no-op 既定の store を作らない**——既定が silently ineffective に
倒れる形は前 closure の教訓そのもの。テストは明示の fake を渡す）。

- **Storage は新規に開く**（`AndroidStorage::new(<filesDir>/state)` をもう 1 つ）。host も
  「bookmarks/history 用」と「net 状態用」で 2 インスタンスを同じプロファイルに開いている（`main.rs:186`）。
  キー空間は分離済み（`bookmarks_v1`/`history_v1`/`resource_policy_v1` ⇔ `cookies`/`cache_*`/`egress_*`）。
  temp 名の採番衝突は `storemin::next_tag`（プロセス global 連番）が防ぐ。
  ⚠️ **不変条件（レビュー N-4）**: `AndroidStorage::new` は毎回 probe と `sweep_temp()` を走らせるため、
  **2 つとも「最初の put より前」に開く**（後発の GC が先発の in-flight temp を掃かない）。JNI `create` で
  net 用・shell 用を連続して開く。
- **Clock は既存の時刻源を使う（レビュー MI-3 回収）**: `AndroidClock` は `net.rs` の `now_unix()`
  （`libc::time`）を `* 1000` した UNIX ms を返す。**新しい libc シンボルを増やさない**
  （下限 API19 の担保は「ビルド＋bionic シンボル照合」だけなので、増やすならシンボル監査の再実施が要る）。
  表示は分までなので ms 精度に用途は無い。テストは fake clock で決定的にする。

### 2.2 履歴の記録点（host と実際に同じ条件にする・レビュー MA-3 回収）

host の記録点は「**navigate 成功**」と「**エラー overlay からの reload 成功**」だけで、
通常のリロード・BACK/FORWARD では記録しない（`main.rs:558-575` の `from_overlay` 分岐）。
Android の `navigate_reload` は `navigate`→`navigate_inner` を通るので、素直に `navigate_inner` へ置くと
**⟳ のたびに 1 行増える**。さらに `CODE_EGRESS_CANCELLED` 後に Java が行う「gate 前 URL の再取得」
（`BrowserActivity.java` の cancel 枝）でも増える。∴:

1. `navigate_inner` に **`record: bool`** を渡し、**外部起点の navigate だけ true**（reload・決定リンク由来の
   内部再ナビ・cancel 復帰は false）。
2. **連続重複の畳み込み**を `shellmin::HistoryLog::record` に持たせる（直前レコードと同一 URL なら
   ts と title を更新するだけで行を増やさない）。これは host にも効く改善なので**両 shell が同時に得る**
   （前段 `shell-state-core` は byte 同一の移設に徹し、畳み込みは本 closure で足す）。

### 2.3 内部ページと決定リンク（Java に表を書かない）

`Session::internal_page_html` に `about:bookmarks`・`about:history` を足す（`pagemin` が描く）。
操作は**決定リンク**で行う:

| リンク | 意味 | 着地 |
|---|---|---|
| `about:bookmark/add` | **現在ページ**をブックマーク（`about:` は no-op＝host `add_bookmark` と同条件） | `about:bookmarks` |
| `about:bookmark/remove/<idx>` | 一覧の 1 件削除（範囲外は no-op） | `about:bookmarks` |
| `about:history/clear` | 全消去の**確認ページ**を出す（実行しない） | 確認ページ |
| `about:history/clear/confirm` | 実際に消す（空 `v1` blob を put） | `about:history` |

- `about:bookmark/`（単数）と `about:bookmarks`（複数＝一覧）の綴り分離は既存規約（`about:cookie/` ⇔ `about:cookies`）。
- **`about:bookmark/add` は「今表示している doc」を読む**。傍受は `navigate()` 入口＝`self.doc` がまだ
  前ページのうちに行うので、追加対象は正しく前ページになる（host の `display_doc()` と同じ意味論）。
- **傍受の位置（レビュー MI-5）**: 既存 3 prefix と同じく **`pending_top`/`pending_host` のクリアより後**に置く
  （同意ページを離れる遷移で gate の残骸を持ち越すと、次の決定が古い宛先へ飛ぶ＝implement/36 §1.3 の不変条件）。
- **2 段確認（レビュー MI-6）**: 500 行のリンクと同じページに 1 タップ不可逆の全消去を置かない。
  ブックマークの 1 件削除は損害が小さいので 1 タップのまま。

### 2.4 Android の入口＝パネルのボタン 4 つ（レビュー B-1 回収）

`LoadingPanel` に足すのは以下だけ（表は Java で書かない）:

| ボタン | 動作 |
|---|---|
| 「ブックマーク」 | `onOpenPage("about:bookmarks")`（既存の内部ページ導線） |
| 「履歴」 | `onOpenPage("about:history")` |
| **「このページを追加」** | `onOpenPage("about:bookmark/add")`——**これが無いと Android でブックマークを 1 件も作れない**（レビュー Blocker） |
| **「常に画像取得」トグル** | JNI の狭い操作（§2.5） |

追加後は `about:bookmarks` が描かれる（＝結果が見える）。Java 側は既存 `onOpenPage` の `push=true` 経路を
そのまま使うので、履歴スタックの扱いは `about:network`/`about:cookies` と完全に同型（新しい特別扱いを作らない）。

### 2.5 画像モードのトグルは「狭い JNI 操作」（レビュー MI-4 の決着）

`about:policy/image/<host>` という決定リンク案は**採らない**。理由:

- 対応する一覧ページが無く、`pagemin` の「ページ 1 つ 1 モジュール（URL 定数・生成・パースを同居）」規約に
  乗る場所が無い（宙に浮く prefix ができる）。
- **画像を見るためのトグルなのに、押すとそのページから離れてしまう**（決定リンクは必ず遷移を伴う）。

∴ JNI に狭い操作を 2 つ足す: `imageAlwaysState()`（現在ページの host の状態＝ボタン表示用・0/1/-1）と
`toggleImageAlways(cssWidth, scale)`（トグル＋永続＋ON 化時は `apply_image_policy` で即取得＋再 render）。
**判定・掃除・blacklist 尊重は `shellmin`**（Java は真偽 1 個を受け取るだけ）＝禁じ手（Java 再実装）に触れない。
host の対応操作は既存 **Cmd+Shift+I**（`ToggleAutofetchSite`。Cmd+I は「今回だけ全取得」＝別物・レビュー MI-1）。

### 2.6 `about:cookies` の操作 host 母集合（レビュー MA-4 回収）

母集合の**源**は `visited_hosts`（in-memory）から**永続履歴**へ移す（両 shell 同源）。
ただし `MAX_VISITED_HOSTS`（32）が持っていたのは寿命ではなく**表示予算**——
「一覧の長さ＝タップ対象の数」（`session.rs:39-46`）。撤去せず**別 const として残す**:

- Android: 履歴由来の host は**新しい順に 32 件**まで。**設定済み policy host は常に全件**（解除できなくなる
  ことを防ぐ既存の不変条件）。
- host（shell-host）: 現状どおり履歴全件から採る（デスクトップの画面で押せる）。
- **両側の const に逆参照コメント**を入れる（資源/可読性予算は OS 依存の量ゆえ共有 crate で縛らない
  ＝ログ上限を host 256 / Android 64 に分けた implement/36 §1.1 と同じ判断）。

## 3. honest scope（やらないこと・非対称のまま残すこと）

- **ユーザー明示の「全取得」は blacklist を上書きする**（レビュー MA-5）。host の Cmd+I（`load_all_now`・
  `main.rs:636`）も Android パネルの「全取得」（`Session::load_images`）も `engine.load_all_images`／
  `load_image` を直接呼び、blacklist を通らない。**両 shell 対称**であり、「明示操作 > ポリシー」という
  読み方を採る。自動取得（`image=Always` による navigate 時取得）は blacklist を尊重する。
  ⚠️ blacklist を作る UI がまだ無い（`add_blacklist_url`/`promotion_suggestions` の production 呼び手ゼロ）ので
  現時点の実害は無い。UI を足す closure（P2 `policy-panel`）で「明示操作でも blacklist を尊重するか」を再判断する。
- **blacklist の作成 UI** は本 closure でも作らない（両 shell とも「ポリシーがあれば効く」まで）。
- **`about:home` は Android に出さない**（起動 URL は `INITIAL_URL` のまま・実機手順を変えない）。
- 履歴の検索・期間指定削除・ブックマークの並べ替え/フォルダは範囲外。
- **時刻表示は UTC 固定**（`fmt_ts`・移設で挙動保存）。端末のローカル時刻/タイムゾーンは範囲外。
- host の UI（キーボードショートカット）は現状維持＝新リンクは about: ページ経由でのみ露出。

## 4. 検証計画

### 4.1 前段 `shell-state-core`（host 完結・機械的立証）

1. **移設の挙動保存**: 移設 5 関数（`bookmarks_page`/`history_page`/`fmt_ts`/`civil_from_days`/`fetch_images_for`）と
   `resource_policy.rs` 全体を関数単位 diff で突合し、宣言した意図的変更（可視性・型パス・serde 削除・
   hint 引数化）を逆正規化して**残差ゼロ**。ページ出力は移設前のリテラルと **byte 同一**をテストで固定。
2. **直列化**: 3 形式の round-trip・**壊れ行 skip**・未知種別 skip・既定値を書かない・上限適用。
   `title`/`url` に `\t`・`\r`・`\n`・`%` を含む round-trip（escape の要）。
   `storemin::escape_field` 昇格後も **fetchmin の既存 blob が byte 同一**であること。
3. **移行**: 旧 JSON → 新 TSV の内容一致（`HostSuffix`/`PathPrefix` を含む）・**旧キー撤去は読み戻し確認後**・
   put を落とす fake Storage で旧キーが残る・二重起動で冪等・**新キーが「空の v1 blob」なら移行しない**
   （＝全消去が復活しない）・**新キーが在るのに旧キーが残っていたら次回起動で撤去される**。
4. **非回帰**: `cargo test --workspace`（`--test-threads=1`）全緑。

### 4.2 後段 `android-shell-state`（host で決定的に＋実機）

1. `Session` 単体（mock net＋fake clock＋実 `AndroidStorage`〔ホストでも動く〕）: 履歴が記録される・
   `about:` は記録しない・**⟳ では増えない**・**連続同一 URL は畳み込まれる**・ブックマーク追加/削除・
   履歴消去は 2 段（確認ページを経ないと消えない）・画像モードのトグルが**永続まで**届く。
2. **転送/適用の効果**（教訓＝戻り値の無い転送は「呼べた」では締まらない）: `apply_image_policy` を
   **実際に呼んでいる**ことを、blacklist 済み URL が fetch されないこと（mock net の fetch 回数）で assert。
   `image=Always` の site で navigate すると画像が取得されることも同時に assert（配線の両端）。
3. **ミューテーション自己点検**: 履歴記録・policy 読み書き・削除リンク傍受・トグルの永続・母集合の源を
   1 つずつ壊し、**対応するテストだけが落ちる**ことを確認する。
4. **実機（KYV43）**: ①ブックマーク追加→force-stop→再起動で残る ②履歴が残り `about:cookies` の host 一覧が
   再起動後も同じ ③「常に画像取得」ON→別ページ→戻ると自動取得→force-stop 跨ぎで維持 ④削除・履歴消去
   （確認 2 段）後、再起動しても消えたまま ⑤内部ページを開いても**サーバのリクエストが増えない**
   ⑥同意ページ表示中に**回転**を挟んでも履歴・BACK が壊れない（implement/36 §3.1 の穴の再確認）
   ⑦`adb shell run-as` で `state/` の実ファイル（`bookmarks_v1` 等）を目視。
   判定は**サーバ側のリクエストログ**と state ファイル実物で取る。

## 5. リスクと既知の落とし穴

- **`Session::new` のシグネチャ変更**は JNI `create` と 21 テストに波及（機械的だが件数が多い）。
- **回転・HOME 復帰の再入**（`rerender`）を入口として数える——内部ページ表示中の回転で履歴・ポリシーが
  二重適用されないこと（`rerender` は `navigate_inner` を通らない＝記録しない、を実コードで確認する）。
- **履歴の書き込み頻度**: 1 ナビゲーションごとに最大 500 行の blob を書き直す（host も同じ）。
  `storemin::put` は fsync 込みで、Android では **blit とスクロールも担う単一 engine スレッド**を直列に塞ぐ
  （UI スレッドではない＝`EngineThread`）。履歴は再生成不能ゆえ fsync 側が正しいが、実機で体感を測り、
  遅ければ append 形式か `put_fast` への降格を**設計判断として記録**する。

## 6. 完了時に更新する doc（レビュー MI-10）

- [`roadmap/22 §4`](../design/roadmap/22_resource_filter.md): 永続キー名（`resource_policy`→`resource_policy_v1`）と
  直列化形式（serde_json→行指向 `v1`）、Android 配線の as-built。
- 旧 roadmap/24 §3（2026-12-04 に [`architecture/00 §3.1`](../design/architecture/00_overview.md) へ昇格）: 「残: `bookmarks_page`/`history_page` は型の置き場を
  決めてから」を解消（`shellmin` に置いた、と記す）＋pagemin のモジュール一覧に `bookmarks`/`history` を追加。
- [`GLOSSARY`](../design/GLOSSARY.md): closure 台帳へ `shell-state-core`／`android-shell-state`、`shellmin` の在処。
- [`architecture/00 §クレート構成`](../design/architecture/00_overview.md): 昇格予約済みの `pagemin` 追記と同時に
  `shellmin`・`storemin` の記載を確認（昇格 closure 側で実施）。
- `docs/sessions/`: 本セッションの handoff。

## 7. 独立設計レビューの回収表（2026-08-29・REQUEST_CHANGES）

| 指摘 | 回収 |
|---|---|
| **B-1** Android にブックマーク追加の入口が無い（機能が丸ごと不達） | §2.4 にボタン「このページを追加」＝`about:bookmark/add`。追加対象は傍受時点の `self.doc`（前ページ）・着地は `about:bookmarks` |
| **MA-1** escape の記述が実装と食い違い（percent 方式・`\r` 込み）＋3 実装目になる | §1.2＝`storemin::escape_field/unescape_field` へ昇格し 1 実装に。fetchmin の既存 blob の byte 同一を検証項目化 |
| **MA-2** 「新キーが空」＋削除で旧 JSON から復活・旧キーが居座る | §1.3＝空の定義を `get()==None` に固定／削除は空 blob の put／新キーが在れば毎起動で旧キー remove |
| **MA-3** 記録点を `navigate_inner` に置くと ⟳・cancel で履歴が増える | §2.2＝`record: bool` を外部起点 navigate に限定＋連続同一 URL の畳み込み |
| **MA-4** `MAX_VISITED_HOSTS` 撤去は表示予算の放棄 | §2.6＝源は永続履歴へ統一しつつ**表示上限は別 const で残す**（policy 設定済み host は全件・両側に逆参照コメント） |
| **MA-5** 「全取得」は blacklist を通らない（両 shell） | §3 honest scope に明記＝「明示操作 > ポリシー」。P2 で再判断する旨も |
| MI-1 Cmd+I ではなく Cmd+Shift+I | §2.5 で訂正 |
| MI-2 site_key 統合の根拠（厳密性は本来別） | §1.4＝「現時点で同一近似・PSL 採用時は再判断」の注記付きで統合 |
| MI-3 `gettimeofday` は新シンボル | §2.1＝`now_unix()*1000`（既存 `libc::time`）を使う |
| MI-4 `about:policy/image` に owning module が無い | §2.5＝決定リンク案を捨て狭い JNI 操作 2 つに決着 |
| MI-5 新 prefix の傍受順序が未指定 | §2.3＝pending クリアより後（既存不変条件） |
| MI-6 履歴全消去に確認段が無い | §2.3＝2 段（`clear`→確認ページ→`clear/confirm`） |
| MI-7 空文言が host 前提（Cmd+D） | §1.5＝hint 引数化（`error_page_html` と同じ形） |
| MI-8 `HostSuffix`/`PathPrefix` の受け入れ API が無い | §1.7＝`insert_blacklist_pattern` を追加（テストの特権アクセスも解消） |
| MI-9 移行を純関数化しないとテストが書けない | §1.3-6＝`&mut dyn hal::Storage` を取る自由関数へ |
| MI-10 他 doc の更新予約が無い | §6 に列挙 |
| MI-11 状態行ラベルが規約外 | ヘッダを `実1 Plan済`＋「実装 Plan」へ訂正 |
| N-1 行アンカーのずれ | §0・§1 のアンカーを実測値へ（`main.rs:286`/`:135`/`:186`） |
| N-2 「UI スレッドを塞ぐ」は不正確 | §5＝「blit とスクロールも担う単一 engine スレッド」へ |
| N-3 `fmt_ts` は UTC 固定 | §3 に明記 |
| N-4 2 つ目の `AndroidStorage` の構築順 | §2.1＝「最初の put より前に両方開く」を不変条件として明記 |
| N-5 「TSV v1 に統一」は半分 | §1.2＝ヘッダ有無の実態を書き分け |

## 8. as-built（実装・検証の記録 2026-08-29）

commit＝`74a3aa5`（前段 `shell-state-core`）／`2b5f10a`（後段 `android-shell-state`）。
`cargo test --workspace`（`--test-threads=1`）**572 緑**（着手前 521）。本 closure 由来の clippy ゼロ。

### 8.1 計画から変えたこと（実装中に判明）

| 変更 | 理由 |
|---|---|
| **確認ページを決定 prefix の外へ**（`about:history/clear` → ページは `about:history-clear`・決定は `about:history/clear`） | 計画どおり「1 段目も決定リンク」にすると、傍受ハンドラが確認ページを描くため**自分自身へ再ナビして無限再帰**する（実装中に stack overflow で検出）。**1 段目はただのページ遷移・2 段目だけが決定**と役割を割ると罠が構造的に消える |
| **BACK/復帰も記録しない**（`navigate_restore`＋JNI `navigateRestore` を新設） | 計画は「reload と内部再ナビを除外」だったが、実機で **BACK のたびに履歴が 1 行増える**（host の `back()` は記録しない＝非対称）。push 性は Java が持っているので**発火側で確定して渡す**形にした |
| **永続キーの綴りを `shellmin` へ**（`BOOKMARKS_KEY` 等） | キーは書式の一部。shell ごとに持つと「同じモデルなのに読めない store」ができる |
| **`escape`/`unescape` を `storemin` へ昇格**（`escape_field`/`unescape_field`） | 設計レビュー MA-1 の回収（percent 方式・`\r` 込み）。fetchmin と shellmin が同一実装を共有する |
| **トグルは独立した行**（`LoadingPanel`） | 横 1 行に 4 ボタンを並べると狭画面（360dp）で最後が画面外へ出て「押せないボタン」になる（実機で検出） |

### 8.2 ミューテーション自己点検（12 種すべて検出）

記録点（外部起点だけ true）／Android の autofetch 適用／blacklist 尊重（適用を `load_all_images` に置換）／
トグルの永続／ブックマーク決定リンクの傍受／履歴決定リンクの傍受／操作 host の源（永続履歴）／
連続重複の畳み込み／移行ガード（削除の復活）／全消去が空 blob（`remove` にしない）／host の決定リンク配線／
永続キーの綴り一致——**いずれも壊すと対応するテストだけが落ちる**ことを実行で確認した。

### 8.3 実機検証（KYV43 / Android 7.1.2 / API25・すべて ✅）

判定は**サーバ側の受信ログ**と**画面**の両方で取った（画面だけでは wire が変わったか分からない）。

1. パネルの「このページを追加」→ 一覧に出る（`about:bookmarks`）。**サーバのリクエスト数は増えない**（7→7）。
2. **force-stop → 再起動**でブックマークが残る。
3. 履歴が残り、**新しい順**・UTC 表示。**連続同一 URL は 1 行**（force-stop を挟んだ同じ URL の再訪が畳まれた）。
4. 「常に画像取得」ON → force-stop → 再訪で**サーバが画像 2 枚を受信**（＝ポリシーが永続し自動取得が効く）。
5. 履歴の全消去は**2 段**（確認ページ「3 件…元に戻せません」→「消す」）。**再起動しても空のまま**
   （＝空 blob を put しているので旧形式から復活しない）。
6. `about:cookies` の操作 host が**再起動後の素の起動でも `127.0.0.1` を出す**（＝母集合が永続履歴由来）。
7. 回転（landscape→portrait）を挟んでも BACK が前ページへ戻る（アプリ終了・ページ飛ばしなし）。
8. **判別力の実測**: `navigate_restore` の Java 分岐だけを revert した APK で同じ手順を踏むと、
   履歴が **3 行**（Page One / Second Page / Page One）に戻る＝修正が no-op でないことを実機で示した。

### 8.4 残（follow-up）

- **`adb shell run-as` での state ファイル目視は未実施**（`AndroidManifest` に `debuggable` が無く、
  検証のためにマニフェストを変えるのは本末転倒と判断）。永続の確認は UI（再起動後の一覧）と
  サーバ受信ログで取った。
- **履歴の書き込みコストは未実測**（1 ナビゲーションごとに最大 500 行を fsync 込みで書き直す）。
  実機で体感の悪化は無かったが、**測ってはいない**。append 形式や `put_fast` への降格は測ってから。
- ブックマークの並べ替え・フォルダ・履歴の検索/期間削除は範囲外のまま。
- 「全取得」が blacklist を上書きする非対称（§3）は据え置き（P2 `policy-panel` で再判断）。

## 9. 独立コードレビューの回収表（2026-08-29・REQUEST_CHANGES）

実装後のレビュー。**実バグ 2 件**（どちらも「宣言した不変条件が未実装」）と**テストの穴 1 件**が出た。

| 指摘 | 実態 | 回収 |
|---|---|---|
| **MA-1** ⟳（`navigate_reload`）が履歴に記録する | `navigate`（record=true）を呼んでいた。既存テストが緑だったのは**連続重複の畳み込みが偶然マスクしていた**だけで、直前が別 URL（BACK 直後）なら 1 行増える。host は記録しない＝両 shell 非対称 | `navigate_common(.., false)`。**畳み込みに頼らない並び**（A→B→BACK→⟳）で固定 |
| **MA-2** gate 決定後の再ナビが `record` を捨てる | Java は `gatePush` で決定リンクへ push 性を引き継いでいるのに、Rust 側だけが情報を落として常に記録していた（BACK 由来の gate で履歴が伸びる） | `handle_egress_decision` に `record` を引き継ぐ。対照（新しい訪問由来なら記録する）も assert |
| **MA-3** トグル ON の即時取得が blacklist を無視しても全緑 | `apply_image_policy` を `load_all_images` に置換して**両 shell とも 95/24 件全緑**（navigate 着地経路しか見ていなかった） | **wire（fetch した URL）**で blacklist 済みが来ないことを assert（両 shell） |
| MI-1 「一覧が傍受に食われない」テストの判別力ゼロ | `internal_page_html` 直呼びで prefix 判定を通っていない | `navigate()` 経由＋**確認ページの表示**まで見る（prefix を `about:history` へ広げる退行が落ちる） |
| MI-2 `toggleImageAlways` の handle 未確保枝が状態を返さない | ボタンが押す前のラベルのまま残る | `onImageAlwaysState(-1)` を post |
| MI-3 「綴りがずれたら大きく失敗する」は不正確 | 決定リンクは prefix さえ合えば**無言 no-op**（押せるのに効かない） | Javadoc を実態へ訂正＋**Java の入口 URL と `pagemin` 定数の一致をテストで固定**（`include_str!`） |
| MI-4 壊れた旧 JSON を空へ潰したうえで旧キーを消す | 手作業の復旧余地まで失う | **撤去するのは「読める」旧 blob だけ**（不変条件 4 として明文化） |
| N-1 到達不能ガード | `about:history` は `about:history/` に一致しない | コメントへ（綴りの不変条件は `pagemin` のテストが固定） |
| N-2 `HISTORY_CLEAR_CONFIRM_URL` が紛らわしい | 確認ページとも確認済み実行とも読める | `HISTORY_CLEAR_EXEC_URL` へ改名 |
| N-3 余分な空行／N-4 空 host ガードの不揃い | — | 整形／`toggle_image_always`・`add_blacklist_url` にもガード＋テスト |

**レビューが「問題なし」と裏取りした点**（偽陽性を避けるため記録）: 移設 12 関数の機械 diff で
**宣言外の意味変更なし**／ページ移設の byte 同一の主張は妥当／fetchmin の既存 blob 形式は不変／
`shellmin` は bare metal（`thumbv7em`）で通り依存の逆流・循環なし／新 3 キーに `remove` を呼ぶ経路は
ゼロ（全消去も削除も空 blob の put）／`AndroidStorage` 2 本は最初の put より前に開いている／
`rerender` は履歴もポリシーも触らない／二重タップの stale `remove/<idx>` は誤削除にならない／
Java にポリシーの複製なし／履歴書き込みコストを「未実測」と正直に書いている。

**⚠️ 実機再検証は未実施**: 回収 commit（`7df55fc`）の後、端末が USB から切断されたため
MA-1／MA-2（記録点の変更）を実機で確かめていない。§8.3 の 8 項目は回収前の APK での結果で、
そのうち **BACK・回転・永続・ポリシーの各項目は回収の影響を受けない**が、
**「⟳ を挟んでも履歴が増えない」は実機未確認**（host テストとミューテーションでは担保済み）。
