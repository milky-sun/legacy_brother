//! imagedec — 画像バイト列 → RGBA8 の正規化デコード。
//!
//! 契約の正準（実装中の設計 doc）: docs/design/architecture/01_engine_pipeline.md。
//! デコードは vetted 純 Rust（zune-jpeg/zune-png・no_std）へ委譲し、
//! 本クレートは「magic bytes 判別＋RGBA8 への詰め替え＋寸法ガード」のみ担う。
//!
//! - 形式判別は Content-Type でなく magic bytes（サーバ誤設定に強い）
//! - 失敗はすべて None（panic しない——寛容回復。呼び手が alt fallback）

#![cfg_attr(not(test), no_std)]
// `as_chunks` は Rust 1.88 で入った API。言語機能・新しい std API への依存を増やさない方針
// （移植性最上位・hal-android の trait upcasting 回避と同じ判断）で `chunks_exact` を保つ（T-07）。
#![allow(clippy::chunks_exact_to_as_chunks)]

extern crate alloc;

use alloc::vec::Vec;

use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_core::result::DecodingResult;

/// デコード寸法の上限（片辺 px）。メモリ・DoS ガード
/// （architecture/01 §取得とガード。4096×4096 RGBA = 64MiB が単画像の最大）
pub const MAX_IMAGE_DIM: usize = 4096;

/// デコード済み RGBA8 画像（width×height×4 バイト）
#[derive(Debug, Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// デコード済み RGBA の総バイト数（ページ総量ガードの計量用）
    pub fn byte_len(&self) -> usize {
        self.pixels.len()
    }
}

/// magic bytes で判別して RGBA8 へデコード。非対応形式・破損・
/// 寸法超過はすべて None。
pub fn decode(data: &[u8]) -> Option<RgbaImage> {
    const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if data.starts_with(&PNG_SIG) {
        decode_png(data)
    } else if data.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(data)
    } else {
        None
    }
}

fn guard_options() -> DecoderOptions {
    DecoderOptions::default()
        .set_max_width(MAX_IMAGE_DIM)
        .set_max_height(MAX_IMAGE_DIM)
}

fn decode_png(data: &[u8]) -> Option<RgbaImage> {
    // 16bit は 8bit へ切り詰め（decode が常に U8 を返す——実ソース確認済み）
    let opts = guard_options().png_set_strip_to_8bit(true);
    let mut dec = zune_png::PngDecoder::new_with_options(data, opts);
    let result = dec.decode().ok()?;
    let DecodingResult::U8(px) = result else {
        return None;
    };
    let (w, h) = dec.get_dimensions()?;
    let cs = dec.get_colorspace()?;
    to_rgba(px, w, h, cs)
}

fn decode_jpeg(data: &[u8]) -> Option<RgbaImage> {
    // 出力色空間を RGBA に指定（グレースケール JPEG も RGBA で返る）
    let opts = guard_options().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(data, opts);
    let px = dec.decode().ok()?;
    let (w, h) = dec.dimensions()?;
    to_rgba(px, w, h, ColorSpace::RGBA)
}

/// デコーダ出力（Luma/LumaA/RGB/RGBA）を RGBA8 に詰め替える。
/// 長さ不整合は None（スライス panic を作らない）。
fn to_rgba(px: Vec<u8>, w: usize, h: usize, cs: ColorSpace) -> Option<RgbaImage> {
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return None;
    }
    let n = w.checked_mul(h)?;
    let out = match cs {
        ColorSpace::RGBA => {
            if px.len() != n.checked_mul(4)? {
                return None;
            }
            px
        }
        ColorSpace::RGB => {
            if px.len() != n.checked_mul(3)? {
                return None;
            }
            let mut out = Vec::with_capacity(n * 4);
            for c in px.chunks_exact(3) {
                out.extend_from_slice(&[c[0], c[1], c[2], 0xFF]);
            }
            out
        }
        ColorSpace::Luma => {
            if px.len() != n {
                return None;
            }
            let mut out = Vec::with_capacity(n * 4);
            for &g in &px {
                out.extend_from_slice(&[g, g, g, 0xFF]);
            }
            out
        }
        ColorSpace::LumaA => {
            if px.len() != n.checked_mul(2)? {
                return None;
            }
            let mut out = Vec::with_capacity(n * 4);
            for c in px.chunks_exact(2) {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        _ => return None,
    };
    Some(RgbaImage {
        width: w as u32,
        height: h as u32,
        pixels: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_2X2: &[u8] = include_bytes!("../testdata/rgba_2x2.png");
    const JPG_2X2: &[u8] = include_bytes!("../testdata/gray_2x2.jpg");

    #[test]
    fn png_2x2_decodes_to_rgba() {
        let img = decode(PNG_2X2).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(img.pixels.len(), 16);
        // 左上=赤・右下=白（フィクスチャ生成時の配置）
        assert_eq!(&img.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&img.pixels[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn jpeg_2x2_decodes_with_rgba_out() {
        let img = decode(JPG_2X2).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        // JPEG は非可逆——長さと不透明 α のみ検証
        assert_eq!(img.pixels.len(), 16);
        assert!(img.pixels.chunks_exact(4).all(|p| p[3] == 0xFF));
    }

    #[test]
    fn garbage_and_truncated_return_none() {
        assert!(decode(b"not an image at all").is_none());
        assert!(decode(&[]).is_none());
        // 正しいシグネチャ＋壊れた中身（panic しない）
        assert!(decode(&PNG_2X2[..20]).is_none());
        assert!(decode(&JPG_2X2[..8]).is_none());
    }

    #[test]
    fn unsupported_format_none() {
        // GIF ヘッダ
        assert!(decode(b"GIF89a\x01\x00\x01\x00").is_none());
    }
}
