---
name: internal-pages-link-defect
description: shell が描く about: 内部ページのリンクは engine で消えていた（3 closure の UI 導線が元からクリック不能）。修理と再発防止の型
metadata:
  type: project
---

`urlmin::Url::parse` は `://` を要求するため `about:egress` は**基底としてパース不能**→engine の link 収集が基底 `None`→`resolve_href` は `Url::parse(href)` しか試さない→`about:egress/allow` も `None`→`make_link` が**リンクごと落とす**。∴ `about:egress` の同意 5 択・`about:network` の再送リンク・`about:cookies` の per-host 可否は、**実装済みと称してきたが元からクリックできなかった**（到達手段はアドレスバー直打ちのみ）。2026-08-29 に closure `egress-consent-android` の着手前調査で実測発見。修理＝`engine::make_link` の navigate 枝に「**基底パース不能 かつ href が `about:` 前置**なら verbatim」フォールバック（commit `3906604`）。正典＝`docs/design/architecture/01 §7（旧 roadmap/24）_internal_pages.md`。

**Why:** tap しか入力手段が無い Android では同意 UI が原理的に成立せず、closure が閉じられなかった。3 つの closure が「UI 導線あり」と報告できていたのは、**ページ生成のテストはあっても render して hit テストするテストが無かった**から——「描ける」と「押せる」は別。

**How to apply:**
1. 内部ページ（shell が `parse_html` に渡す `about:*`）に**新しいリンクを足したら、render して `Frame.links` に載ることを確かめるテストを対で置く**。`crates/hal-android/src/session.rs` の `gate_renders_consent_page_with_tappable_decisions` が型（実フォント必須）。
2. `about:` 限定なのは architecture/01 の「辿るのは http/https/file のみ」契約を壊さないため。無条件に素通しすると内部ページ上で空 href・`javascript:`・`mailto:` まで `LinkArea` に載る。
3. **同一ページアンカー（`#foo`）枝は未修理**（基底 `None` で落ち続ける）。内部ページで `#` を使うなら `make_link` の署名変更が要る＝roadmap/04_backlog。
4. 修理方針の選択基準＝**次の作者が同じ穴に落ちない側**を採る（綴りを `about://` に変える案は core 改変ゼロだが、trap が残り pagemin を経由しない将来の内部ページに効かない）。関連: [[demo-phase-ratify-waiver]]（レビュー APPROVE で ratify 相当に進める特例）。
