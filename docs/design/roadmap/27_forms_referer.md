# フォーム・POST と Referer — 送出の種類を GET の外へ広げる [2026-12-5-forms-referer]

> 状態: 設1（設計の枠と裁定待ち。T-12 から起票・2026-12-05） · 最終更新: 2026-12-05 · SoT: このdoc
> **核心**: engine はフォームを持たない（`<form>`・`<input>` は描かず、送れない）。httpmin の送出は GET だけで、`Method` と由来 `Source::Referer` は枠だけある（[`architecture/02 §6`](../architecture/02_hal_contract.md)）。検索窓とログインが使えないのが、現役サイトを読むうえでの最大の欠け。フォームの送信と Referer の送出は、どちらも「何を外へ送るか」を広げる変更で、architecture/02 §5.5 が「フォーム対応（POST）を入れる時が再訪の期限」とした CSRF・SameSite の判断と一緒に決める。
> **昇格先予約**: 実装・検証後に [`architecture/01 §4・§8`](../architecture/01_engine_pipeline.md)（フォーム部品のレイアウトと engine API）・[`architecture/02 §5.5・§6`](../architecture/02_hal_contract.md)（POST・SameSite・Referer の送出）へ吸収。closure `forms-get`・`forms-post`・`referer` を [`GLOSSARY`](../GLOSSARY.md) へ。
> 前提 doc: [`architecture/02 §5.5`](../architecture/02_hal_contract.md)（意図的逸脱とセキュリティ境界）・§6（RequestSpec と由来）・[`04_backlog`](04_backlog.md)「SameSite 判定・third-party 制限」「サイトごとの制御の残り」④・「戻るの境界付き Document キャッシュ」（POST の再訪）。

## 1. 現状（実コード裏取り済） [2026-12-5-forms-referer]

- `hal::Net::fetch(&self, url: &str)` は URL だけを受ける。method・body・送出元の文脈（どのページから・どのサイトとして）を渡す口が無い。
- `httpmin::spec::Method` は `Get` だけ。`Source::Referer` は表示名（`pagemin`）だけがあり、作る経路が無い。
- html の木構築は `<form>`・`<input>` を要素として作る（WHATWG の木構築の範囲）が、style・layout は部品として扱わない（中身の無いインラインとして流れる）。
- Cookie の SameSite 属性は保存しているが、判定には使っていない（architecture/02 §5.5）。

## 2. 分け方（closure） [2026-12-5-forms-referer]

### 2.1 `forms-get` — GET で送るフォーム（検索窓）

- 部品: `<input type=text|search|hidden|submit>`・`<button type=submit>`・`<select>`（1 つ選ぶ）・`<textarea>` は後。描画は枠付きの箱と値の文字列（no_std の layout で済む）。
- 入力: shell が部品のタップを受けて、OS の入力（Android は `EditText` のダイアログ・host はキー入力）で値を受け取り、engine の Document に値を書く。engine は値を持つだけで、IME を持たない。
- 送信: `action` を基底 URL で解決し、`application/x-www-form-urlencoded` の query を付けて**ナビゲーション**する（今の GET の経路のまま。Net の trait は変えない）。文字コードは文書の文字コード（Shift_JIS のページの検索は Shift_JIS で送る）。
- 影響: Net・httpmin は無改変。CSRF の面は今と同じ（GET だけ）。

### 2.2 `forms-post` — POST で送るフォーム（ログイン）

- `Net` の trait に method と body を渡す口を足す（`fetch_request(&RequestSpec)` を足し、`fetch(url)` は GET の近道として残す）。hal-host・hal-android・fetchmin・httpmin の送出に波及する。
- POST の結果は戻る・再読み込みで再送しない（再送の確認を出すか、GET で取り直さず「再送が要る」と表示する）。Android の「戻る＝再取得」の契約（[`roadmap/02`](02_android_port.md)）と衝突するので、POST の結果の扱いを決める。
- SameSite の判定を入れる（送出の文脈＝トップレベルのナビゲーションか、どのサイトからか、を `RequestSpec` に持たせる）。cross-site の POST に `SameSite=Lax`（既定）の Cookie を付けない。
- 302・303 の後は GET に変える（RFC 9110 §15.4）。307・308 は method と body を保つ。

### 2.3 `referer` — Referer の送出

- 今は送らない（追跡の面が最も小さい）。送らないと困るのは、画像の直リンク防止（Referer が自サイトでない画像要求を拒む）と、サーバ側の CSRF 検査（Referer か Origin を見る）。
- `RequestSpec` に `Source::Referer` の値を作る経路を足し、`about:network` で見えるようにする（由来の表示は既にある）。送る範囲は裁定待ち（§3）。

## 3. 判断（裁定待ち） [2026-12-5-forms-referer]

- フォームをどこまで入れるか: [`pending-decision/T-28-1.md`](../../../pending-decision/T-28-1.md)（推奨: `forms-get` を先に入れ、`forms-post` は SameSite とまとめて次の段で）。
- Referer をどこへ送るか: [`pending-decision/T-28-2.md`](../../../pending-decision/T-28-2.md)（推奨: 同じサイト〔`site_key` が同じ〕には fragment を除いた URL、別サイトには送らない）。

## 4. 検証の方針 [2026-12-5-forms-referer]

- `forms-get`: 部品の描画（reftest 風の画素テスト）・query の組み立て（文字コード・空白は `+`・改行は CRLF）・host と実機で検索窓から検索結果へ着地。
- `forms-post`: 模擬 Connector で method・body・Content-Type・redirect 後の method を確かめる・SameSite の判定表（cache-tests の模擬サーバと同じ作り）・戻るで再送しない。
- `referer`: 模擬 Connector で同じサイト・別サイト・redirect の各 hop の Referer を確かめる・`about:network` の表示。
