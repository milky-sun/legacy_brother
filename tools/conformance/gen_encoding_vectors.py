"""WHATWG Encoding の Shift_JIS / EUC-JP decoder を仕様どおりに書いた参照実装でテストベクタを作る（T-18）。

使い方: python3 -I gen_encoding_vectors.py <index-jis0208.txt> <出力 dir>
入力: 全 1 バイト・全 2 バイト・lead 域（0x80–0xFF）＋任意＋'A' の 3 バイト。EUC-JP の 0x8F（JIS X 0212）始まりは
宣言済みの範囲外として除く。出力の 1 行は「入力の hex<空白>期待 code point の hex をカンマ区切り」。
"""
import sys, json
idx = {}
for line in open(sys.argv[1], encoding='utf-8'):
    if line.startswith('#') or not line.strip(): continue
    p, cp = line.split('\t')[:2]; idx[int(p)] = int(cp, 16)

class OOS(Exception): pass

def sjis(bs):
    out=[]; lead=0; q=list(bs)
    while True:
        if not q:
            if lead: out.append(0xFFFD)
            return out
        b=q.pop(0)
        if lead:
            l=lead; lead=0; ptr=None
            off = 0x40 if b<0x7F else 0x41
            loff = 0x81 if l<0xA0 else 0xC1
            if 0x40<=b<=0x7E or 0x80<=b<=0xFC: ptr=(l-loff)*188+b-off
            if ptr is not None and 8836<=ptr<=10715: out.append(0xE000+ptr-8836); continue
            cp = idx.get(ptr) if ptr is not None else None
            if cp is not None: out.append(cp); continue
            if b<0x80: q.insert(0,b)
            out.append(0xFFFD); continue
        if b<=0x80: out.append(b)
        elif 0xA1<=b<=0xDF: out.append(0xFF61-0xA1+b)
        elif 0x81<=b<=0x9F or 0xE0<=b<=0xFC: lead=b
        else: out.append(0xFFFD)

def eucjp(bs):
    out=[]; lead=0; q=list(bs)
    while True:
        if not q:
            if lead: out.append(0xFFFD)
            return out
        b=q.pop(0)
        if lead==0x8E and 0xA1<=b<=0xDF: lead=0; out.append(0xFF61-0xA1+b); continue
        if lead==0x8F: raise OOS()  # JIS X 0212 は宣言済みの範囲外
        if lead:
            l=lead; lead=0; cp=None
            if 0xA1<=l<=0xFE and 0xA1<=b<=0xFE: cp=idx.get((l-0xA1)*94+b-0xA1)
            if cp is not None: out.append(cp); continue
            if b<0x80: q.insert(0,b)
            out.append(0xFFFD); continue
        if b<=0x7F: out.append(b)
        elif b in (0x8E,0x8F) or 0xA1<=b<=0xFE: lead=b
        else: out.append(0xFFFD)

inputs=[bytes([a]) for a in range(256)]+[bytes([a,b]) for a in range(256) for b in range(256)]
inputs+=[bytes([a,b,0x41]) for a in range(0x80,0x100) for b in range(256)]
for name,f in (('sjis',sjis),('eucjp',eucjp)):
    with open(f'{sys.argv[2]}/{name}.vec','w') as o:
        n=oos=0
        for bs in inputs:
            try: exp=f(bs)
            except OOS: oos+=1; continue
            o.write(bs.hex()+' '+','.join('%x'%c for c in exp)+'\n'); n+=1
    print(name,'vectors',n,'範囲外',oos)
