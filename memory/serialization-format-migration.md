---
name: serialization-format-migration
description: 永続形式を変える移行は「未移行＝キー不在」で判定する（削除の復活を防ぐ）／全消去は remove でなく空 blob
metadata:
  type: feedback
---

永続の直列化形式を変える（JSON→行指向 等）とき、旧キーを読むかの判定は **`Storage::get(新キー)` が
`None` か（キーの存在）**で行う。「新キーの中身が空か」で判定すると、**ユーザーが全消去した直後に
旧データが復活**する。∴ **「全消去」は `remove` でなく空 blob の put**（キーの存在＝移行済みの証拠）。

**Why:** `Storage::put` は成否を返さない／プロセスは put と remove の間で死ぬ。判定を「中身」に置くと
削除という不可逆操作を勝手に取り消してしまい、ユーザーの意思が壊れる。

**How to apply:** ①旧キー撤去は**読み戻し確認の後** ②**新キーが在るなら毎起動で旧キーを remove**
（put 成功〜remove 前の死で旧キーが永久に居座り remove が再試行されないため）③移行は
`&mut dyn hal::Storage` を取る自由関数にして fake store で決定的にテストする。
正典＝docs/design/DEVELOPMENT.md §4.1-5・出自＝closure `shell-state-core`（2026-08-29）。
関連＝[[atomic-persistence-review-lens]]・[[shared-crate-scope-lens]]
