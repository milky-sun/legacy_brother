//! ツリービルダ（architecture/01 §HTML パース契約）。
//!
//! open 要素スタックで入れ子を管理。void 要素・暗黙の終了タグ・
//! 不一致 EndTag の無視・EOF の暗黙クローズで寛容に回復する。

use alloc::string::String;
use alloc::vec::Vec;

use dom::{Dom, Element, NodeId, NodeKind};

use crate::tokenizer::Token;

/// 子を持たない void 要素（push しない）
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link",
    "meta", "param", "source", "track", "wbr",
];

/// 同名の連続で前の要素を暗黙クローズする要素
const CLOSE_SAME: &[&str] = &["p", "li", "dt", "dd", "option", "tr", "td", "th"];

/// 開始時に、開いている <p> を暗黙クローズするブロック要素
const BLOCK_CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "div", "dl", "fieldset",
    "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr",
    "main", "nav", "ol", "p", "pre", "section", "table", "ul",
];

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

pub fn build(tokens: Vec<Token>) -> Dom {
    let mut dom = Dom::new();
    // (ノード, タグ名) の open スタック。底は Document ルート
    let mut stack: Vec<(NodeId, String)> =
        alloc::vec![(dom.root(), String::new())];

    // `<pre>`・`<listing>` の直後の改行 1 つは捨てる（WHATWG「in body」: 次のトークンが LF なら
    // 無視）。ソースを読みやすく `<pre>\ncode` と書く慣習のため。残すと先頭に空行が出る（T-16）。
    let mut drop_lf_in: Option<NodeId> = None;
    for tok in tokens {
        let drop_lf = drop_lf_in.take();
        match tok {
            Token::Text(t) => {
                let parent = stack.last().unwrap().0;
                let t = match drop_lf {
                    Some(pre) if pre == parent => t
                        .strip_prefix("\r\n")
                        .or_else(|| t.strip_prefix('\n'))
                        .unwrap_or(&t),
                    _ => &t,
                };
                append_text(&mut dom, parent, t);
            }
            Token::Comment(c) => {
                let parent = stack.last().unwrap().0;
                let n = dom.create(NodeKind::Comment(c));
                dom.append_child(parent, n);
            }
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                // 暗黙の終了タグ（同名連続）
                if CLOSE_SAME.contains(&name.as_str())
                    && stack.last().map(|(_, n)| n == &name).unwrap_or(false)
                {
                    stack.pop();
                }
                // ブロック開始は開いている <p> を閉じる
                if BLOCK_CLOSES_P.contains(&name.as_str())
                    && stack.last().map(|(_, n)| n == "p").unwrap_or(false)
                {
                    stack.pop();
                }
                // 見出し同士の相互クローズ
                if is_heading(&name)
                    && stack
                        .last()
                        .map(|(_, n)| is_heading(n))
                        .unwrap_or(false)
                {
                    stack.pop();
                }
                let parent = stack.last().unwrap().0;
                let id = dom.create(NodeKind::Element(Element {
                    name: name.clone(),
                    attrs,
                }));
                dom.append_child(parent, id);
                if !self_closing && !VOID.contains(&name.as_str()) {
                    if matches!(name.as_str(), "pre" | "listing") {
                        drop_lf_in = Some(id);
                    }
                    stack.push((id, name));
                }
            }
            Token::EndTag { name } => {
                // 上から一致を探して pop。無ければ無視（寛容）。
                // ルート（pos 0）は絶対に pop しない
                if let Some(pos) =
                    stack.iter().rposition(|(_, n)| n == &name)
                {
                    if pos > 0 {
                        stack.truncate(pos);
                    }
                }
            }
        }
    }
    // EOF: スタック残りは暗黙クローズ（何もしなくてよい）
    dom
}

/// 直前の子が Text なら結合して追加（隣接 Text の統合）
fn append_text(dom: &mut Dom, parent: NodeId, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(&last) = dom.children(parent).last() {
        if let NodeKind::Text(t) = &mut dom.node_mut(last).kind {
            t.push_str(text);
            return;
        }
    }
    let n = dom.create(NodeKind::Text(String::from(text)));
    dom.append_child(parent, n);
}
