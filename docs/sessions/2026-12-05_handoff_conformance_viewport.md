# handoff — 標準適合の計測（T-19・T-20）とビューポート描画（T-12）2026-12-05

> 旧入口（現在の入口は [`2026-12-12_handoff_device_font.md`](2026-12-12_handoff_device_font.md)）。前 handoff＝[`2026-08-29_handoff_shell_state.md`](2026-08-29_handoff_shell_state.md)。
> タスクの状態・順・受入の正本は [`docs/Task.md`](../Task.md)。ここは到達点と次の一手の pointer だけを持つ（DEVELOPMENT §2.1）。
> 実機（KYV43）は**外してある**。このセッションの後半はコードだけで進めた（2026-12-05 user「実験機を外したいです。コードのみの作業でOKですか？」）。

## 0. このセッションの成果

| タスク | 状態 | 何をしたか | 正本 |
|---|---|---|---|
| T-19 HTTP キャッシュと Cookie の適合 | done | cache-tests・http-state の計測器。Cookie 214/214・cache required 67/68・optimal 61/74 | Task.md T-19・roadmap/25 |
| T-20 CSS 2.1 reftest | done | WPT css/CSS2 の reftest 計測器・CSS の回復規則と値の修正。範囲内 213 件のうち一致 122（開始時 83） | Task.md T-20・roadmap/25・architecture/01 §3 |
| T-12 ビューポート描画 | open（**実機の確認待ち**） | 帯の描画を paint・engine・shellmin・shell-host・hal-android＋Java に実装。独立レビューの major 1・minor 2 を回収 | Task.md T-12・roadmap/26 |
| T-25 内部ページの `#` アンカー | done | `about:` ページでも同一ページアンカーが効く | Task.md T-25・architecture/01 §7 |
| T-28 フォーム・POST と Referer | open（**裁定待ち**） | T-12 から分けて roadmap/27 に枠を起票 | Task.md T-28・roadmap/27 |
| T-11・T-24・T-26・T-27 | （前半） | blacklist の作成 UI・後続 hop のログ・内部ページの戻る・same-site redirect の cookie（T-27 は裁定待ち） | Task.md 各節 |

すべて origin/main に push 済み。`tools/check.sh`（clippy 0）・`tools/conformance.sh`（全下限）・`bash android/build_apk.sh` は最後の状態で通過。

## 1. 次の一手（この順）

1. **台帳の掃除**: Task.md の `done` の節を Task-Archive.md へ逐語で移す（`archived:` 欄・台帳の書式どおり「次のセッションの頭で」）。
2. **user の裁定待ちを確かめる**（`pending-decision/` に 7 件。返事があれば裁定を本文に書いて file と `pending:` 欄を消す）:
   - T-11-1（明示の「全取得」でも blacklist を守るか）・T-13-1（uBlock の写しを外すか）・T-14-1（2026-12-05 の architecture への昇格の承認）・T-27-1（再送の後続 hop の cookie）
   - **今回の新規**: T-20-1（縦マージンの相殺を入れるか・推奨 A）・T-28-1（フォームの範囲・推奨 GET を先に）・T-28-2（Referer の送り先・推奨 同じサイトだけ）
3. **T-12 の実機の確認**（実験機を繋いだら）: 手順は Task.md T-12 の「実機の確認の手順」。検証用サーバに長いページ `/long` を足してある（`tools/device_verify_server.py`）。通ったら roadmap/26 を architecture/01 §6・§8 へ昇格する（今は両節に ⚠️要修正 を付けてある）。
4. 裁定が出たら: T-20-1 が A なら layout の縦マージンの相殺（reftest の「縦の間隔だけ違う」61 件が対象・`conformance.sh` の `MIN_CSS_OK` を上げる）。T-28 は roadmap/27 の closure 順に。

## 2. 計測（conformance）の使い方の要点

- `bash tools/conformance.sh` が URL・文字コード・HTML・Cookie・HTTP キャッシュ・CSS reftest を測り、下限と比べる。初回はネットワークと node が要る（テスト集を固定版で `tools/conformance/.data/` に取る。WPT の css/CSS2＋fonts だけで約 90MB・追跡しない）。
- 範囲の切り方は各計測器の冒頭に書いてある（`tools/conformance/src/bin/{cookies,cache,reftest}.rs`）。reftest の不一致の画像は `reftest <css/CSS2> <Ahem.ttf> -v --png DIR` で書き出せる。
- 下限を上げたら roadmap/25 §1 の表と Task.md の `実測` 行も直す。

## 3. 設計の要点（詳細は正本へ）

- **ビューポート描画**（roadmap/26）: `Engine::layout_page` が `Page`（ディスプレイリスト・領域・画像の `Arc` の写し）を返し、`paint_band(page, y0, h)` が帯を描く。帯は全ページの切り出しと画素単位で一致する（テストで固定）。帯の置き方は `shellmin::band_around`/`band_covers`（画面の 3 倍）。shell-host は UI が自分の Engine で描く（worker は取得で塞がるため＝DEVELOPMENT §4.1 の 9）。Android は JNI `paintBand` が direct ByteBuffer へ直接描く。`render` は 8,192px の互換の契約として残る。
- **CSS の回復規則**（architecture/01 §3）: 構文として無効なセレクタはルールごと捨て、有効だが非対応のセレクタはそれだけ捨てる。

## 4. 知っておくこと

- `tools/conformance` は workspace の外の crate で `check.sh` の clippy に入らない。既存の `map_or` の警告 4 件（url.rs・html.rs・cache.rs）が残っている（reftest.rs には無い）。
- `cargo fmt` は強制していない（元から差分がある）。
- 実機確認用のサーバ（`tools/device_verify_server.py`）はこのセッションの終わりに止めた。gnirehtet も止まっている。
- commit は日本語・細かく・ファイルを明示して add し、都度 origin/main へ push する（認証の渡し方は user の memory にある。repo には書かない）。
