# implement/34 — Android の HTTP 状態層配線（storemin＋AndroidStorage＋fetchmin 経由化）

> 状態: 実3 検証済（実機 KYV43/API25・2026-08-29） · 最終更新: 2026-08-29 · SoT: [`architecture/02 §5`](../design/architecture/02_hal_contract.md)（本 doc は実装記録）
> **これは何か**: closure **`android-http-state`** の実装計画と as-built。[`architecture/02 §5.7`](../design/architecture/02_hal_contract.md)（HAL への波及）に残っていた **hal-android 配線**を実装し、Android 実機で Cookie・HTTP キャッシュ・egress enforce・net ログを host と同一ロジックで通す。
> SoT: [`architecture/02 §5`](../design/architecture/02_hal_contract.md)（HTTP 状態層・§8 が本 closure の契約）・[`roadmap/02`](../design/roadmap/02_android_port.md)（Android 側の HAL 実装形・JNI 境界・スレッド契約・ライフサイクル）・[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)（egress gate/strip）・[`DEVELOPMENT §4.1-4`](../design/DEVELOPMENT.md)（非 atomic 永続化のバグ族）。
> commit＝`b211ea0`（storemin 切り出し＋hal-host 移設）・`c738fac`（Android 配線本体）。
> 実機＝**KYV43 / Android 7.1.2 / API25 / arm64-v8a（armeabi-v7a 互換）・serial `179609313184`**（2026-08-29 接続確認）。

## 0. 現状（着手時・Repo 接地）と問題

- `crates/hal-android/src/net.rs` の fetch が **`httpmin::fetch` を直呼び**していた。∴ Android は
  **Cookie jar・HTTP キャッシュ・egress guard・net ログ・cookie/egress policy のいずれも通らない**
  （host は `crates/hal-host/src/net.rs:HostNet::fetch` が `fetchmin::fetch` を通る）。
- Android には **永続層が皆無**（`hal::Storage` 実装が 0 件）。`loading-panel` closure
  （[`implement/28`](28_loading_panel_plan.md)）で判明し follow-up `policy-store-android` に分割された、
  その永続層がここで建つ。
- 結果、host で 5 closure ぶん積んだ privacy/性能の実装が**プラットフォーム片側だけ有効**という
  skew（ログイン維持不能・再訪で毎回フル取得・cross-site 追跡 redirect が cookie を運ぶ）。本 closure がこれを閉じる。

## 1. 根本対策としての設計判断（独立設計レビュー済＝§8）

### 1.1 永続ロジックは Java(SharedPreferences) でなく Rust(`hal::Storage`) に建てる

当初案（handoff 群 §4・[`implement/28`](28_loading_panel_plan.md)）は「Android に SharedPreferences ベースの
**Java** 永続層を建て、per-site policy のマッチングを Java へ**忠実に移植**する」だった。**採らない**:

- マッチング・直列化・上限/eviction・policy 解釈を Java へ再実装すると、同一設計ロジックが 2 言語
  2 箇所に分裂する。cookie 受理規則・cache freshness・egress 分類は**すべて既に no_std 純粋計算**
  （fetchmin）として存在し、移植すべき唯一のものは **byte 列の読み書き（OS 依存）** だけ。
- ∴ Android 側に建てるのは **`hal::Storage` 実装 1 つ（libc ファイル I/O）**。per-site policy・cookie・
  cache はそこへ相乗りし、**ロジックは fetchmin/urlmin の既存コードがそのまま動く**
  （鉄律＝移植性最上位の実践。実際に fetchmin/urlmin/httpmin は本 closure で無改変〔fetchmin の
  観測点追加のみ・§1.5〕）。
- Java は UI だけを持つ（overlay パネル・タブ）。UI は後続 closure（§7）。

### 1.2 atomic put アルゴリズムを共有する（新 core crate `storemin`）

`HostStorage` は ①キー字種検証 `[A-Za-z0-9_-]`（パストラバーサル防止）②temp 書き＋同一 dir rename
（crash consistency）③起動時 temp GC（`.<key>.tmp.<pid>.<seq>` の掃除）④無いキーの remove 許容
——を持つ。これは [`DEVELOPMENT §4.1-4`](../design/DEVELOPMENT.md) に正典化されたバグ族への対策そのもので、
**Android 側で再実装すれば必ず分岐・退行する**（temp 名書式が食い違えば GC が本体を消す／掃除しない、
キー字種が食い違えば temp が get から読める、等）。

∴ **新 no_std crate `storemin`** に「キー字種契約＋atomic 置換＋temp GC」を**一箇所**で置いた（as-built）:

- `is_valid_key(key) -> bool`（`[A-Za-z0-9_-]`・非空）。
- `temp_name(key, TempTag) -> String` / `is_temp_name(name) -> bool` — **書式と GC 述語を対で**持つ。
- `TempTag { pid, seq }` と **`next_tag(pid)`**（seq は **crate 内 static** で採番）。連番を実装ごとに
  持つと、同一ディレクトリに store インスタンスが 2 つできた瞬間に temp 名が衝突する（設計レビュー m-2）。
- `trait RawFs { type Error: Debug; read/write_file/rename/unlink/list }` — **ファイル名と byte だけ**の
  最小 OS 面。ディレクトリの所有と path 組み立ては実装側（storemin は名前しか知らない）。
  `Error` を関連型にしたのは、OS のエラー（`io::Error` / errno）を**情報を落とさず**呼び手の報告まで
  運ぶため（`bool` 返しでは既存 stderr 文言を保存できない＝設計レビュー M-1）。
- `KeyStore<F: RawFs>` — `get`（不正キー・不在・読み取りエラーは一様に `None`＝寛容回復）／
  `put`（**キー検証 → temp write → rename → 失敗時 temp 後始末**・`StoreError<E>` を返す）／
  `remove`（不正キー・不在は成功）／`sweep_temp`（起動時 GC・戻り＝消した個数）。
- **依存ゼロ・`#![no_std]`＋alloc**。in-memory `RawFs` mock で網羅テスト（両実装が正しさを継承）。

`hal` crate に置く案は却下: `hal` は「core が依存する trait 境界の宣言」に徹しており、OS 実装補助の
FS 抽象を混ぜると境界 doc（[`architecture/02`](../design/architecture/02_hal_contract.md)）の役割が濁る。
共有しない案（各実装で重複）も却下（上記のとおり退行が必然）。crate 数最小化の原則とは衝突するが、
共有面が「**分裂したら必ず退行する不変条件**」であるため許容——既存の `urlmin`/`httpmin`/`fetchmin`/
`charsetmin` と同じ「小さく検証可能な純粋計算 crate」の系列に収まる。

### 1.3 crash consistency と power-loss durability を分離して宣言する

[`DEVELOPMENT §4.1-4`](../design/DEVELOPMENT.md) が「両者を分離して過不足を判定する」ことをレビュー観点に
定めている。本 closure の選択（`storemin` の doc に契約として明記）:

- **crash consistency（プロセス死・ページキャッシュ生存）＝保証する**: temp+rename（POSIX rename は atomic）。
- **power-loss durability（電源断）＝cookie/policy については保証する**: `RawFs::write_file` の契約に
  **fsync 相当**を含め、hal-host は `File::sync_all`・hal-android は `libc::fsync` で満たす。理由＝
  ターゲットはレガシー端末で電池抜き/電池切れが日常であり、遅延割り当て（ext4/f2fs）下で temp を
  同期せず rename すると **rename 後の本体が 0 長**になり得る（cookie jar 全損）。
- **再生成可能なデータ（HTTP キャッシュの本体と index）は fsync しない**（コードレビュー M-2）:
  `KeyStore::put_fast`／`RawFs::write_file_fast`／`StateStore::put_volatile`（いずれも**既定は安全側へ
  委譲**するので実装は必要なときだけ上書きする）。理由＝cache の put は 1 ナビゲーションで
  サブリソースぶん走り、**blit も担う単一 engine スレッド**を直列に塞ぐ。失っても再取得できる
  （キャッシュは「速くする」だけで結果を変えない）。∴ **fsync は cookie/policy 変更時のみ＝
  1 ナビゲーションあたり実質 0〜1 回**。頻度が構造的に上限を持つので実測に頼らず判断できる。
- **rename 自体の durability（親 dir の fsync）＝非目標**: 電源断で rename が失われても本体は「旧完全」
  のままで「旧完全 or 新完全」の保証を破らない（1 世代ぶんの更新が消えるだけ）。

### 1.4 Android の egress は「常に非対話」＝silent strip で enforce し、**回数を観測できるようにする**

host の top-level ナビは egress gate で**停止して同意を求める**（`egress-consent`）。Android には同意
overlay がまだ無い（§7）。∴ `EgressGuard.interactive` を **常に false** に固定する:

- `interactive=false` の分類結果は `Strip{drop_cookie, rewritten_query}`＝**cross-site 追跡 hop の cookie と
  tracking param を黙って剥がして追従**（`crates/fetchmin/src/policy.rs`）。**停止しない**＝UI 不在でも
  ナビゲーションが詰まらない。fail-closed（privacy 側に倒す）。
- ∴ `armed`/`once`/`take_pending_request` は Android では**作らない**（UI＝reader が無い writer は skew）。
- **⚠️ 観測点を作る（設計レビュー M-4 の回収）**: silent strip は Disposition にも first-hop 限定の
  `RequestRecord.spec` にも現れない＝**enforce が効いたか誰も確認できない**（silently ineffective へ
  退行しても気付けない）。∴ `EgressGuard` に **strip カウンタ＋`take_stripped()`** を additive に足し、
  hal-android は fetch ごとに回収して logcat の `egress_strip=N` に出す。host 側は既存挙動不変
  （将来 `about:network` の reader を足せる）。
- **honest scope（Android の platform 逸脱）**: 「今回だけ許可／常に許可」の選択肢が Android に無い＝
  cross-site 追跡 redirect で cookie を要求する正当なサイトは通らない。[`architecture/02 §6.3`](../design/architecture/02_hal_contract.md)
  の「top-level は停止提示・per-site で選べる」契約からの platform 逸脱として同 doc に起票済み。

### 1.5 net ログは「保持」でなく「logcat へ 1 行」

`fetchmin::fetch` の `log` は host では `about:network` の reader を持つ。Android は reader（Network タブ）が
無いため、**一時 Vec に受けて logcat へ 1 行出して捨てる**（保持は Network タブ closure で格上げ）。
出す情報＝`url → final_url`（クエリ以降は落とす）・`disp`（network/cache-hit/not-modified/egress-blocked）・
`redirected`・`status`・`len`・`egress_strip`。デモ段階 ratify 特例の条件②「デバッグ可能なログ機構」を
Android 側でも満たす。**`egress-blocked` は `interactive=false` 固定ゆえ現状は出ない**（同意 overlay closure で到達）。

### 1.6 リロード（⟳）を**同じ closure に入れる**

当初計画は「Android にリロード導線が無い（grep 実証）ため `Mode::Normal` 固定・`force_revalidate` は
writer-only skew になるので入れない」としていた。**これを撤回する**（設計レビュー m-10）: キャッシュを
入れた上でリロードが無いと、長い `max-age` の誤エントリを掴んだとき**アプリのデータ削除以外に回復手段が無い**
（キャッシュ消去 UI も未実装）。**危険を導入して回復手段を次 closure に置く形は採らない**。

- `Session::navigate_reload` が `SessionNet::set_force_revalidate(true)` → `navigate` → `false` と
  **1 コールに寿命を閉じる**（Java へ setter を出さない＝戻し忘れで以後ずっと no-cache になる漏れを構造排除）。
- `SessionNet`（`hal::Net`＋強制検証スイッチ）は **hal-android 内部の trait**。`hal::Net` の trait 面は
  無改変（エンジンが見る面を変えない）＝host が `HostNet` の inherent setter で同じことをしているのと同じ分界。
- **declared semantic effect**: Android の「戻る＝再フェッチ」契約（[`roadmap/02 §ライフサイクル`](../design/roadmap/02_android_port.md)）は
  **維持**（engine は再 load する）が、HTTP キャッシュが fresh なら wire へ出ない。これは同 doc が
  「再フェッチのネットワークコストは fetchmin の hal-android 配線でキャッシュヒット化して縮む」と
  予告していた筋そのもので、資源姿勢（メモリを持たない）も破らない。同 doc の「Android はライブ再取得」
  記述は fresh entry では成り立たなくなるため更新した。

### 1.7 filesDir 不正・書けない state dir は fail-fast（ハンドル 0）

`Session` 生成時に `filesDir` を受け取り `AndroidStorage` を構築する。`getFilesDir()` は Android で常に
有効ゆえ、空/非 UTF-8/掘れない/**書けない**は異常事態。store 無しでも動く二経路（`Option<Store>` 分岐）を
作らず、`create` は 0 を返して Java がエラー表示する（フォント不在時と同じ作法）。

- **⚠️ 書き込みプローブ（設計レビュー M-2 の回収）**: `mkdir` が成功（or EEXIST）でも書けない dir
  （資源枯渇・権限・SELinux）なら以後の get/put が黙って失敗し **cookie/cache が silently
  ineffective** になる。∴ `AndroidStorage::new` で `storemin::KeyStore::probe`（write→read→unlink・
  **temp 名**で行うので残骸は起動時 GC が回収する）を 1 往復して**実際に書けること**を確かめる。
  「best-effort mkdir」だけでは fail-fast にならない。
- **⚠️ 検出と fail-fast は別判断（コードレビュー M-3）**: プローブ失敗を一律 `None` にすると、
  **ストレージ枯渇（ENOSPC/EDQUOT）でブラウザが起動すらしなくなる**——レガシー端末では日常的な
  一過性条件で、privacy/性能の劣化より重い故障になる。∴ errno で分ける: 資源枯渇は
  **store を返して継続**（jar はメモリ上で機能し put だけ失敗＝空きが戻れば永続が自然復帰・
  `log::error!` で観測可能）／設定・権限起因（EACCES/EROFS 等）は**直さない限り回復しない**ので
  従来どおり `None` で fail-fast。

### 1.8 state は `<filesDir>/state/` に隔離する

filesDir 直下は Java が将来別用途で使う。キー字種（`.` 不可）と temp 書式（`.` 始まり）の不変条件を
守るため、専用サブディレクトリを 1 段掘る（`mkdir` は EEXIST 無視・それ以外の errno は `None`）。

### 1.9 VIEW インテント（他アプリからの URL 起動）を足す

**検証の再現性のために足し、機能としても正当**: `am start -a VIEW -d <url>` で任意 URL へ遷移でき、
実機検証が「IME でアドレスバーに打つ」（日本語 IME 下で GO がリトライ前提＝既知の不安定さ）に依存しなくなる。
`android:launchMode="singleTop"`＋`onNewIntent`（`setIntent` を忘れず）で Activity を積み上げない
＝`BrowserApp` が持つ engine/戻るスタックの唯一性を保つ。ブラウザとして必要な最小の入口でもある。

## 2. 鉄律の遵守（移植性最上位）

- **crates/{engine,dom,html,css,style,layout,paint} 無改変**（`git diff` 空を検証済）。
- **`hal` crate 無改変**（trait 面も含む）。`Storage`/`Net` は既存契約のまま。
- **httpmin・urlmin 無改変**。**fetchmin は additive な観測点 1 つのみ**（`EgressGuard` の strip カウンタ＋
  `take_stripped`。既存の判定・戻り値・永続書式は不変）。
- **hal-host は挙動保存の内部 refactor＋宣言済みの意図的変更 1 点**（fsync 追加）。既存テスト 7 本が無改変で緑。
- 新規は `crates/storemin`（純粋計算）と `crates/hal-android/src/storage.rs`（unsafe 例外領域）。

## 3. as-built（commit 単位）

### 3.1 `b211ea0` — `crates/storemin`（新 crate）＋hal-host の移設

- `crates/storemin/{Cargo.toml,src/lib.rs}`: §1.2 の API。テスト 10（往復/上書き・不正キーは本体も temp も
  作らない・write/rename 失敗で本体不変かつ temp 残骸なし・sweep は temp のみ・**temp 名は決して有効キーで
  ない**不変条件・`next_tag` のプロセス内単調性）。
- `crates/hal-host/src/storage.rs`: `HostStorage` を `KeyStore<HostFs>` の薄いラッパへ。`HostFs` が
  `dir: PathBuf` を所有し `std::fs` で `RawFs` を実装（名前に `/`・`..` が混入したら防御的に拒否）。
  stderr 文言は `StoreError` の variant から**同一文言に復元**（rename 失敗時は本体 path を表示＝旧挙動）。
- workspace members に `crates/storemin` 追加。

### 3.2 `c738fac` — Android 配線本体

- `crates/hal-android/src/storage.rs`（新規）: `AndroidStorage`＝`KeyStore<AndroidFs>`。`AndroidFs` が
  libc で `RawFs` を実装（`open`/read ループ/write ループ〔部分 write・EINTR〕/**fsync**/`rename`/`unlink`
  〔ENOENT は成功〕/`opendir`+`readdir`+`closedir`）。全 unsafe に `// SAFETY:`。
  `impl hal::Storage` と `impl fetchmin::StateStore` の 2 面（hal-host と同型）。
  **全ターゲットでコンパイル**（libc の API は macOS/Linux でも同じ）＝ホストで**実ファイル I/O の
  単体テスト 8 本**（往復・上書きで temp 残骸なし・不正キーは何も作らない・remove の寛容・
  64KiB 超のチャンク往復・起動時 GC が temp だけ消す・書けない dir は `None`・StateStore 面の一致）。
  ⚠️ `impl hal::Storage` の production reader は**まだ無い**（shell 永続は後続）——既存 HAL スロットを
  埋めるだけで、`StateStore` 面が本 closure の実 reader（fetchmin）。
- `crates/hal-android/src/net.rs`: `AndroidNet` が状態層を内包（`state`/`jar`/`egress` は `RefCell`・
  `force_revalidate` は `Cell`）。`AndroidNet::new(store)` が `fetchmin::load_jar`＋`EgressGuard::load` で復元。
  `fetch` は `fetchmin::fetch` 経由（`Mode` は `force_revalidate` で決定）。`run_fetch` が
  `(結果, records, stripped)` を**返す**ので、ホストテストが enforce の発火を assert できる。
  `SessionNet` trait を定義。`Default` 実装は撤去（store 無しでは構築できない＝誤用をコンパイルで防ぐ）。
- `crates/hal-android/src/lib.rs`: `os_errno()` を net/storage の**共有ヘルパ**へ移設（errno の取り方が
  2 箇所で食い違わないように）。`mod storage`＋`pub use AndroidStorage`。
- `crates/hal-android/src/session.rs`: `net: Box<dyn SessionNet>`・`navigate_reload`。
- `crates/hal-android/src/jni.rs`: `create(fontTtf, filesDirUtf8)`（`<filesDir>/state` を組み立て・
  fail-fast）／`reload(h, url, w, scale)`。
- Java: `NativeEngine`（宣言 2 変更）・`EngineThread`（`createSession` 引数追加／`navigate`・`reload` を
  共通本体 `postNavigate` へ＝分岐 1 行）・`BrowserApp`（`getFilesDir()` を UTF-8 で渡す）・
  `BrowserActivity`（⟳ ボタン／`reloadCurrent`／`urlFromIntent`／`onNewIntent`）・`AndroidManifest`
  （`singleTop`＋VIEW インテント filter）。
- `crates/fetchmin/src/lib.rs`: `EgressGuard` の strip カウンタ＋`take_stripped`（テスト 1）。
- 既存 clippy ブロッカーの解消: `hal-android` のテスト target が `E0716`（`format_args!` の一時値を
  文をまたいで借用）で **clippy から compile 不能**だったため、`build`→`format_message` を 1 文に閉じた。
  これにより本 closure の新規テストにも lint が掛かる。

## 4. 稼働に効く値（新規宣言）

| 定数 | 値 | 根拠 |
|---|---|---|
| state dir | `<filesDir>/state` | Java 用途との名前空間分離（§1.8） |
| ファイル mode | `0o600` / dir `0o700` | アプリ専用領域・他アプリから読ませない |
| write の 1 回ぶんのバッファ | 64 KiB（`IO_CHUNK`） | **syscall 回数**の削減（書き出しは呼び手の借用をそのまま渡す） |
| read のバッファ幅 | `fstat` サイズを 4 KiB〜64 KiB にクランプ | 小 blob（cookies/index）に毎回 64 KiB を確保しない・大 blob では syscall 回数を抑える（コードレビュー n-2） |
| プローブの書き込み名 | `temp_name("probe", tag)` | 書き込み可否の実検出（§1.7）。**temp 書式**ゆえ残骸は起動時 GC が回収する（n-3） |

※ Cookie/cache の上限値は fetchmin の既存定数（[`architecture/02 §5.8`](../design/architecture/02_hal_contract.md)）をそのまま継承。

## 5. 検証（実施済み）

- `cargo test --workspace -- --test-threads=1` **474 緑**（着手時 442 → storemin 12・hal-android storage 11・
  hal-android net +5〔既存 2 本を新経路へ差し替え＋7 本追加〕・hal-android session 1・hal-host 1・fetchmin 2）。
- `cargo build -p hal-android --release --target armv7-linux-androideabi` 成功（no_std 純度＋libc の
  `opendir`/`readdir`/`fsync`/`__errno` が bionic 向けに露出することの実証）。
- `android/build_apk.sh`＝署名済み APK 1.4MB が組み上がる。
- **本 closure 由来の clippy ゼロ**（残る 2 件は既存＝`net.rs` の `iter_cloned_collect`・`session.rs` の
  `video_rect_px` 未使用）。
- `git diff --stat` で engine/dom/html/css/style/layout/paint/hal/httpmin/urlmin **差分ゼロ**。

### 5.1 実機検証（KYV43・API25・2026-08-29）

`adb reverse tcp:8347 tcp:8347` でローカル検証サーバ（`/set`・`/echo`・`/cached`・`/track`→`/land`）へ、
`adb reverse tcp:8348` で `tests/` 静的配信へ到達させ、`am start -a VIEW -d <url>` で遷移した。

| # | 検証 | 実測エビデンス |
|---|---|---|
| 1 | state dir が掘れる | logcat `AndroidStorage: dir=/data/user/0/jp.legacybrother.shell/files/state temp GC=0 件`（書き込みプローブ通過＝以後 put/get が効く） |
| 2 | **cookie** | `/set` の Set-Cookie 受理 → `/echo` のリクエストに `Cookie: sid=abc123`（サーバログ）。画面にも `cookie=sid=abc123` を描画 |
| 3 | **キャッシュ** | `/cached` 再訪で logcat `disp=cache-hit`・**サーバ側リクエストは 1 回のみ**（wire 不発） |
| 4 | **リロード（⟳）** | タップで `If-None-Match: "v1"` 付き条件付き GET がサーバに届く（`ForceRevalidate` が JNI→Session→AndroidNet を貫通） |
| 5 | **egress enforce** | `http://127.0.0.1:8347/track` → cross-site `localhost` へ 302。logcat `egress_strip=1`・サーバ受信は `/land?keep=1` で **`utm_source` 消失・`Cookie:` ヘッダ無し**（jar に localhost の cookie があるのに運ばれない） |
| 6 | **永続（プロセス kill 跨ぎ）** | `am force-stop` → 再起動（新 pid）→ `/echo` に `Cookie: sid=abc123`。`temp GC=0 件`＝orphan temp 無し |
| 7 | 回帰（画像） | `tests/images.html` が placeholder 込みで描画（load 時の画像 fetch ゼロ）・placeholder タップで**当該 1 枚だけ** fetch（`lazy-resources` の実機挙動を保存） |
| 8 | 回帰（動画） | `tests/video_play.html` で動画オーバーレイが描画・`MediaPlayer: isPlaying: 1`（`video-overlay` の実機挙動を保存） |
| 10 | **M-1 修正（VIEW インテント）** | 戻るで Activity を破棄（`ps` でプロセス生存を確認）した後に `am start -a VIEW -d .../basic.html` → **新 URL を fetch**（修正前は `currentUrl != null` ゆえ rerender に落ちて古いページが出る経路） |
| 9 | クリーン初回起動 | `pm clear` 後の起動で state dir を**新規作成**（mkdir 経路）してプローブ通過・cookie は消えている（`/echo` に Cookie 無し）＝`pm clear` が state ごと初期化する回復手段の実証 |

⚠️ **起動時 temp GC の実機実行は未観測**（orphan temp を仕込むには app private dir への書き込みが必要で、
`android:debuggable` を付けていないため `run-as` が使えない。**browser に debuggable は付けない**判断）。
GC は同一 libc コード＋同一述語のホストテスト（`init_sweeps_orphan_temp`）でカバーする。

## 6. 想定リスクの結果

1. **libc の no_std android での API 露出**（`opendir`/`readdir`/`fsync`/`__errno`）→ **解消**（armv7 ビルド成功）。
   代案（readdir 不使用の GC）は不要になった（そもそも temp 名書式を 2 つ抱える案で、§1.2 の不変条件を
   薄めるため採らない＝設計レビュー m-3）。
2. **cache による表示の古さ** → **リロード（⟳）を同 closure に入れて解消**（§1.6）。なお最終手段として
   `adb shell pm clear jp.legacybrother.shell`（アプリのデータ削除）で state ごと初期化できる。
3. **API25 実機と API19 目標のギャップ** → §7 に honest 明記（機体調達不可が確定）。
4. **時刻源が端末時計**（`libc::time`）ゆえ、時計が大きく狂った機体では cookie 失効・freshness 判定が
   一斉に倒れる（全 fresh または全失効）。cache は失っても正しさに影響せず、cookie は再ログインで復帰する
   ため致命ではないが、レガシー機（電池抜きで時計が飛ぶ）では起こり得る既知の劣化。

## 7. honest scope（本 closure でやらないこと）

- **Android の policy UI**（cookie/egress/resource の per-site 操作パネル・`about:network`/`about:cookies`
  相当のタブ）。∴ Android の policy は**既定値のみ**（cookie=Allow・egress=Prompt→非対話 Strip）。
  host のプロファイルとは別 store ゆえ host で作った policy は効かない。
- **egress の対話 gate（停止して同意）と AlwaysAllow/AlwaysStrip の選択** → §1.4 の platform 逸脱。
- **net ログの保持と Network タブ** → logcat 1 行のみ（§1.5）。redirect 後続 hop の spec ログ化は
  net-inspector 側の未回収 follow-up（`RequestRecord.spec` は first-hop 限定）。
- **shell 永続（ブックマーク・履歴・resource policy）の Android 配線** → `hal::Storage` スロットは埋まったが
  Java 側 reader は無い。次の closure の最短路になった。
- **`file://`** → Android では従来どおり非対応（httpmin が `UnsupportedScheme`）。
- **ストレージ枯渇時は「永続なしで継続」**（§1.7）: cookie/cache が効かないまま閲覧は続く。
  UI 通知は無い（logcat の error のみ）——**空き容量が戻るまで privacy/性能の設定が保持されない**
  ことをユーザーに伝える手段は後続（Toast/パネル）。`pm clear` では空き容量は増えない。
- **API19（Android 4.4）実機検証** → **機体調達不可が確定**（user 2026-08-29「Android 4 は用意できなかった。
  手元の最低は Android 6」）。∴ 下限 API19 の担保は従来どおり**ビルド＋シンボル監査**（bionic スタブ照合）で
  行い、実機検証は API25（KYV43）で行う。API23（Android 6）機体が使える時は、minSdk<23 の非抽出型
  native lib 読み込み境界を跨ぐ確認先として価値がある（[`roadmap/02 §APK`](../design/roadmap/02_android_port.md)）。

## 8. 独立レビュー

### 8.1 設計レビュー（計画 §1 に対して）＝**REQUEST_CHANGES → 回収**

| 指摘 | 回収 |
|---|---|
| **M-1** `RawFs` を `bool` 返しにすると既存 stderr 文言（path＋`io::Error`）を保存できない＝計画の自己矛盾 | `RawFs::Error` を関連型にし `StoreError<E>` が `source` を運ぶ形へ（§1.2）。文言は同一に復元 |
| **M-2** 「fail-fast」と「mkdir は best-effort」が矛盾し、書けない dir で silently ineffective になる | `new` に**書き込みプローブ**を追加（§1.7）。⚠️当初挙げた回収証拠 `unwritable_dir_is_none` は **mkdir 失敗しか突いていなかった**（コードレビュー m-1）→「mkdir は通るが書けない dir」を突く `existing_but_unwritable_dir_is_none` を追加し、ミューテーションで落ちることを確認 |
| **M-3** §4.1-4 が要求する crash consistency と durability の**分離宣言**が無く、`force-stop` 検証は落ちない試験 | `write_file` の契約に fsync を入れ、3 段に分けて宣言（§1.3）。検証名も「プロセス kill」に正した（§5.1-6） |
| **M-4** silent strip は Disposition にも spec ログにも現れず **enforce を観測できない**／§3.4-3 が実行不能／architecture/02 §6.3 からの platform 逸脱が未起票 | `EgressGuard` に strip カウンタ＋`take_stripped` を追加し logcat `egress_strip=N` へ（§1.4）。実機検証はローカル echo サーバで受信ヘッダ/クエリを実測（§5.1-5）。逸脱は architecture/02 §6.3 に起票 |
| m-1 既存テストは 8 本でなく 7 本 | 修正（§3.1） |
| m-2 seq を per-instance にすると host の static と非対称＝2 インスタンスで temp 衝突 | `storemin::next_tag`（crate 内 static）へ集約（§1.2） |
| m-3 代案の temp 名書式（pid/seq なし）は GC 述語と食い違う | 代案そのものを撤回（§6-1） |
| m-4 libc 露出は実測で確認できる（リスク過大評価） | ビルドで実証・記述を更新（§6-1） |
| m-5 `run-as` は `android:debuggable` が無いと使えない | debuggable は**付けない**判断（browser の攻撃面を広げない）。検証を logcat/echo サーバ観測に置換（§5.1・GC は §5.1 の ⚠️） |
| m-6 「host の net.rs と同型」は機構が違う／既存 2 テストの改修が計画に無い | 送出 request を記録する `SeqConnector` を実装し、既存 2 本を新経路へ差し替え（§3.2） |
| m-7 pid の供給元が未記述 | `libc::getpid()`（§1.2・as-built） |
| m-8 実 temp dir を使うテストは dir 名一意化が必要 | 各テストが tag 付き一意 dir を使い、開く前に `remove_dir_all`（§3.2） |
| m-9 §1.4 の整合主張の citing が弱く、更新すべき roadmap/02 の行を見落とし | roadmap/02 の該当行を引き、「Android はライブ再取得」記述を更新（§1.6） |
| m-10 cache を入れて reload を次 closure に置くのは危険の先送り | **リロード（⟳）を同 closure に入れた**（§1.6） |
| m-11 SoT doc の更新ステップが計画に無い | architecture/02 §5・roadmap/02・architecture/02 §6・roadmap/03・GLOSSARY を更新（§9） |
| n-1〜n-6 | 引用の正確化・`write_new`→`write_file` 改名・`hal::Storage` reader 不在の declare・`interactive=false` の理由付け訂正・バッファ根拠の訂正・時計依存の明記（§1.2・§3.2・§4・§6-4） |

### 8.2 コードレビュー（実装 2 commit＋回収 commit `960dda5`）＝**APPROVE with minor → 全件回収**

unsafe 面（fd リーク経路の全走査・EINTR/部分 write/進捗ゼロ・errno 取得位置・`d_name` の `addr_of!`）・
crash consistency（`is_valid_key`×`is_temp_name` の交差不可・sweep が本体を消さない・`join_cpath` の防御）・
hal-host 移設の挙動保存（stderr 4 文言の逐一一致）・egress enforce の正当性（`interactive=false` で
`Stop` は構造的に発生しない・classify は hop あたり 1 回）・host 非退行（`hal-host/src/net.rs` 差分ゼロ）・
JNI シグネチャ一致は**いずれも実コードで裏取り済み**と報告された。以下は指摘と回収。

| 指摘 | 回収 |
|---|---|
| **M-1**（実バグ）VIEW インテントの URL が「戻るで Activity 破棄・プロセス生存」後に無視され**古いページが出る**（初回ロード判定が `app.currentUrl() == null` だけ） | `onCreate` で `savedInstanceState == null` のときだけ intent URL を `pendingUrl` に控え、`surfaceChanged` が優先消費（回転では控えない＝再取得しない）。**実機で修正を確認**（§5.1-10） |
| **M-2** put ごとの fsync が **blit も担う単一 engine スレッド**を塞ぐ／`fetchmin` は cache ヒットでも index を無条件 put する | **再生成可能なデータに durability は不要**という切り分けを入れた（§1.3）。`KeyStore::put_fast`／`RawFs::write_file_fast`／`StateStore::put_volatile`（いずれも既定は安全側へ委譲）を additive 追加し、**HTTP キャッシュの本体と index だけ fsync を省く**。∴ fsync は cookie/policy 変更時のみ＝**1 ナビゲーションあたり実質 0〜1 回**（従来はサブリソース毎に 1〜2 回）。頻度が構造的に上限を持つので、実測に頼らず解消できた |
| **M-3** プローブ失敗＝**ブラウザが起動不能**（ENOSPC で brick）。検出と fail-fast は別判断 | 資源枯渇（ENOSPC/EDQUOT）は**一過性**ゆえ store を返して継続（jar はメモリで機能し、空きが戻れば永続が自然復帰・`log::error!` で観測可能）。設定/権限起因（EACCES 等）は従来どおり fail-fast（§1.7） |
| m-1 プローブ（M-2 回収の中核）がテストで踏まれていない（`unwritable_dir_is_none` は mkdir 失敗しか突いていない） | 既存 dir を r-x にする `existing_but_unwritable_dir_is_none` を追加。**プローブを潰すと落ちる**ことをミューテーションで確認（root では skip） |
| m-2 `navigate_reload` のフラグ寿命（§1.6 の構造的主張）にテストが無い | 記録 mock（`Cell` 共有）で「fetch 中 true・戻り後 false」を固定 |
| m-3 `egress_strip` が「実際に剥がした数」でなく「Strip と分類した数」（chain 超過は落とすものが無い） | 純関数 `strip_drops_anything`（cookie を実際に落としたか／query が実際に変わったか）で数える。テスト追加 |
| m-4 `stripped` は host に reader が無く累積する | host も fetch ごとに `take_stripped` で回収（表示は net-inspector の後続 follow-up と明記） |
| m-5 `onNewIntent` がロードしていない URL をアドレスバーに残す | `loadUrl` を bool 化し、**受理されたときだけ** `setText` |
| m-6 `sweep_temp` の戻り値が幻の削除を数える | 「unlink を試みた temp 名の数」と doc・戻り値の意味を正した（unlink は不在も成功） |
| m-7 `RawFs` 層の traversal/NUL 防御が無テスト（`list()` 由来の任意名が unlink へ渡る＝実際の外部入力面） | `AndroidFs`／`HostFs` 直叩きのテストを両側に追加 |
| m-8 `readdir` の終端とエラーを区別しない（掃除できていないのに `temp GC=0` に見える） | `set_errno(0)`→NULL 時に errno を見て `log::warn`（best-effort は維持） |
| n-1 `&dyn SessionNet`→`&dyn Net` は **trait upcasting（Rust 1.86+）** 依存＝暗黙の MSRV 床 | `SessionNet::as_net()` を明示に持たせて言語機能依存を除去（移植性最上位） |
| n-2 read が毎回 64KiB 確保 | `fstat` サイズで幅を決める（`MIN_IO_CHUNK`〜`IO_CHUNK` にクランプ） |
| n-3 プローブキーが残ると GC 対象外 | プローブを storemin へ移し **temp 名**で行う（残骸は起動時 GC が回収） |
| n-4 `is_temp_name` が生成書式より広い | doc に明記（store は専用 dir を専有する前提） |
| n-5 doc の回収証拠が不正確 | m-1 のテスト追加に合わせて §8.1 の記述を訂正（本表） |

⚠️ 回収作業で **clippy が新たに 1 件検出**（`while sync {}` は `while_immutable_condition` で deny）
→ `if sync { loop { … } }` へ。**本 closure 由来 clippy はゼロ**を維持。

## 9. 更新した設計 doc（SoT 追従）

- [`architecture/02 §5`](../design/architecture/02_hal_contract.md): 状態行（残＝hal-android 配線 → 実機検証済へ）・§8 に as-built・
  昇格予約に `storemin` の登録先を追記。
- [`roadmap/02`](../design/roadmap/02_android_port.md): 状態行（残＝fetchmin 配線を消化）・「Android はライブ再取得」の
  キャッシュ後の実態・API19 実機検証の不可確定。
- [`architecture/02 §6.3`](../design/architecture/02_hal_contract.md): Android の platform 逸脱（常時非対話 strip）を起票。
- [`roadmap/03`](../design/roadmap/03_video.md): 「API19 実機スモークは別機体待ち」→ 調達不可確定へ。
- [`GLOSSARY`](../design/GLOSSARY.md): closure `android-http-state` を台帳へ・`storemin` を crate として明記。
