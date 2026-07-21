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

/// CSS テキスト → Stylesheet（寛容・panic しない）
pub fn parse_stylesheet(src: &str) -> Stylesheet {
    let src = strip_comments(src);
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut rules = Vec::new();
    let mut i = 0;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'@' {
            i = skip_at_rule(&src, i);
            continue;
        }
        // セレクタ部（'{' まで）
        let sel_start = i;
        while i < len && bytes[i] != b'{' {
            i += 1;
        }
        if i >= len {
            break; // '{' が無い残骸は捨てる（寛容）
        }
        let selector_text = &src[sel_start..i];
        i += 1; // '{'
        // 宣言ブロック（'}' まで）
        let decl_start = i;
        while i < len && bytes[i] != b'}' {
            i += 1;
        }
        let decl_text = &src[decl_start..i.min(len)];
        if i < len {
            i += 1; // '}'
        }
        let selectors: Vec<Selector> = selector_text
            .split(',')
            .filter_map(parse_selector)
            .collect();
        if selectors.is_empty() {
            continue; // 解釈できるセレクタが無ければルールごと捨てる
        }
        let declarations = parse_declarations(decl_text);
        rules.push(Rule {
            selectors,
            declarations,
        });
    }
    Stylesheet { rules }
}

/// `/* … */` を除去（未終端は末尾まで）
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// @規則を読み飛ばす。`;` 終端（@import 等）または
/// ネスト対応の `{ … }` ブロック終端まで。
fn skip_at_rule(src: &str, from: usize) -> usize {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = from;
    while i < len && bytes[i] != b';' && bytes[i] != b'{' {
        i += 1;
    }
    if i >= len {
        return len;
    }
    if bytes[i] == b';' {
        return i + 1;
    }
    // ブロック: 深さを数えて対応 '}' まで
    let mut depth = 0usize;
    while i < len {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    len
}

/// 単一セレクタのパース。子結合子 `>` は子孫近似（意図的簡略——Plan）。
/// 擬似クラス・属性選択子など解釈できない字句を含む場合は None。
fn parse_selector(text: &str) -> Option<Selector> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut compounds = Vec::new();
    // '>' を空白に置換して子孫近似
    let normalized: String = text
        .chars()
        .map(|c| if c == '>' { ' ' } else { c })
        .collect();
    for part in normalized.split_whitespace() {
        compounds.push(parse_compound(part)?);
    }
    if compounds.is_empty() {
        return None;
    }
    Some(Selector { compounds })
}

fn parse_compound(part: &str) -> Option<Compound> {
    let mut c = Compound::default();
    let bytes = part.as_bytes();
    let mut i = 0;
    let len = bytes.len();
    while i < len {
        match bytes[i] {
            b'*' => {
                i += 1;
            }
            b'#' => {
                let (name, next) = read_ident(part, i + 1)?;
                c.id = Some(name);
                i = next;
            }
            b'.' => {
                let (name, next) = read_ident(part, i + 1)?;
                c.classes.push(name);
                i = next;
            }
            b':' | b'[' => return None, // 擬似クラス・属性選択子は非対応
            _ => {
                if i != 0 {
                    return None; // tag は先頭のみ
                }
                let (name, next) = read_ident(part, i)?;
                c.tag = Some(name.to_ascii_lowercase());
                i = next;
            }
        }
    }
    Some(c)
}

/// 識別子（英数・`-`・`_`・非 ASCII）を読む
fn read_ident(part: &str, from: usize) -> Option<(String, usize)> {
    let bytes = part.as_bytes();
    let len = bytes.len();
    let mut i = from;
    while i < len {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80 {
            i += 1;
        } else {
            break;
        }
    }
    if i == from {
        return None;
    }
    Some((String::from(&part[from..i]), i))
}

/// 宣言ブロック（`name:value;…`・中括弧無し）をパースする。
/// `parse_stylesheet` のルール本体と、`style` 属性（インラインスタイル
/// ——architecture/01 inline-style）の両方から使う公開入口。
pub fn parse_declarations(text: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for piece in text.split(';') {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        let Some(colon) = piece.find(':') else {
            continue; // 壊れた宣言は捨てる（寛容）
        };
        let name = piece[..colon].trim().to_ascii_lowercase();
        let mut value = piece[colon + 1..].trim();
        // !important は接尾辞を剥がして通常扱い
        if let Some(v) = value
            .strip_suffix("!important")
            .or_else(|| value.strip_suffix("! important"))
        {
            value = v.trim();
        }
        if name.is_empty() || value.is_empty() {
            continue;
        }
        out.push(Declaration {
            name,
            value: String::from(value),
        });
    }
    out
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
}
