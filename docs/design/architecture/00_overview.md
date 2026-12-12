# 全体像 — 鉄律・三層構造・移植戦略 [2026-7-16-index]

> 状態: 実3 検証済 · 最終更新: 2026-12-04 · SoT: このdoc（MVP 検証記録は [`implement/09`](../../implement/09_mvp_verification.md)。Android 移植・動画は roadmap で育成中）
> **核心**: 移植性が最上位。`#![no_std]` のエンジン + 薄い HAL + shell の三層に分け、まず macOS ホストで完成させる。Android 4 移植は「HAL と shell をもう一組実装するだけ」に還元する。
> 前提知識: [`DEVELOPMENT.md`](../DEVELOPMENT.md)（開発規約）・[`GLOSSARY.md`](../GLOSSARY.md)（用語）。パイプラインの中身は [`01`](01_engine_pipeline.md)、HAL 契約は [`02`](02_hal_contract.md)。

## 1. 背景と制約 [2026-7-16-index]

SeaMonkey のような「簡易だが実用的な」ブラウザを、レンダリングエンジン本体も含め Rust で自作する（学習重視）。機能スコープ＝基本ナビゲーション（アドレスバー・戻る/進む・リロード）＋ブックマーク・履歴。HTTPS 必須。将来はスクロール・リンククリックに加え動画再生も視野に入れる。

最終ターゲットは **Android 4.x（API 14〜19）**。ここに決定的な制約がある: **Rust std の最小 Android API は 21**（Rust 1.68 の NDK r25 移行以降。文末の参考文献）。つまり std 前提のコードは Android 4 に載らない。そこで「使えるシステムコールを厳選する」という要求を「**エンジンを OS 非依存（no_std）にし、OS 依存を HAL に列挙して閉じ込める**」と読み替える。no_std のコードは std の API 制約と無関係に、最小の下回りさえ与えれば古い Android でも動く。

狙いは**レガシー OS のサポート**（Android 4 世代の機体を現役の閲覧端末にする）であって、閲覧対象を古いサイトに限る意図ではない——**モダンサイトも対象に含む**。ゆえに HTTPS（現行 TLS・現行 CA）・外部 CSS・文字参照といった「現代 Web の当たり前」は MVP から契約に含める（[`01`](01_engine_pipeline.md)・[`roadmap/02`](../roadmap/02_android_port.md)）。

## 2. 三層構造 [2026-7-16-index]

```mermaid
flowchart TD
    subgraph SHELL["shell 層（プラットフォーム UI・std 可）"]
        SH["shell-host（winit+softbuffer・ナビ状態）"]
        SA["Android アプリ（Java+JNI・将来）"]
    end
    subgraph ENGINE["エンジン層（no_std 純粋計算）"]
        EG["engine（パイプライン統合）"]
    end
    subgraph HAL["HAL 層（trait 境界・no_std）"]
        HT["hal（Net / Storage / Clock / FontProvider）"]
    end
    HH["hal-host（rustls・std::fs — std 可）"]
    SH -->|"RGBA を blit・入力を配送"| EG
    SA -->|"同上（将来）"| EG
    EG -->|"Net / FontProvider を借りる"| HT
    SH -->|"Storage / Clock を借りる"| HT
    HH -.->|"実装を注入"| HT
```

- **エンジン層**: HTML バイト列から RGBA ピクセルバッファ＋リンク領域リストまでの純粋計算。OS・画面・スレッドを知らない。
- **HAL 層**: エンジンと shell が借りる OS 機能の trait 列挙（＝「厳選 syscall」の実体）。エンジンが借りるのは Net/FontProvider、shell が借りるのは Storage/Clock。契約は [`02_hal_contract.md`](02_hal_contract.md)。
- **shell 層**: ウィンドウ・入力・ナビ状態（履歴スタック等）・ブックマーク UI。プラットフォームごとに実装（ホスト=Rust std、Android=Java）。 サイトごとのポリシー（cookie・egress・画像の自動取得）の**状態と UI** も shell が持つ。評価は no_std の純ロジック（`fetchmin::policy`・`shellmin`）、enforce は Net 実装の内側で、engine は関与しない（[`02 §6`](02_hal_contract.md)）。Android はページの上に重ねるパネル（≡ ボタン）で画像の候補とサイトごとの設定を出し、通信ログ・cookie 設定・ブックマーク・履歴は内部ページ（`about:*`・`pagemin`）で両 shell 共通に出す。

依存方向は常に「shell → エンジン、shell/エンジン → HAL trait」の一方向（HAL 側から上への逆流なし）。HAL の具体実装は shell が起動時に注入する。

## 3. クレート構成と依存方向 [2026-7-16-index][2026-12-4-shell-shared]

| クレート | 区分 | 責務 |
|---|---|---|
| `dom` | no_std+alloc | DOM ノード/ツリー型 |
| `html` | no_std+alloc | HTML トークナイザ＋ツリービルダ → dom |
| `charsetmin` | no_std+alloc | charset 検出（BOM/ヘッダ/`<meta>`）＋Shift_JIS(CP932)/EUC-JP→UTF-8 デコード |
| `css` | no_std+alloc | CSS トークナイザ＋パーサ → スタイルシート型 |
| `style` | no_std+alloc | カスケード/継承/計算値 → styled tree |
| `layout` | no_std+alloc | ボックスツリー＋ブロック/インライン整形 |
| `paint` | no_std+alloc | layout tree → ディスプレイリスト → RGBA |
| `imagedec` | no_std+alloc | `<img>` 画像デコード（zune-jpeg/zune-png 委譲・magic bytes 判別・RGBA8 化） |
| `urlmin` | no_std+alloc | 最小 URL 型・相対→絶対解決・入力衛生（制御文字の除去/encode） |
| `httpmin` | no_std+alloc | HTTP/1.1 クライアント（GET・redirect/gzip・wire ガード。hal-host/hal-android が socket/TLS を注入） |
| `fetchmin` | no_std+alloc | Cookie＋HTTP キャッシュ＋egress ポリシーの状態層（httpmin を包む）。両 Net 実装が内側に持つ状態の束 `NetState` もここ |
| `storemin` | no_std+alloc | キー値の永続（キー字種・temp+rename の atomic put・durability の段・temp 残骸の GC・行指向のフィールド escape）。byte I/O は `RawFs` として OS 側が注入 |
| `shellmin` | no_std+alloc | shell の永続状態のモデル（ブックマーク・履歴・per-site リソースポリシー）と読み書きの口・ポリシーの適用・アドレスバーの文字の解釈（`address`: URL なら scheme を補い〔localhost・IPv4 は http・ドメインらしい名前は https〕、それ以外は DuckDuckGo の HTML 版で検索・`?` で始まれば強制検索。2026-12-12・T-35） |
| `pagemin` | no_std+alloc | 内部ページ（`about:*`・エラー・egress 同意）の HTML 生成と決定リンクの解釈 |
| `hal` | no_std | プラットフォーム trait 定義のみ |
| `engine` | no_std+alloc | パイプライン統合。二段 API: load（URL+Hal→Document）と render（Document+幅→Frame） |
| `hal-host` | std | ホスト HAL 実装（通信・fs・フォント供給） |
| `hal-android` | no_std, cdylib | Android(API19+) HAL 実装（JNI cdylib・core 群を同梱する OS adapter） |
| `shell-host` | std, bin | ウィンドウ・イベントループ・ナビゲーション |

ワークスペースは `crates/` 直下に flat に置く。core 群（[`GLOSSARY`](../GLOSSARY.md) に明示列挙＝上表の `no_std` 行のうち cdylib/bin の OS adapter〔hal-android〕を除く）は **OS 依存を持たない**。外部クレートへの依存は下記「自作と委譲の線引き」の委譲表にある no_std クレート（fontdue 等）に限り、core 群内部の依存はパイプライン順の一方向（html→dom、engine→全段など）。fontdue に依存するのは layout（テキスト計測）と paint（ラスタライズ）で、計測インタフェースは両者で共有する。

### 3.1 両 shell が共有する crate [2026-12-4-shell-shared]

🔗依存: internal-pages-shared（`pagemin`）; shell-state-core（`shellmin`）; android-http-state（`storemin`）

host（`shell-host`）と Android（`hal-android`）は**同じブラウザの 2 つの shell** で、同じ意味で動かなければならない。片方だけ直す改修（実例: Android だけ決定の `record` を捨てる・host だけ egress の arm を解除しない）を構造的に防ぐため、**OS に依らない「解釈と適用」は no_std の共有 crate に置き、shell には OS 依存（画面・入力・JNI・socket/TLS・fs・時刻）と振り分けだけを残す**。

- 共有 crate: `pagemin`（内部ページ）・`shellmin`（shell の永続状態）・`storemin`（永続の正しさ）・`fetchmin::NetState`（Net 実装の HTTP 状態）。これらは core 群と同じく `tools/check.sh` の no_std 純度検査の対象＝std が混ざると Android だけビルド不能になる事故を機械的に止める。
- **寄せるのは綴りだけでなく解釈と適用まで**: 綴り（URL 定数・直列化）だけを共有して適用を各 shell に残すと、片方が適用を忘れてもテストは全緑になる。
- **資源予算は寄せない**: ログ上限など OS 依存の量は各 shell が持ち、共有層には引数で渡す（例: fetch ログ上限 host 256・Android 64）。
- **意味が違うものは寄せない**（例: リンクの当たり判定——Android は同一ページアンカーを返さない）。
- 依存方向は `pagemin → shellmin → storemin` と `pagemin → fetchmin → httpmin`（逆流・循環なし）。shell が新たに持つ依存辺は共有 crate への辺だけ。

## 4. 自作と委譲の線引き [2026-7-16-index]

**自作するのはエンジン本体**（パース〜スタイル〜レイアウト〜描画）と最小 URL 処理。それ以外の「危険 or 巨大」領域は vetted な純 Rust クレート／プラットフォーム機能に委譲する:

| 領域 | 委譲先 | 理由 |
|---|---|---|
| TLS | `rustls`（ホスト・Android とも同梱） | 暗号の自作は禁じ手（[`却下案`](../却下案.md)）。旧 Android の system TLS は現代 Web に非対応のため、CA ストアごと同梱して OS から独立。TLS 実装は Rust だが暗号 provider（aws-lc-rs/ring）は C/asm を含み、Android 向け選定は未決（[`roadmap/02`](../roadmap/02_android_port.md)） |
| HTTP 実務（redirect/gzip） | `ureq` 等（hal-host 内・std 側） | エンジンの学習価値と無関係な実務 |
| フォントラスタライズ | `fontdue`（純 Rust・no_std+alloc） | グリフ描画は巨大。学習焦点はレイアウト |
| 画像デコード | `zune-jpeg`/`zune-png`（純 Rust・no_std・`imagedec` が委譲） | デコーダは巨大・攻撃面。形式判別は magic bytes |
| ウィンドウ/入力 | `winit`+`softbuffer` | OS ごとの実装は本題でない |
| 動画復号 | プラットフォーム（将来。[`roadmap/03`](../roadmap/03_video.md)） | コーデック自作は非現実的 |

## 5. 移植戦略 [2026-7-16-android-port]

🔗依存: android-port（Android 側の詳細設計は roadmap で育成中）

**host-first**: 開発・テスト・検証はすべて macOS ホストで行う（hal-host + shell-host）。Android 4 移植は後続マイルストーンで、（1）`hal-android`（JNI cdylib）と（2）Java の shell アプリを追加実装する。エンジン層・HAL trait は無改変で載る想定——これが成立することが鉄律（移植性最上位）の検証そのものである。Android 側では rustls＋CA ストアを同梱し、ストレージ・`SurfaceView` blit・入力転送をプラットフォームから借り、フォントはシステムフォント読込（asset 同梱は fallback）とする。詳細は [`roadmap/02_android_port.md`](../roadmap/02_android_port.md)。

## 参考文献

- Rust の Android ターゲット最小 API（21）: <https://doc.rust-lang.org/rustc/platform-support/android.html>
- Rust 1.68 の NDK r25・API 21 移行: <https://blog.rust-lang.org/2023/01/09/android-ndk-update-r25/>
- Matt Brubeck, "Let's build a browser engine!"（toy エンジン robinson の解説連載）: <https://limpet.net/mbrubeck/2014/08/08/toy-layout-engine-1.html>
- Web Browser Engineering（ブラウザ実装の教科書）: <https://browser.engineering/>
