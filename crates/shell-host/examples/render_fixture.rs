//! 検証用: URL を engine で描画し PNG に書き出す（ウィンドウ不要）。
//!
//! 使い方: cargo run -p shell-host --example render_fixture -- \
//!   <URL> <出力.png> [幅] [scale] [load]
//!   load="all" のとき全画像を遅延取得してから描画（architecture/01 §9 の取得後を視認）。
//!   省略時は未取得＝placeholder のまま描画。

use hal::Net;

fn main() {
    let mut args = std::env::args().skip(1);
    let url = args.next().expect("URL");
    let out = args.next().expect("出力パス");
    let width: u32 = args
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(800);
    let scale: f32 = args
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let load_all = args.next().as_deref() == Some("all");

    let mut eng = engine::Engine::new();
    let font = hal_host::HostFontProvider::new().expect("font");
    eng.ensure_font(&font).expect("font ctx");
    // 検証ツールは使い捨ての状態層（プロファイルのキャッシュ/Cookie と
    // 干渉させず、実行ごとに素の取得を再現する）
    let state_dir = std::env::temp_dir().join(format!(
        "lb_fixture_state_{}",
        std::process::id()
    ));
    let net = hal_host::HostNet::new(
        hal_host::HostStorage::with_dir(state_dir).expect("state dir"),
    );
    // Net trait の可視化（dyn 化のため）
    let _: &dyn Net = &net;

    let mut doc = eng.load(&url, &net).expect("load");
    if load_all {
        eng.load_all_images(&mut doc, &net);
    }
    let frame = eng.render(&doc, width, scale);
    eprintln!(
        "title={:?} height={} links={} image_areas={} truncated={}",
        doc.title,
        frame.height,
        frame.links.len(),
        frame.image_areas.len(),
        frame.truncated
    );

    let file = std::fs::File::create(&out).expect("create");
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(file),
        frame.width,
        frame.height,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("header");
    writer.write_image_data(&frame.pixels).expect("write");
    eprintln!("wrote {out}");
}
