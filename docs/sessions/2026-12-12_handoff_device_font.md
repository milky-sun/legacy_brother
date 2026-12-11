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
| T-28 フォーム・Referer | `forms-get`・`referer` 済 | GET のフォーム（両 shell・実機 OK）と Referer（hop ごと・既定のブラウザより少なく・実機 OK）。独立レビュー 2 回（M-1 Enter の送信・M-2 文書を跨ぐ node・R-1 読込中が戻らない回帰）を回収。残りは `forms-post` | roadmap/27 §2.1・§2.3 |

実機の数字（KYV43・同じページ）:

| | 帯の描画の前 | 帯の描画（T-12） | ＋フォントの遅延化（T-29） |
|---|---|---|---|
| `/long` の TOTAL PSS | 484,874 KB | 416,038 KB | 100,733 KB |
| `/second` の Native Heap | — | 338,640 KB | 26,536 KB |
| フォントを読んでからセッションができるまで | 約 6.1 秒 | 約 6.1 秒 | 約 0.2 秒 |

すべて origin/main に push 済み。`tools/check.sh`（638 件・clippy 0）・`tools/conformance.sh`（全下限・css_ok 182〔T-32 の後〕）・`bash android/build_apk.sh` は最後の状態で通過。

## 1. 次の一手（この順）

1. **台帳の掃除**: done の T-12・T-29・T-31・T-30・T-27・T-11・T-32・T-13・T-20 を Task-Archive.md へ移す（T-13・T-20 は裁定が決まったので「判断待ち」節からも外れる）。
2. **T-14-1 の承認待ち**（architecture への昇格・人間の層）。返事があれば本文に書いて file と `pending:` 欄を消す。
3. **T-28 の残り**: `forms-post`（`hal::Net` に method と body・SameSite の判定・302/303 で GET へ・戻るで再送しない。roadmap/27 §2.2）。フォームの残り（04_backlog の「フォームの残り」①〜⑧）。
4. `forms-get`・`referer` を architecture/01 §4・§8・02 §6 へ昇格する案を作る（`hal::Net::fetch_from` は HAL の契約の追加＝人間の承認が要る層）。

## 2. 知っておくこと

- **実機はネットワーク ADB で繋がる**: KYV43 は Mac と同じ Wi-Fi で `adb connect 192.168.8.201:5555`（DHCP なので変わりうる）。ネットワーク ADB だと `adb reverse` が「more than one device/emulator」で通らない。端末から **Mac の LAN の IP**（今回は `192.168.8.135`）の `tools/device_verify_server.py`（0.0.0.0:8099）へ直接繋ぐ。
- **画面写真の座標の読み違いに注意**: `sips -Z 540` は 1080×1920 を 304×540 に縮める（倍率 1/3.56）。2 倍で読むとタップがずれる。今回、サブエージェントがこれで「アンカーが効かない」と誤報し、`onLink` に一時的なログを入れて見つけた。サブエージェントに渡すときは倍率を明記するか、`sips -z 960 540`（ちょうど半分）を使わせる。
- **vendor/fontdue**: crates.io の fontdue 0.9.3 の改修版。`[patch.crates-io]` で workspace と `tools/conformance` に効かせている。**lock が新しい版を固定していると patch は黙って使われない**ので、`cargo tree -i fontdue` に vendor のパスが出ることで確かめる。vendor を更新したら `tools/fontdue_compare` で上流と比べる。
- roadmap/26 の削除は、先に stage してあったため memory の commit（`ceb81a2`）に入った。push 済みなので履歴は直していない。
- 実機確認用のサーバはこのセッションの終わりに止めた。端末の画面消灯は 15 秒に戻した。
- **shell-host の自己撮影**: `LB_AUTOSHOT=<script> LB_AUTOSHOT_OUT=<dir>` で、命令（`nav`・`wait_loaded`・`click_href`・`click_control`・`type`・`enter`・`shot` など）を順に実行して窓の画素を ppm に書く。台本は `tools/autoshot/`。`wait_loaded` の直後のクリックは `sleep 300` を挟む（描画の前に押すと外れる）。検証サーバのログの `referer=` で Referer を判定できる。
- **端末の日本語 IME**: 初期がかな入力のことがあり、`adb shell input text abc` が「あbc」になる。英数へ切り替えてから打つ。
- commit は日本語・細かく・ファイルを明示して add し、都度 origin/main へ push する。
