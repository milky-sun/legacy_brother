#!/usr/bin/env python3
"""crates/charsetmin/src/jis0208.rs（decode 表）を WHATWG index-jis0208.txt から生成する。

roadmap/07（charset-decode）の決定に従い、Shift_JIS(CP932) と EUC-JP の decode を
単一の index-jis0208 表で賄う（NEC/IBM ベンダ拡張も pointer 空間に内包）。

入力: WHATWG Encoding Standard の index-jis0208.txt
  https://encoding.spec.whatwg.org/index-jis0208.txt
  行形式: "<pointer>\t0x<codepoint>\t# comment"（コメント行は '#' 始まり）

出力: pub(crate) static JIS0208: [u16; 11104]（未割当は 0 番兵）。
  全コードポイントは BMP（<= 0xFFFF）で u16 に収まる。0x0000 は割当に現れないため番兵に使える。

使い方: python3 tools/gen_jis0208.py <index-jis0208.txt> > crates/charsetmin/src/jis0208.rs
"""
import sys

SRC_URL = "https://encoding.spec.whatwg.org/index-jis0208.txt"
LEN = 11104  # max pointer 11103 + 1（WHATWG 版で固定）


def main() -> int:
    if len(sys.argv) != 2:
        sys.stderr.write("usage: gen_jis0208.py <index-jis0208.txt>\n")
        return 2
    table = [0] * LEN
    with open(sys.argv[1], encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            ptr = int(parts[0])
            cp = int(parts[1], 16)
            if cp > 0xFFFF:
                sys.stderr.write(f"codepoint over u16: {cp:#x}\n")
                return 1
            table[ptr] = cp

    out = sys.stdout
    out.write(
        "//! JIS X 0208 decode 表（pointer -> Unicode コードポイント）。\n"
        "//!\n"
        "//! **自動生成**: `tools/gen_jis0208.py` が WHATWG index-jis0208.txt から生成する。\n"
        f"//! 出典: {SRC_URL}\n"
        "//! 手編集しないこと（再生成で上書きされる）。設計は docs/design/roadmap/07_charset.md。\n"
        "//!\n"
        "//! 未割当 pointer は 0 番兵（0x0000＝NUL は割当に現れない）。Shift_JIS・EUC-JP\n"
        "//! 双方がこの 1 本を引く（NEC/IBM 拡張も pointer 空間に内包）。\n\n"
    )
    out.write(f"pub(crate) static JIS0208: [u16; {LEN}] = [\n")
    for i in range(0, LEN, 16):
        row = ", ".join(f"0x{v:04X}" for v in table[i : i + 16])
        out.write(f"    {row},\n")
    out.write("];\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
