# handoff 2026-07-17（夜）— Android blocker 実測 go・画像表示実装

> **これは何か**: fresh セッション再開用 pointer 集（前回 handoff＝[`同日昼の MVP 完成版`](2026-07-17_handoff_mvp_completion.md) の続き。環境の非自明ポイントはそちら §3 が正準——本 doc は追加分のみ）。
> **必読順**: ルート `CLAUDE.md` → [`design/DEVELOPMENT.md`](../design/DEVELOPMENT.md) → [`architecture/00`](../design/architecture/00_overview.md) → 本 doc。

## 1. 到達点（このセッションで完了したこと）

1. **Android 移植の旧 Blocker 2 件を実測で go 判定**（[`implement/10`](../implement/10_android_blocker_probe.md)＝実施記録・[`roadmap/02`](../design/roadmap/02_android_port.md)＝正典化済み）:
   - NDK r25＋Rust 1.95 で no_std cdylib の **API19 リンク成功**・シンボル監査で未解決ゼロ
   - **エンジン 9 クレート無改変で armv7 ビルド**・実機（KYV43・Android 7.1.2 の ARM32 互換）で dlopen→HTML パース実行
   - **ring 0.17 クロスビルド成功＋実機で SHA-256 期待値一致**（aws-lc-rs もビルド可）。ring は `getauxval` 要求＝**Android 4.3+ 制約**（4.0〜4.2 は要追加調査）
   - probe 資産は `experiments/`（main workspace 外）。**残**: 4.x 実 OS での dlopen（実機確保待ち）
   - **（同日深夜の追記）socket 経路・rustls no_std 統合も実測 go**（[`implement/12`](../implement/12_android_net_probe.md)）:
     dlopen した no_std `.so` から libc socket 直叩き成功、**rustls 0.23 no_std＋ring＋webpki-roots＋自前
     TimeProvider で letsencrypt.org と実 TLS ハンドシェイク成立**（証明書検証の反証テスト込み）。
     実機は Wi-Fi 不能→ **`adb reverse` の USB トンネル**で計測（TLS はエンドツーエンドで有効）。
     ring 乱数は API28 `getrandom` シンボル非依存（syscall＋/dev/urandom）。socket は**ネイティブ層
     libc 直叩きを正式採用**。
   - **（同日さらに追記）no_std HTTP 層も設計→実装→実機 E2E まで完了**: 設計は roadmap/02
     §no_std HTTP クライアント層（独立レビュー 2 Round APPROVE）、実装は新 core crate
     **`crates/httpmin`**（単体 37 件・コードレビュー APPROVE・CR/LF 注入ガード込み）。
     実機 E2E＝implement/12 N5（letsencrypt.org を CL framing＋gzip 伸長込み取得。rustls unbuffered の
     `httpmin::Stream` ラッパ＝hal-android の雛形も実証）。core 群は 11 クレートに。
     残 Blocker＝DNS 実行実測・JNI 型設計・TimeProvider の HAL 配線・4.x 実機
2. **画像表示（`<img>`+png/jpeg）を設計→レビュー→実装→検証まで完了**（設計＝[`roadmap/05`](../design/roadmap/05_images.md)・実装/検証記録＝[`implement/11`](../implement/11_images_plan.md)）:
   - 新クレート **imagedec**（zune-jpeg/zune-png 委譲・no_std 実証済み）。core 群は 10 クレートに
   - load 段取得（ユニーク URL 32・64MiB ガード）・置換インライン・Image 命令・最近傍 blit
   - 検証: 単体 104 件・PNG 目視（scale1/2）・**Wikipedia 実サイトでロゴ描画確認**
   - **残**: 実3 昇格（architecture/01・00 への吸収）は**人間 ratify 待ち**——昇格予約は roadmap/05 冒頭

## 2. 環境の追加ポイント（昼の handoff §3 に加えて）

- **Android**: NDK **r25.2.9519653** 導入済み（API19 対応最終世代。r26+ は不可）。`sdkmanager` は `JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"` が必須（無指定だと exit 0 で何もしない）。実機は `adb devices` で KYV43（7.1.2）が繋がっていた——4.x 実機は未確保。
- Rust target `armv7-linux-androideabi` 追加済み。`.so` は **DT_NEEDED 明示**（`--no-as-needed -lc -ldl`）と **unwind スタブ**が必要（詳細は implement/10 §判明した注意点）。
- crates.io が時々 SSL timeout する——ビルド済み依存なら `--offline` で回避。

## 3. 次の一手（候補・user 未選択）

1. **画像表示の実3 昇格 ratify**（人間レビュー→architecture/01・00 へ吸収→roadmap/05 撤去。昇格チェックリストは DEVELOPMENT §2.5.1）
2. **hal-android＋Java シェルの本実装**（設計はすべて完了: [`roadmap/02`](../design/roadmap/02_android_port.md) §hal-android と Android シェル層——JNI 型・スレッド契約・ライフサイクル・ログ機構まで独立レビュー 2 Round 済み。**OS 下限は Android 4.4+/API19 に user 確定**。デモ特例（DEVELOPMENT §5.1・レビュー APPROVE＋ログ機構で ratify 不要）も正典化済み。残る実測は DNS と 4.4 実機のみ）
3. backlog（タブ・Shift_JIS・テーブルレイアウト・取得の非同期化等——[`roadmap/04`](../design/roadmap/04_backlog.md)）

## 4. レビュー結果（回収済み）

- 画像実装のコードレビュー（独立 Agent・commit b7834fc 対象）: **APPROVE**（Blocker/Major ゼロ・Minor 4）。うち 2 件（予算枯渇後のストア済み URL 再利用・`data:` src の無駄 fetch）は即修正、メモリ瞬間ピークは roadmap/05 §2 に既知制約として明記、u32 添字は既存 fill_rect と同流儀のため据え置き。
