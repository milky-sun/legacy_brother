//! 文字参照のデコード（architecture/01 §HTML パース契約）。
//!
//! 名前付き最小セット（amp/lt/gt/quot/apos/nbsp）＋数値参照。
//! 未知の実体は literal のまま残す（寛容）。

use alloc::string::String;

/// テキスト・属性値の文字参照をデコードする。
/// `href="?a=1&amp;b=2"` のような属性値にも必ず適用すること
/// （残すとリンク遷移が壊れる——契約）。
pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return String::from(input);
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            // ';' を近傍（最大 32 byte）で探す。'&' も ';' も ASCII
            // なので途中に多バイト文字があってもスライス境界は安全。
            let window_end = (i + 32).min(bytes.len());
            let semi = bytes[i + 1..window_end]
                .iter()
                .position(|&b| b == b';');
            if let Some(off) = semi {
                if let Some(c) = decode_one(&input[i + 1..i + 1 + off]) {
                    out.push(c);
                    i += off + 2;
                    continue;
                }
            }
            out.push('&');
            i += 1;
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b'&' {
                i += 1;
            }
            out.push_str(&input[start..i]);
        }
    }
    out
}

fn decode_one(entity: &str) -> Option<char> {
    if let Some(num) = entity.strip_prefix('#') {
        let (digits, radix) = match num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            Some(hex) => (hex, 16),
            None => (num, 10),
        };
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
            return None; // 数字が無い・混じり物は参照でない（literal のまま）
        }
        // 桁あふれは飽和させて「範囲外」に倒す（WHATWG: U+FFFD）
        let cp = digits.chars().fold(0u32, |v, c| {
            v.saturating_mul(radix).saturating_add(c.to_digit(radix).unwrap_or(0))
        });
        return Some(numeric_reference(cp));
    }
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{A0}'),
        _ => None,
    }
}

/// 数値文字参照の値の補正（WHATWG「numeric character reference end state」）。
/// 0・サロゲート・U+10FFFF 超は U+FFFD。0x80–0x9F は windows-1252 として読み替える——
/// 古いページ（Word 由来）が `&#146;`（’）・`&#150;`（–）と書くため（T-16）。
fn numeric_reference(cp: u32) -> char {
    const C1: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022,
        0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    let cp = match cp {
        0x80..=0x9F => C1[(cp - 0x80) as usize],
        0 => 0xFFFD,
        _ => cp,
    };
    char::from_u32(cp).unwrap_or('\u{FFFD}') // サロゲート・範囲外（panic しない——契約）
}
