//! 文字参照のデコード（architecture/01 §HTML パース契約）。
//!
//! 名前付き（HTML 4.01 の集合・`entity_table.rs`）＋数値参照。`;` 無しの旧形式も WHATWG どおり受ける。
//! 未知の実体は literal のまま残す（寛容）。

use alloc::string::String;

use crate::entity_table::NAMED;

/// テキストの文字参照をデコードする。属性値は [`decode_entities_in_attr`] を使う——
/// `href="?a=1&amp;b=2"` のような属性値にも必ずデコードを適用すること
/// （残すとリンク遷移が壊れる——契約）。
pub fn decode_entities(input: &str) -> String {
    decode(input, false)
}

/// 属性値用。`;` 無しの旧形式は、直後が英数字か `=` なら参照と見なさない（WHATWG）——
/// `href="?a=1&copy=2"` の `&copy` を © に化けさせない（T-23）。
pub fn decode_entities_in_attr(input: &str) -> String {
    decode(input, true)
}

fn decode(input: &str, in_attr: bool) -> String {
    if !input.contains('&') {
        return String::from(input);
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some((c, used)) = decode_at(&input[i + 1..], in_attr) {
                out.push(c);
                i += 1 + used;
                continue;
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

/// `&` の直後 `rest` から参照を 1 つ読む。成功なら（文字, 消費バイト数）。
/// 走査するのは ASCII だけなので、多バイト文字の途中で切れない。
fn decode_at(rest: &str, in_attr: bool) -> Option<(char, usize)> {
    let b = rest.as_bytes();
    if let Some(num) = rest.strip_prefix('#') {
        // 数値参照（`;` は任意——WHATWG。無ければ数字の終わりまで）
        let (digits_at, radix) = match num.as_bytes().first() {
            Some(b'x') | Some(b'X') => (2, 16),
            _ => (1, 10),
        };
        let len = rest[digits_at..].bytes().take_while(|c| (*c as char).is_digit(radix)).count();
        if len == 0 {
            return None;
        }
        let digits = &rest[digits_at..digits_at + len];
        // 桁あふれは飽和させて「範囲外」に倒す（WHATWG: U+FFFD）
        let cp = digits.chars().fold(0u32, |v, c| {
            v.saturating_mul(radix).saturating_add(c.to_digit(radix).unwrap_or(0))
        });
        let mut used = digits_at + len;
        if b.get(used) == Some(&b';') {
            used += 1;
        }
        return Some((numeric_reference(cp), used));
    }
    // 名前付き: 英数字の並び（最長 32）
    let run = b.iter().take(32).take_while(|c| c.is_ascii_alphanumeric()).count();
    if run == 0 {
        return None;
    }
    if b.get(run) == Some(&b';') {
        if let Some((c, _)) = lookup(&rest[..run]) {
            return Some((c, run + 1));
        }
    }
    // `;` 無しの旧形式: 表にある最長の接頭辞（`&notit` → ¬ + `it`——WHATWG）
    for n in (2..=run).rev() {
        if let Some((c, true)) = lookup(&rest[..n]) {
            let next = b.get(n).copied();
            if in_attr && next.is_some_and(|x| x.is_ascii_alphanumeric() || x == b'=') {
                return None;
            }
            return Some((c, n));
        }
    }
    None
}

fn lookup(name: &str) -> Option<(char, bool)> {
    NAMED
        .binary_search_by(|(n, _, _)| n.as_bytes().cmp(name.as_bytes()))
        .ok()
        .map(|i| (NAMED[i].1, NAMED[i].2))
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
