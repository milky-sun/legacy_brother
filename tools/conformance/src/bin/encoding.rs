//! charsetmin の decoder を WHATWG 参照ベクタ（gen_encoding_vectors.py が作る）と突き合わせる（T-18）。
//!
//! 使い方: `encoding <ベクタの dir>`。
use charsetmin::{decode, Encoding};
use std::collections::BTreeMap;
fn main() {
    let dir = std::env::args().nth(1).expect("vector dir");
    let mut score = String::from("SCORE");
    for (file, enc) in [("sjis.vec", Encoding::ShiftJis), ("eucjp.vec", Encoding::EucJp)] {
        let (mut ok, mut ng) = (0usize, 0usize);
        let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for line in std::fs::read_to_string(format!("{dir}/{file}")).unwrap().lines() {
            let (h, e) = line.split_once(' ').unwrap();
            let bytes: Vec<u8> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect();
            let want: Vec<u32> = if e.is_empty() { vec![] } else { e.split(',').map(|x| u32::from_str_radix(x, 16).unwrap()).collect() };
            let got: Vec<u32> = decode(&bytes, enc).chars().map(|c| c as u32).collect();
            if got == want { ok += 1; continue; }
            ng += 1;
            // 分類: 先頭バイト帯 × 差の形
            let lead = bytes[0];
            let shape = if got.len() != want.len() { "FFFD/再処理の数" } else if want.contains(&0xFFFD) || got.contains(&0xFFFD) { "未定義/定義の差" } else { "別の文字" };
            let key = format!("{shape} lead={:02X}", lead);
            let ent = kinds.entry(key).or_insert((0, format!("{h} want={want:X?} got={got:X?}")));
            ent.0 += 1;
        }
        println!("== {file}: 一致 {ok} / {} 不一致 {ng}", ok + ng);
        score.push_str(&format!(" enc_{}_ng={ng} enc_{}_total={}", &file[..file.len() - 4], &file[..file.len() - 4], ok + ng));
        let mut v: Vec<_> = kinds.into_iter().collect();
        v.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
        let mut tot: BTreeMap<String, usize> = BTreeMap::new(); for (k, (n, _)) in &v { *tot.entry(k.split(" lead").next().unwrap().to_string()).or_default() += n; } println!("  形ごと {tot:?}");
        for (k, (n, ex)) in v.iter().filter(|(k, _)| !k.starts_with("FFFD")).take(10) { println!("  {n:6} {k}  例 {ex}"); }
        println!("  （分類 {} 種）", v.len());
    }
    println!("{score}");
}
