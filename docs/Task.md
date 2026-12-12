# タスク台帳

> **タスクの状態と依存の正本（SoT）。** harness の todo はセッションごとに消えるので、セッションを跨ぐ正はここに置く。
> 掃いた（done / dropped）タスクは [`Task-Archive.md`](Task-Archive.md) へ移す。テーマの一覧（未起票の構想）は [`design/roadmap/04_backlog.md`](design/roadmap/04_backlog.md)、設計の中身は roadmap / architecture、手順は implement が持つ。本台帳は「何を・どの順で・何が済めば終わりか」だけを持つ。
> 規約の正典は [`design/DEVELOPMENT.md`](design/DEVELOPMENT.md)（§2.1 routing・§5.5 commit）。

## 書式

- **1 タスク 1 節**（表にしない — `|` の escape で列がずれる事故を避ける）。見出しは `### T-nn 題名`。**ID は再利用しない**。
- 欄:
  - `status`: `open` / `doing` / `done` / `dropped`
  - `blockedBy`: `T-nn` / `user`（裁定待ち）/ `device`（実機待ち）/ `obs`（実測待ち）/ `—`。**語彙だけを空白区切りで書き、理由は本文へ**
  - `order`: 着手の順（小さいほど先）。おすすめ順の正本はこの欄
  - `pending`: user の裁定待ちの問い。問いの中身（入れる代価・入れない代価・推奨・選択肢）は repo 直下の `pending-decision/T-nn-k.md` に置き、この欄はその file 名を指す。裁定が済んだら file と欄を消し、裁定を本文に書く（code-as-doc の作法・2026-12-05 user）
  - `dropped` のときは `alternative`（やろうとしていたこと）/ `reason` / `revisit` の 3 欄を足す
  - 本文 / **受入**（何を観測したら done か・母集団と期待値）/ `SoT`（結果を書く先）
- `doing` は**今動いている**タスクだけ。止まったら `open` に戻し、理由を本文に書く。
- done / dropped は**次のセッションの頭で** `Task-Archive.md` へ逐語で移し、`archived:` 欄に移した日を書く。移す前に受入の未消化分を承継先のタスクへ移す。
- ただし `pending:` の残る done は移さず「判断待ち」節に置く（`pending-decision/` の file が Task.md の節を指すため）。裁定が済んで `pending:` 欄を消してから移す（2026-12-12）。
- 数値（テスト件数など）は日付つきの `実測` 行にだけ書く。

---

## 機能（handoff 2026-08-29 §5 の残）

### T-27 same-site の redirect で、外した cookie が jar から付け直る件

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 11
- 本文: 04_backlog「サイトごとの制御の残り」⑤。T-24 で、付け直った cookie は `about:network` の hop ごとの表示で見えるようになった。
- 判断 2026-12-12（Claude・user 指示「標準を調べて自分で判断できるなら進めて」で T-27-1 を閉じた）: **B＝再送の連鎖では後続の hop も cookie を付けず、応答の Set-Cookie も jar に保存しない。** 根拠は Fetch Standard: 「cookie 無しで再送」は credentials mode "omit" に当たる。redirect は同じ request で main fetch をやり直すので mode は連鎖の全 hop に残り、HTTP-network-or-cache fetch の includeCredentials は各 hop で false になる（Cookie を付けない）。HTTP-network fetch は Set-Cookie の保存を「includeCredentials が true なら」に限る。起票時の推奨 A（保存は続ける）は、再送の応答がログイン中の cookie を上書き・削除して**元のログイン状態を壊し得る**ので採らない（「ログインしていない状態ならどう見えるか」を見る用途で、見ただけで状態が変わるのは逆）
- 受入: ①再送の連鎖で same-site の 2 hop 目に Cookie が付かない（wire で確認）②再送の応答の Set-Cookie が jar に入らない ③通常の閲覧（再送でない取得）の cookie の送受は変わらない ④`tools/check.sh` 通過
- 結果 2026-12-12: `RequestSpec` に `omit_credentials`（Fetch の credentials mode "omit"）を足した。立てるのは Cookie を外す編集（`strip` の `drop_cookies`・`Edit::DropHeader("Cookie")`）だけで、もともと Cookie の無い spec の「そのまま再送」は立てない（区別しないと、cross-site の AlwaysAllow 先へ cookie を運ぶ既存の契約まで変わる）。httpmin `fetch_with` は hop 0 の spec にこれが立っていれば連鎖の全 hop で jar を外す。両 shell は fetchmin の `fetch_spec` を通るので、どちらも同じに変わる。`about:network` の開示文・architecture/02 §6.4 を直した
- 実測 2026-12-12: fetchmin `fetch_spec_nocookie_resend_omits_credentials_on_whole_chain`（hop 2 に Cookie なし・再送の応答の `Set-Cookie: sid=LOGGEDOUT` と `other=2` が jar に入らず、次の通常の取得で `sid=1` が付く）・`fetch_spec_asis_resend_without_cookie_still_uses_jar`・httpmin `dropping_cookie_sets_omit_credentials`。`opts.jar = None` を消す負の対照で前者が落ちる。旧 `fetch_spec_same_site_redirect_readds_cookie` は置き換え、`log_later_hops_match_wire` は omit でない再送に替えて「jar から付けた cookie が記録に出る」を保った
- SoT: architecture/02 §6.4

### T-11 blacklist の作成 UI（P2 policy-panel の残）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 18
- 本文: `add_blacklist_url`／`promotion_suggestions` に production の呼び手が無い。あわせて「ユーザー明示の全取得が blacklist を上書きする」非対称を再判断する（両 shell 対称）。
- 受入: ①両 shell で、表示中のページの画像をブロック・一覧から外す・昇格提案を適用できる（同じ pagemin のページ）②ブロックした URL を自動取得が取らない（wire で確認）③全取得の扱いが裁定どおり ④`tools/check.sh` 通過 ⑤実機でパネルの「ブロック」から操作できる
- SoT: architecture/02 §6.5・roadmap/22
- 状態 2026-12-05: ①②④⑤は済み。③は裁定待ち（T-11-1）。
- 判断 2026-12-12（Claude・T-11-1 を閉じた）: **A＝「全取得」（host の Cmd+I・Android の「全取得」・「常に全取得」の ON 化）は blacklist を守る。1 枚ずつのタップ取得は blacklist に関わらず取る。** 標準の決めは無い（利用者の設定の解釈の問題）。先例の uBlock Origin は、ブロックした要求を利用者が個別に許可するまで一切通さず、「まとめて許可」の操作はフィルタを素通りしない。blacklist は利用者自身の明示の決定で、「全取得」はそれを 1 件ずつ覆す意図までは持たない。1 枚だけ見たいときの逃げ道はタップ取得に残る
  - 作ったもの: 内部ページ `about:blocklist`（`pagemin::blocklist`）。開いた時点のページを対象（host と画像候補）として shell が控え、決定リンク `about:block/<add|remove|promote>/<idx>` の後も控えを使う。shellmin に `remove_blacklist_at`・`apply_promotion`（覆われる `Exact` を消す）を足した。入口は host が Cmd+J、Android がパネルの「ブロック」
  - 一覧ページには「全取得とタップの 1 枚取得はブロックに関わらず取得する」と今の挙動を書いた。裁定で変えたら文言も直す
- 実測 2026-12-05: shellmin `remove_blacklist_at_and_prune`・`apply_promotion_drops_covered_exacts`、pagemin の blocklist 5 件、shell-host `blocklist_links_work_on_host`、hal-android `blocklist_add_is_respected_by_autofetch_on_the_wire`（ブロックした `ads.png` を再起動後の自動取得が取らない）が通過。控えの使い回しを外すミュータントは host のテストが検出（Android は決定後に内部再ナビで戻るので控えを取り直さない）
- 結果 2026-12-12（③）: shellmin に `load_all_explicit`（host の Cmd+I）・`load_images_explicit`（Android のパネルの「全取得」＝node の列）を足し、どちらも blacklist に入った URL を取らない。両 shell はこれを呼ぶだけ。1 枚のタップ取得（`load_image`）は今までどおり取る。`about:blocklist` の説明文を「『全取得』でも取得しない・1 枚だけ見たいときはタップ」に直した。architecture/02 §6.5・roadmap/22 を直した
- 実測 2026-12-12: hal-android `explicit_fetch_all_respects_blacklist_but_tap_does_not`（wire: 全取得で a.png だけ・ads.png はタップで取る）・shellmin `load_all_explicit_respects_blacklist`（file:// は全部取る）。shellmin の除外を外す負の対照で前者が落ちる。実機は未確認（パネルの「全取得」の経路は Rust の `load_images` 1 か所で、Java は変えていない）
- 実測 2026-12-05 実機 KYV43（`bae51b2`〜`53e302e` の APK・検証用サーバ `/two`）: パネルの「ブロック」→ 一覧に a.png・b.png の 2 件 → b.png をブロックすると「ブロック中」になり、一覧に「外す」の行が出る → `/two` で「常に画像取得」を ON にすると、サーバのログは `GET /img/a.png` の 1 行だけ（b.png は取得しない）→ OFF に戻して「外す」で一覧は空。5 段すべて期待どおり

### T-12 ビューポート描画

- status: `done`（2026-12-12・shell-host の目視は T-30 へ承継）
- blockedBy: `—`
- order: 21
- 本文: 全ページの RGBA（高さ上限 8,192px）をやめ、レイアウトとディスプレイリストまでを全ページで持ち、スクロール位置のまわりの帯だけをラスタライズする。設計は roadmap/26（2026-12-05 起票・2026-12-12 に architecture/01 §6・§8 へ昇格して撤去）。POST・Referer は T-28 に分けた。
- 受入: roadmap/26 §5 の host の検証（帯＝全ページの切り出し・8,192px を超えるページを最後まで描く・既存のテストと reftest の下限）。実機の検証（長いページ・メモリ）は実験機を繋いだときに行う
- SoT: architecture/01 §6・§8（契約）・implement/38（記録）
- 経過 2026-12-05: roadmap/26 §4 の 1〜4 を実装した（paint の帯描画・engine の `layout_page`/`paint_band`・shellmin の帯の置き方・shell-host と hal-android の帯）。host のテスト（帯＝全ページの切り出し・18,000px のページの末尾の帯・worker の帯の依頼）・`tools/check.sh`・reftest 122・APK のビルドは通過。**残り: 実機の確認**（長いページの末尾まで・帯の描き直しの引っかかり・メモリ）と shell-host の目視。実験機を繋いだら行う
- 経過 2026-12-05（独立レビュー）: blocker 0。major 1（shell-host で帯を worker に頼むと、worker が次のナビの取得で塞がる間、今のページのスクロールが白くなる）と minor 2（古い位置の帯が良い帯を上書きする・UI 側の帯の処理にテストが無い）を回収した＝`Page` に画像の `Arc` の写しを持たせ、shell-host は UI が自分の Engine で帯を描く。nit（32 bit での長さの桁あふれ）も直した。残した nit: ①Android で回転の瞬間に古い画面の高さで帯を描くことがある（直後の rerender で直る）②文字のカリングは「baseline の上 2×size・下 1×size」を仮定する（極端に背の高いグリフで帯の境目だけ差が出得る）
- 実機の確認の手順（次に実験機を繋いだとき）:
  1. `bash android/build_apk.sh` → `adb install -r android/legacy_brother.apk`
  2. `python3 tools/device_verify_server.py` を起動し、`adb reverse tcp:8099 tcp:8099` → `adb shell am start -a android.intent.action.VIEW -d http://127.0.0.1:8099/long jp.legacybrother.shell`（`/long` は倍率 2 で 8,192px を超える長いページ・末尾に緑の「END」）
  3. 観測: ①指で末尾までスクロールでき、緑の「END」が出る（切れない）②1 画面以上の速いスクロールで、帯の描き直しの白い帯や引っかかりが目に見えて悪化しない ③先頭の「末尾へ」をタップすると末尾へ飛ぶ ④`adb shell dumpsys meminfo jp.legacybrother.shell` の `TOTAL` と `Graphics`/`Native Heap` を、同じページで旧 APK（Android を帯にする直前の commit `9ec7590` を別の worktree に取り出して `build_apk.sh` で作る）と比べる ⑤回転して戻しても表示が崩れない
  4. shell-host: `cargo run -p shell-host -- http://127.0.0.1:8099/long` で同じ①〜③を目視。加えて、遅いサイトへのリンクを押した直後に今のページをスクロールしても白くならない（レビューの major の回収の確認）
  5. 通ったら roadmap/26 を architecture/01 §6・§8 と roadmap/02 の JNI 契約へ昇格し（⚠️要修正 を外す）、T-12 を done にする
- 実測 2026-12-12（KYV43・ネットワーク ADB・新 APK＝`620e71d` のコード・旧 APK＝`9ec7590`。詳細は implement/38 §4.2）: 手順 3 の ①〜⑤ すべて ✅。①段落 400 の下の「END」まで描ける（旧は「一部のみ表示」で切れる）②フリング直後と 1 秒後で白い帯なし（screencap に 0.3 秒かかるので一瞬の乱れは捉えられない）③「末尾へ」で `anchorY=61858` へ飛ぶ ④同じページで TOTAL PSS 旧 484,874 KB → 新 416,038 KB（Java Heap 71,676 → 37,276 KB）⑤回転して戻しても崩れない。手順 2 の `adb reverse` はネットワーク ADB では通らないので、端末から Mac の LAN の IP へ直接繋いだ。手順 4（shell-host の目視）は画面を見られないので T-30 へ
- 結果 2026-12-12: roadmap/26 を architecture/01 §6（描画モデル）・§8（`layout_page`・`Page`・`paint_band`）へ昇格して撤去した。JNI の受け渡しは roadmap/02 に書いてあった。課題・段取り・as-built・検証は implement/38。コードのコメントの参照を張り替えた
- 見つけたこと: Native Heap の約 339MB は帯と無関係で、フォントの解析の常駐分（小さなページでも同じ）→ T-29

### T-29 フォントの解析が Native Heap を約 339MB 使う

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 19
- 本文: Android（KYV43）で、どのページでも Native Heap が約 339MB ある（小さなページ `/second` で 338,848 KB）。`fontdue::Font::from_bytes` が NotoSansCJK（`/system/fonts/NotoSansCJK-Regular.ttc`・65,535 グリフ・18.7MB）の全グリフの輪郭を前もって展開するため。host（64bit）で同じフォントを `from_bytes` するだけで最大 RSS 462MB。Android 4 世代の端末（RAM 512MB〜1GB）では起動できないか、すぐ殺されるおそれがある。帯の描画（T-12）で画素は減ったが、こちらが支配的。
- 受入: ①Android の Native Heap が小さなページで 100MB 未満（目安・今の 339MB から）②描画が変わらない（reftest の一致数が下がらない・既存テスト）③`tools/check.sh` 通過・APK のビルドと実機で日本語が描ける
- SoT: architecture/01 §5（テキストとフォント）
- 経過 2026-12-12: 原因の切り分けまで（host の計測は scratchpad の使い捨て）。対策の選び方はこれから
- 判断 2026-12-12（自分でした。描画結果を変えないので裁定を待たない）: 別のフォントライブラリ（ab_glyph など）へ替えると画素が変わり、reftest や既存の見た目を測り直すことになる。fontdue の改修版を vendor し、`from_bytes` で全グリフを作らず要るたびに 1 つ作るだけにした（ラスタライズのコードは上流のまま）。上流の写しと改修を別の commit にして、差分を `git log -p -- vendor/fontdue` で見られるようにした
- 結果 2026-12-12: `vendor/fontdue`（改修の中身は `vendor/fontdue/LEGACY_BROTHER.md`）＋workspace と `tools/conformance` の `[patch.crates-io]`。上流と並べて比べる道具 `tools/fontdue_compare/`。LICENSE・README に第三者の crate として記載。architecture/01 §5・GLOSSARY `font-lazy-glyphs`
- 実測 2026-12-12: ①KYV43 の `/second` で Native Heap 338,640 → 26,536 KB・TOTAL PSS 396,384 → 84,216 KB（`/long` は 100,733 KB）。フォントを読んでからセッションができるまで 6.1 秒 → 0.2 秒 ②上流と遅延版の `rasterize` の Metrics と画素が 3 本のフォント（NotoSansCJK・Arial Unicode〔glyf〕・Hiragino Sans GB の index 1）× 全 cmap 文字 × 大きさ 6 通りで一致（違い 0）・`tools/conformance.sh` の css_ok 122 は変わらず ③`tools/check.sh` 638 件・警告 0・APK のビルドと実機で日本語の描画とアンカーの移動を確認
- 独立レビュー 2026-12-12: REQUEST_CHANGES（blocker 0・major 1・minor 4・nit 3）→ 全件回収。major＝`tools/conformance` の lock が fontdue 0.9.5 を固定していて patch が効いていなかった（`cargo tree -i fontdue` で確かめ、0.9.3 に揃えた）。minor＝範囲外の cmap の扱いの違いを文書化・比べる道具を repo に・LICENSE に第三者の crate を記載・cache のキーの `bold`（T-31 へ）。nit＝`#![allow(warnings)]` の理由を記録・workspace の `exclude`・バイト列の複製（18.7MB・今は許容）

### T-31 グリフの cache のキーから `bold` を外す

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 20
- 本文: paint の `FontCtx` の cache のキーは `(文字, 大きさ×4, bold)` だが、`fontdue::rasterize` は bold を見ない（疑似ボールドは描画側で 1px ずらして 2 回描くだけ）。太字の文字は同じビットマップを 2 回作って 2 回持っている。T-29 のレビューで指摘（cache に無いときの費用が少し増えたので目立つようになった）。
- 受入: ①キーから bold を外しても画素が変わらない（既存のテスト・reftest の一致数）②太字と通常の同じ文字で cache が 1 件になることをテストで固定 ③`tools/check.sh` 通過
- SoT: architecture/01 §5
- 結果 2026-12-12: `FontCtx` の cache のキーを `(文字, 大きさ×4)` にし、`glyph` から bold を外した（`char_advance` の bold は使わない＝疑似ボールドは字幅を変えない）。テスト `measurer_and_cache` に「太字で引いても cache が増えず字幅も同じ」を足した
- 実測 2026-12-12: 見出し・`<b>`・`<strong>`・日本語と英数字を混ぜたページを `render_fixture`（幅 600・倍率 2）で改修前（`e235fc1`）と描き比べ、PNG がバイト単位で一致。`tools/check.sh` 638 件・`tools/conformance.sh` の css_ok 122 は変わらず

### T-30 shell-host で長いページを目視する（T-12 の残り）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 24
- 本文: T-12 の手順 4。Claude はこの端末で画面を見られない（画面収録の権限が無い）。`python3 tools/device_verify_server.py` を起動し、`cargo run -p shell-host -- http://127.0.0.1:8099/long` で ①末尾までスクロールでき緑の「END」が出る ②速いスクロールで白い帯や引っかかりが目立たない ③「末尾へ」で末尾へ飛ぶ ④遅いサイトへのリンクを押した直後に今のページをスクロールしても白くならない（T-12 のレビューの major の回収の確認）。
- 受入: ①〜④の合否を本文に書く
- SoT: implement/38 §4
- 判断 2026-12-12（user 指示「ADB＋screenshot などで自分で確かめて」）: shell-host は Mac の窓なので ADB は使えない。代わりに shell-host に自動操作を足した（`LB_AUTOSHOT=<命令の file>`・`LB_AUTOSHOT_OUT=<dir>`。命令の例は `tools/autoshot/t30_long.txt`。命令は `nav`・`wait_loaded`・`scroll`・`scroll_to`・`click_anchor`・`click_href`・`shot`・`exit`）。`shot` は窓へ出すのと**同じ関数**（`compose_window`）で組んだ画素を書くので、画面収録の権限なしに UI の本当の経路（帯の描き直し・クリック・worker の待ち）を撮れる。④用に検証サーバへ `/slow`（既定 5 秒待って返す）を足した
- 結果 2026-12-12（1800×1400・倍率 2）: ①〜④すべて ✅。①`scroll_to end` で scroll=max=40030・緑の「END」が写る ③`click_anchor`（「末尾へ」）で scroll=40030 へ飛び、「END」が写る ②3000・3000・9000・−7000 px の一気のスクロールの直後に撮って、ページ部の白一色の行の最長は 73 行（段落の間）④`/slow?s=6` を押して読込中（ツールバーに「[読込中]」）の間に 5000・−12000 px スクロールしても描ける（同じく最長 73 行）。**負の対照**: 帯の描き直しを止めた版では、②④の 6 枚がページ部全面白（1340/1340 行）になり、物差しが欠陥を拾うことを確かめた（①③の 2 枚は、初回の移動の結果が遅れて届いて帯が作り直され、負の対照でも白くならなかった＝①③は scroll 値と「END」の写りで判定した）

### T-32 ブロックの縦マージンの相殺（CSS 2.1 §8.3.1）

- status: `done`（2026-12-12）
- blockedBy: `—`
- order: 12
- 本文: T-20-1 の判断（T-20 の本文）。engine はブロックの縦マージンを足し算で積むので、`p` の段落が続くと間がブラウザの約 2 倍になる。§8.3.1 のうち float・clearance に関わらない部分を入れる: 隣り合う兄弟・親（border・padding・高さの指定が無いとき）と最初/最後の子・空のブロックの上下。負のマージンは「正の最大＋負の最小（絶対値の最大）」。ルート要素（`html`）と、新しい block formatting context を作る箱（table のセル・`overflow` が visible でない箱）は子と相殺しない
- 受入: ①layout の単体テスト（兄弟・親子・空・負・border で止まる）②WPT css/CSS2 reftest の一致数が 122 から増え、`conformance.sh` の下限を上げる③画像の取得前後でレイアウトが跳ねない約束（architecture/01 §9）のテストが通る ④`tools/check.sh` 通過 ⑤architecture/01 §4 に書く
- SoT: architecture/01 §4
- 結果 2026-12-12: `layout` に `Collapse`（相殺中のマージン＝正の最大と負の最小）と `Flow`（置いた中身の下端・まだ相殺できるマージン・入口のマージンを確定した値）を入れ、`layout_children`・`layout_block` が相殺中のマージンを持ち回す形にした。上端の開いた箱は上マージンを子へ持ち込み、最初に中身（行・閉じた箱・表）を置いたところで確定する（border-box の上端＝そこ）。表は兄弟とだけ相殺し、セルの中は BFC。architecture/01 §4・GLOSSARY `margin-collapse`・roadmap/25
- 実測 2026-12-12: layout の単体テスト 6 件を足した（兄弟・負・親子と border で止まる・空の箱の素通り・body と最初の子／html で止まる・表）。`block_stacking_with_margins` の期待値を 27・44 → 22・39 に直した（積み上げ → 相殺）。reftest の一致 122 → **182 / 213**（見込みの最大 61 件のうち 60 件）・panic 0。`conformance.sh` の下限を 182 に上げた。`tools/check.sh`・workspace のテスト（画像の取得前後で跳ねない約束を含む）通過。見本のページ（見出し・段落・リスト・背景つき div・枠つき div）を `render_fixture` で撮り、ページの高さ 513 → 409px・背景つき div はマージンが外へ出て、枠つき div は中に残ることを目で確かめた

### T-28 フォーム・POST と Referer

- status: `done`
- blockedBy: `—`
- order: 23
- 判断 2026-12-12（Claude・T-28-1 を閉じた）: **A＝GET で送るフォームを先に入れ、POST は SameSite の判定とまとめて次の段で。** GET の送信は HTML Standard の form submission で「action の URL の query を書き換えて navigate する」だけで、`hal::Net` の trait も CSRF の面も変えない。POST は architecture/02 §5.5 の再訪（SameSite・third-party）と「戻る・再読み込みで再送しない」をまとめて入れる必要があり、段を分けた方が検証しやすい
- 判断 2026-12-12（Claude・T-28-2 を閉じた）: **起票時の選択肢のどれでもなく「一般のブラウザの既定（`strict-origin-when-cross-origin`）より常に少なく送る」規則にする**: 同じ origin には URL（fragment と userinfo を除く）・同じサイトの別 origin には origin だけ・別サイトには送らない・https から http へは送らない。redirect の各 hop で、その hop の URL に対して判定し直す。根拠: Referrer Policy の既定は `strict-origin-when-cross-origin`（W3C Referrer Policy §3・Fetch main fetch）。推奨だった A は「同じサイトの別 origin に URL 全体」を送り、既定のブラウザより**多く**渡す場合がある（例: `www.example.jp/news/1?q=…` の path と query が `img.example.jp` へ）。直リンク防止はふつう Referer のホストを見るので origin で足り、自サイトの CSRF 検査も同じ origin の送信なら URL 全体が届く。別サイトに何も渡さないのは「最小送出」（DEVELOPMENT §1.2）どおりで、既定のブラウザより少ない。ページの `Referrer-Policy`・`<meta name=referrer>` は当面読まない（読むなら「より絞る」向きだけを効かせる）
- 承認 2026-12-12（user・T-28-3 を閉じた）: **A＝`hal::Net::fetch_from` の追加を事後承認し、forms-get・referer を architecture へ昇格する**（「推奨で進んでください」）
- 裁定 2026-12-12（user・T-28-4 を閉じた）: **A＝forms-post に推奨の形で進む**。あわせて user 指示「ブラウザーの標準を守ってください。セキュリティ面は、ネットの既存 Project（Chromium・Ladybird）を参考して良い。軽量且つセキュリティー機能を備えているブラウザーにしましょう」。形: `hal::Net` に既定の実装つきの `fetch_request`（未対応の実装は POST を送らない）・`application/x-www-form-urlencoded` だけ（UTF-8）・POST の結果は戻る・再読み込みで再送しない・Cookie の SameSite を RFC 6265bis §5.8.3 どおりに効かせる（属性無しは Lax 相当・None は Secure 必須・Chromium の Lax+POST は §8.8.6 が一時措置とするので入れない）・Origin を Fetch §3.2 どおり GET/HEAD 以外に付ける・redirect の method は Fetch §4.5（301/302 の POST と 303 は GET へ・307/308 は保つ）・body は通信ログ・logcat・キャッシュ・再送に残さない。根拠の調査（Fetch・RFC 6265bis・HTML・Ladybird・Chromium の該当節）は architecture/02 §6.6
- 本文: T-12 から分けた。フォーム部品・GET の送信・POST（`hal::Net` の trait の変更と SameSite の判定）・Referer の送出。設計の枠だった roadmap/27 は 2026-12-12 に architecture/01 §10・02 §6.6 へ昇格して撤去（全文は commit `2ef7767`）。
- 受入: 裁定に沿って closure（`forms-get`・`forms-post`・`referer`）ごとに書く
- SoT: architecture/01 §10・architecture/02 §5.5・§6.6
- 結果 2026-12-12（`forms-get`）: engine・両 shell に GET のフォームを入れた。中身は architecture/01 §10。コード `0ebf5a4`（engine）・`f35f6aa`（host）・`b9c9862`（Android）。あわせて urlmin の `javascript:` などを相対パスとして解決する既存の不具合を直した（`73dea19`）
- 結果 2026-12-12（`referer`）: architecture/02 §6.6 の規則で Referer を送る（hop ごと・ページの中のリンク・フォーム・文書の CSS・画像だけ）。中身は architecture/02 §6.6。コード `6d57c2d`（httpmin・fetchmin）・`303a5d4`（hal・engine・両 shell）
- 実機 2026-12-12（KYV43・Sonnet）: フォーム＝文字入力のダイアログから送信（`GET /search?q=abc&lang=ja&src=form`）・チェックと選択を変えてボタンで送信（`…&exact=on&lang=en&src=form&btn=2`）。Referer＝同じ origin のリンク・画像・フォームは URL 全体、VIEW インテントで開いたページは無し。T-11 の「全取得」がブロックした画像を取らず、単発のタップでは取ることもあわせて確認（ブロックは後で外した）。日本語 IME の初期がかな入力で `input text abc` が「あbc」になったのは端末側の都合
- レビュー 2026-12-12（独立・3 回）: 1 回目 REQUEST_CHANGES（M-1 Enter の送信が既定ボタンを無視＝POST のログインで Enter するとパスワードが URL に乗る・M-2 部品の node が読込中・戻った後に別の文書へ届く・minor 9）→ 回収（`1d6f4cf`〜`33735bc`）。2 回目 REQUEST_CHANGES（R-1 送れなかったときに host の「読込中」が戻らない回帰）→ 回収（`6d5aa98`・修正を戻すと `tools/autoshot/t28_postform.txt` が止まることを確認）。3 回目 APPROVE（nit 1 は 04_backlog「フォームの残り」⑨）。修正後の APK も KYV43 でフォーム・Referer の 5 項目を再確認（PASS）
- 結果 2026-12-12（`forms-post`）: T-28-4 の A の形で POST を入れた（urlencoded・Origin・SameSite・redirect の method・POST のキャッシュ・戻る・再読み込みで再送しない）。中身と規則・根拠は architecture/02 §6.6（engine 側は 01 §10）。コード `5d7e2d6`（httpmin・fetchmin）・`4d6da04`（hal〜両 shell）・`9e434aa`（tools）
- レビュー 2026-12-12（`forms-post`・独立・2 回）: 1 回目 REQUEST_CHANGES（M-1 redirect-tainted origin の Origin が null にならない・M-2 Android が POST の結果を URL で覚えるので同じ URL の GET のページへ戻れない・M-3 httpmin の配線の改悪で落ちるテストが無い・minor 6・nit 2）→ 回収（`b721971`・`46c3b01`。改悪 8 種がそれぞれテストを 1 本落とすことを確認）。2 回目 APPROVE（残りの nit は 04_backlog「フォームの残り」⑭⑮・Nit-3 は §3.1 に記載）
- 実機 2026-12-12（`forms-post`・KYV43・Sonnet・2 回）: ログインの POST（body・Origin・Content-Type）→ 303 → GET（`lax=1; strict=1`・Secure の無い `SameSite=None` は捨てた）、307 で method と body を保つ、⟳ で再送せず知らせ、戻るで再送しない、自分自身へ POST するフォームから戻ると GET のフォーム、履歴の二重積みなし。すべて PASS。別サイトの SameSite（`/xsite`）は host の autoshot でだけ確認（ネットワーク ADB で `adb reverse` が使えず、端末から 2 つのサイトを作れない＝04_backlog ⑪）
- 昇格 2026-12-12（T-28-3 の A）: forms-get・forms-post・referer を architecture/01 §10（§8 の API）・02 §2・§5.5・§6.1・§6.6 へ書き、roadmap/27 を撤去。GLOSSARY・roadmap/README・04_backlog（「SameSite 判定・third-party 制限」行を消し、「サイトごとの制御の残り」④を済に）とコードのコメントの参照を付け替えた
- 残り: フォームの残り（04_backlog）

## 判断待ち

作業は済んだ（`done`）が、user の裁定が `pending-decision/` に残っているタスク。裁定が出たら本文に書き、file と `pending:` 欄を消してから Task-Archive へ移す。

### T-13 ライセンスの扱いを決める

- status: `done`
- blockedBy: `—`
- order: 13
- 本文: README は「MIT」だが LICENSE ファイルが無い。`docs/reference/uBlock-master`（1049 ファイル・GPLv3）が commit されている。公開・配布するなら LICENSE を置き、uBlock の扱い（取り除いて参照リンクにする／残して扱いを明記する）を決める。DEVELOPMENT §2.1 では `design/reference/` が外部素材の置き場で、`docs/reference/` は routing に無い。
- 受入: user の裁定が本文にあり、それに沿って LICENSE と配置が直っている
- SoT: README・DEVELOPMENT §2.1
- 裁定 2026-12-04 user: 「作って」（LICENSE を置く）
- 結果 2026-12-04: `LICENSE`（MIT・Copyright (c) 2026 milky-sun。著作権者は commit の作者・年は初 commit の 2026-07-16）を置いた。uBlock の写しは**残し**、MIT の対象外（GPL-3.0・同梱の `LICENSE.txt`）であることを `LICENSE` 末尾・README・`docs/reference/README.md`（新設の目録）に明記した。crate と APK には取り込まれていない（`crates`・`android`・`tools` に uBlock への参照 0 件・設計の参照は roadmap/23 の 1 か所だけ）。DEVELOPMENT §2.1 の routing に `docs/reference/` の行を足した
- 判断 2026-12-12（Claude・T-13-1 を閉じた）: **B＝作業木から外し、upstream へのリンクと版だけにする。履歴は書き換えない。** 起票時の推奨は「今は非公開なので残し、公開する時点で B」だったが、確かめると origin（GitHub）は**既に公開**だった（認証なしの `git ls-remote` が通る）。写しは GPL-3.0 の同梱で配布の違反ではないが、MIT の repo に同居すると取り違える余地が残るので、推奨の条件どおり B にした。履歴からも消す C（`git filter-repo`＋force push）は取り消せず他の clone と食い違うので、Claude はしない（要るなら user が決める）
- 結果 2026-12-12: 写し（1049 file）を追跡から外し（`git rm --cached`）、手元の file は残して `.gitignore` に足した（2026-07 の handoff では元々「user の参照素材・commit 対象外」の未追跡だった）。`docs/reference/README.md` を upstream のリンクと版（`dist/version` 1.72.3.9）と履歴の在処の目録にし、LICENSE・README・DEVELOPMENT §2.1・architecture/02 の参考文献を直した

### T-14 検証済みの roadmap（06・20・21・22・23）を Repo 接地で状態更新し architecture へ昇格する

- status: `done`（2026-12-05）
- blockedBy: `—`
- order: 9
- 承認 2026-12-12（user・T-14-1 を閉じた）: **A＝昇格を承認する**（「推奨で進んでください」）。architecture の 00・01・02 の変更はそのまま確定
- 本文: roadmap/21・22・23 の状態行は「設2（設計＋設計レビューまで）」のままだが、§7 の phasing は大半が実装・検証済（GLOSSARY の closure 台帳と実コード）。06 は実3・20 は設3=実3 で昇格待ち。DEVELOPMENT §2.5 の「状態は Repo で判定」に沿って状態行を更新し、検証済み部分は §2.5.1 の昇格チェックリストで architecture/00・01・02 へ吸収する（handoff 2026-08-29「site-policy 系（21/22/23）は検証後に architecture/00・02 へ吸収予定」）。未実装の残（22 の blacklist 作成 UI＝T-11 など）は roadmap に残す。architecture は人間監修の層なので、変更点は完了報告で列挙する。
- 受入: ①各 doc の状態行が Repo の実装と一致 ②昇格した節が architecture にあり roadmap 側の節は撤去 ③GLOSSARY の在処が更新 ④相対リンク切れ 0
- SoT: architecture/00〜02・roadmap/README・GLOSSARY
- 結果 2026-12-05（デモ段階の特例 DEVELOPMENT §5.1 で進めた＝人間の事後承認待ち。architecture で変えた所は下の一覧）:
  - 段 1 状態行: 21・22・23 の §7 phasing を実コードとテストで裏取り（Sonnet の read-only 調査・file:line 付き）。21 は全 phasing 実装済、22・23 は実装済＋未実装の残り。GLOSSARY `autofetch-policy` の「Android UI は follow-up」を実態に直した（`c099bdd`）
  - 段 2 roadmap/06 → **architecture/02 §5「HTTP 状態層」**（旧 §k→§5.(k−1)・Android as-built は §5.7.1）。§1 の Storage・Clock の呼び手に Net 実装、§2 の trait 表に `Storage::remove`、§3 の Storage に storemin、§4 に Android 配線済みの旨。検証計画と backlog の差分は implement/14 付録 A（`ebfa323`・参照の張り替え `5e9c6dd`）
  - 段 3 roadmap/20 → **architecture/01 §9「遅延リソース」**。あわせて §4（img の 3 状態と placeholder の寸法）・§6（placeholder の描画）・§8（load は画像を取得しない・`load_image`/`load_all_images`・取得の会計・`image_areas`）が**2026-07-22 からの遅延契約に追いついていなかった**のを直した。検証方針と as-built は implement/23 付録 B（`e9cabf3`・`64ef39c`）
  - 段 4 roadmap/21・23 → **architecture/02 §6「サイトごとのポリシーと送出リクエストの制御」**（§6.1 置き場所・§6.2 cookie・§6.3 egress 同意・§6.4 RequestSpec と通信ログ・§6.5 画像のポリシー）。§2 の trait 表に `NetError::EgressBlocked`、architecture/00 の shell 層にポリシーの状態と UI。未実装の残り 6 件は 04_backlog「サイトごとの制御の残り」行。設計時の議論の全文は撤去前の commit `64ef39c` の版を §6 冒頭で指した（`25f0e78`・`ac81f38`）
  - 段 5 roadmap/22: 実装済みの部分を architecture/02 §6.5・01 §8（`image_manifest`）・00 へ移し、22 は残りの設計（blacklist の作成 UI＝T-11・iframe/CSS/JS への拡張・inspect element）に絞った。状態は「設2（残り）」（`b641e9b`）
  - 参照の張り替え: コードのコメントと implement の文書で約 80 ファイル。日付つきの handoff（sessions/）・notes・memory は当時の記録として残した
- 実測 2026-12-05: 変更した文書の相対リンク切れ 0（repo の外を指す roadmap/19 の fuchrome への既存 3 件を除く）。`tools/check.sh` 全通過（段ごと）。roadmap/ の実ファイルと README の表の差 0

### T-20 CSS 2.1 と Acid1/Acid2 で描画を測る（reftest）

- status: `done`（2026-12-05）
- blockedBy: `—`
- order: 20
- 本文: 描画の適合は reftest（期待画像との比較）で測る。shell-host で Frame を画像に書き出す経路を作るところから。マージン相殺の非対応など**意図的な簡略**が多いので、通らないケースを「宣言済みの簡略」と「バグ」に分けるのが主目的。Acid2 は全体像の目安として 1 枚撮る。
- 受入: reftest の harness・CSS 2.1 の範囲内の一致率・バグに分類したものの起票
- SoT: architecture/01 §3〜§4・本台帳
- 結果 2026-12-05:
  - 計測器: `tools/conformance/src/bin/reftest.rs`（WPT `css/CSS2` の reftest。テストと参照を engine で CSS 幅 800・倍率 1 で描き、800×600 を画素で比べる。書体は全テスト Ahem）。範囲は engine の対応セットだけでできたテスト（非対応プロパティ・`>` `+` `~` `:` `[` `*`・@font-face 以外の @ 規則・script・flags=http は範囲外。EOF で閉じていないブロックの中身も調べる）。`conformance.sh` に組み込み、下限を固定した。範囲外は 6,305 件のうち 6,092 件（多い理由: 非対応セレクタ 3,951・height 3,726・position 1,421・font 1,289）
  - 直したもの（バグ・すべてこの task で直した）: css ①区切りを文字列・エスケープ・入れ子の外だけにする（`color{;color:red}`・`\/*`）②構文として無効なセレクタ（`body,,div`・`#1digit`・`.6ident`）でルールごと捨てる ③識別子のエスケープの復号 ④改行で閉じた文字列・`! fail` の宣言を捨てる ⑤EOF で括弧を閉じる。style ⑥長さの単位 ex・in・cm・mm・pt・pc と font-size: 0 ⑦rgb() の百分率とクランプ・`# ff0000` の拒否 ⑧font-weight の不正な値と明示の `inherit` ⑨グループの詳細度を「マッチしたうちの最大」に
  - 残りの不一致 91 件の分類（すべて宣言済みの簡略か範囲の外の前提）: **縦の間隔だけ違う 61 件**（マージンの相殺をしない。syntax 43・selectors 15・cascade 2・media 1。修正が当たって色が合ったテストの多くがここへ移った）→ 裁定待ちだった T-20-1（2026-12-12 に入れると判断・T-32）。そのほか 30 件: display の inline-block・table-*（box-display 5・color/font-family-applies-to 11・normal-flow 3・visuren 1）・block-in-inline と split-inner-inline 2・背景画像 `url()` 5・text-indent の参照（参照側が非対応の寸法を使う）2・XHTML の大文字小文字の区別 1（case-sensitive-007＝engine は全文書を HTML として読む）
  - Acid1/Acid2 を `render_fixture` で 1 枚ずつ撮った（画像は repo に入れない）。Acid1: float を持たないので箱が縦に積まれる（色・枠・余白・文字は出る）。Acid2: 顔は描けない（position・float・height・`:hover` などが非対応）。赤い面と「ERROR」が見え、全体像の目安としては「CSS2.1 の配置モデルの大半が無い」状態
- 実測 2026-12-05: 範囲内 213 件のうち一致 122（計測開始時 83・単位の修正で 118・構文の修正で 122）・panic 0・2 秒超 0。`tools/check.sh`・`tools/conformance.sh` 通過
- 判断 2026-12-12（Claude・T-20-1 を閉じた）: **A＝CSS 2.1 §8.3.1 のうち float・clearance に関わらない部分（兄弟・親と最初/最後の子・空のブロック・負のマージン）の相殺を入れる。** 標準そのものの規則で、相殺しないのは engine の簡略にすぎない。実装は T-32
