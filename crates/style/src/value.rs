//! 値のパース（色・長さ・shorthand）と宣言の適用。

use alloc::vec::Vec;

use crate::{ComputedStyle, Display, Edges, Width};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 0xFF }
    }
}

/// font-size のみ先行適用（em 解決の基準づくり。親 font-size 基準）
pub fn apply_font_size(value: &str, parent_px: f32, style: &mut ComputedStyle) {
    let v = value.trim();
    if v.eq_ignore_ascii_case("inherit") {
        style.font_size = parent_px;
    } else if let Some(px) = parse_length(v, parent_px) {
        // 0 は有効（文字を描かない）。負値は不正な宣言として捨てる（CSS 2.1 §15.7）
        if px >= 0.0 {
            style.font_size = px;
        }
    } else if let Some(pct) = v.strip_suffix('%') {
        if let Ok(p) = pct.trim().parse::<f32>() {
            style.font_size = parent_px * p / 100.0;
        }
    }
}

/// 宣言 1 つを適用（font-size は apply_font_size 済みのため無視）
pub fn apply_declaration(name: &str, value: &str, style: &mut ComputedStyle) {
    let em = style.font_size; // box 系の em は自要素基準
    match name {
        "display" => {
            style.display = match value {
                "inline" => Display::Inline,
                "none" => Display::None,
                // 未知の display（flex 等）は block に fallback（Plan）
                _ => Display::Block,
            };
        }
        "color" => {
            if let Some(c) = parse_color(value) {
                style.color = c;
            }
        }
        "background-color" | "background" => {
            // shorthand は色トークンのみ抽出
            for tok in value.split_whitespace() {
                if let Some(c) = parse_color(tok) {
                    style.background = if c.a == 0 { None } else { Some(c) };
                    break;
                }
            }
        }
        "font-size" => {} // 先行適用済み
        "font-weight" => match value.to_ascii_lowercase().as_str() {
            "bold" | "bolder" | "600" | "700" | "800" | "900" => style.bold = true,
            "normal" | "lighter" | "100" | "200" | "300" | "400" | "500" => style.bold = false,
            _ => {} // 不正な値は無視（前の宣言を残す）
        },
        "width" => {
            if let Some(pct) = value.strip_suffix('%') {
                if let Ok(p) = pct.trim().parse::<f32>() {
                    style.width = Width::Percent(p);
                }
            } else if value == "auto" {
                style.width = Width::Auto;
            } else if let Some(px) = parse_length(value, em) {
                style.width = Width::Px(px.max(0.0));
            }
        }
        "margin" => apply_box_shorthand(value, em, &mut style.margin),
        "margin-top" => apply_side(value, em, &mut style.margin.top),
        "margin-right" => apply_side(value, em, &mut style.margin.right),
        "margin-bottom" => apply_side(value, em, &mut style.margin.bottom),
        "margin-left" => apply_side(value, em, &mut style.margin.left),
        "padding" => apply_box_shorthand(value, em, &mut style.padding),
        "padding-top" => apply_side(value, em, &mut style.padding.top),
        "padding-right" => apply_side(value, em, &mut style.padding.right),
        "padding-bottom" => apply_side(value, em, &mut style.padding.bottom),
        "padding-left" => apply_side(value, em, &mut style.padding.left),
        "border" => {
            // "1px solid red" — 長さと色を抽出（style キーワードは無視）
            for tok in value.split_whitespace() {
                if let Some(px) = parse_length(tok, em) {
                    let w = px.max(0.0);
                    style.border_width =
                        Edges { top: w, right: w, bottom: w, left: w };
                } else if let Some(c) = parse_color(tok) {
                    style.border_color = c;
                }
            }
        }
        "border-collapse" => {
            // collapse のみ true・それ以外（separate/初期値）は false（roadmap/17）
            style.border_collapse = value.trim() == "collapse";
        }
        "border-width" => apply_box_shorthand(value, em, &mut style.border_width),
        "border-color" => {
            if let Some(c) = parse_color(value) {
                style.border_color = c;
            }
        }
        _ => {} // 未対応プロパティは無視（寛容）
    }
}

fn apply_side(value: &str, em: f32, side: &mut f32) {
    // auto は 0 扱い（中央寄せ非対応——Plan）
    if value == "auto" {
        *side = 0.0;
        return;
    }
    if let Some(px) = parse_length(value, em) {
        *side = px;
    }
}

/// 1〜4 値の shorthand 展開（CSS 標準の順序）
fn apply_box_shorthand(value: &str, em: f32, edges: &mut Edges) {
    let vals: Vec<f32> = value
        .split_whitespace()
        .map(|t| {
            if t == "auto" {
                Some(0.0)
            } else {
                parse_length(t, em)
            }
        })
        .collect::<Option<Vec<f32>>>()
        .unwrap_or_default();
    match vals.len() {
        1 => *edges = Edges { top: vals[0], right: vals[0], bottom: vals[0], left: vals[0] },
        2 => *edges = Edges { top: vals[0], right: vals[1], bottom: vals[0], left: vals[1] },
        3 => *edges = Edges { top: vals[0], right: vals[1], bottom: vals[2], left: vals[1] },
        4 => *edges = Edges { top: vals[0], right: vals[1], bottom: vals[2], left: vals[3] },
        _ => {}
    }
}

/// 長さ（CSS 2.1 §4.3.2）を px へ。単位は px・em・ex・in・cm・mm・pt・pc と単位なしの 0
/// （% は呼び手が個別処理）。ex は字形の x 高さを測らず 0.5em とする（§4.3.2 が許す近似）。
/// 数値は `[+-]?` の後に数字と小数点だけ（指数表記・`inf`・`NaN` は CSS 2.1 に無いので受けない。
/// Rust の `f32::parse` はそれらを受けるので、前もって弾く）。T-20（WPT css/CSS2 の
/// font-size-001〜102 は pt・pc・in などの 0 と負値を使う）。
/// CSS の数（`[+-]?` 数字と小数点 1 つまで）。それ以外の字があれば None。
fn parse_number(num: &str) -> Option<f32> {
    let digits = num.strip_prefix(['+', '-']).unwrap_or(num);
    if digits.is_empty()
        || digits == "."
        || digits.matches('.').count() > 1
        || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return None;
    }
    num.parse().ok()
}

fn parse_length(value: &str, em: f32) -> Option<f32> {
    let v = value.trim();
    let split = v
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && (c == '+' || c == '-'))))
        .map_or(v.len(), |(i, _)| i);
    let (num, unit) = v.split_at(split);
    let n = parse_number(num)?;
    let px_per_in = 96.0;
    let factor = match unit.to_ascii_lowercase().as_str() {
        "" if n == 0.0 => 0.0,
        "px" => 1.0,
        "em" => em,
        "ex" => em * 0.5,
        "in" => px_per_in,
        "cm" => px_per_in / 2.54,
        "mm" => px_per_in / 25.4,
        "pt" => px_per_in / 72.0,
        "pc" => px_per_in / 6.0,
        _ => return None,
    };
    Some(n * factor)
}

/// 色文字列（`#rgb`/`#rrggbb`/名前）→ Color。presentational 属性
/// `bgcolor` の解釈（layout の table）でも使う公開入口（architecture/01）。
pub fn parse_color(value: &str) -> Option<Color> {
    let v = value.trim();
    if let Some(hex) = v.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = v.to_ascii_lowercase();
    if let Some(inner) = lower.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        return parse_rgb_args(inner);
    }
    named_color(&lower)
}

/// `rgb()` の中身。3 つとも整数（0〜255 に丸める）か、3 つとも百分率（0〜100% に丸める）
/// （CSS2.1 §4.3.6）。混在・個数違いは None。
fn parse_rgb_args(inner: &str) -> Option<Color> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let pct = parts[0].ends_with('%');
    let mut ch = [0u8; 3];
    for (out, p) in ch.iter_mut().zip(&parts) {
        if p.ends_with('%') != pct {
            return None;
        }
        *out = if pct {
            let n = parse_number(p.strip_suffix('%')?)?;
            (n.clamp(0.0, 100.0) * 255.0 / 100.0 + 0.5) as u8
        } else {
            let (neg, digits) = match p.as_bytes().first()? {
                b'-' => (true, &p[1..]),
                b'+' => (false, &p[1..]),
                _ => (false, *p),
            };
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if neg { 0 } else { digits.parse::<u32>().map_or(255, |n| n.min(255) as u8) }
        };
    }
    Some(Color::rgb(ch[0], ch[1], ch[2]))
}

/// `#` の直後から。`# ff0000` のように空白を挟んだものは受けない（CSS の hash は 1 トークン）。
fn parse_hex(h: &str) -> Option<Color> {
    // マルチバイト文字での byte slice panic を防ぐ（`#あ` 等の敵対的入力。
    // ASCII 保証で len()==文字数となりスライス境界が安全——DEVELOPMENT §4.1）
    if !h.is_ascii() {
        return None;
    }
    match h.len() {
        3 => {
            let r = u8::from_str_radix(&h[0..1], 16).ok()?;
            let g = u8::from_str_radix(&h[1..2], 16).ok()?;
            let b = u8::from_str_radix(&h[2..3], 16).ok()?;
            Some(Color::rgb(r * 17, g * 17, b * 17))
        }
        6 => {
            let r = u8::from_str_radix(&h[0..2], 16).ok()?;
            let g = u8::from_str_radix(&h[2..4], 16).ok()?;
            let b = u8::from_str_radix(&h[4..6], 16).ok()?;
            Some(Color::rgb(r, g, b))
        }
        _ => None,
    }
}

fn named_color(name: &str) -> Option<Color> {
    let c = match name {
        "black" => Color::rgb(0, 0, 0),
        "white" => Color::rgb(0xFF, 0xFF, 0xFF),
        "red" => Color::rgb(0xFF, 0, 0),
        "green" => Color::rgb(0, 0x80, 0),
        "lime" => Color::rgb(0, 0xFF, 0),
        "blue" => Color::rgb(0, 0, 0xFF),
        "yellow" => Color::rgb(0xFF, 0xFF, 0),
        "orange" => Color::rgb(0xFF, 0xA5, 0),
        "purple" => Color::rgb(0x80, 0, 0x80),
        "fuchsia" | "magenta" => Color::rgb(0xFF, 0, 0xFF),
        "aqua" | "cyan" => Color::rgb(0, 0xFF, 0xFF),
        "gray" | "grey" => Color::rgb(0x80, 0x80, 0x80),
        "silver" => Color::rgb(0xC0, 0xC0, 0xC0),
        "maroon" => Color::rgb(0x80, 0, 0),
        "olive" => Color::rgb(0x80, 0x80, 0),
        "navy" => Color::rgb(0, 0, 0x80),
        "teal" => Color::rgb(0, 0x80, 0x80),
        "transparent" => Color { r: 0, g: 0, b: 0, a: 0 },
        _ => return None,
    };
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_color_hex_and_named() {
        assert_eq!(parse_color("#fff"), Some(Color::rgb(0xFF, 0xFF, 0xFF)));
        assert_eq!(parse_color("#334488"), Some(Color::rgb(0x33, 0x44, 0x88)));
        assert_eq!(parse_color("red"), Some(Color::rgb(0xFF, 0, 0)));
        assert_eq!(parse_color("nosuch"), None);
        assert_eq!(parse_color("# ff0000"), None, "# と桁の間に空白は置けない");
    }

    /// rgb() は整数（0〜255 に丸める）か百分率（0〜100%）。混在は無効（CSS2.1 §4.3.6）。
    #[test]
    fn rgb_integers_percentages_and_clamping() {
        assert_eq!(parse_color("rgb(0%\n , 50%, 0%\n)"), Some(Color::rgb(0, 128, 0)));
        assert_eq!(parse_color("RGB(-500, 128, -1)"), Some(Color::rgb(0, 128, 0)));
        assert_eq!(parse_color("rgb(300, +1, 255)"), Some(Color::rgb(255, 1, 255)));
        assert_eq!(parse_color("rgb(150%, -5%, 100%)"), Some(Color::rgb(255, 0, 255)));
        assert_eq!(parse_color("rgb(0, 50%, 0)"), None);
        assert_eq!(parse_color("rgb(0, 1.5, 0)"), None);
        assert_eq!(parse_color("rgb(0, 0)"), None);
    }

    #[test]
    fn font_weight_invalid_value_keeps_previous() {
        let mut s = ComputedStyle::initial();
        apply_declaration("font-weight", "bold", &mut s);
        apply_declaration("font-weight", "heavy", &mut s);
        assert!(s.bold);
        apply_declaration("font-weight", "Normal", &mut s);
        assert!(!s.bold);
    }

    #[test]
    fn length_units_and_number_syntax() {
        let em = 16.0;
        assert_eq!(parse_length("12px", em), Some(12.0));
        assert_eq!(parse_length("2em", em), Some(32.0));
        assert_eq!(parse_length("2ex", em), Some(16.0));
        assert_eq!(parse_length("1in", em), Some(96.0));
        assert_eq!(parse_length("72pt", em), Some(96.0));
        assert_eq!(parse_length("1pc", em), Some(16.0));
        assert!((parse_length("2.54cm", em).unwrap() - 96.0).abs() < 1e-3);
        assert!((parse_length("25.4mm", em).unwrap() - 96.0).abs() < 1e-3);
        for z in ["0", "+0", "-0", "0px", "-0pt", "+0em", "0.0in"] {
            assert_eq!(parse_length(z, em), Some(0.0), "{z}");
        }
        assert_eq!(parse_length("-1px", em), Some(-1.0));
        assert_eq!(parse_length(".5em", em), Some(8.0));
        for bad in ["1", "px", "1e3px", "infpx", "NaNpx", "1..2px", "1 px", "12qq", "."] {
            assert_eq!(parse_length(bad, em), None, "{bad}");
        }
    }

    #[test]
    fn font_size_zero_is_valid_negative_is_ignored() {
        let mut st = ComputedStyle::initial();
        apply_font_size("0", 16.0, &mut st);
        assert_eq!(st.font_size, 0.0);
        let mut st = ComputedStyle::initial();
        let before = st.font_size;
        apply_font_size("-1px", 16.0, &mut st);
        assert_eq!(st.font_size, before, "負値は捨てる");
        apply_font_size("12pt", 16.0, &mut st);
        assert_eq!(st.font_size, 16.0);
    }

    #[test]
    fn parse_color_multibyte_no_panic() {
        // マルチバイト入力で panic しない（byte slice 境界バグの回帰）
        assert_eq!(parse_color("#あ"), None); // 3 バイト・len()==3
        assert_eq!(parse_color("#ああ"), None); // 6 バイト・len()==6
        assert_eq!(parse_color("あいう"), None);
        assert_eq!(parse_color("#gg"), None);
    }
}
