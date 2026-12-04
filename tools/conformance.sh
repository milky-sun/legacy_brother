#!/usr/bin/env bash
# 公開の適合テスト集で core crate の一致数を測り、下限を割っていないか確かめる（docs/Task.md T-15）。
#
# テスト集は repo に取り込まない（WPT の tree テストだけで数 MB・ライセンス表記が増える）。代わりに
# **版を固定して** tools/conformance/.data/ へ取る（初回だけネットワークが要る・2 回目以降は再利用）。
# ネットワークが要るので tools/check.sh には入れない。core crate（urlmin・charsetmin・html）を
# 変えたら手で回す。
#
#   bash tools/conformance.sh          # URL・文字コード・HTML を測って下限と比べる
#   bash tools/conformance.sh --tls    # 加えて badssl.com へ繋ぐ（下限なし・表だけ出す）
#
# 下限は「直した後の実測」。一致数を上げたら下限も上げる（下げるのは理由を Task.md に書いてから）。
set -euo pipefail

cd "$(dirname "$0")/conformance"
DATA=.data
mkdir -p "$DATA"

# ---- 固定する版 ----
WPT_SHA=27bce597338078c4b46d04d1d2d807d6c8df8a5a           # web-platform-tests/wpt（BSD-3-Clause）
HTML5LIB_SHA=c5495c539ca8a79c3c5107f5f14010bcff9a35d5      # html5lib/html5lib-tests（MIT）
JIS0208_SHA256=341dcde7e8b984e9c7bbf5ed75c8da7c6087d47083a1a2b3ed558bfd5bef9468  # WHATWG index-jis0208.txt 2024-09-18

# ---- 下限（2026-12-04 の実測） ----
MIN_URL_OK=387        # urltestdata.json 範囲内 592 件のうち期待どおり（一致＋正しく拒否）
MIN_HTML_TOK=4680     # html5lib-tests tokenizer 範囲内 6,696 件のうち一致
MIN_HTML_TREE=583     # WPT tree construction 範囲内 992 件のうち一致

fetch() { # url → path（無ければ取る）
  [ -s "$2" ] && return 0
  curl -sSfL -o "$2.tmp" "$1" && mv "$2.tmp" "$2"
}

echo "== テスト集の取得（固定版・取得済みなら再利用）"
fetch "https://raw.githubusercontent.com/web-platform-tests/wpt/$WPT_SHA/url/resources/urltestdata.json" "$DATA/urltestdata.json"
fetch "https://encoding.spec.whatwg.org/index-jis0208.txt" "$DATA/index-jis0208.txt"
got=$(shasum -a 256 "$DATA/index-jis0208.txt" | cut -d' ' -f1)
if [ "$got" != "$JIS0208_SHA256" ]; then
  echo "index-jis0208.txt の版が変わった（sha256 $got）。WHATWG の更新を確かめてから JIS0208_SHA256 と表を更新する" >&2
  exit 1
fi
if [ ! -d "$DATA/html5lib-tests" ]; then
  git init -q "$DATA/html5lib-tests"
  git -C "$DATA/html5lib-tests" fetch -q --depth 1 https://github.com/html5lib/html5lib-tests.git "$HTML5LIB_SHA"
  git -C "$DATA/html5lib-tests" checkout -q FETCH_HEAD
fi
if [ ! -d "$DATA/wpt-parsing" ]; then
  git init -q "$DATA/wpt-parsing"
  git -C "$DATA/wpt-parsing" sparse-checkout set html/syntax/parsing/resources
  git -C "$DATA/wpt-parsing" fetch -q --depth 1 --filter=blob:none https://github.com/web-platform-tests/wpt.git "$WPT_SHA"
  git -C "$DATA/wpt-parsing" checkout -q FETCH_HEAD
fi
if [ ! -s "$DATA/sjis.vec" ] || [ ! -s "$DATA/eucjp.vec" ]; then
  python3 -I gen_encoding_vectors.py "$DATA/index-jis0208.txt" "$DATA"
fi

echo "== ビルド"
cargo build -q --release

scores=""
# grep は「該当なし＝exit 1」なので pipefail 下では `|| true` で中和する（DEVELOPMENT §4）
run() {
  local out; out=$("$@")
  { echo "$out" | grep -v '^SCORE' || true; }
  scores="$scores $({ echo "$out" | grep '^SCORE' || true; } | cut -d' ' -f2-)"
}
echo "== URL（urlmin × WPT urltestdata.json）";     run ./target/release/url "$DATA/urltestdata.json"
echo "== 文字コード（charsetmin × WHATWG 参照 decoder）"; run ./target/release/encoding "$DATA"
echo "== HTML（html × html5lib-tests・WPT）";        run ./target/release/html "$DATA"

val() { # 無い key は -1（下限比較で必ず NG になる）
  local v; v=$({ echo "$scores" | tr ' ' '\n' | grep "^$1=" || true; } | cut -d= -f2)
  echo "${v:--1}"
}
fail=0
check() { # 名前 実測 条件の説明 真偽
  if [ "$4" = 1 ]; then echo "  OK   $1 = $2（$3）"; else echo "  NG   $1 = $2（$3）"; fail=1; fi
}
echo "== 下限との比較"
check url_ok        "$(val url_ok)"       ">= $MIN_URL_OK"            "$([ "$(val url_ok)" -ge $MIN_URL_OK ] && echo 1 || echo 0)"
check url_panic     "$(val url_panic)"    "= 0"                       "$([ "$(val url_panic)" -eq 0 ] && echo 1 || echo 0)"
check enc_sjis_ng   "$(val enc_sjis_ng)"  "= 0 / $(val enc_sjis_total)"  "$([ "$(val enc_sjis_ng)" -eq 0 ] && echo 1 || echo 0)"
check enc_eucjp_ng  "$(val enc_eucjp_ng)" "= 0 / $(val enc_eucjp_total)" "$([ "$(val enc_eucjp_ng)" -eq 0 ] && echo 1 || echo 0)"
check html_tok      "$(val html_tok)"     ">= $MIN_HTML_TOK"          "$([ "$(val html_tok)" -ge $MIN_HTML_TOK ] && echo 1 || echo 0)"
check html_tree     "$(val html_tree)"    ">= $MIN_HTML_TREE"         "$([ "$(val html_tree)" -ge $MIN_HTML_TREE ] && echo 1 || echo 0)"
check html_panic    "$(val html_panic)"   "= 0"                       "$([ "$(val html_panic)" -eq 0 ] && echo 1 || echo 0)"
check html_slow     "$(val html_slow)"    "= 0・200ms を超えた件数"      "$([ "$(val html_slow)" -eq 0 ] && echo 1 || echo 0)"

if [ "${1:-}" = "--tls" ]; then
  echo "== TLS（hal-host × badssl.com・下限なし）"
  ./target/release/tls
fi

if [ $fail -ne 0 ]; then echo "conformance.sh: 下限を割った" >&2; exit 1; fi
echo "conformance.sh: すべて下限以上"
