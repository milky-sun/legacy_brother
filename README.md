# legacy_brother

**レガシー OS 向けの軽量ブラウザ**を、レンダリングエンジン本体まで含めて Rust でゼロから自作するプロジェクト。SeaMonkey のような「簡易だが実用的な」ブラウザを目指し、最終ターゲットは **Android 4.x（API 19 / 4.4+）**。

古い機体を現役の閲覧端末にすることが狙いで、閲覧対象は古いサイトに限らず**モダンサイトも含む**（HTTPS・外部 CSS・文字参照などは MVP から対応）。

> **鉄律（最上位の設計原則）**: 移植性が最優先。パース〜スタイル〜レイアウト〜描画のエンジン本体は `#![no_std]` の純粋計算として OS から切り離し、OS 依存は薄い HAL（Hardware Abstraction Layer）の向こうに厳選して閉じ込める。
>
> 背景: Rust std がサポートする最小 Android API は 21。std 前提のコードは Android 4 に載らない。そこで「エンジンを OS 非依存（no_std）にし、OS 依存を HAL に列挙して閉じ込める」ことで、最小の下回りさえ与えれば古い Android でも動く構造にしている。

## アーキテクチャ — 三層構造

```
shell 層（プラットフォーム UI・std 可）     … winit+softbuffer のホスト shell / Android は Java+JNI
      │  RGBA を blit・入力を配送
エンジン層（no_std 純粋計算）              … HTML バイト列 → RGBA + リンク領域。OS/画面/スレッドを知らない
      │  Net / FontProvider を借りる
HAL 層（trait 境界・no_std）              … Net / Storage / Clock / FontProvider の trait 定義のみ
      ↑  実装を注入
hal-host（rustls・std::fs）/ hal-android（JNI）
```

依存方向は常に一方向（`shell → engine`、`shell/engine → hal` trait）。HAL の具体実装は shell が起動時に注入する。macOS ホストでまず完成させ、Android 移植を「HAL と shell をもう一組実装するだけ」に還元するのが移植戦略。

### クレート構成（Cargo workspace）

| クレート | 区分 | 責務 |
|---|---|---|
| `dom` / `html` | no_std+alloc | DOM 型 / HTML トークナイザ＋ツリービルダ |
| `charsetmin` | no_std+alloc | charset 検出＋Shift_JIS(CP932)/EUC-JP→UTF-8 デコード |
| `css` / `style` | no_std+alloc | CSS パーサ / カスケード・継承・計算値 |
| `layout` / `paint` | no_std+alloc | ボックスツリー・整形 / ディスプレイリスト → RGBA |
| `imagedec` | no_std+alloc | 画像デコード（JPEG/PNG 委譲・RGBA8 化） |
| `urlmin` | no_std+alloc | 最小 URL 型・相対→絶対解決・入力衛生 |
| `httpmin` / `fetchmin` | no_std+alloc | HTTP/1.1 クライアント / Cookie＋キャッシュ＋egress の状態層 |
| `storemin` | no_std+alloc | キー値の永続の正しさ（atomic put・durability・temp の GC） |
| `shellmin` / `pagemin` | no_std+alloc | 両 shell が共有する永続状態（ブックマーク・履歴・リソースポリシー）/ 内部ページ（`about:*`）の生成と決定リンクの解釈 |
| `hal` | no_std | プラットフォーム trait 定義のみ |
| `engine` | no_std+alloc | パイプライン統合。二段 API（`load`: URL→Document / `render`: Document→Frame） |
| `hal-host` | std | ホスト HAL 実装（rustls 通信・fs・フォント供給） |
| `hal-android` | — | Android HAL 実装（JNI 境界・native ライブラリ） |
| `shell-host` | std | ホストのブラウザ shell（ウィンドウ・入力・ナビ状態） |

## 環境構築

### 共通

Rust（stable）を rustup で導入する。ツールチェーンは [`rust-toolchain.toml`](rust-toolchain.toml) で `stable` に固定されている。

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### ホスト（macOS / Linux）で動かす場合

エンジンは CJK グリフを含むフォントを要求する（見つからなければ起動時にエラー）。

- **macOS**: `Arial Unicode.ttf` / `Hiragino Sans GB.ttc` などを自動検出するので追加設定は不要なことが多い。
- **Linux など**: CJK フォントのパスを環境変数 `LB_FONT_PATH` で指定する。

```sh
export LB_FONT_PATH=/path/to/NotoSansCJK-Regular.ttc   # 必要な環境のみ
```

### Android APK をビルドする場合（任意）

Gradle は使わず hand-roll でビルドする（[`android/build_apk.sh`](android/build_apk.sh)）。必要なもの:

- Android SDK（`build-tools 35.0.0`・`platforms/android-34`）
- NDK r25
- JBR（Android Studio 同梱の javac）
- Rust の Android ターゲット: `rustup target add armv7-linux-androideabi`

パスは `build_apk.sh` 冒頭の環境変数（`ANDROID_SDK` / `JBR_HOME` / `BUILD_TOOLS` など）で上書きできる。詳細は [`memory/android-build-toolchain.md`](memory/android-build-toolchain.md)。

## 使い方

### ブラウザを起動

```sh
cargo run -p shell-host                       # about:home を開く
cargo run -p shell-host -- https://example.com/   # URL 指定で起動
```

**操作**:

| 操作 | キー |
|---|---|
| アドレスバー入力 / 移動 | 文字入力 / `Enter` |
| スクロール | ホイール・`↑` `↓`・`PageUp` `PageDown` |
| リロード | `Cmd`(`Ctrl`)+`R` |
| 戻る / 進む | `Cmd`+`[` / `Cmd`+`]`（`Alt`+`←` `→` も可） |
| ブックマーク追加 / 一覧 / 履歴 | `Cmd`+`D` / `Cmd`+`B` / `Cmd`+`Y` |
| 画像を個別取得 | プレースホルダをクリック |
| 全画像取得（今回だけ / この site を常に） | `Cmd`+`I` / `Cmd`+`Shift`+`I` |

画像は既定では取得せずプレースホルダ表示（帯域・メモリの最小化）。ユーザー操作で取得する遅延読込方式。

### 1 枚レンダリング（スクリーンショット生成）

ウィンドウを開かず、URL を 1 枚の PNG に描画する検証用ツール:

```sh
cargo run -p shell-host --example render_fixture -- <URL> <out.png> [幅] [scale] [all]
# 例:
cargo run -p shell-host --example render_fixture -- file://$PWD/tests/basic.html out.png 800 1
```

`tests/` にサンプル fixture（`basic.html` / `japanese.html` / `images.html` / `anchor.html` / `video.html` など）がある。

### テスト

```sh
cargo test --workspace
```

### Android APK

```sh
android/build_apk.sh          # コンパイル → dex → パッケージ → 署名 → 検証
# → android/legacy_brother.apk（armv7 / minSdk 19）
```

## ディレクトリ構成

```
crates/       各層のクレート（上記の構成表を参照）
shell-host    ホストのブラウザ shell（crates/shell-host）
android/      Android アプリ（Java+JNI・hand-roll APK ビルド）
tests/        HTML fixture（レンダリング検証用）
docs/         設計・実装ドキュメント（下記）
experiments/  検証用の使い捨てコード
tools/        補助スクリプト
```

## ドキュメント

- 開発・文書ルールの正典: [`docs/design/DEVELOPMENT.md`](docs/design/DEVELOPMENT.md)（**鉄律・レビュー規約・進め方**）
- 設計の入口: [`docs/design/architecture/00_overview.md`](docs/design/architecture/00_overview.md)（三層構造・移植戦略）
- パイプライン詳細: [`docs/design/architecture/01_engine_pipeline.md`](docs/design/architecture/01_engine_pipeline.md)
- HAL 契約: [`docs/design/architecture/02_hal_contract.md`](docs/design/architecture/02_hal_contract.md)
- 用語集: [`docs/design/GLOSSARY.md`](docs/design/GLOSSARY.md)
- 今後の計画: [`docs/design/roadmap/`](docs/design/roadmap/)

## ライセンス

[MIT](LICENSE)。ただし `docs/reference/uBlock-master/` は第三者（uBlock Origin）の素材の写しで、MIT の対象外（GPL-3.0・同梱の `LICENSE.txt` に従う）。設計の参考に置いているだけで、crate にも APK にも取り込まない（[`docs/reference/README.md`](docs/reference/README.md)）。`vendor/fontdue/` は第三者の crate（fontdue 0.9.3）を改修した写しで、crate と APK に取り込む。ライセンスは上流のまま（MIT OR Apache-2.0 OR Zlib・同梱の `LICENSE-*`）。改修の中身は [`vendor/fontdue/LEGACY_BROTHER.md`](vendor/fontdue/LEGACY_BROTHER.md)。
