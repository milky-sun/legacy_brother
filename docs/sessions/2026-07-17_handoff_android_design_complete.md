# handoff 2026-07-17（深夜）— Android 移植の設計フェーズ完了・次は設計続行（実機テスト保留）

> **これは何か**: fresh セッション再開用 pointer 集（前回=[`同日夜の Android go・画像版`](2026-07-17_handoff_android_go_images.md)。環境の非自明ポイントは[`同日昼の MVP 完成版`](2026-07-17_handoff_mvp_completion.md) §3 が正準）。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。
> **user 方針（2026-07-17）**: ①次セッションは**実機テスト・hal-android 本実装をせず設計を詰め続ける** ②デモ段階特例=独立レビュー APPROVE＋ログ機構整備で人間 ratify 不要（正典は [`DEVELOPMENT §5.1`](../design/DEVELOPMENT.md)）。

## 1. 到達点（このセッションで完了したこと）

1. **Android 移植の Blocker 実測が全部 go**（[`implement/12`](../implement/12_android_net_probe.md) N1〜N5・実機 KYV43＋`adb reverse` USB トンネル）:
   - socket=libc 直叩き採用・rustls no_std＋ring＋webpki-roots＋libc TimeProvider で**実 TLS ハンドシェイク成立**（反証テスト込み）・ring 乱数は API28 `getrandom` 非依存。
2. **新 core crate `httpmin` 完成**（no_std HTTP/1.1・GET・Connection: close）:
   - 設計=[`roadmap/02 §no_std HTTP クライアント層`](../design/roadmap/02_android_port.md)（独立レビュー 2 Round APPROVE）
   - 実装=`crates/httpmin`（単体 37 件・コードレビュー APPROVE・CR/LF 注入ガード込み・実装 Plan=[`implement/13`](../implement/13_httpmin_plan.md)＝実2b）
   - **実機 E2E 済**（N5: letsencrypt.org を CL framing＋gzip 伸長込み取得。rustls の `httpmin::Stream` ラッパ＝hal-android の雛形も実証）。core 群は 11 クレート。
3. **hal-android＋Android シェル層の設計完了**（[`roadmap/02 §hal-android と Android シェル層`](../design/roadmap/02_android_port.md)・独立レビュー 2 Round 済み）:
   - ログ機構（log facade→`__android_log_write`・panic→FATAL）・JNI 型設計（ハンドル・単一 engine thread 契約・全文字列 UTF-8 byte[]・エラーコード表）・ライフサイクル（Session=Application スコープ・メモリ試算・largeHeap）・shell 詳細（戻るスタック・4.4 APK 条件）。
4. **確定・正典化**: 対象 OS 下限=**Android 4.4+（API19）**（user ratify）・デモ段階特例（DEVELOPMENT §5.1）・設計穴の起票（backlog: Cookie・HTTP キャッシュ・urlmin 入力衛生・keep-alive・経路一本化・伸長後ガード・全体デッドライン）。

## 2. 環境の追加ポイント（昼 §3・夜 §2 に加えて）

- probe の cargo ビルドは `CC_armv7_linux_androideabi`（API19 clang）に加え **`AR_armv7_linux_androideabi`（NDK の llvm-ar）**が必要。crates.io の SSL timeout は `--offline` で回避。
- 実機 KYV43 は **Wi-Fi 有効化不能**（機内モード解除・`svc wifi enable` とも radio 起きず）→ ネットワーク実測は `adb reverse`＋host 中継（`experiments/net-probe-api19/host/tls_relay.py`・再現手順は implement/12）。
- `adb`・`cargo` は PATH に無い: `~/Library/Android/sdk/platform-tools/adb`・`export PATH="$HOME/.cargo/bin:$PATH"`。

## 3. 次の一手（user 方針=設計続行。候補・未選択）

1. **Cookie（＋HTTP キャッシュ）の設計**（backlog 起票済み・モダンサイトのログイン/同意状態に直結。置き場所（Net 層 or エンジン）と Storage 永続化の設計から）
2. **ナビゲーション系の設計**: 戻るの Document キャッシュ（shell-host 契約との差の解消）・取得の非同期化（roadmap/04）
3. **レンダリング系 backlog の設計**: テーブルレイアウト・style 属性・CSS 拡張・文字コード（Shift_JIS/EUC-JP）——レガシー/モダン両サイトの実用性向上
4. **動画**（[`roadmap/03`](../design/roadmap/03_video.md)・設1 のまま）
5. （設計以外の待ち）画像表示の実3 昇格 ratify（人間）・hal-android 本実装と実機テスト（**user 指示で保留**）・DNS 実行実測と 4.4 実機確保（実測待ち）

## 4. レビュー結果（回収済み）

- httpmin 設計（roadmap/02）: Round1 Major6/Minor8 → Round2 **APPROVE**
- httpmin 実装: Major1（CR/LF 注入）＋Minor6 → 回収確認で **APPROVE**
- hal-android/シェル層設計: Round1 Major5/Minor8 → Round2 残置 1 件除去で **APPROVE 相当**（レビュアー判定・再レビュー不要）
