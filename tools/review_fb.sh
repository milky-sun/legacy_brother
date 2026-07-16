#!/usr/bin/env bash
# レビュー FB マーカー回収（docs/design/DEVELOPMENT.md §3）
# 使い方: bash tools/review_fb.sh [path...]  # 省略時は docs/ 全体
set -euo pipefail
cd "$(dirname "$0")/.."
targets=("${@:-docs}")
pattern='<!-- FB(\?|!|\(C\))?:'
found=$(grep -rn --include='*.md' -E "$pattern" \
  "${targets[@]}" || true)
if [ -n "$found" ]; then
  echo "$found"
else
  echo "FB なし"
fi
