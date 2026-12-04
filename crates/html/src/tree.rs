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

/// 同名の連続で前の要素を暗黙クローズする要素（スタックの頂上だけ見る簡略）。
/// `p`・`li`・`dd`・`dt`・表の行とセルは WHATWG の規則で別に扱う（下の関数）。
const CLOSE_SAME: &[&str] = &["option"];

/// 開始時に、開いている `<p>` を閉じる要素（WHATWG「in body」で "close a p element" するもの全部・T-23）
const BLOCK_CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div",
    "dl", "fieldset", "figcaption", "figure", "footer", "header", "hgroup", "main", "menu",
    "nav", "ol", "p", "search", "section", "summary", "ul", "h1", "h2", "h3", "h4", "h5", "h6",
    "pre", "listing", "form", "li", "dd", "dt", "plaintext", "table", "hr", "xmp",
];

/// `<p>` を探すときに越えない境界（WHATWG「button scope」の要素のうち HTML のもの）。
const BUTTON_SCOPE: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template", "button",
];

/// WHATWG の "special" 要素。`<li>`・`<dd>`/`<dt>` の暗黙クローズの探索はここで止まる
/// （`address`・`div`・`p` は越える）。
const SPECIAL: &[&str] = &[
    "address", "applet", "area", "article", "aside", "base", "basefont", "bgsound", "blockquote",
    "body", "br", "button", "caption", "center", "col", "colgroup", "dd", "details", "dir",
    "div", "dl", "dt", "embed", "fieldset", "figcaption", "figure", "footer", "form", "frame",
    "frameset", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html",
    "iframe", "img", "input", "keygen", "li", "link", "listing", "main", "marquee", "menu",
    "meta", "nav", "noembed", "noframes", "noscript", "object", "ol", "p", "param", "plaintext",
    "pre", "script", "search", "section", "select", "source", "style", "summary", "table",
    "tbody", "td", "template", "textarea", "tfoot", "th", "thead", "title", "tr", "track", "ul",
    "wbr", "xmp",
];

/// 開いている `<p>` を button scope の中で探し、あればそれより上ごと閉じる。
/// 頂上だけ見ると `<p><span><div>` で `<p>` が閉じない（T-23）。
fn close_p_in_button_scope(stack: &mut Vec<(NodeId, String)>) {
    for pos in (1..stack.len()).rev() {
        let n = stack[pos].1.as_str();
        if n == "p" {
            stack.truncate(pos);
            return;
        }
        if BUTTON_SCOPE.contains(&n) {
            return;
        }
    }
}

/// `<li>`（`names`＝["li"]）・`<dd>`/`<dt>` の開始で、開いている同種を閉じる（WHATWG）。
/// special 要素（`address`・`div`・`p` を除く）に当たったら止める＝入れ子のリストは壊さない。
fn close_list_item(stack: &mut Vec<(NodeId, String)>, names: &[&str]) {
    for pos in (1..stack.len()).rev() {
        let n = stack[pos].1.as_str();
        if names.contains(&n) {
            stack.truncate(pos);
            return;
        }
        if SPECIAL.contains(&n) && !matches!(n, "address" | "div" | "p") {
            return;
        }
    }
}

/// 表の構造要素の開始で、直近の `<table>` より上に開いている `closes` のうち一番下（table に近い）
/// から上を閉じる。`</td></tr>` を省いた `<tr><td>a<tr>` で次の行がセルの中に入れ子にならない
/// （WHATWG「in table」系の挿入モードの簡略・入れ子の表は越えない・T-23）。
fn close_table_parts(stack: &mut Vec<(NodeId, String)>, closes: &[&str]) {
    let Some(table) = stack.iter().rposition(|(_, n)| n == "table") else {
        return;
    };
    if let Some(off) = stack[table + 1..].iter().position(|(_, n)| closes.contains(&n.as_str())) {
        stack.truncate(table + 1 + off);
    }
}

/// 要素を作ってスタック頂上の子にし、push する（暗黙の `tbody`・`tr` 用）。
fn insert_implied(dom: &mut Dom, stack: &mut Vec<(NodeId, String)>, name: &str) {
    let parent = stack.last().unwrap().0;
    let id = dom.create(NodeKind::Element(Element {
        name: String::from(name),
        attrs: Vec::new(),
    }));
    dom.append_child(parent, id);
    stack.push((id, String::from(name)));
}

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
                // `<li>`・`<dd>`/`<dt>` は開いている同種を閉じる（WHATWG・入れ子を越えない）
                match name.as_str() {
                    "li" => close_list_item(&mut stack, &["li"]),
                    "dd" | "dt" => close_list_item(&mut stack, &["dd", "dt"]),
                    "tr" => close_table_parts(&mut stack, &["tr", "td", "th"]),
                    "td" | "th" => close_table_parts(&mut stack, &["td", "th"]),
                    "tbody" | "thead" | "tfoot" | "caption" | "colgroup" => close_table_parts(
                        &mut stack,
                        &["tbody", "thead", "tfoot", "tr", "td", "th", "caption", "colgroup"],
                    ),
                    // `<button>` の中の `<button>` は外側を閉じる（WHATWG）
                    "button" => {
                        if let Some(pos) = stack.iter().rposition(|(_, n)| n == "button") {
                            if pos > 0 {
                                stack.truncate(pos);
                            }
                        }
                    }
                    _ => {}
                }
                // ブロック開始は開いている <p> を閉じる（button scope の中を探す）
                if BLOCK_CLOSES_P.contains(&name.as_str()) {
                    close_p_in_button_scope(&mut stack);
                }
                // 暗黙の `<tbody>`・`<tr>`（WHATWG「in table」）: `<table>` 直下の行・セルを
                // 行グループに入れる。layout は tbody を行グループとして読む（T-23）
                let top = stack.last().map(|(_, n)| n.as_str()).unwrap_or("");
                match (name.as_str(), top) {
                    ("tr", "table") => insert_implied(&mut dom, &mut stack, "tbody"),
                    ("td" | "th", "table") => {
                        insert_implied(&mut dom, &mut stack, "tbody");
                        insert_implied(&mut dom, &mut stack, "tr");
                    }
                    ("td" | "th", "tbody" | "thead" | "tfoot") => {
                        insert_implied(&mut dom, &mut stack, "tr")
                    }
                    _ => {}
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
