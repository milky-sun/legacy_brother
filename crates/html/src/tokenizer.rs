//! HTML トークナイザ（architecture/01 §HTML パース契約）。
//!
//! バイト走査の停止文字はすべて ASCII（`<` `>` `/` `=` 引用符・空白）
//! なので、UTF-8 の多バイト文字の途中でスライスが切れることはない。

use alloc::string::String;
use alloc::vec::Vec;

use crate::entities::{decode_entities, decode_entities_in_attr};

#[derive(Debug, PartialEq)]
pub enum Token {
    Text(String),
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Comment(String),
}

/// トークン数の上限（敵対的な極小要素の大量反復＝`<b></b>` 反復での
/// `Vec<Token>` 膨張、ひいては下流の DOM arena・style の per-node 配列の
/// 膨張を防ぐ）。上限到達で以降の入力を読み飛ばして打ち切る＝tolerant
/// recovery（panic しない・roadmap/19 §5.1）。512K トークンで peak は
/// 数十 MB に収まり 512MB 端末でも安全。
const MAX_TOKENS: usize = 512 * 1024;

/// 1 タグあたりの属性数の上限（単一タグへの大量属性 `<x a a a …>` での
/// `attrs` Vec の増幅を防ぐ。上限到達で当該タグの残りを `>` まで読み飛ばす。
/// 実 HTML で 1 要素 1024 属性は非現実的・roadmap/19 §5.1）。
const MAX_ATTRS_PER_TAG: usize = 1024;

pub fn tokenize(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut tokens: Vec<Token> = Vec::new();
    let mut i = 0;

    while i < len {
        // トークン上限で打ち切り（roadmap/19 §5.1・以降の入力は無視＝degrade）
        if tokens.len() >= MAX_TOKENS {
            break;
        }
        if bytes[i] == b'<' {
            // コメント / DOCTYPE
            if i + 1 < len && bytes[i + 1] == b'!' {
                if input[i..].starts_with("<!--") {
                    let start = i + 4;
                    match input[start..].find("-->") {
                        Some(off) => {
                            tokens.push(Token::Comment(String::from(
                                &input[start..start + off],
                            )));
                            i = start + off + 3;
                        }
                        None => {
                            // 未終端コメントは EOF まで（寛容）
                            tokens.push(Token::Comment(String::from(&input[start..])));
                            i = len;
                        }
                    }
                } else {
                    // <!DOCTYPE …> 等は '>' まで読み飛ばし
                    match input[i..].find('>') {
                        Some(off) => i += off + 1,
                        None => i = len,
                    }
                }
                continue;
            }
            // 終了タグ
            // `<?…>`（XML 宣言・処理命令）は WHATWG では bogus comment。描画しないので捨てる
            // （`<!…>` と同じ扱い）。文字として残すと XHTML 文書の先頭に
            // `<?xml version="1.0"?>` が本文として出る（T-16）。
            if i + 1 < len && bytes[i + 1] == b'?' {
                match input[i..].find('>') {
                    Some(off) => i += off + 1,
                    None => i = len,
                }
                continue;
            }
            if i + 1 < len && bytes[i + 1] == b'/' {
                let mut j = i + 2;
                let name_start = j;
                while j < len && !is_tag_name_end(bytes[j]) {
                    j += 1;
                }
                let name = input[name_start..j].to_ascii_lowercase();
                while j < len && bytes[j] != b'>' {
                    j += 1;
                }
                i = if j < len { j + 1 } else { len };
                if !name.is_empty() {
                    tokens.push(Token::EndTag { name });
                }
                continue;
            }
            // 開始タグ
            if i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                let (tok, next) = parse_start_tag(input, i);
                // rawtext 要素: script は破棄・style は生のまま保持
                let raw = match &tok {
                    Token::StartTag {
                        name,
                        self_closing: false,
                        ..
                    } if name == "script" || name == "style" => Some(name.clone()),
                    _ => None,
                };
                tokens.push(tok);
                i = next;
                if let Some(name) = raw {
                    let (content, after) = read_rawtext(input, i, &name);
                    if name == "style" && !content.is_empty() {
                        // CSS 入力として保持（entity 非適用＝rawtext）
                        tokens.push(Token::Text(content));
                    }
                    // script の中身は捨てる（実行も保持もしない——契約）
                    tokens.push(Token::EndTag { name });
                    i = after;
                }
                continue;
            }
            // 孤立した '<' はテキストとして扱う（寛容）
            push_text(&mut tokens, "<");
            i += 1;
            continue;
        }
        // テキスト run（次の '<' まで）
        let start = i;
        while i < len && bytes[i] != b'<' {
            i += 1;
        }
        push_text(&mut tokens, &decode_entities(&input[start..i]));
    }
    tokens
}

/// 直前トークンが Text なら結合して push（隣接 Text の統合）
/// タグ名の終わり（WHATWG tag name state: 空白・`/`・`>` まで）。英数字で切ると
/// カスタム要素 `<my-app>` が要素 `my`＋属性 `-app` に割れる（T-16）。
/// すべて ASCII ゆえ多バイト文字の途中で切れない。
fn is_tag_name_end(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'/' | b'>')
}

fn push_text(tokens: &mut Vec<Token>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Token::Text(prev)) = tokens.last_mut() {
        prev.push_str(text);
        return;
    }
    tokens.push(Token::Text(String::from(text)));
}

/// `start` は '<' の位置。(トークン, 次の読み取り位置) を返す。
fn parse_start_tag(input: &str, start: usize) -> (Token, usize) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut j = start + 1;
    let name_start = j;
    while j < len && !is_tag_name_end(bytes[j]) {
        j += 1;
    }
    let name = input[name_start..j].to_ascii_lowercase();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_closing = false;

    loop {
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= len {
            break; // 未終端タグは EOF で打ち切り（寛容）
        }
        match bytes[j] {
            b'>' => {
                j += 1;
                break;
            }
            b'/' => {
                if j + 1 < len && bytes[j + 1] == b'>' {
                    self_closing = true;
                    j += 2;
                    break;
                }
                j += 1; // 孤立 '/' は読み飛ばし（寛容）
            }
            _ => {
                // 属性名
                let an_start = j;
                while j < len
                    && !bytes[j].is_ascii_whitespace()
                    && bytes[j] != b'='
                    && bytes[j] != b'>'
                    && bytes[j] != b'/'
                {
                    j += 1;
                }
                let attr_name = input[an_start..j].to_ascii_lowercase();
                while j < len && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let mut value = String::new();
                if j < len && bytes[j] == b'=' {
                    j += 1;
                    while j < len && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < len && (bytes[j] == b'"' || bytes[j] == b'\'') {
                        let quote = bytes[j];
                        j += 1;
                        let v_start = j;
                        while j < len && bytes[j] != quote {
                            j += 1;
                        }
                        value = decode_entities_in_attr(&input[v_start..j]);
                        if j < len {
                            j += 1; // 閉じ引用符
                        }
                    } else {
                        let v_start = j;
                        while j < len
                            && !bytes[j].is_ascii_whitespace()
                            && bytes[j] != b'>'
                        {
                            j += 1;
                        }
                        value = decode_entities_in_attr(&input[v_start..j]);
                    }
                }
                if !attr_name.is_empty() {
                    attrs.push((attr_name, value));
                    if attrs.len() >= MAX_ATTRS_PER_TAG {
                        // 属性上限：当該タグの残りを '>' まで読み飛ばして
                        // 打ち切る（roadmap/19 §5.1・panic せず degrade）。
                        // 1024 属性超という adversarial 入力でのみ到達するため、
                        // ここでは引用符内 '>' を尊重しない（意図的な simplicity・
                        // 最悪でも早めの '>' で復帰し断片が text に漏れるだけ）。
                        while j < len && bytes[j] != b'>' {
                            j += 1;
                        }
                        if j < len {
                            j += 1;
                        }
                        break;
                    }
                }
            }
        }
    }
    (
        Token::StartTag {
            name,
            attrs,
            self_closing,
        },
        j,
    )
}

/// `</name` （大文字小文字非区別）まで生テキストを読む。
/// 終了タグが無ければ EOF まで（寛容）。
fn read_rawtext(input: &str, from: usize, name: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let needle = name.as_bytes();
    let mut j = from;
    while j + 2 + needle.len() <= len {
        if bytes[j] == b'<'
            && bytes[j + 1] == b'/'
            && bytes[j + 2..j + 2 + needle.len()].eq_ignore_ascii_case(needle)
        {
            let content = String::from(&input[from..j]);
            let mut k = j + 2 + needle.len();
            while k < len && bytes[k] != b'>' {
                k += 1;
            }
            let after = if k < len { k + 1 } else { len };
            return (content, after);
        }
        j += 1;
    }
    (String::from(&input[from..]), len)
}
