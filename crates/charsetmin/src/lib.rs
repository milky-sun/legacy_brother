//! charsetmin — 入力バイト列の charset 検出と Shift_JIS/EUC-JP→UTF-8 デコード。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md（closure: charset-decode）。
//!
//! - 検出: BOM(UTF-8) → HTTP `Content-Type` の charset → 先頭 1024B の `<meta>`
//!   prescan → UTF-8 fallback（WHATWG encoding sniffing のサブセット）。
//! - デコード: Shift_JIS(CP932)・EUC-JP は単一の index-jis0208 表（jis0208.rs・
//!   NEC/IBM 拡張を pointer 空間に内包）を共有。半角カナ/ASCII は算術。UTF-8 は lossy。
//!   **UTF-16 は BOM 付きのみ対応**（LE/BE・サロゲートペア）。
//! - スコープ外（architecture/01 §2）: ISO-2022-JP・中韓レガシー・JIS X 0212
//!   （EUC-JP の 0x8F 前置）・宣言なしの統計的自動判定・**BOM 無し UTF-16**・UTF-32。
//!   いずれも panic せず fallback。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

mod jis0208;
use jis0208::JIS0208;

/// 検出・デコードの対象エンコーディング（architecture/01 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// Shift_JIS を CP932(Windows-31J) として解釈（web 慣行）
    ShiftJis,
    EucJp,
    /// UTF-16 リトルエンディアン（BOM 付きのみ検出・architecture/01 §2）
    Utf16Le,
    /// UTF-16 ビッグエンディアン
    Utf16Be,
}

/// 入力バイト列と（あれば）HTTP `Content-Type` から charset を検出する。
/// 優先順: BOM(UTF-8) → Content-Type → `<meta>` prescan(先頭 1024B) → UTF-8。
pub fn detect(bytes: &[u8], content_type: Option<&str>) -> Encoding {
    // 1. BOM 検出（最優先）。UTF-16 は BOM 付きのみ対応（裸 utf-16 ラベルは header/meta とも
    //    UTF-8 に倒す＝BOM 必須。真の UTF-16 文書の <meta> は prescan に当たらず、
    //    当たるのは UTF-8 実体ゆえ UTF-16 デコードは退行になる）。
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::Utf8;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Encoding::Utf16Le; // UTF-32LE は非対応ゆえ FF FE は UTF-16LE 確定
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Encoding::Utf16Be;
    }
    // 2. HTTP Content-Type の charset=
    if let Some(ct) = content_type {
        if let Some(enc) = find_charset(ct.as_bytes()) {
            return enc;
        }
    }
    // 3. <meta> prescan（先頭 1024B）
    if let Some(enc) = prescan_meta(bytes) {
        return enc;
    }
    // 4. fallback
    Encoding::Utf8
}

/// 指定エンコーディングでバイト列を UTF-8 `String` へデコードする（lossy）。
pub fn decode(bytes: &[u8], enc: Encoding) -> String {
    match enc {
        Encoding::Utf8 => decode_utf8(bytes),
        Encoding::ShiftJis => decode_shift_jis(bytes),
        Encoding::EucJp => decode_euc_jp(bytes),
        Encoding::Utf16Le => decode_utf16(bytes, true),
        Encoding::Utf16Be => decode_utf16(bytes, false),
    }
}

/// 検出＋デコードの合成入口。engine/html から呼ぶ（architecture/01 §2）。
pub fn decode_document(bytes: &[u8], content_type: Option<&str>) -> String {
    decode(bytes, detect(bytes, content_type))
}

// --- 検出の下請け ---

/// バイト列中の `charset` トークンを見つけて Encoding を返す。
/// Content-Type 値・`<meta>` タグ内容の両方に使う（`charset=<label>` を拾う）。
fn find_charset(hay: &[u8]) -> Option<Encoding> {
    let pos = find_ignore_case(hay, b"charset")?;
    let mut k = pos + 7;
    while k < hay.len() && (hay[k] == b' ' || hay[k] == b'\t') {
        k += 1;
    }
    if k >= hay.len() || hay[k] != b'=' {
        return None;
    }
    k += 1;
    while k < hay.len() && (hay[k] == b' ' || hay[k] == b'\t') {
        k += 1;
    }
    let quote = if k < hay.len() && (hay[k] == b'"' || hay[k] == b'\'') {
        let q = hay[k];
        k += 1;
        q
    } else {
        0
    };
    let start = k;
    while k < hay.len() {
        let c = hay[k];
        if quote != 0 {
            if c == quote {
                break;
            }
        } else if matches!(c, b' ' | b'\t' | b';' | b'/' | b'>' | b'"' | b'\'') {
            // 引用符無し値の終端。`content="...; charset=euc-jp"` のように
            // 外側引用符に囲まれた charset 値でも、閉じ引用符で正しく切る。
            break;
        }
        k += 1;
    }
    label_to_encoding(&hay[start..k])
}

/// WHATWG Encoding Standard のラベル別名を吸収する（大小・前後空白無視）。
fn label_to_encoding(label: &[u8]) -> Option<Encoding> {
    let l = trim_ascii(label);
    // label は WHATWG Encoding の表（encodings.json）全件＋慣行の別名（cp932・eucjp は WHATWG に無いが
    // 実在のページが書くので受ける——未知 label の fallback は UTF-8 で、SJIS 文書が化けるより良い）。
    let any = |names: &[&[u8]]| names.iter().any(|n| eq_ignore_case(l, n));
    if any(&[b"utf-8", b"utf8", b"unicode-1-1-utf-8", b"unicode11utf8", b"unicode20utf8", b"x-unicode20utf8"]) {
        Some(Encoding::Utf8)
    } else if any(&[
        b"shift_jis", b"shift-jis", b"sjis", b"x-sjis", b"windows-31j", b"ms932", b"csshiftjis",
        b"ms_kanji", b"cp932",
    ]) {
        Some(Encoding::ShiftJis)
    } else if any(&[b"euc-jp", b"x-euc-jp", b"cseucpkdfmtjapanese", b"eucjp"]) {
        Some(Encoding::EucJp)
    } else {
        None
    }
}

/// 先頭 1024 バイトを走査し `<meta>` の charset を探す（architecture/01 §2）。
/// 区切り ASCII 記号は全て <0x40 で SJIS trail(0x40–0xFC)/EUC(0x8E/0x8F/0xA1–0xFE)
/// と非衝突のため、生バイト走査でも多バイト 2 バイト目が区切りに化けない。
fn prescan_meta(bytes: &[u8]) -> Option<Encoding> {
    let end = bytes.len().min(1024);
    let win = &bytes[..end];
    let mut i = 0;
    while i < win.len() {
        if win[i] != b'<' {
            i += 1;
            continue;
        }
        // コメントはスキップ
        if win[i..].starts_with(b"<!--") {
            let mut j = i + 4;
            while j + 3 <= win.len() && &win[j..j + 3] != b"-->" {
                j += 1;
            }
            i = j + 3;
            continue;
        }
        // <meta（直後が空白/ / / >）
        if starts_with_ignore_case(&win[i..], b"<meta") {
            let after = i + 5;
            let ok = after < win.len()
                && matches!(win[after], b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>');
            if ok {
                let mut j = after;
                while j < win.len() && win[j] != b'>' {
                    j += 1;
                }
                if let Some(enc) = find_charset(&win[after..j.min(win.len())]) {
                    return Some(enc);
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    None
}

// --- デコーダ（WHATWG Encoding Standard に準拠。JIS X 0212 のみ非対応） ---

fn decode_utf8(bytes: &[u8]) -> String {
    // 先頭 UTF-8 BOM は落とす
    let b = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        bytes
    };
    String::from_utf8_lossy(b).into_owned()
}

/// UTF-16（LE/BE）→ UTF-8。BOM 付きなら先頭 1 個を落とす。サロゲートペアを結合し、
/// 孤立サロゲート・奇数バイト余りは U+FFFD（panic せず継続）。architecture/01 §2。
fn decode_utf16(bytes: &[u8], le: bool) -> String {
    let bom: &[u8] = if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] };
    let b = if bytes.starts_with(bom) { &bytes[2..] } else { bytes };
    let mut out = String::with_capacity(b.len() / 2);
    let mut i = 0;
    let mut high: Option<u32> = None; // 直前の high surrogate（low 待ち）
    while i + 1 < b.len() {
        let u = if le {
            u16::from_le_bytes([b[i], b[i + 1]])
        } else {
            u16::from_be_bytes([b[i], b[i + 1]])
        } as u32;
        i += 2;
        if let Some(h) = high.take() {
            if (0xDC00..=0xDFFF).contains(&u) {
                // high+low のペアを結合
                let c = 0x10000 + ((h - 0xD800) << 10) + (u - 0xDC00);
                out.push(char::from_u32(c).unwrap_or('\u{FFFD}'));
                continue;
            }
            // 孤立 high。FFFD を出し、u は消費せず下で通常処理する（捨てない）。
            out.push('\u{FFFD}');
        }
        if (0xD800..=0xDBFF).contains(&u) {
            high = Some(u); // high surrogate: 次 unit を待つ
        } else if (0xDC00..=0xDFFF).contains(&u) {
            out.push('\u{FFFD}'); // 孤立 low
        } else {
            out.push(char::from_u32(u).unwrap_or('\u{FFFD}'));
        }
    }
    if high.is_some() {
        out.push('\u{FFFD}'); // 末尾の孤立 high
    }
    if i < b.len() {
        out.push('\u{FFFD}'); // 奇数バイト余り
    }
    out
}

fn decode_shift_jis(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b <= 0x80 {
            // ASCII および 0x80（WHATWG: そのままのコードポイント）
            out.push(b as char);
        } else if (0xA1..=0xDF).contains(&b) {
            // 半角カナ
            out.push(halfwidth_kana(b));
        } else if (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b) {
            // 2 バイト lead
            if i >= bytes.len() {
                out.push('\u{FFFD}'); // 末尾で trail 欠落
                break;
            }
            let t = bytes[i];
            if (0x40..=0x7E).contains(&t) || (0x80..=0xFC).contains(&t) {
                let lead_off = if b < 0xA0 { 0x81 } else { 0xC1 };
                let trail_off = if t < 0x7F { 0x40 } else { 0x41 };
                let ptr = (b as usize - lead_off) * 188 + (t as usize - trail_off);
                let c = jis_pointer_to_char(ptr, true);
                if c != '\u{FFFD}' {
                    i += 1;
                    out.push(c);
                    continue;
                }
            }
            // 不正 trail・未定義 pointer: FFFD。trail が ASCII なら消費せず次で再処理
            // （WHATWG prepend——本文の英字を落とさない）、非 ASCII なら消費する。
            if t >= 0x80 {
                i += 1;
            }
            out.push('\u{FFFD}');
        } else {
            // 0xA0, 0xFD–0xFF
            out.push('\u{FFFD}');
        }
    }
    out
}

fn decode_euc_jp(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b <= 0x7F {
            out.push(b as char);
        } else if b == 0x8E {
            // 半角カナ（0x8E 前置）
            if i < bytes.len() && (0xA1..=0xDF).contains(&bytes[i]) {
                out.push(halfwidth_kana(bytes[i]));
                i += 1;
            } else {
                skip_non_ascii_trail(bytes, &mut i);
                out.push('\u{FFFD}');
            }
        } else if b == 0x8F {
            // JIS X 0212（補助漢字）はスコープ外（architecture/01 §5）。
            // FFFD を 1 つ出し、後続の trail 域バイトを最大 2 つ読み飛ばして再同期。
            out.push('\u{FFFD}');
            let mut consumed = 0;
            while consumed < 2 && i < bytes.len() && (0xA1..=0xFE).contains(&bytes[i]) {
                i += 1;
                consumed += 1;
            }
        } else if (0xA1..=0xFE).contains(&b) {
            if i < bytes.len() && (0xA1..=0xFE).contains(&bytes[i]) {
                let ptr = (b as usize - 0xA1) * 94 + (bytes[i] as usize - 0xA1);
                let c = jis_pointer_to_char(ptr, false);
                if c != '\u{FFFD}' {
                    i += 1;
                    out.push(c);
                    continue;
                }
            }
            skip_non_ascii_trail(bytes, &mut i);
            out.push('\u{FFFD}');
        } else {
            // 0x80–0x8D, 0x90–0xA0, 0xFF
            out.push('\u{FFFD}');
        }
    }
    out
}

/// WHATWG の lead 付きエラー: 次のバイトが非 ASCII なら消費し、ASCII なら残して次で再処理する
/// （prepend）。EUC-JP の不正 trail で FFFD を 2 つ出さない・ASCII を落とさない（T-18）。
fn skip_non_ascii_trail(bytes: &[u8], i: &mut usize) {
    if *i < bytes.len() && bytes[*i] >= 0x80 {
        *i += 1;
    }
}

/// 半角カナのバイト（0xA1–0xDF）→ U+FF61.. のコードポイント
fn halfwidth_kana(b: u8) -> char {
    // 0xA1..=0xDF は必ず U+FF61..=U+FF9F に収まる（unwrap 安全）
    char::from_u32(0xFF61 + (b as u32 - 0xA1)).unwrap_or('\u{FFFD}')
}

// --- 符号化（フォームの送信・Encoding Standard §13） ---

/// フォームの `accept-charset` の 1 つのラベルから、送る符号化を引く（HTML §4.10.21.6・
/// Encoding Standard「get an encoding」と「get an output encoding」）。大小と前後の空白は無視。
/// 文書の検出用の表（[`label_to_encoding`]）と違い、標準の表だけを引く:
/// - UTF-16 系と replacement 系のラベルは標準では有効で、出力は UTF-8 → `Utf8`
/// - 慣行の別名 `cp932`・`eucjp`（標準に無い）は失敗 → None（次のラベルへ）
/// - 標準では有効でも符号化器を持たないもの（`iso-8859-1` など）は None（宣言した差）
pub fn form_encoding_for_label(label: &str) -> Option<Encoding> {
    let l = trim_ascii(label.as_bytes());
    let any = |names: &[&[u8]]| names.iter().any(|n| eq_ignore_case(l, n));
    if any(&[b"cp932", b"eucjp"]) {
        return None;
    }
    if any(&[
        // UTF-16BE・UTF-16LE（encodings.json）
        b"unicodefffe", b"utf-16be", b"csunicode", b"iso-10646-ucs-2", b"ucs-2", b"unicode",
        b"unicodefeff", b"utf-16", b"utf-16le",
        // replacement
        b"csiso2022kr", b"hz-gb-2312", b"iso-2022-cn", b"iso-2022-cn-ext", b"iso-2022-kr",
        b"replacement",
    ]) {
        return Some(Encoding::Utf8);
    }
    label_to_encoding(l)
}

impl Encoding {
    /// Encoding Standard の名前（`_charset_` の値・HTML §4.10.21.4）
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::ShiftJis => "Shift_JIS",
            Encoding::EucJp => "EUC-JP",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
        }
    }

    /// 送るときの符号化（Encoding Standard「get an output encoding」: UTF-16 は UTF-8）
    pub fn output(self) -> Encoding {
        match self {
            Encoding::Utf16Le | Encoding::Utf16Be => Encoding::Utf8,
            e => e,
        }
    }
}

/// 文字列を `enc` の出力の符号化（[`Encoding::output`]）でバイト列にする。符号化できない文字は
/// `&#N;`（10 進）にする（Encoding Standard の error mode "html"。URL Standard の urlencoded
/// serializer がこの形で使う）
pub fn encode_html(s: &str, enc: Encoding) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if !encode_char(c, enc, &mut out) {
            out.extend_from_slice(alloc::format!("&#{};", c as u32).as_bytes());
        }
    }
    out
}

/// 1 文字を `enc` の出力の符号化で `out` に足す。符号化できなければ何も足さず false（error mode
/// を呼び手が選ぶ: フォームは `&#N;`・URL の query は `%26%23N%3B`）
pub fn encode_char(c: char, enc: Encoding, out: &mut Vec<u8>) -> bool {
    match enc.output() {
        Encoding::ShiftJis => encode_shift_jis_char(c, out),
        Encoding::EucJp => encode_euc_jp_char(c, out),
        _ => {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            true
        }
    }
}

/// Shift_JIS の encoder（Encoding Standard §13.3.2）。符号化できなければ false
fn encode_shift_jis_char(c: char, out: &mut Vec<u8>) -> bool {
    let mut cp = c as u32;
    if cp <= 0x80 {
        out.push(cp as u8);
        return true;
    }
    match cp {
        0xA5 => {
            out.push(0x5C);
            return true;
        }
        0x203E => {
            out.push(0x7E);
            return true;
        }
        0xFF61..=0xFF9F => {
            out.push((cp - 0xFF61 + 0xA1) as u8);
            return true;
        }
        0x2212 => cp = 0xFF0D,
        _ => {}
    }
    // index Shift_JIS pointer: index jis0208 から pointer 8272〜8835 を除いた最初の一致
    let ptr = match jis_pointer(cp, 0) {
        Some(p) if (8272..=8835).contains(&p) => jis_pointer(cp, 8836),
        p => p,
    };
    let Some(ptr) = ptr else {
        return false;
    };
    let lead = ptr / 188;
    let lead_off = if lead < 0x1F { 0x81 } else { 0xC1 };
    let trail = ptr % 188;
    let off = if trail < 0x3F { 0x40 } else { 0x41 };
    out.push((lead + lead_off) as u8);
    out.push((trail + off) as u8);
    true
}

/// EUC-JP の encoder（Encoding Standard §13.1.2）。符号化できなければ false
fn encode_euc_jp_char(c: char, out: &mut Vec<u8>) -> bool {
    let mut cp = c as u32;
    if cp <= 0x7F {
        out.push(cp as u8);
        return true;
    }
    match cp {
        0xA5 => {
            out.push(0x5C);
            return true;
        }
        0x203E => {
            out.push(0x7E);
            return true;
        }
        0xFF61..=0xFF9F => {
            out.push(0x8E);
            out.push((cp - 0xFF61 + 0xA1) as u8);
            return true;
        }
        0x2212 => cp = 0xFF0D,
        _ => {}
    }
    let Some(ptr) = jis_pointer(cp, 0) else {
        return false;
    };
    out.push((ptr / 94 + 0xA1) as u8);
    out.push((ptr % 94 + 0xA1) as u8);
    true
}

/// index jis0208 の、pointer `from` 以降で `cp` に当たる最初の pointer。
/// 表を順に引く＝1 文字 O(11104)（逆引きの表〔約 28KB〕は持たずメモリを増やさない）。
/// 送信のたびに 1 回で、1 万字の textarea でも host の release で数十 ms・ARMv7 で 1 秒弱の
/// 見込み（2026-12-12 のレビューの計測）。長い本文で問題になれば逆引きの表を遅延生成する
fn jis_pointer(cp: u32, from: usize) -> Option<usize> {
    if cp == 0 || cp > 0xFFFF {
        return None;
    }
    let cp = cp as u16;
    JIS0208.get(from..)?.iter().position(|&v| v == cp).map(|p| p + from)
}

/// index-jis0208 の pointer → 文字。`sjis` のとき EUDC(user-defined)域を PUA へ。
fn jis_pointer_to_char(ptr: usize, sjis: bool) -> char {
    // Shift_JIS の EUDC 域（WHATWG）: pointer 8836..=10715 は PUA へ
    if sjis && (8836..=10715).contains(&ptr) {
        return char::from_u32(0xE000 + (ptr as u32 - 8836)).unwrap_or('\u{FFFD}');
    }
    if ptr < JIS0208.len() {
        let cp = JIS0208[ptr];
        if cp != 0 {
            return char::from_u32(cp as u32).unwrap_or('\u{FFFD}');
        }
    }
    '\u{FFFD}'
}

// --- ASCII バイト操作の小物 ---

fn trim_ascii(s: &[u8]) -> &[u8] {
    let mut a = 0;
    let mut b = s.len();
    while a < b && matches!(s[a], b' ' | b'\t' | b'\n' | b'\r') {
        a += 1;
    }
    while b > a && matches!(s[b - 1], b' ' | b'\t' | b'\n' | b'\r') {
        b -= 1;
    }
    &s[a..b]
}

fn eq_ignore_case(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.eq_ignore_ascii_case(b)
}

fn starts_with_ignore_case(hay: &[u8], prefix: &[u8]) -> bool {
    hay.len() >= prefix.len() && hay[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// 大小無視の部分列検索（needle は小文字前提でなくてよい）
fn find_ignore_case(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let last = hay.len() - needle.len();
    let mut i = 0;
    while i <= last {
        if hay[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_jis_ascii_kana_kanji() {
        // ASCII
        assert_eq!(decode(b"abc", Encoding::ShiftJis), "abc");
        // 半角カナ 0xB1 -> ｱ(U+FF71)
        assert_eq!(decode(&[0xB1], Encoding::ShiftJis), "\u{FF71}");
        // 全角スペース 0x8140 -> U+3000
        assert_eq!(decode(&[0x81, 0x40], Encoding::ShiftJis), "\u{3000}");
        // 亜 0x889F -> U+4E9C
        assert_eq!(decode(&[0x88, 0x9F], Encoding::ShiftJis), "亜");
    }

    #[test]
    fn euc_jp_ascii_kana_kanji() {
        assert_eq!(decode(b"abc", Encoding::EucJp), "abc");
        // 半角カナ 0x8E 0xB1 -> ｱ
        assert_eq!(decode(&[0x8E, 0xB1], Encoding::EucJp), "\u{FF71}");
        // 亜 0xB0A1 -> U+4E9C（Shift_JIS と同一 pointer 1410 を共有）
        assert_eq!(decode(&[0xB0, 0xA1], Encoding::EucJp), "亜");
    }

    #[test]
    fn shared_table_same_char() {
        // 「亜」は SJIS 0x889F・EUC 0xB0A1 で同一 pointer(1410) を引く
        let a = decode(&[0x88, 0x9F], Encoding::ShiftJis);
        let b = decode(&[0xB0, 0xA1], Encoding::EucJp);
        assert_eq!(a, b);
        assert_eq!(a, "亜");
    }

    #[test]
    fn wave_dash_is_fullwidth_tilde() {
        // CP932 慣行: 0x8160 -> U+FF5E FULLWIDTH TILDE（波ダッシュ問題）
        assert_eq!(decode(&[0x81, 0x60], Encoding::ShiftJis), "\u{FF5E}");
    }

    #[test]
    fn broken_bytes_no_panic_fffd() {
        // 末尾 lead 欠落
        assert_eq!(decode(&[0x88], Encoding::ShiftJis), "\u{FFFD}");
        // 不正 trail は FFFD を出しつつ trail を ASCII として再処理
        assert_eq!(decode(&[0x88, 0x20], Encoding::ShiftJis), "\u{FFFD} ");
        // EUC 単独 lead
        assert_eq!(decode(&[0xB0], Encoding::EucJp), "\u{FFFD}");
    }

    #[test]
    fn utf8_bom_stripped() {
        let mut v = alloc::vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice("あ".as_bytes());
        assert_eq!(decode(&v, Encoding::Utf8), "あ");
    }

    #[test]
    fn detect_bom_wins() {
        let mut v = alloc::vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice(b"x");
        // Content-Type が shift_jis でも BOM が UTF-8 を確定
        assert_eq!(detect(&v, Some("text/html; charset=shift_jis")), Encoding::Utf8);
    }

    #[test]
    fn detect_content_type() {
        assert_eq!(
            detect(b"<html>", Some("text/html; charset=Shift_JIS")),
            Encoding::ShiftJis
        );
        assert_eq!(
            detect(b"<html>", Some("text/html;charset=euc-jp")),
            Encoding::EucJp
        );
        // 未知ラベルは fallback(UTF-8)
        assert_eq!(detect(b"<html>", Some("text/html; charset=big5")), Encoding::Utf8);
    }

    #[test]
    fn detect_meta_charset() {
        assert_eq!(
            detect(br#"<html><head><meta charset="shift_jis"></head>"#, None),
            Encoding::ShiftJis
        );
        assert_eq!(
            detect(
                br#"<meta http-equiv="Content-Type" content="text/html; charset=EUC-JP">"#,
                None
            ),
            Encoding::EucJp
        );
    }

    #[test]
    fn detect_header_beats_meta() {
        // ヘッダ(shift_jis) が meta(euc-jp) に優先
        let html = br#"<meta charset="euc-jp">"#;
        assert_eq!(detect(html, Some("text/html; charset=shift_jis")), Encoding::ShiftJis);
    }

    #[test]
    fn detect_meta_after_1024_ignored() {
        let mut v = alloc::vec![b' '; 1100];
        v.extend_from_slice(br#"<meta charset="shift_jis">"#);
        // 1024B を越えた meta は無視 -> fallback UTF-8
        assert_eq!(detect(&v, None), Encoding::Utf8);
    }

    #[test]
    fn detect_comment_meta_not_falsely_matched() {
        // コメント内はスキップ。実 meta が無ければ fallback
        let html = br#"<!-- <meta charset="shift_jis"> --><body>x</body>"#;
        assert_eq!(detect(html, None), Encoding::Utf8);
    }

    #[test]
    fn utf16_detect_bom() {
        assert_eq!(detect(&[0xFF, 0xFE, 0x42, 0x00], None), Encoding::Utf16Le);
        assert_eq!(detect(&[0xFE, 0xFF, 0x00, 0x42], None), Encoding::Utf16Be);
        // BOM がヘッダより優先
        assert_eq!(
            detect(&[0xFF, 0xFE, 0x42, 0x00], Some("text/html; charset=shift_jis")),
            Encoding::Utf16Le
        );
    }

    #[test]
    fn utf16_label_falls_back_to_utf8_not_utf16() {
        // 裸 utf-16 ラベルは UTF-16 にしない（真の UTF-16 の <meta> は prescan に当たらず、
        // 当たるのは UTF-8 実体ゆえ退行防止・Major 回収）。header も meta も UTF-8 fallback。
        assert_eq!(detect(b"<html>", Some("text/html; charset=utf-16")), Encoding::Utf8);
        assert_eq!(
            detect(br#"<meta charset="utf-16">"#, None),
            Encoding::Utf8
        );
    }

    #[test]
    fn utf16_decode_basic() {
        // LE/BE の "B"（BOM 付き・BOM は落ちる）
        assert_eq!(decode(&[0xFF, 0xFE, 0x42, 0x00], Encoding::Utf16Le), "B");
        assert_eq!(decode(&[0xFE, 0xFF, 0x00, 0x42], Encoding::Utf16Be), "B");
        // あ U+3042（LE = 42 30）
        assert_eq!(decode(&[0x42, 0x30], Encoding::Utf16Le), "あ");
    }

    #[test]
    fn utf16_surrogate_pair() {
        // 😀 U+1F600 = D83D DE00（LE = 3D D8 00 DE）
        assert_eq!(decode(&[0x3D, 0xD8, 0x00, 0xDE], Encoding::Utf16Le), "😀");
        // 孤立 high のみ → U+FFFD
        assert_eq!(decode(&[0x3D, 0xD8], Encoding::Utf16Le), "\u{FFFD}");
        // 孤立 high ＋ BMP unit（B）→ FFFD を出し B を再処理（捨てない）
        assert_eq!(decode(&[0x3D, 0xD8, 0x42, 0x00], Encoding::Utf16Le), "\u{FFFD}B");
        // 孤立 low → U+FFFD
        assert_eq!(decode(&[0x00, 0xDC], Encoding::Utf16Le), "\u{FFFD}");
    }

    #[test]
    fn utf16_odd_bytes_no_panic() {
        // 奇数バイト余り → 末尾 U+FFFD（panic せず）
        assert_eq!(decode(&[0x42, 0x00, 0x41], Encoding::Utf16Le), "B\u{FFFD}");
    }

    #[test]
    fn utf16_decode_document_end_to_end() {
        // 入口契約: BOM 付き UTF-16LE 文書が decode_document で UTF-8 化される
        assert_eq!(decode_document(&[0xFF, 0xFE, 0x42, 0x00], None), "B");
    }

    #[test]
    fn decode_document_end_to_end() {
        // <meta charset=shift_jis> 付き SJIS 断片
        let mut v = alloc::vec![];
        v.extend_from_slice(br#"<meta charset="shift_jis"><p>"#);
        v.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        v.extend_from_slice(b"</p>");
        let s = decode_document(&v, None);
        assert!(s.contains("日本"), "got: {s}");
    }

    // --- T-18: WHATWG Encoding（label 表・decoder のエラー処理）---

    #[test]
    fn whatwg_labels_for_japanese_encodings() {
        for l in ["csshiftjis", "MS_Kanji", "ms932", "windows-31j", "x-sjis", "Shift-JIS"] {
            assert_eq!(label_to_encoding(l.as_bytes()), Some(Encoding::ShiftJis), "{l}");
        }
        for l in ["cseucpkdfmtjapanese", "x-euc-jp", "EUC-JP"] {
            assert_eq!(label_to_encoding(l.as_bytes()), Some(Encoding::EucJp), "{l}");
        }
        for l in ["unicode-1-1-utf-8", "unicode11utf8", "x-unicode20utf8", " utf-8 "] {
            assert_eq!(label_to_encoding(l.as_bytes()), Some(Encoding::Utf8), "{l}");
        }
        assert_eq!(label_to_encoding(b"iso-2022-jp"), None, "範囲外は None（呼び手が UTF-8 へ）");
    }

    #[test]
    fn sjis_unmapped_pair_keeps_ascii_trail() {
        // 0x82 0x41 は index に無い。trail の 'A' は落とさず再処理（WHATWG prepend）
        assert_eq!(decode(&[0x82, 0x41, 0x42], Encoding::ShiftJis), "\u{FFFD}AB");
        // 非 ASCII の不正 trail（0xFD）は消費して FFFD 1 つ
        assert_eq!(decode(&[0x82, 0xFD, 0x41], Encoding::ShiftJis), "\u{FFFD}A");
    }

    #[test]
    fn eucjp_bad_trail_is_one_replacement() {
        // 非 ASCII の不正 trail は消費して FFFD 1 つ（以前は 2 つ出していた）
        assert_eq!(decode(&[0xA4, 0x80, 0x41], Encoding::EucJp), "\u{FFFD}A");
        assert_eq!(decode(&[0x8E, 0x80, 0x41], Encoding::EucJp), "\u{FFFD}A");
        // ASCII の trail は再処理
        assert_eq!(decode(&[0xA4, 0x41], Encoding::EucJp), "\u{FFFD}A");
        // 未定義の 2 バイト（0xA9 0xA1）は両方消費して FFFD 1 つ
        assert_eq!(decode(&[0xA9, 0xA1, 0x41], Encoding::EucJp), "\u{FFFD}A");
    }

    // ---- 符号化（Encoding Standard §13・フォームの送信） ----

    #[test]
    fn shift_jis_encoder_follows_encoding_standard() {
        let sj = |t: &str| encode_html(t, Encoding::ShiftJis);
        assert_eq!(sj("aZ09 "), b"aZ09 ".to_vec());
        assert_eq!(sj("あ日本"), vec![0x82, 0xA0, 0x93, 0xFA, 0x96, 0x7B]);
        // 特例: U+00A5→0x5C・U+203E→0x7E・半角カナ・U+2212→U+FF0D（0x817C）
        assert_eq!(sj("\u{A5}\u{203E}ｱ\u{2212}"), vec![0x5C, 0x7E, 0xB1, 0x81, 0x7C]);
        // NEC の丸数字（pointer 8272 未満の NEC 特殊文字）
        assert_eq!(sj("①"), vec![0x87, 0x40]);
        // U+0080 は Shift_JIS では 0x80（EUC-JP では符号化しない）。U+FF9F は半角カナの端
        assert_eq!(sj("\u{80}\u{FF9F}"), vec![0x80, 0xDF]);
        // 除外の下端 pointer 8272 の「纊」は、もう 1 つの pointer 10744（0xFA5C）で
        assert_eq!(sj("纊"), vec![0xFA, 0x5C]);
        // 「髙」は pointer 8272〜8835（NEC 選定 IBM 拡張）を飛ばして IBM 拡張の 0xFBFC
        assert_eq!(sj("髙"), vec![0xFB, 0xFC]);
        // 符号化できない文字は &#N;（error mode html）
        assert_eq!(sj("x😀y"), b"x&#128512;y".to_vec());
        assert_eq!(sj("\u{E000}"), b"&#57344;".to_vec(), "PUA は符号化しない");
    }

    #[test]
    fn euc_jp_encoder_follows_encoding_standard() {
        let ej = |t: &str| encode_html(t, Encoding::EucJp);
        assert_eq!(ej("aあ日本"), vec![b'a', 0xA4, 0xA2, 0xC6, 0xFC, 0xCB, 0xDC]);
        assert_eq!(ej("\u{A5}\u{203E}ｱ\u{2212}"), vec![0x5C, 0x7E, 0x8E, 0xB1, 0xA1, 0xDD]);
        assert_eq!(ej("\u{80}"), b"&#128;".to_vec(), "0x80 は EUC-JP では符号化しない");
        assert_eq!(ej("\u{FF9F}"), vec![0x8E, 0xDF]);
        assert_eq!(ej("😀"), b"&#128512;".to_vec());
    }

    /// 表の全文字が往復する（decode(encode(c)) == c）。Shift_JIS は 8272〜8835 の重複を別の
    /// pointer で表すので、往復は文字で比べる
    #[test]
    fn every_jis0208_char_round_trips() {
        let mut n = 0;
        for &v in JIS0208.iter() {
            if v == 0 {
                continue;
            }
            let c = char::from_u32(v as u32).unwrap();
            let t = alloc::string::ToString::to_string(&c);
            for enc in [Encoding::ShiftJis, Encoding::EucJp] {
                let b = encode_html(&t, enc);
                assert!(!b.starts_with(b"&#"), "{enc:?} U+{v:04X} が符号化できない");
                assert_eq!(decode(&b, enc), t, "{enc:?} U+{v:04X}");
            }
            n += 1;
        }
        assert!(n > 7000, "{n}");
    }

    #[test]
    fn labels_names_and_output_encoding() {
        assert_eq!(form_encoding_for_label(" Windows-31J "), Some(Encoding::ShiftJis));
        assert_eq!(form_encoding_for_label("euc-jp"), Some(Encoding::EucJp));
        assert_eq!(form_encoding_for_label("iso-2022-jp"), None, "符号化器を持たない");
        // 標準どおり: UTF-16 系・replacement 系は UTF-8 で送る。慣行の別名は標準に無いので失敗
        assert_eq!(form_encoding_for_label("utf-16"), Some(Encoding::Utf8));
        assert_eq!(form_encoding_for_label("ISO-2022-KR"), Some(Encoding::Utf8));
        assert_eq!(form_encoding_for_label("cp932"), None);
        assert_eq!(form_encoding_for_label("eucjp"), None);
        assert_eq!(Encoding::ShiftJis.name(), "Shift_JIS");
        assert_eq!(Encoding::Utf16Le.output(), Encoding::Utf8);
        assert_eq!(encode_html("あ", Encoding::Utf16Be), "あ".as_bytes().to_vec());
    }

}
