#!/usr/bin/env bash
# build + test + no_std 純度 + clippy 0 件のチェック（DEVELOPMENT §4・
# docs/implement/01_stage1_workspace.md §検証）
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# core 群＋**両 shell が共有する crate**（charsetmin/storemin/fetchmin/pagemin/shellmin）。
# 共有 crate に std が混ざると Android 側だけビルド不能になる＝ここで機械的に止める。
CORE="dom html css style layout paint imagedec urlmin httpmin hal engine \
charsetmin storemin fetchmin pagemin shellmin"
BARE_TARGET="thumbv7em-none-eabihf"

echo "== 1/4 workspace build =="
cargo build --workspace

echo "== 2/4 workspace test =="
cargo test --workspace --quiet

echo "== 3/4 no_std 純度（${BARE_TARGET}＝std 不在での build） =="
if rustup target list --installed | grep -q "$BARE_TARGET"; then
  for c in $CORE; do
    cargo build -p "$c" --target "$BARE_TARGET" --quiet
    echo "  no_std OK: $c"
  done
else
  echo "NG: $BARE_TARGET 未導入。rustup target add $BARE_TARGET"
  exit 1
fi

# clippy は警告 0 を保つ（docs/Task.md T-07 で 0 にした・user 裁定 2026-12-04）。
# 直せない指摘は理由つきの allow をその場に書く（gate を緩めない）。
# android target（hal-android の jni 等）は NDK が要るので gate に入れない——
# `cargo clippy -p hal-android --target armv7-linux-androideabi` を APK ビルド時に手で回す。
echo "== 4/4 clippy（警告 0） =="
cargo clippy --workspace --all-targets --quiet -- -D warnings
echo "  clippy OK"

echo "check.sh: すべて通過"
