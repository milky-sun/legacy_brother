# implement/25 — autofetch-policy（A3 phasing 初手・host 実装計画）

> 設計正典: [`architecture/02 §6.5・§7`](../design/architecture/02_hal_contract.md)（closure `site-policy` の実装 phasing ①`autofetch-policy`）。本 plan は **host（shell-host）実装**を対象。**Android UI は follow-up**（architecture/02 §6.5・A2 と同じ順序）。
> 鉄律: **crates/engine 無改変**（既存 API `Engine::load_all_images`〔`engine/src/lib.rs:326`〕を呼ぶのみ）・**fetchmin 非依存**（画像取得は `Net::fetch` 直行）・hal trait 無改変。変更は shell-host に閉じる。

## 1. 目的

A2 遅延読込（[`architecture/01 §9`](../design/architecture/01_engine_pipeline.md)）は既定 placeholder＋クリック取得。**「この site は常に全画像を読む」というユーザー選択を per-site で永続化**し、当該 site への navigate 時に自動で全画像を取得する。加えて「今回だけ全取得」の一発操作も提供する。DEVELOPMENT §1.2②「制御はユーザー・細粒度（何を自動取得するか）」の per-site 記憶版。

現状（[`architecture/02 §6.1`](../design/architecture/02_hal_contract.md) で確認）: 全取得トグル UI は未実装。`load_all_images` の非 test 呼び出しは `examples/render_fixture.rs:41`（CLI）のみ・インタラクティブ shell は per-image `LoadImage` だけ。∴ **トグル UI は新規作成**。

## 2. site キー

- **host をキーにする**（`urlmin::Url::parse(final_url).host`）。登録ドメイン（eTLD+1）が理想だが PSL 不採用（[`architecture/02 §5.5`](../design/architecture/02_hal_contract.md)）ゆえ host 近似。**auto-fetch は安全性ではなく利便性の選択**（誤って別 host を巻き込んでも「画像を読む」だけで害が無い）ゆえ host 近似で十分（cookie/egress の登録ドメイン厳密性は closure 2/3 の課題）。
- `about:`・`file://`（host 空）・parse 不能は対象外（記憶しない）。
- shell-host に `urlmin` 依存を追加（core no_std crate・workspace 内）。

## 3. shell-host の変更（engine 無改変）

### 3.1 メッセージ契約（`Request` 拡張）
- `Request::LoadAllImages { width, scale }` — **今回だけ**: 現表示 Document に `load_all_images`→再 render（`reset_scroll=false`）。永続しない。
- `Request::ToggleAutofetchSite { width, scale }` — **この site を常に**: 現表示ページの host の永続フラグをトグル。ON にしたら即 `load_all_images`→再 render。OFF は記憶を消すのみ（既取得画像はそのまま）。

### 3.2 EngineWorker
- 永続: `load_autofetch_sites()`/`save_autofetch_sites(&[String])`（bookmarks/history と同型・`hal::Storage` キー **`autofetch_sites`**・`serde_json` で `Vec<String>`〔host 列〕・壊れ JSON は空扱い）。
- `site_key(url) -> Option<String>`＝`urlmin::Url::parse(url)` の host（空/`about:` は None）。
- `navigate()` 成功パス: doc 構築後・履歴 push の前に、`site_key(doc.final_url)` が保存集合に在れば `self.engine.load_all_images(&mut doc, &self.net)`。その後 push→render（既存フロー不変）。**reload も同様**（fresh load ゆえ）。**back/forward は対象外**（再フェッチしない契約・既訪 Document は既に画像を保持）。
- `load_all_now(width, scale)`＝現 display doc（overlay 優先・可変借用は `load_image` と同型）に `load_all_images`→`make_rendered(false)`。
- `toggle_autofetch_site(width, scale)`＝現 display doc の host を集合にトグル→save。ON 化時は `load_all_images` も実行→`make_rendered(false)`。host 取得不能/`about:` は no-op（None 返し UI は無反応）。
- `run_worker` の dispatch に 2 アーム追加。

### 3.3 App（UI・キーバインド）
- `Cmd+I`（`i`）→ `Request::LoadAllImages`（今回だけ）。`page_frame.is_some()` guard（未表示は no-op）。
- `Cmd+Shift+I`（`self.mods.shift_key()`）→ `Request::ToggleAutofetchSite`（この site を常に）。文字は cmd 下で `i`/`I` 揺れるため `s.eq_ignore_ascii_case("i")` で判定し shift で分岐。
- `about:home` の操作ヘルプに 1 行追記（Cmd+I / Cmd+Shift+I）。

## 4. 検証方針

- **ユニット（shell-host・`#[cfg(test)]`）**: (a) `site_key` が http(s) の host を返し `about:`/`file://`/不正を None にする。(b) autofetch 集合の save→load 往復（トグル ON/OFF の集合遷移）。純粋関数として切り出してテスト（Storage をモックせず、集合遷移ロジックを関数化）。
- **非回帰（最重要）**: 保存集合が空（既定）なら navigate/reload は現挙動と完全一致＝`load_all_images` を呼ばない。`cargo test --workspace` 全緑（前回 321）。
- **手動視認**（`render_fixture` は CLI ゆえ shell の対話は目視）: 画像複数の fixture で (1) 既定=placeholder、(2) Cmd+I で全取得、(3) Cmd+Shift+I 後に別ページ→当該 host 再訪で自動全取得、(4) 別 host は placeholder のまま。※対話 UI ゆえ最終視認は人手（デモ特例 §5.1 のログ＝本 plan＋コードレビュー）。
- 独立コードレビュー（`reviewer`）→回収→commit。

## 5. スコープ外（follow-up）

- **Android UI**（architecture/02 §6.5・A2 follow-up と同順）: JNI `loadAllImages` getter/呼び手＋per-site 記憶（Java or `hal::Storage`）。engine 無改変で getter パターン。
- closure 2/3（`cookie-policy`/`egress-consent`）は別 closure（architecture/02 §6）。
- placeholder caption の alt 表示等（architecture/01 §9）は lazy-resources follow-up で別件。
