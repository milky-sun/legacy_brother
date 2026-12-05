//! css — CSS トークナイザ＋パーサ（→ スタイルシート型）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! §CSS とスタイル解決。実装 Plan は docs/implement/04_stage3_css_style.md。
//!
//! 寛容パース: 解釈できないセレクタはそのセレクタだけ捨てる・
//! @規則はネスト対応で読み飛ばし・壊れた宣言は捨てて継続。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

#[derive(Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, PartialEq)]
pub struct Declaration {
    /// 小文字化済みプロパティ名
    pub name: String,
    /// trim 済み値（!important は除去済み）
    pub value: String,
}

/// 子孫チェーンのセレクタ。`compounds` の末尾が対象要素。
#[derive(Debug, PartialEq)]
pub struct Selector {
    pub compounds: Vec<Compound>,
}

/// 複合セレクタ（tag.class#id）。`*` は tag=None。
#[derive(Debug, Default, PartialEq)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

impl Selector {
    /// 詳細度 (id 数, class 数, tag 数)
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut s = (0, 0, 0);
        for c in &self.compounds {
            if c.id.is_some() {
                s.0 += 1;
            }
            s.1 += c.classes.len() as u32;
            if c.tag.is_some() {
                s.2 += 1;
            }
        }
        s
    }
}

/// CSS テキスト → Stylesheet（寛容・panic しない）。
///
/// 回復の規則（CSS2.1 §4.2・css-syntax）: 文字列・エスケープ・入れ子の括弧の中の `{` `}` `;` `,`
/// は区切りにしない。グループ内に**構文として無効な**セレクタ（空・`#1digit` 等）が 1 つでも
/// あればルールごと捨てる。構文は有効だが非対応のセレクタ（擬似クラス・属性・`+` `~`）は
/// そのセレクタだけ捨てる。改行で閉じた文字列を含む宣言・ルールは捨てる。EOF で閉じていない
/// 括弧は閉じたものとして扱う。
pub fn parse_stylesheet(src: &str) -> Stylesheet {
    let src = strip_comments(src);
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut rules = Vec::new();
    let mut i = 0;

    while i < len {
        while i < len && is_ws(bytes[i]) {
            i += 1;
        }
        if i >= len {
            break;
        }
        // CDO/CDC（`<style>` 内の HTML コメント記号）はトップレベルでは読み飛ばす
        if src[i..].starts_with("<!--") {
            i += 4;
            continue;
        }
        if src[i..].starts_with("-->") {
            i += 3;
            continue;
        }
        if bytes[i] == b'@' {
            // @規則は読み飛ばす（`;` 終端か、入れ子対応の `{ … }` 終端まで）
            let s = scan(bytes, i, b";{");
            i = match s.stop {
                Some(b';') => s.end + 1,
                Some(_) => {
                    let b = scan(bytes, s.end + 1, b"}");
                    b.end + usize::from(b.stop.is_some())
                }
                None => len,
            };
            continue;
        }
        let pre = scan(bytes, i, b"{");
        if pre.stop.is_none() {
            break; // '{' が無い残骸は捨てる
        }
        let prelude = &src[i..pre.end];
        let body = scan(bytes, pre.end + 1, b"}");
        let block = &src[pre.end + 1..body.end];
        i = body.end + usize::from(body.stop.is_some());
        let Some(selectors) = parse_selector_group(prelude) else {
            continue; // 無効なセレクタを含む＝ルールごと捨てる
        };
        if selectors.is_empty() {
            continue; // 解釈できるセレクタが無い
        }
        rules.push(Rule {
            selectors,
            declarations: parse_declarations(block),
        });
    }
    Stylesheet { rules }
}

/// CSS の空白（space・tab・LF・CR・FF）。
fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

fn trim_ws(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_ascii() && is_ws(c as u8))
}

/// `/* … */` を除去（未終端は末尾まで）。文字列とエスケープ（`\/*`）の中は除去しない。
fn strip_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' | b'\'' => i = skip_string(bytes, i).0,
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str(&src[copied..i]);
                i = match src[i + 2..].find("*/") {
                    Some(e) => i + 2 + e + 2,
                    None => bytes.len(),
                };
                copied = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&src[copied.min(bytes.len())..]);
    out
}

/// 文字列を飛ばす。戻り値は (次の位置, 改行で閉じた＝bad string)。EOF で閉じていないのは
/// 正常扱い（css-syntax）。
fn skip_string(bytes: &[u8], from: usize) -> (usize, bool) {
    let q = bytes[from];
    let mut i = from + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2, // `\`＋改行は行の継続
            b'\n' | b'\r' | 0x0c => return (i, true),
            c if c == q => return (i + 1, false),
            _ => i += 1,
        }
    }
    (bytes.len(), false)
}

/// [`scan`] の結果。
struct Scan {
    /// 止まった位置（見つからなければ入力の長さ）。常に ASCII 字の位置か末尾＝スライス境界。
    end: usize,
    /// 見つけた区切り字。None は EOF。
    stop: Option<u8>,
    /// 途中に改行で閉じた文字列があった。
    bad_string: bool,
    /// EOF の時点で閉じていない括弧の閉じ字（開いた順）。
    open: Vec<u8>,
}

/// `from` から、`stops` のどれかが入れ子の外で現れる所まで進む。文字列・エスケープ・
/// 入れ子の `()` `[]` `{}` の中は飛ばす。対応しない閉じ括弧はただの字として扱う。
fn scan(bytes: &[u8], from: usize, stops: &[u8]) -> Scan {
    let mut open: Vec<u8> = Vec::new();
    let mut bad = false;
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        if open.is_empty() && stops.contains(&b) {
            return Scan { end: i, stop: Some(b), bad_string: bad, open };
        }
        match b {
            b'\\' => {
                i += 2;
                continue;
            }
            b'"' | b'\'' => {
                let (next, by_newline) = skip_string(bytes, i);
                bad |= by_newline;
                i = next;
                continue;
            }
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b'{' => open.push(b'}'),
            b')' | b']' | b'}' if open.last() == Some(&b) => {
                open.pop();
            }
            _ => {}
        }
        i += 1;
    }
    Scan { end: bytes.len(), stop: None, bad_string: bad, open }
}

/// セレクタ 1 つの解釈結果。
enum Sel {
    Ok(Selector),
    /// 構文は有効だが非対応（このセレクタだけ捨てる）。
    Unsupported,
    /// 構文として無効（ルールごと捨てる）。
    Invalid,
}

/// `,` 区切りのセレクタ群。無効なセレクタを含めば None。
fn parse_selector_group(text: &str) -> Option<Vec<Selector>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let s = scan(bytes, start, b",");
        if s.bad_string {
            return None;
        }
        match parse_selector(&text[start..s.end]) {
            Sel::Ok(sel) => out.push(sel),
            Sel::Unsupported => {}
            Sel::Invalid => return None,
        }
        match s.stop {
            Some(_) => start = s.end + 1,
            None => return Some(out),
        }
    }
}

/// 単一セレクタのパース。子結合子 `>` は子孫近似（意図的簡略——Plan）。
fn parse_selector(text: &str) -> Sel {
    let t = trim_ws(text);
    let b = t.as_bytes();
    let mut compounds = Vec::new();
    let mut cur: Option<Compound> = None; // 作りかけの compound
    let mut after_combinator = false; // 結合子の後で次の compound を待っている
    let mut unsupported = false;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            c if is_ws(c) => {
                if let Some(c) = cur.take() {
                    compounds.push(c);
                }
                i += 1;
            }
            c @ (b'>' | b'+' | b'~') => {
                if c != b'>' {
                    unsupported = true;
                }
                if let Some(c) = cur.take() {
                    compounds.push(c);
                } else if compounds.is_empty() || after_combinator {
                    return Sel::Invalid; // 先頭の結合子・結合子の連続
                }
                after_combinator = true;
                i += 1;
            }
            b':' | b'[' => return Sel::Unsupported, // 擬似クラス・属性選択子は非対応
            b'*' => {
                if cur.is_some() {
                    return Sel::Invalid;
                }
                cur = Some(Compound::default());
                after_combinator = false;
                i += 1;
            }
            c @ (b'#' | b'.') => {
                // ID は識別子でなければならない（`#1digit` は無効——css-selectors）
                let Some((name, next)) = read_ident(t, i + 1) else {
                    return Sel::Invalid;
                };
                let cmp = cur.get_or_insert_with(Compound::default);
                if c == b'#' {
                    cmp.id = Some(name);
                } else {
                    cmp.classes.push(name);
                }
                after_combinator = false;
                i = next;
            }
            _ => {
                // 型セレクタは compound の先頭だけ
                if cur.is_some() {
                    return Sel::Invalid;
                }
                let Some((name, next)) = read_ident(t, i) else {
                    return Sel::Invalid;
                };
                cur = Some(Compound {
                    tag: Some(name.to_ascii_lowercase()),
                    ..Compound::default()
                });
                after_combinator = false;
                i = next;
            }
        }
    }
    if let Some(c) = cur {
        compounds.push(c);
    }
    if after_combinator || compounds.is_empty() {
        return Sel::Invalid;
    }
    if unsupported {
        return Sel::Unsupported;
    }
    Sel::Ok(Selector { compounds })
}

/// `b[i]` から名前開始字（英字・`_`・非 ASCII・有効なエスケープ）が始まるか。
fn starts_name(b: &[u8], i: usize) -> bool {
    match b.get(i) {
        Some(&c) if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => true,
        Some(b'\\') => !matches!(b.get(i + 1), None | Some(b'\n' | b'\r' | 0x0c)),
        _ => false,
    }
}

/// 識別子を読む（`-`? 名前開始字 名前字*・`--` 始まりも可——css-syntax）。エスケープは復号する。
/// `from` は字の境界であること。
fn read_ident(text: &str, from: usize) -> Option<(String, usize)> {
    let b = text.as_bytes();
    let mut out = String::new();
    let mut i = from;
    if b.get(i) == Some(&b'-') {
        out.push('-');
        i += 1;
        if b.get(i) == Some(&b'-') {
            out.push('-');
            i += 1;
        } else if !starts_name(b, i) {
            return None; // `-1ident` は識別子でない
        }
    } else if !starts_name(b, i) {
        return None; // 数字始まりは識別子でない
    }
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            let (ch, next) = read_escape(text, i)?;
            out.push(ch);
            i = next;
        } else if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' {
            out.push(c as char);
            i += 1;
        } else if c >= 0x80 {
            let ch = text[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    Some((out, i))
}

/// `text[i]` の `\` から始まるエスケープを復号する。16 進は 1〜6 桁で、直後の空白 1 つ
/// （`\r\n` は 1 つ）を区切りとして食う。0・サロゲート・範囲外は U+FFFD。`\`＋改行と
/// `\`＋EOF は None（識別子の中では有効なエスケープでない）。
fn read_escape(text: &str, i: usize) -> Option<(char, usize)> {
    let rest = &text[i + 1..];
    let c = rest.chars().next()?;
    if matches!(c, '\n' | '\r' | '\x0c') {
        return None;
    }
    if !c.is_ascii_hexdigit() {
        return Some((c, i + 1 + c.len_utf8()));
    }
    let digits = rest.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
    let v = u32::from_str_radix(&rest[..digits], 16).ok()?;
    let mut next = i + 1 + digits;
    if text[next..].starts_with("\r\n") {
        next += 2;
    } else if text.as_bytes().get(next).is_some_and(|&b| is_ws(b)) {
        next += 1;
    }
    let ch = if v == 0 { '\u{FFFD}' } else { char::from_u32(v).unwrap_or('\u{FFFD}') };
    Some((ch, next))
}

/// 宣言ブロック（`name:value;…`・中括弧無し）をパースする。
/// `parse_stylesheet` のルール本体と、`style` 属性（インラインスタイル
/// ——architecture/01 inline-style）の両方から使う公開入口。
///
/// 宣言は入れ子の外の `;` で区切る（`color{;color:red}` は 1 つの壊れた宣言）。名前が識別子で
/// ない・`:` が続かない・`!` の後が `important` でない・改行で閉じた文字列を含む宣言は捨てる。
pub fn parse_declarations(text: &str) -> Vec<Declaration> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let s = scan(bytes, start, b";");
        if !s.bad_string {
            if let Some(d) = parse_declaration(&text[start..s.end], &s.open) {
                out.push(d);
            }
        }
        match s.stop {
            Some(_) => start = s.end + 1,
            None => return out,
        }
    }
}

/// 宣言 1 つ。`unclosed` は EOF で閉じていない括弧の閉じ字（値の末尾に補う）。
fn parse_declaration(piece: &str, unclosed: &[u8]) -> Option<Declaration> {
    let p = trim_ws(piece);
    if p.is_empty() {
        return None;
    }
    let (name, next) = read_ident(p, 0)?;
    let rest = trim_ws(&p[next..]).strip_prefix(':')?;
    let mut value = String::from(trim_ws(rest));
    for c in unclosed.iter().rev() {
        value.push(*c as char);
    }
    // !important は剥がして通常扱い。`!` の後がそれ以外なら宣言ごと無効
    let bang = scan(value.as_bytes(), 0, b"!");
    if bang.stop.is_some() {
        if !trim_ws(&value[bang.end + 1..]).eq_ignore_ascii_case("important") {
            return None;
        }
        value.truncate(bang.end);
    }
    let value = trim_ws(&value);
    if value.is_empty() {
        return None;
    }
    Some(Declaration {
        name: name.to_ascii_lowercase(),
        value: String::from(value),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn basic_rule_and_compound_selector() {
        let s = parse_stylesheet("p.note#top { color: red; width: 10px }");
        assert_eq!(s.rules.len(), 1);
        let sel = &s.rules[0].selectors[0];
        assert_eq!(sel.compounds.len(), 1);
        let c = &sel.compounds[0];
        assert_eq!(c.tag.as_deref(), Some("p"));
        assert_eq!(c.id.as_deref(), Some("top"));
        assert_eq!(c.classes, ["note"]);
        assert_eq!(sel.specificity(), (1, 1, 1));
        assert_eq!(s.rules[0].declarations.len(), 2);
    }

    #[test]
    fn descendant_and_group_selectors() {
        let s = parse_stylesheet("div p, .a .b { color: blue }");
        let sels = &s.rules[0].selectors;
        assert_eq!(sels.len(), 2);
        assert_eq!(sels[0].compounds.len(), 2);
        assert_eq!(sels[1].specificity(), (0, 2, 0));
    }

    #[test]
    fn child_combinator_approximated_as_descendant() {
        let s = parse_stylesheet("ul > li { color: red }");
        assert_eq!(s.rules[0].selectors[0].compounds.len(), 2);
    }

    #[test]
    fn comments_stripped() {
        let s = parse_stylesheet("/* x */ p { /* y */ color: red } /* z");
        assert_eq!(s.rules.len(), 1);
        assert_eq!(s.rules[0].declarations[0].value, "red");
    }

    #[test]
    fn at_rules_skipped_with_nesting() {
        let css = "@import url(x.css); \
                   @media screen { p { color: blue } div { width: 1px } } \
                   p { color: red }";
        let s = parse_stylesheet(css);
        assert_eq!(s.rules.len(), 1);
        assert_eq!(s.rules[0].declarations[0].value, "red");
    }

    #[test]
    fn unsupported_selector_dropped_not_rule() {
        let s = parse_stylesheet("a:hover, a { color: red }");
        // :hover は捨て、a だけ残る
        assert_eq!(s.rules[0].selectors.len(), 1);
        assert_eq!(
            s.rules[0].selectors[0].compounds[0].tag.as_deref(),
            Some("a")
        );
    }

    #[test]
    fn important_stripped_and_broken_decl_skipped() {
        let s = parse_stylesheet("p { color: red !important; oops; width: 2px }");
        let d = &s.rules[0].declarations;
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].value, "red");
    }

    #[test]
    fn universal_selector() {
        let s = parse_stylesheet("* { color: black }");
        let c = &s.rules[0].selectors[0].compounds[0];
        assert_eq!(c.tag, None);
        assert_eq!(c.id, None);
        assert!(c.classes.is_empty());
    }

    #[test]
    fn multibyte_class_name() {
        let s = parse_stylesheet(".見出し { color: red }");
        assert_eq!(
            s.rules[0].selectors[0].compounds[0].classes,
            ["見出し".to_string()]
        );
    }

    fn tags(s: &Stylesheet) -> Vec<Vec<Option<String>>> {
        s.rules
            .iter()
            .map(|r| r.selectors.iter().map(|x| x.compounds[0].tag.clone()).collect())
            .collect()
    }

    /// 構文として無効なセレクタがあればルールごと捨てる（非対応のセレクタはそれだけ捨てる）。
    #[test]
    fn invalid_selector_drops_whole_rule() {
        for css in ["body,,div { color: red }", "p, { color: red }", "#1digit, p { color: red }",
            ".6ident, p { color: red }", ".-1ident, p { color: red }", "> p { color: red }",
            "p > { color: red }", "p ) { color: red }"]
        {
            assert!(parse_stylesheet(css).rules.is_empty(), "{css}");
        }
        let s = parse_stylesheet(".-ident, #--x, p + q, p { color: green }");
        assert_eq!(s.rules[0].selectors.len(), 3, "`p + q` だけ捨てる");
        assert_eq!(s.rules[0].selectors[0].compounds[0].classes, ["-ident"]);
    }

    /// エスケープは復号し、16 進の後の空白 1 つは区切りとして食う（`\0031 p` は子孫ではない）。
    #[test]
    fn escapes_in_identifiers() {
        let s = parse_stylesheet(r".css\0031 p { color: red } .\31st\'C\27 { color: red } .-\31x { color: red }");
        let classes: Vec<&str> = s.rules.iter().map(|r| r.selectors[0].compounds[0].classes[0].as_str()).collect();
        assert_eq!(classes, ["css1p", "1st'C'", "-1x"]);
        assert_eq!(s.rules[0].selectors[0].compounds.len(), 1);
    }

    /// 宣言は入れ子の外の `;` で区切り、壊れた宣言だけ捨てる。
    #[test]
    fn malformed_declarations_recover() {
        let d = parse_declarations("color: green; color{;color: red;}");
        assert_eq!(d, [Declaration { name: "color".into(), value: "green".into() }]);
        let d = parse_declarations("color: red; color{;color: red}; color: green");
        assert_eq!(d.last().unwrap().value, "green");
        assert_eq!(d.len(), 2);
        // `!` の後が important でなければ無効
        assert!(parse_declarations("background: red ! fail; color: y ! important fail").is_empty());
        assert_eq!(parse_declarations("color: red ! IMPORTANT")[0].value, "red");
    }

    /// 改行で閉じた文字列を含む宣言は、次の `;` まで丸ごと捨てる。
    #[test]
    fn unterminated_string_drops_declaration() {
        let d = parse_declarations("color: green;\n font-family: 'Courier;\n color: red;\n");
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].value, "green");
    }

    /// エスケープした `/` はコメント開始にならない。文字列の中の `/*` もコメントではない。
    #[test]
    fn comments_respect_escapes_and_strings() {
        let s = parse_stylesheet("div { \\/*;color: green;*/ }");
        assert_eq!(s.rules[0].declarations[0].value, "green");
        let s = parse_stylesheet("p { font-family: \"a/*b\"; color: red }");
        assert_eq!(s.rules[0].declarations.len(), 2);
    }

    /// EOF で閉じていない括弧・ブロックは閉じたものとして扱う。
    #[test]
    fn eof_closes_open_constructs() {
        let s = parse_stylesheet("div { color: rgb(0, 128, 0\n");
        assert_eq!(s.rules[0].declarations[0].value, "rgb(0, 128, 0)");
        assert_eq!(tags(&parse_stylesheet("<!-- p { color: red } -->")), [[Some("p".into())]]);
    }

    /// 敵対的な入力で panic しない（`\` の直後のマルチバイト・末尾の `\`・閉じない文字列）。
    #[test]
    fn adversarial_input_no_panic() {
        let parts = ["\\", "\\あ", "あ", "\"", "'", "\n", "{", "}", "(", ")", "[", ";", ",", ":", "!", "#",
            ".", "-", "/*", "*/", "@", "<!--", "\\31 ", "\\\r\n", "a", " ", ">"];
        let mut seed: u32 = 1;
        for _ in 0..3000 {
            let mut css = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                css.push_str(parts[(seed >> 16) as usize % parts.len()]);
            }
            let _ = parse_stylesheet(&css);
            let _ = parse_declarations(&css);
        }
    }
}
