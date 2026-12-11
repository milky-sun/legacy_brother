//! 使い方: `cargo run --release -- <フォント> [collection_index]`
//! cmap の全文字＋無い文字 1 つ × 大きさ 6 通りで、上流と遅延版の `rasterize` の Metrics と画素、
//! `horizontal_line_metrics`・`glyph_count` を比べる。違いがあれば最初の 10 件を出して exit 1。
//! あわせて `from_bytes` の時間を出す（メモリは `/usr/bin/time -l` などで別に測る）。

use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("フォントのパスを渡す");
    let index: u32 = args.get(2).map(|s| s.parse().expect("collection_index")).unwrap_or(0);
    let data = std::fs::read(path).expect("フォントを読めない");

    let t = Instant::now();
    let up = fontdue_upstream::Font::from_bytes(
        data.as_slice(),
        fontdue_upstream::FontSettings { collection_index: index, ..Default::default() },
    );
    let t_up = t.elapsed();
    let t = Instant::now();
    let lazy = fontdue_lazy::Font::from_bytes(
        data.as_slice(),
        fontdue_lazy::FontSettings { collection_index: index, ..Default::default() },
    );
    let t_lazy = t.elapsed();
    let (up, lazy) = match (up, lazy) {
        (Ok(u), Ok(l)) => (u, l),
        (u, l) => {
            println!("from_bytes: upstream ok={} lazy ok={}（片方だけ失敗なら差）", u.is_ok(), l.is_ok());
            std::process::exit(if u.is_ok() == l.is_ok() { 0 } else { 1 });
        }
    };
    println!("from_bytes: upstream {:?} / lazy {:?}", t_up, t_lazy);

    let mut diffs = Vec::new();
    if up.glyph_count() != lazy.glyph_count() {
        diffs.push(format!("glyph_count {} != {}", up.glyph_count(), lazy.glyph_count()));
    }
    let mut chars: Vec<char> = up.chars().keys().copied().collect();
    chars.sort();
    chars.push('\u{10FFFF}'); // 無い文字（index 0）
    let sizes = [9.0f32, 12.0, 16.0, 21.5, 32.0, 48.0];
    for &px in &sizes {
        let a = format!("{:?}", up.horizontal_line_metrics(px));
        let b = format!("{:?}", lazy.horizontal_line_metrics(px));
        if a != b {
            diffs.push(format!("line_metrics {px}: {a} != {b}"));
        }
    }
    let mut n = 0usize;
    for c in &chars {
        for &px in &sizes {
            let (ma, ba) = up.rasterize(*c, px);
            let (mb, bb) = lazy.rasterize(*c, px);
            n += 1;
            if format!("{:?}", ma) != format!("{:?}", mb) || ba != bb {
                diffs.push(format!("U+{:04X} {px}px: {:?} != {:?}", *c as u32, ma, mb));
            }
        }
    }
    println!("比べた数: {} 文字 × {} 通り = {}・違い {}", chars.len(), sizes.len(), n, diffs.len());
    for d in diffs.iter().take(10) {
        println!("  {d}");
    }
    std::process::exit(if diffs.is_empty() { 0 } else { 1 });
}
