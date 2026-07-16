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
        let cp = if let Some(hex) =
            num.strip_prefix('x').or_else(|| num.strip_prefix('X'))
        {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        // 不正コードポイントは U+FFFD（panic しない——契約）
        return Some(char::from_u32(cp).unwrap_or('\u{FFFD}'));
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
