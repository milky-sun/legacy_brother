---
name: commit-and-push-each-time
description: legacy_brother では commit したら都度 origin/main へ push する
metadata:
  type: feedback
---

commit したら、その都度 `origin main` へ push する（ブランチや PR は作らない）。

**Why:** user 指示 2026-12-05「commit& pushは都度で。」。それまでは「push しない」で 43 commit 溜めていた。

**How to apply:** 作業の区切りで commit したら、続けて push する。認証は [[repo-clone-and-pat]] の渡し方。push 前に fetch して ahead だけか確かめる。
