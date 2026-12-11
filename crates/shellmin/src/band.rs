//! ビューポート描画の帯の置き方（両 shell 共通・architecture/01 §6）。
//!
//! shell はページのうち帯（画面の高さの [`BAND_SCREENS`] 倍）だけを画素で持つ。スクロール後の
//! 見える範囲が帯に収まっていれば blit だけ、はみ出したら見える範囲を中央にして帯を描き直す。
//! 座標はすべて物理 px のページ座標。

/// 帯の高さ＝画面の高さの何倍か（上下に 1 画面ずつの余白）。
pub const BAND_SCREENS: u32 = 3;

/// 見える範囲 `[scroll, scroll + view_h)` を中央に置いた帯の `(y0, 高さ)`。ページの上端・下端では
/// 帯をページの内側へ寄せ、帯の高さはページの高さを超えない（どちらも 1 以上）。
pub fn band_around(scroll: u32, view_h: u32, page_h: u32) -> (u32, u32) {
    let page_h = page_h.max(1);
    let h = view_h.saturating_mul(BAND_SCREENS).clamp(1, page_h);
    let y0 = scroll.saturating_sub(view_h).min(page_h - h);
    (y0, h)
}

/// 帯 `(y0, h)` が、見える範囲のうちページの中にある部分を覆うか。
pub fn band_covers(y0: u32, h: u32, scroll: u32, view_h: u32, page_h: u32) -> bool {
    let end = scroll.saturating_add(view_h).min(page_h);
    let start = scroll.min(end);
    y0 <= start && end <= y0.saturating_add(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn band_centers_on_view_and_stays_inside_page() {
        assert_eq!(band_around(0, 100, 10_000), (0, 300), "上端では寄せる");
        assert_eq!(band_around(500, 100, 10_000), (400, 300), "見える範囲の上に 1 画面");
        assert_eq!(band_around(9_900, 100, 10_000), (9_700, 300), "下端では寄せる");
        assert_eq!(band_around(0, 100, 150), (0, 150), "短いページは全体");
        assert_eq!(band_around(0, 0, 0), (0, 1));
    }

    /// 置いた帯は必ず見える範囲を覆い、少しスクロールしても覆い続ける（描き直しが続かない）。
    #[test]
    fn placed_band_covers_view_with_margin() {
        for page_h in [50u32, 299, 300, 10_000] {
            for scroll in (0..page_h).step_by(37) {
                let (y0, h) = band_around(scroll, 100, page_h);
                assert!(band_covers(y0, h, scroll, 100, page_h), "page={page_h} scroll={scroll}");
                assert!(y0 + h <= page_h.max(1));
            }
        }
        let (y0, h) = band_around(5_000, 100, 10_000);
        assert!(band_covers(y0, h, 5_099, 100, 10_000));
        assert!(band_covers(y0, h, 4_901, 100, 10_000));
        assert!(!band_covers(y0, h, 5_101, 100, 10_000), "1 画面を超えたら描き直す");
    }
}
