//! paint — layout tree → ディスプレイリスト → RGBA ラスタライズ。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §描画・
//! §テキストとフォント。実装 Plan は docs/implement/06_stage5_paint.md。
//!
//! - ピクセル形式は RGBA 正準（表示先変換は shell の blit 時）
//! - 高さ上限 MAX_PAGE_HEIGHT_PX でクランプ＋truncated フラグ
//! - FontCtx が layout::TextMeasurer を実装（計測と描画で同一メトリクス）
//! - bold は 1px 右への二重描画（疑似ボールド）

#![cfg_attr(not(test), no_std)]
// `as_chunks` は Rust 1.88 で入った API。言語機能・新しい std API への依存を増やさない方針
// （移植性最上位・hal-android の trait upcasting 回避と同じ判断）で `chunks_exact` を保つ（T-07）。
#![allow(clippy::chunks_exact_to_as_chunks)]

extern crate alloc;

use alloc::collections::BTreeMap;
use core::borrow::Borrow;
use alloc::string::String;
use alloc::vec::Vec;

use layout::{LayoutTree, LineMetrics, Rect, TextMeasurer};
use style::Color;

/// 全ページ描画の高さ上限（px）。メモリ保護の必須ガード
/// （architecture/01 §描画。幅 720 で約 23MB）。
pub const MAX_PAGE_HEIGHT_PX: u32 = 8192;

/// `<video>` プレースホルダの箱の色（暗色。再生前・poster 無し時の下地
/// ——roadmap/03 §4）。
const VIDEO_PLACEHOLDER_BG: Color = Color::rgb(0x22, 0x22, 0x22);
/// 再生マーカーの色（明色の小箱＝矩形近似。三角形▶は Rect で描けないため
/// ——roadmap/03 §4）。
const VIDEO_MARKER_FG: Color = Color::rgb(0xEE, 0xEE, 0xEE);

/// `<img>` 未取得プレースホルダの下地（薄灰。architecture/01 §9）。
const IMG_PLACEHOLDER_BG: Color = Color::rgb(0xEE, 0xEE, 0xEE);
/// プレースホルダの枠線（灰・1px 四辺）。
const IMG_PLACEHOLDER_BORDER: Color = Color::rgb(0xAA, 0xAA, 0xAA);
/// プレースホルダ中央 caption の文字色（中灰）。
const IMG_CAPTION_FG: Color = Color::rgb(0x66, 0x66, 0x66);

/// 矩形 r の四辺に太さ t の枠を描く（Rect 4 本）。
fn push_frame(items: &mut Vec<DisplayItem>, r: Rect, t: f32, color: Color) {
    if t <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let t = t.min(r.w).min(r.h);
    items.push(DisplayItem::Rect {
        rect: Rect { x: r.x, y: r.y, w: r.w, h: t },
        color,
    });
    items.push(DisplayItem::Rect {
        rect: Rect { x: r.x, y: r.y + r.h - t, w: r.w, h: t },
        color,
    });
    items.push(DisplayItem::Rect {
        rect: Rect { x: r.x, y: r.y, w: t, h: r.h },
        color,
    });
    items.push(DisplayItem::Rect {
        rect: Rect { x: r.x + r.w - t, y: r.y, w: t, h: r.h },
        color,
    });
}

/// `<img>` 未取得プレースホルダを描く（下地＋枠＋中央 caption「画像」）。
/// フォント計測を持たない build 段階ゆえ caption は全角 2 文字前提の近似
/// センタリング（cosmetic・ずれは実害なし）。architecture/01 §9。
fn push_image_placeholder(items: &mut Vec<DisplayItem>, r: Rect) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    items.push(DisplayItem::Rect {
        rect: r,
        color: IMG_PLACEHOLDER_BG,
    });
    push_frame(items, r, 1.0, IMG_PLACEHOLDER_BORDER);
    // 「画像」＝全角 2 文字。箱に収まる範囲でサイズを選ぶ
    let size = (r.h * 0.35).clamp(8.0, 16.0).min(r.w / 2.0);
    if size >= 6.0 {
        let est_w = size * 2.0; // 全角 2 文字 ≈ 2×size
        let x = r.x + ((r.w - est_w) / 2.0).max(0.0);
        let baseline = r.y + (r.h + size * 0.7) / 2.0;
        items.push(DisplayItem::Text {
            text: String::from("画像"),
            x,
            baseline,
            size,
            bold: false,
            color: IMG_CAPTION_FG,
        });
    }
}

#[derive(Debug, Clone)]
pub enum DisplayItem {
    Rect { rect: Rect, color: Color },
    Text {
        text: String,
        x: f32,
        baseline: f32,
        size: f32,
        bold: bool,
        color: Color,
    },
    /// 画像 blit。ピクセルは複製せず Document 画像ストアの index 参照
    /// （rasterize が `&[RgbaImage]` を借りる——architecture/01 §描画）
    Image { rect: Rect, store: usize },
}

#[derive(Debug, Default, Clone)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
}

/// layout tree → ディスプレイリスト（背景→ボーダー→テキストの描画順）
pub fn build_display_list(tree: &LayoutTree) -> DisplayList {
    let mut items = Vec::new();
    for b in &tree.blocks {
        let r = b.border_rect;
        if let Some(bg) = b.background {
            items.push(DisplayItem::Rect { rect: r, color: bg });
        }
        let bw = b.border_width;
        let bc = b.border_color;
        if bw.top > 0.0 {
            items.push(DisplayItem::Rect {
                rect: Rect { x: r.x, y: r.y, w: r.w, h: bw.top },
                color: bc,
            });
        }
        if bw.bottom > 0.0 {
            items.push(DisplayItem::Rect {
                rect: Rect {
                    x: r.x,
                    y: r.y + r.h - bw.bottom,
                    w: r.w,
                    h: bw.bottom,
                },
                color: bc,
            });
        }
        if bw.left > 0.0 {
            items.push(DisplayItem::Rect {
                rect: Rect { x: r.x, y: r.y, w: bw.left, h: r.h },
                color: bc,
            });
        }
        if bw.right > 0.0 {
            items.push(DisplayItem::Rect {
                rect: Rect {
                    x: r.x + r.w - bw.right,
                    y: r.y,
                    w: bw.right,
                    h: r.h,
                },
                color: bc,
            });
        }
    }
    // 描画順: 背景・ボーダー→画像→テキスト（画像上のキャプションを潰さない）。
    // store=None は未取得プレースホルダ（枠＋caption・architecture/01 §9）。
    for img in &tree.images {
        match img.store {
            Some(store) => items.push(DisplayItem::Image {
                rect: img.rect,
                store,
            }),
            None => push_image_placeholder(&mut items, img.rect),
        }
    }
    // 動画は画像と同じ層。プラットフォームサーフェスが将来この矩形に重なる
    // が、本 closure ではプレースホルダを焼く（暗色箱→poster→矩形マーカー
    // ——roadmap/03 §4。α 合成はせず既存 Rect/Image のみ）。
    for v in &tree.videos {
        items.push(DisplayItem::Rect {
            rect: v.rect,
            color: VIDEO_PLACEHOLDER_BG,
        });
        if let Some(store) = v.poster {
            items.push(DisplayItem::Image {
                rect: v.rect,
                store,
            });
        }
        // 中央の再生マーカー（矩形近似）。一辺 = min(w,h)*0.2
        let ms = v.rect.w.min(v.rect.h) * 0.2;
        if ms > 0.0 {
            items.push(DisplayItem::Rect {
                rect: Rect {
                    x: v.rect.x + (v.rect.w - ms) / 2.0,
                    y: v.rect.y + (v.rect.h - ms) / 2.0,
                    w: ms,
                    h: ms,
                },
                color: VIDEO_MARKER_FG,
            });
        }
    }
    for run in &tree.runs {
        items.push(DisplayItem::Text {
            text: run.text.clone(),
            x: run.x,
            baseline: run.baseline,
            size: run.size,
            bold: run.bold,
            color: run.color,
        });
    }
    DisplayList { items }
}

/// フォントコンテキスト。Font＋グリフキャッシュ。
/// **ナビゲーションを跨いで保持する**（契約——保持主体は engine）。
pub struct FontCtx {
    font: fontdue::Font,
    /// (char, サイズ×4 量子化) → ラスタ済みグリフ。bold はキーに入れない（ラスタは bold に依らず、
    /// 疑似ボールドは描画側で 1px ずらして 2 回描くだけ＝同じビットマップを 2 つ持たない・T-31）
    cache: BTreeMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl FontCtx {
    pub fn new(font_bytes: &[u8]) -> Result<Self, &'static str> {
        let font = fontdue::Font::from_bytes(
            font_bytes,
            fontdue::FontSettings::default(),
        )
        .map_err(|_| "フォントのパースに失敗")?;
        Ok(FontCtx {
            font,
            cache: BTreeMap::new(),
        })
    }

    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// nbsp は空白として扱う（グリフ欠落フォント対策）
    fn map_char(c: char) -> char {
        if c == '\u{A0}' {
            ' '
        } else {
            c
        }
    }

    fn glyph(&mut self, c: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let c = Self::map_char(c);
        let key = (c, (px * 4.0) as u32);
        if !self.cache.contains_key(&key) {
            let g = self.font.rasterize(c, px);
            self.cache.insert(key, g);
        }
        self.cache.get(&key).unwrap()
    }
}

impl TextMeasurer for FontCtx {
    fn char_advance(&mut self, c: char, px: f32, _bold: bool) -> f32 {
        // 疑似ボールドは字幅を変えない（描画側で 1px ずらすだけ）
        self.glyph(c, px).0.advance_width
    }

    fn line_metrics(&mut self, px: f32) -> LineMetrics {
        match self.font.horizontal_line_metrics(px) {
            Some(m) => LineMetrics {
                ascent: m.ascent,
                descent: -m.descent, // fontdue の descent は負値
            },
            None => LineMetrics {
                ascent: px * 0.8,
                descent: px * 0.2,
            },
        }
    }
}

/// ディスプレイリスト → RGBA バッファ。
/// images は Document の画像ストア本体（Image 命令の store index が指す先。
/// 画像が無ければ空スライスでよい）。
/// 戻り値 = (RGBA ピクセル, 実際の高さ px, truncated)
pub fn rasterize<I: Borrow<imagedec::RgbaImage>>(
    list: &DisplayList,
    width: u32,
    content_height: f32,
    font: &mut FontCtx,
    images: &[I],
) -> (Vec<u8>, u32, bool) {
    let wanted = libm_ceil(content_height.max(1.0)) as u32;
    let truncated = wanted > MAX_PAGE_HEIGHT_PX;
    let height = wanted.min(MAX_PAGE_HEIGHT_PX);
    (rasterize_band(list, width, 0, height, font, images), height, truncated)
}

/// ページ座標 `y0` から高さ `height` の帯だけを RGBA に描く（architecture/01 §6）。
///
/// 各命令の画素座標はページ座標で求めてから `y0` を引く（整数のずれなので丸めと交換でき、
/// 帯は全ページを描いて切り出したものと画素単位で一致する）。帯と交わらない文字は描かない。
/// 高さ上限は掛けない（呼び手が帯の大きさを決める）。戻り値は `width × height × 4` バイト
/// （幅・高さの 0 は 1 とみなす）。
pub fn rasterize_band<I: Borrow<imagedec::RgbaImage>>(
    list: &DisplayList,
    width: u32,
    y0: u32,
    height: u32,
    font: &mut FontCtx,
    images: &[I],
) -> Vec<u8> {
    let (width, height) = (width.max(1), height.max(1));
    let mut out = alloc::vec![0; (width as usize) * (height as usize) * 4];
    rasterize_band_into(list, width, y0, height, font, images, &mut out);
    out
}

/// [`rasterize_band`] を呼び手のバッファへ描く（Android の direct ByteBuffer へ中間の Vec を
/// 作らずに描くため）。`out` の長さが `width × height × 4` でなければ何も描かず false。
pub fn rasterize_band_into<I: Borrow<imagedec::RgbaImage>>(
    list: &DisplayList,
    width: u32,
    y0: u32,
    height: u32,
    font: &mut FontCtx,
    images: &[I],
    out: &mut [u8],
) -> bool {
    let need = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
    if width == 0 || height == 0 || need != Some(out.len()) {
        return false; // 32 bit で桁あふれする大きさも描かない
    }
    let mut canvas = Canvas { pixels: out, width, height, oy: y0 };
    canvas.fill(Color::WHITE);
    let (top, bottom) = (y0 as f32, y0.saturating_add(height) as f32);
    for item in &list.items {
        match item {
            DisplayItem::Rect { rect, color } => canvas.fill_rect(*rect, *color),
            DisplayItem::Text {
                text,
                x,
                baseline,
                size,
                bold,
                color,
            } => {
                // グリフは baseline の上に最大で文字の大きさ程度・下に字の降り分が出る。
                // 余裕を持って [baseline − 2×size, baseline + size] を縦の範囲とみなす
                if *baseline + *size < top || *baseline - 2.0 * *size > bottom {
                    continue;
                }
                draw_text(&mut canvas, font, text, *x, *baseline, *size, *bold, *color);
            }
            DisplayItem::Image { rect, store } => {
                // 範囲外 index は無視（寛容回復——落ちるブラウザにしない）
                if let Some(img) = images.get(*store) {
                    draw_image(&mut canvas, img.borrow(), *rect);
                }
            }
        }
    }
    true
}

/// 最近傍スケーリングで RGBA 画像を矩形へ blit（α はカバレッジ合成）。
fn draw_image(canvas: &mut Canvas<'_>, img: &imagedec::RgbaImage, r: Rect) {
    if r.w <= 0.0 || r.h <= 0.0 || img.width == 0 || img.height == 0 {
        return;
    }
    let x0 = r.x.max(0.0) as u32;
    let x1 = (r.x + r.w).max(0.0).min(canvas.width as f32) as u32;
    let (y0, y1) = canvas.rows(r);
    for dy in y0..y1 {
        // 目標矩形内の相対位置 → ソース行（最近傍）
        let ty = ((dy as f32 - r.y) / r.h).clamp(0.0, 1.0);
        let sy = ((ty * img.height as f32) as u32).min(img.height - 1);
        for dx in x0..x1 {
            let tx = ((dx as f32 - r.x) / r.w).clamp(0.0, 1.0);
            let sx = ((tx * img.width as f32) as u32).min(img.width - 1);
            let si = ((sy * img.width + sx) * 4) as usize;
            let Some(px) = img.pixels.get(si..si + 4) else {
                return; // 長さ不整合は描画中断（panic しない）
            };
            let c = Color::rgb(px[0], px[1], px[2]);
            match px[3] {
                0 => {}
                0xFF => {
                    let di = (((dy - canvas.oy) * canvas.width + dx) * 4) as usize;
                    canvas.pixels[di] = c.r;
                    canvas.pixels[di + 1] = c.g;
                    canvas.pixels[di + 2] = c.b;
                    canvas.pixels[di + 3] = 0xFF;
                }
                a => canvas.blend(dx as i64, dy as i64, c, a),
            }
        }
    }
}

/// no_std で使える ceil（f32 の整数化。負値は 0 扱い）
fn libm_ceil(v: f32) -> f32 {
    let i = v as u32 as f32;
    if v > i {
        i + 1.0
    } else {
        i
    }
}

/// 描画先。`oy` は帯の上端のページ座標（全ページなら 0）。描画命令はページ座標で受け、
/// 画素の行は `oy` を引いて書く。
struct Canvas<'a> {
    /// width × height × 4 バイト（呼び手が長さを確かめて渡す）
    pixels: &'a mut [u8],
    width: u32,
    height: u32,
    oy: u32,
}

impl Canvas<'_> {
    /// 矩形が覆う行（ページ座標・半開区間）を帯に切り詰める。丸めは全ページ描画と同じ
    /// （負は 0・切り捨て）で、切り詰めは丸めの後に行う。
    fn rows(&self, r: Rect) -> (u32, u32) {
        let end = self.oy.saturating_add(self.height);
        let y0 = (r.y.max(0.0) as u32).max(self.oy);
        let y1 = ((r.y + r.h).max(0.0) as u32).min(end);
        (y0, y1.max(y0))
    }

    fn fill(&mut self, c: Color) {
        for px in self.pixels.chunks_exact_mut(4) {
            px[0] = c.r;
            px[1] = c.g;
            px[2] = c.b;
            px[3] = 0xFF;
        }
    }

    fn fill_rect(&mut self, r: Rect, c: Color) {
        if c.a == 0 {
            return;
        }
        let x0 = r.x.max(0.0) as u32;
        let x1 = (r.x + r.w).max(0.0).min(self.width as f32) as u32;
        let (y0, y1) = self.rows(r);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (((y - self.oy) * self.width + x) * 4) as usize;
                self.pixels[i] = c.r;
                self.pixels[i + 1] = c.g;
                self.pixels[i + 2] = c.b;
                self.pixels[i + 3] = 0xFF;
            }
        }
    }

    /// カバレッジ α ブレンドで 1 ピクセル描く（`y` はページ座標）
    fn blend(&mut self, x: i64, y: i64, c: Color, cov: u8) {
        let y = y - self.oy as i64;
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 4) as usize;
        let a = cov as u32;
        let inv = 255 - a;
        self.pixels[i] = ((self.pixels[i] as u32 * inv + c.r as u32 * a) / 255) as u8;
        self.pixels[i + 1] =
            ((self.pixels[i + 1] as u32 * inv + c.g as u32 * a) / 255) as u8;
        self.pixels[i + 2] =
            ((self.pixels[i + 2] as u32 * inv + c.b as u32 * a) / 255) as u8;
        self.pixels[i + 3] = 0xFF;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    canvas: &mut Canvas<'_>,
    font: &mut FontCtx,
    text: &str,
    x: f32,
    baseline: f32,
    size: f32,
    bold: bool,
    color: Color,
) {
    let mut pen = x;
    // bold は 1px 右へ二重描画（疑似ボールド——Plan）
    let passes: &[f32] = if bold { &[0.0, 1.0] } else { &[0.0] };
    for c in text.chars() {
        let (metrics, bitmap) = {
            let g = font.glyph(c, size);
            (g.0, g.1.clone())
        };
        for &dx in passes {
            let gx = (pen + dx + metrics.xmin as f32) as i64;
            // fontdue のメトリクスはベースライン基準（ymin は下端の上方向オフセット）
            let gy = (baseline - metrics.height as f32 - metrics.ymin as f32) as i64;
            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let cov = bitmap[row * metrics.width + col];
                    if cov > 0 {
                        canvas.blend(gx + col as i64, gy + row as i64, color, cov);
                    }
                }
            }
        }
        pen += metrics.advance_width;
    }
}

#[cfg(test)]
mod tests {
    /// 画像の無い描画（型を決めるため）。
    const NO_IMAGES: &[imagedec::RgbaImage] = &[];
    use super::*;
    use layout::{BlockBox, TextRun};
    use style::Edges;

    /// hal-host と同じ候補（テスト環境に無ければ skip）
    fn load_font() -> Option<FontCtx> {
        for p in [
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ] {
            if let Ok(data) = std::fs::read(p) {
                if let Ok(f) = FontCtx::new(&data) {
                    return Some(f);
                }
            }
        }
        None
    }

    fn tree_with_block_and_text() -> LayoutTree {
        let mut t = LayoutTree::default();
        t.blocks.push(BlockBox {
            node: 1,
            border_rect: Rect { x: 10.0, y: 10.0, w: 50.0, h: 30.0 },
            background: Some(Color::rgb(0xFF, 0, 0)),
            border_width: Edges { top: 2.0, right: 2.0, bottom: 2.0, left: 2.0 },
            border_color: Color::rgb(0, 0, 0xFF),
        });
        t.runs.push(TextRun {
            text: String::from("あ"),
            x: 15.0,
            baseline: 30.0,
            size: 16.0,
            bold: false,
            color: Color::BLACK,
            link: None,
            rect: Rect { x: 15.0, y: 12.0, w: 16.0, h: 19.2 },
        });
        t.height = 50.0;
        t
    }

    #[test]
    fn display_list_order_background_borders_text() {
        let t = tree_with_block_and_text();
        let dl = build_display_list(&t);
        // 背景 1 + ボーダー 4 + テキスト 1
        assert_eq!(dl.items.len(), 6);
        assert!(matches!(dl.items[0], DisplayItem::Rect { .. }));
        assert!(matches!(dl.items[5], DisplayItem::Text { .. }));
    }

    #[test]
    fn rect_fill_and_white_background() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let t = tree_with_block_and_text();
        let dl = build_display_list(&t);
        let (px, h, truncated) = rasterize(&dl, 100, t.height, &mut font, NO_IMAGES);
        assert_eq!(h, 50);
        assert!(!truncated);
        // (0,0) は白背景
        assert_eq!(&px[0..4], &[0xFF, 0xFF, 0xFF, 0xFF]);
        // (45,15) は背景赤（ボーダー内側・テキスト「あ」と重ならない位置）
        let i = ((15 * 100 + 45) * 4) as usize;
        assert_eq!(&px[i..i + 3], &[0xFF, 0, 0]);
        // (10,10) はボーダー青
        let i = ((10 * 100 + 10) * 4) as usize;
        assert_eq!(&px[i..i + 3], &[0, 0, 0xFF]);
    }

    #[test]
    fn cjk_glyph_rendered_not_tofu() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut t = LayoutTree::default();
        t.runs.push(TextRun {
            text: String::from("永"),
            x: 2.0,
            baseline: 20.0,
            size: 20.0,
            bold: false,
            color: Color::BLACK,
            link: None,
            rect: Rect { x: 2.0, y: 0.0, w: 20.0, h: 24.0 },
        });
        t.height = 30.0;
        let dl = build_display_list(&t);
        let (px, _, _) = rasterize(&dl, 40, t.height, &mut font, NO_IMAGES);
        // 非白ピクセルが十分ある（豆腐の白抜き枠だけなら少ない）
        let dark = px
            .chunks_exact(4)
            .filter(|p| p[0] < 0x80 && p[1] < 0x80 && p[2] < 0x80)
            .count();
        assert!(dark > 20, "dark={dark}");
    }

    #[test]
    fn image_item_between_blocks_and_text_and_blits() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut t = tree_with_block_and_text();
        t.images.push(layout::ImageBox {
            node: 2,
            store: Some(0),
            rect: Rect { x: 60.0, y: 0.0, w: 4.0, h: 4.0 },
            link: None,
        });
        let dl = build_display_list(&t);
        // 背景 1+ボーダー 4 → 画像 → テキスト の順
        assert_eq!(dl.items.len(), 7);
        assert!(matches!(dl.items[5], DisplayItem::Image { .. }));
        assert!(matches!(dl.items[6], DisplayItem::Text { .. }));
        // 2x2（左上=赤・右下=白）を 4x4 に最近傍拡大して blit
        let img = imagedec::RgbaImage {
            width: 2,
            height: 2,
            pixels: alloc::vec![
                255, 0, 0, 255, 0, 255, 0, 255, //
                0, 0, 255, 255, 255, 255, 255, 255,
            ],
        };
        let (px, _, _) = rasterize(&dl, 100, t.height, &mut font, &[img]);
        let at = |x: u32, y: u32| {
            let i = ((y * 100 + x) * 4) as usize;
            (px[i], px[i + 1], px[i + 2])
        };
        assert_eq!(at(60, 0), (255, 0, 0)); // 左上=赤
        assert_eq!(at(63, 0), (0, 255, 0)); // 右上=緑
        assert_eq!(at(60, 3), (0, 0, 255)); // 左下=青
        // 範囲外 store index は無視（panic しない）
        let mut t2 = LayoutTree::default();
        t2.images.push(layout::ImageBox {
            node: 0,
            store: Some(9),
            rect: Rect { x: 0.0, y: 0.0, w: 2.0, h: 2.0 },
            link: None,
        });
        t2.height = 4.0;
        let dl2 = build_display_list(&t2);
        let _ = rasterize(&dl2, 10, t2.height, &mut font, NO_IMAGES);
    }

    #[test]
    fn image_placeholder_box_frame_and_caption() {
        // store=None（未取得）: 下地 Rect + 枠 4 Rect + caption Text の 6 要素
        let mut t = LayoutTree::default();
        t.images.push(layout::ImageBox {
            node: 3,
            store: None,
            rect: Rect { x: 10.0, y: 10.0, w: 100.0, h: 50.0 },
            link: None,
        });
        t.height = 70.0;
        let dl = build_display_list(&t);
        assert_eq!(dl.items.len(), 6, "下地1+枠4+caption1");
        assert!(matches!(dl.items[0], DisplayItem::Rect { .. }));
        // 最後は caption「画像」
        match &dl.items[5] {
            DisplayItem::Text { text, color, .. } => {
                assert_eq!(text, "画像");
                assert_eq!(*color, IMG_CAPTION_FG);
            }
            other => panic!("caption Text を期待: {other:?}"),
        }
    }

    #[test]
    fn tiny_image_placeholder_omits_caption() {
        // 極小箱は caption を省く（下地1+枠4 のみ・size<6）
        let mut t = LayoutTree::default();
        t.images.push(layout::ImageBox {
            node: 3,
            store: None,
            rect: Rect { x: 0.0, y: 0.0, w: 4.0, h: 4.0 },
            link: None,
        });
        t.height = 4.0;
        let dl = build_display_list(&t);
        assert_eq!(dl.items.len(), 5, "下地1+枠4・caption なし");
        assert!(dl
            .items
            .iter()
            .all(|it| matches!(it, DisplayItem::Rect { .. })));
    }

    #[test]
    fn video_placeholder_box_and_marker() {
        // poster 無し: 暗色箱 + 中央マーカーの 2 要素（画像層＝テキストの前）
        let mut t = LayoutTree::default();
        t.videos.push(layout::VideoBox {
            node: 5,
            poster: None,
            rect: Rect { x: 10.0, y: 10.0, w: 100.0, h: 50.0 },
            link: None,
        });
        t.height = 70.0;
        let dl = build_display_list(&t);
        // 箱(Rect) + マーカー(Rect) の 2 要素
        assert_eq!(dl.items.len(), 2);
        assert!(matches!(
            dl.items[0],
            DisplayItem::Rect { color, .. } if color == VIDEO_PLACEHOLDER_BG
        ));
        assert!(matches!(
            dl.items[1],
            DisplayItem::Rect { color, .. } if color == VIDEO_MARKER_FG
        ));

        // poster 有り: 箱 + poster(Image) + マーカー の 3 要素
        let mut t2 = LayoutTree::default();
        t2.videos.push(layout::VideoBox {
            node: 5,
            poster: Some(2),
            rect: Rect { x: 0.0, y: 0.0, w: 40.0, h: 20.0 },
            link: None,
        });
        t2.height = 20.0;
        let dl2 = build_display_list(&t2);
        assert_eq!(dl2.items.len(), 3);
        assert!(matches!(dl2.items[0], DisplayItem::Rect { .. }));
        assert!(matches!(
            dl2.items[1],
            DisplayItem::Image { store: 2, .. }
        ));
        assert!(matches!(dl2.items[2], DisplayItem::Rect { .. }));
    }

    #[test]
    fn video_placeholder_drawn_before_text() {
        // 動画は画像層＝テキストの前（テキストが上に来る）
        let mut t = tree_with_block_and_text();
        t.videos.push(layout::VideoBox {
            node: 9,
            poster: None,
            rect: Rect { x: 60.0, y: 0.0, w: 20.0, h: 10.0 },
            link: None,
        });
        let dl = build_display_list(&t);
        // 背景 1 + ボーダー 4 + 動画(箱+マーカー 2) + テキスト 1 = 8
        assert_eq!(dl.items.len(), 8);
        assert!(matches!(dl.items[7], DisplayItem::Text { .. }));
    }

    #[test]
    fn truncated_flag_on_huge_content() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let dl = DisplayList::default();
        let (_, h, truncated) =
            rasterize(&dl, 10, (MAX_PAGE_HEIGHT_PX as f32) * 2.0, &mut font, NO_IMAGES);
        assert!(truncated);
        assert_eq!(h, MAX_PAGE_HEIGHT_PX);
    }

    #[test]
    fn measurer_and_cache() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let a1 = font.char_advance('a', 16.0, false);
        let a2 = font.char_advance('あ', 16.0, false);
        assert!(a1 > 0.0 && a2 > 0.0);
        // CJK は Latin より広い（プロポーショナル）
        assert!(a2 > a1);
        let m = font.line_metrics(16.0);
        assert!(m.ascent > 0.0 && m.descent > 0.0);
        // キャッシュヒット（同キー再要求で増えない）
        let n = font.cache_len();
        let _ = font.char_advance('a', 16.0, false);
        assert_eq!(font.cache_len(), n);
        // 太字でも同じグリフを引く（ラスタは bold に依らない・T-31）。字幅も同じ
        let b = font.char_advance('a', 16.0, true);
        assert_eq!(font.cache_len(), n, "bold で別の cache を作らない");
        assert_eq!(b, a1);
    }

    /// 帯の描画は、全ページを描いて同じ行を切り出したものと画素単位で一致する（architecture/01 §6）。
    /// 端数の座標の矩形・帯の境目を跨ぐ文字・半透明の画素を持つ画像で、いくつかの y0 を試す。
    #[test]
    fn band_equals_slice_of_full_page() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let mut items = Vec::new();
        for k in 0..12 {
            let y = k as f32 * 13.37;
            items.push(DisplayItem::Rect {
                rect: Rect { x: 3.5, y, w: 40.25, h: 7.6 },
                color: Color::rgb(0x10 * k as u8, 0x80, 0x40),
            });
            items.push(DisplayItem::Text {
                text: String::from("Agあ永"),
                x: 50.0,
                baseline: y + 11.3,
                size: 14.0,
                bold: k % 2 == 0,
                color: Color::rgb(0, 0, 0x90),
            });
        }
        items.push(DisplayItem::Image { rect: Rect { x: 10.0, y: 40.4, w: 30.0, h: 50.3 }, store: 0 });
        let img = imagedec::RgbaImage {
            width: 2,
            height: 2,
            pixels: alloc::vec![255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 9, 9, 9, 255],
        };
        let dl = DisplayList { items };
        let (w, page_h) = (120u32, 170u32);
        let (full, h, _) = rasterize(&dl, w, page_h as f32, &mut font, core::slice::from_ref(&img));
        assert_eq!(h, page_h);
        let row = (w * 4) as usize;
        for (y0, bh) in [(0u32, 170u32), (1, 30), (13, 17), (40, 51), (95, 75), (150, 40), (169, 1)] {
            let band = rasterize_band(&dl, w, y0, bh, &mut font, core::slice::from_ref(&img));
            assert_eq!(band.len(), row * bh as usize);
            let in_page = bh.min(page_h - y0) as usize;
            let want = &full[y0 as usize * row..(y0 as usize + in_page) * row];
            assert!(band[..in_page * row] == *want, "y0={y0} h={bh} で全ページの切り出しと違う");
            assert!(band[in_page * row..].iter().all(|&b| b == 0xFF), "ページの下は白");
        }
    }

    /// 呼び手のバッファへ描く版は、長さが合わなければ描かずに false。合えば Vec 版と同じ。
    #[test]
    fn band_into_checks_length_and_matches_vec_version() {
        let Some(mut font) = load_font() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let t = tree_with_block_and_text();
        let dl = build_display_list(&t);
        let mut short = alloc::vec![7u8; 100 * 20 * 4 - 1];
        assert!(!rasterize_band_into(&dl, 100, 5, 20, &mut font, NO_IMAGES, &mut short));
        assert!(short.iter().all(|&b| b == 7), "長さ違いは触らない");
        let mut out = alloc::vec![7u8; 100 * 20 * 4];
        assert!(rasterize_band_into(&dl, 100, 5, 20, &mut font, NO_IMAGES, &mut out));
        assert_eq!(out, rasterize_band(&dl, 100, 5, 20, &mut font, NO_IMAGES));
    }
}
