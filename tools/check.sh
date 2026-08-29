#!/usr/bin/env bash
# build + test + no_std 純度チェック（DEVELOPMENT §4・
# docs/implement/01_stage1_workspace.md §検証）
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# core 群＋**両 shell が共有する crate**（charsetmin/storemin/fetchmin/pagemin/shellmin）。
# 共有 crate に std が混ざると Android 側だけビルド不能になる＝ここで機械的に止める。
CORE="dom html css style layout paint imagedec urlmin httpmin hal engine \
charsetmin storemin fetchmin pagemin shellmin"
BARE_TARGET="thumbv7em-none-eabihf"

echo "== 1/3 workspace build =="
cargo build --workspace

echo "== 2/3 workspace test =="
cargo test --workspace --quiet

echo "== 3/3 no_std 純度（${BARE_TARGET}＝std 不在での build） =="
if rustup target list --installed | grep -q "$BARE_TARGET"; then
  for c in $CORE; do
    cargo build -p "$c" --target "$BARE_TARGET" --quiet
    echo "  no_std OK: $c"
  done
else
  echo "NG: $BARE_TARGET 未導入。rustup target add $BARE_TARGET"
  exit 1
fi

echo "check.sh: すべて通過"
