# handoff — 台帳の掃除・T-12 の実機確認と昇格・フォントの遅延化（T-29・T-31）2026-12-12

> **現在の入口**。前 handoff＝[`2026-12-05_handoff_conformance_viewport.md`](2026-12-05_handoff_conformance_viewport.md)。
> タスクの状態・順・受入の正本は [`docs/Task.md`](../Task.md)。ここは到達点と次の一手の pointer だけを持つ（DEVELOPMENT §2.1）。
> 後半は user が不在（「しばらく指示出せないので、進められるタスクを進んでください」）。その後の指示で、T-30 の自己確認と裁定待ちの自己判断（T-14-1 を除く）、詰まったら後回しにして台帳の他のタスクを進めることになった。

## 0. このセッションの成果

| タスク | 状態 | 何をしたか | 正本 |
|---|---|---|---|
| 台帳の掃除 | 済 | done の 20 件を Task-Archive.md へ逐語で移した。裁定の残る done（T-13・T-14・T-20）は「判断待ち」節に置く規則を書式に足した | Task.md・Task-Archive.md |
| memory の整理 | 済 | 昔の memory（`~/.claude` 側の 4 本）の合流を確認。索引を薄く作り直し、入口を最新の handoff に | memory/MEMORY.md |
| T-12 ビューポート描画 | done | KYV43 で 5 項目とも ✅。roadmap/26 を architecture/01 §6・§8 へ昇格して撤去。記録は implement/38 | architecture/01・implement/38 |
| T-29 フォントのメモリ | done | fontdue を vendor して遅延化（画素は上流と一致）。独立レビュー REQUEST_CHANGES（major 1）→ 全件回収 | architecture/01 §5・vendor/fontdue/LEGACY_BROTHER.md |
| T-31 cache のキーの bold | done | 太字が同じビットマップを 2 つ持たないように。描画はバイト一致 | Task.md T-31 |
| T-30 shell-host の目視 | done | user の指示「ADB＋screenshot などで自分で確かめて」→ shell-host に自己撮影の自動操作（`LB_AUTOSHOT`）を入れ、`/long` で 4 項目とも確認 | Task.md T-30 |
| 裁定待ち 7 件 | 6 件を決定 | user の指示「標準や資料を調べ、自分で判断できるなら進めて」→ T-11-1・T-13-1・T-20-1・T-27-1・T-28-1・T-28-2 を決めて実装。T-14-1（architecture への昇格の承認）だけ人間に残す | Task.md 各タスク |
| T-27・T-11・T-32 | done | cookie 無しの再送は全 hop で omit・「全取得」がブロックを守る・縦マージンの相殺（reftest css_ok 122→182） | Task.md |
| T-28 フォーム・Referer | done | GET のフォーム・Referer（独立レビュー 3 回）と、user の裁定（T-28-4 A・「標準を守る・Chromium・Ladybird を参考に・軽量でセキュリティ機能を備える」）に沿った POST（urlencoded・Origin〔redirect-taint で null〕・SameSite〔RFC 6265bis §5.7・§5.8.3・schemeful〕・redirect の method・POST のキャッシュの無効化・戻る・再読み込みで再送しない・body を残さない）。POST は独立レビュー 2 回（M-1 Origin の taint・M-2 Android が URL で覚える・M-3 配線のテスト）を回収して APPROVE、実機 2 回 PASS。architecture へ昇格して roadmap/27 を撤去（T-28-3 A） | architecture/01 §10・02 §6.6 |

実機の数字（KYV43・同じページ）:

| | 帯の描画の前 | 帯の描画（T-12） | ＋フォントの遅延化（T-29） |
|---|---|---|---|
| `/long` の TOTAL PSS | 484,874 KB | 416,038 KB | 100,733 KB |
| `/second` の Native Heap | — | 338,640 KB | 26,536 KB |
| フォントを読んでからセッションができるまで | 約 6.1 秒 | 約 6.1 秒 | 約 0.2 秒 |

すべて origin/main に push 済み。`tools/check.sh`（638 件・clippy 0）・`tools/conformance.sh`（全下限・css_ok 182〔T-32 の後〕）・`bash android/build_apk.sh` は最後の状態で通過。

## 1. 次の一手（この順）

1. **台帳の掃除**: 済（2026-12-12。done の T-27・T-11・T-12・T-29・T-31・T-30・T-32・T-28・T-13・T-14・T-20 を Task-Archive.md の「2 回目」へ逐語で移した。Task.md の未完了のタスクは無い）。次のタスクは 04_backlog から起票する。
2. **承認待ちは無い**（2026-12-12 に user が T-14-1・T-28-3・T-28-4 をすべて推奨＝A で裁定。決定は Task.md の T-14・T-28 と architecture/02 §6.6）。
3. **実用化の続き（2026-12-12 の後半・user「進んでください、実用化しましょう」）**: T-33（フォームを文書の文字コードで）・T-34（文書の中の URL の query）・T-35（アドレスバーの検索）・T-36（取得の全体の期限）・T-37（meta refresh）。状態と残りは Task.md の各節。端末の設定（screen_off_timeout・IME）は戻した。T-35 の実機（資格情報・`javascript:`・`magnet:`・`nas:5000`・回帰）は 6 項目 PASS。T-35 はレビュー 11 回目で APPROVE（検索の URL を作るのは最後の関門 1 か所・語ごとの判定）→ done。T-38（送る Cookie を 1 つずつ選ぶ・T-37-1 の user の裁定）はレビュー APPROVE、**残りは実機の ⑤**（about:cookies で nosec を「送らない」→ /welcome の受信ログで nosec だけ無い・再起動後も残る・「送る」で戻る）。2026-12-12 は機体のポケットモード（近接センサー）が画面を消し続けて実施できなかった＝機体を表向きにしてから。T-37 の Cookie の扱いは user の裁定 2026-12-12（T-37 の節）（推奨 A で実装済み・user の裁定で覆せる）。
4. **フォームの残り**（04_backlog の「フォームの残り」①〜⑮）は承認を待たずに進めてよい。⑪（別サイトの SameSite の実機確認）は USB で `adb reverse` が使えるときに `tools/autoshot/t28_xsite.txt` と同じ手順を端末で。

## 2. 知っておくこと

- **実機はネットワーク ADB で繋がる**: KYV43 は Mac と同じ Wi-Fi で `adb connect 192.168.8.201:5555`（DHCP なので変わりうる。2026-12-12 の後半は端末 `10.88.115.107`・Mac `10.88.115.247` に変わった＝user が教えてくれた）。ネットワーク ADB だと `adb reverse` が「more than one device/emulator」で通らない。端末から **Mac の LAN の IP**（今回は `192.168.8.135`）の `tools/device_verify_server.py`（0.0.0.0:8099）へ直接繋ぐ。
- **画面写真の座標の読み違いに注意**: `sips -Z 540` は 1080×1920 を 304×540 に縮める（倍率 1/3.56）。2 倍で読むとタップがずれる。今回、サブエージェントがこれで「アンカーが効かない」と誤報し、`onLink` に一時的なログを入れて見つけた。サブエージェントに渡すときは倍率を明記するか、`sips -z 960 540`（ちょうど半分）を使わせる。
- **vendor/fontdue**: crates.io の fontdue 0.9.3 の改修版。`[patch.crates-io]` で workspace と `tools/conformance` に効かせている。**lock が新しい版を固定していると patch は黙って使われない**ので、`cargo tree -i fontdue` に vendor のパスが出ることで確かめる。vendor を更新したら `tools/fontdue_compare` で上流と比べる。
- roadmap/26 の削除は、先に stage してあったため memory の commit（`ceb81a2`）に入った。push 済みなので履歴は直していない。
- 実機確認用のサーバはこのセッションの終わりに止めた。端末の画面消灯は 15 秒に戻した。
- **shell-host の自己撮影**: `LB_AUTOSHOT=<script> LB_AUTOSHOT_OUT=<dir>` で、命令（`nav`・`wait_loaded`・`click_href`・`click_control`・`type`・`enter`・`shot` など）を順に実行して窓の画素を ppm に書く。台本は `tools/autoshot/`。`wait_loaded` の直後のクリックは `sleep 300` を挟む（描画の前に押すと外れる）。検証サーバのログの `referer=` で Referer を判定できる。
- **フォームの確かめ**: 検証サーバの `/postform`（POST /login は 303 と Cookie 3 つ）・`/keep`（307）・`/echo`・`/xsite`（別サイトからの POST とリンク）・`/selfpost`（自分自身へ POST）。受信ログに `origin=` と POST の `type=`・`body=` が出る（本物の資格情報を入れない）。自動操作に `reload`・`back` を足した。入力ダイアログの「送信」はその場でフォームを送るので、欄を埋めるだけなら「OK」
- **端末の日本語 IME**: 初期がかな入力のことがあり、`adb shell input text abc` が「あbc」になる。英数へ切り替えてから打つ。
- commit は日本語・細かく・ファイルを明示して add し、都度 origin/main へ push する。
