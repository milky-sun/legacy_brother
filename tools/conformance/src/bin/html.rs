//! html を html5lib-tests（tokenizer）と WPT html/syntax/parsing（tree construction）で測る（T-16・T-23）。
//!
//! 使い方: `html <data dir> [詳細の出力 dir]`（data dir は tools/conformance.sh が版を固定して作る）。
//! tokenizer は crate の外に公開されていないので、ソースを `#[path]` で取り込んで測る（crate は無改変）。
use dom::{Dom, NodeId, NodeKind};
extern crate alloc;
#[path = "../../../../crates/html/src/entities.rs"]
mod entities;
#[path = "../../../../crates/html/src/entity_table.rs"]
mod entity_table;
#[allow(dead_code)]
#[path = "../../../../crates/html/src/tokenizer.rs"]
mod tokenizer;
use tokenizer::{tokenize, Token};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Instant;

// ---- 範囲の切り方（測る前に固定）----
// 共通: <script>（中身を捨てる契約）・foreign content（svg/math）・template・frameset・
// RCDATA/RAWTEXT 要素（textarea/title/xmp/plaintext/iframe/noembed/noframes/noscript）は範囲外。
const OOS_TAGS: &[&str] = &["<script", "<svg", "<math", "<template", "<frameset", "<frame", "<textarea", "<title", "<xmp", "<plaintext", "<iframe", "<noembed", "<noframes", "<noscript", "<![cdata["];
fn oos(data: &str) -> bool {
    let l = data.to_ascii_lowercase();
    OOS_TAGS.iter().any(|t| l.contains(t))
}
fn uses_other_named_entity(s: &str) -> bool {
    let b = s.as_bytes();
    (0..b.len()).any(|i| {
        if b[i] != b'&' || i + 1 >= b.len() || !b[i + 1].is_ascii_alphabetic() { return false; }
        let run = b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        !entity_table::NAMED.iter().any(|(n, _, _)| *n == &s[i + 1..i + 1 + run])
    })
}
fn has_custom_tag(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'<' && (b[i + 1].is_ascii_alphabetic() || (b[i + 1] == b'/' )) {
            let mut j = i + 1 + (b[i + 1] == b'/') as usize;
            while j < b.len() && b[j].is_ascii_alphanumeric() { j += 1; }
            if j < b.len() && !matches!(b[j], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'>') { return true; }
        }
        i += 1;
    }
    false
}

fn classify(data: &str) -> &'static str {
    if uses_other_named_entity(data) { "名前付き文字参照（HTML 4.01 の集合の外）" }
    else if has_custom_tag(data) { "タグ名に英数字以外（カスタム要素など）" }
    else { "その他" }
}

// ---- tokenizer ----
fn tok_expected(out: &Value) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for t in out.as_array().unwrap() {
        let a = t.as_array().unwrap();
        match a[0].as_str().unwrap() {
            "DOCTYPE" => {}
            "Character" => push_chars(&mut v, a[1].as_str().unwrap()),
            "Comment" => v.push(format!("C:{}", a[1].as_str().unwrap())),
            "EndTag" => v.push(format!("E:{}", a[1].as_str().unwrap())),
            "StartTag" => {
                let attrs: BTreeMap<String, String> = a[2].as_object().unwrap().iter().map(|(k, x)| (k.clone(), x.as_str().unwrap().to_string())).collect();
                let sc = a.get(3).and_then(Value::as_bool).unwrap_or(false);
                v.push(format!("S:{}{:?}{}", a[1].as_str().unwrap(), attrs, if sc { "/" } else { "" }));
            }
            _ => {}
        }
    }
    v
}
fn push_chars(v: &mut Vec<String>, s: &str) {
    if let Some(last) = v.last_mut() { if let Some(t) = last.strip_prefix("T:") { *last = format!("T:{t}{s}"); return; } }
    v.push(format!("T:{s}"));
}
fn tok_ours(input: &str) -> Vec<String> {
    let mut v = Vec::new();
    for t in tokenize(input) {
        match t {
            Token::Text(s) => push_chars(&mut v, &s),
            Token::Comment(c) => v.push(format!("C:{c}")),
            Token::EndTag { name } => v.push(format!("E:{name}")),
            Token::StartTag { name, attrs, self_closing } => {
                let mut m = BTreeMap::new();
                for (k, x) in attrs { m.entry(k).or_insert(x); }
                v.push(format!("S:{name}{m:?}{}", if self_closing { "/" } else { "" }));
            }
        }
    }
    v
}

// ---- tree ----
fn ser(dom: &Dom, id: NodeId, depth: usize, out: &mut Vec<String>) {
    for &c in dom.children(id) {
        let ind = "  ".repeat(depth);
        match &dom.node(c).kind {
            NodeKind::Element(e) => {
                if matches!(e.name.as_str(), "html" | "head" | "body") { ser(dom, c, depth, out); continue; }
                out.push(format!("{ind}<{}>", e.name));
                let mut a: Vec<_> = e.attrs.clone(); a.sort(); a.dedup_by(|x, y| x.0 == y.0);
                for (k, x) in a { out.push(format!("{ind}  {k}=\"{x}\"")); }
                ser(dom, c, depth + 1, out);
            }
            NodeKind::Text(t) => push_text(out, &ind, t),
            NodeKind::Comment(t) => out.push(format!("{ind}<!-- {t} -->")),
            NodeKind::Document => {}
        }
    }
}
fn push_text(out: &mut Vec<String>, ind: &str, t: &str) {
    if t.trim_matches(|c: char| c.is_ascii_whitespace()).is_empty() { return; } // 空白だけの Text は比較しない
    let line = format!("{ind}\"{t}\"");
    if let Some(last) = out.last_mut() { if last.starts_with(&format!("{ind}\"")) && last.ends_with('"') { last.pop(); last.push_str(&format!("{t}\"")); return; } }
    out.push(line);
}
/// 期待木: html/head/body を外して子を持ち上げ、DOCTYPE と空白だけの Text を落とす。
fn expected_tree(doc: &str) -> Vec<String> {
    // 行を (深さ, 本文) に。複数行 Text は結合。
    let mut items: Vec<(usize, String)> = Vec::new();
    for line in doc.lines() {
        if let Some(rest) = line.strip_prefix("| ") {
            let d = rest.len() - rest.trim_start().len();
            items.push((d / 2, rest.trim_start().to_string()));
        } else if let Some(last) = items.last_mut() { last.1.push('\n'); last.1.push_str(line); }
    }
    let mut out = Vec::new();
    let mut lift: Vec<usize> = Vec::new(); // 外した wrapper の深さ
    for (d, body) in items {
        while lift.last().is_some_and(|&w| d <= w) { lift.pop(); }
        let nd = d - lift.len();
        if body.starts_with("<!DOCTYPE") { continue; }
        if matches!(body.as_str(), "<html>" | "<head>" | "<body>") { lift.push(d); continue; }
        let ind = "  ".repeat(nd);
        if body.starts_with('"') { push_text(&mut out, &ind, &body[1..body.len() - 1]); } else { out.push(format!("{ind}{body}")); }
    }
    // 持ち上げで同じ深さに並んだ Text を結合
    out
}

fn main() {
    let base = std::env::args().nth(1).expect("data dir");
    let out = std::env::args().nth(2);
    std::panic::set_hook(Box::new(|_| {}));
    // tokenizer
    let mut cnt: BTreeMap<String, usize> = BTreeMap::new();
    let mut ex: BTreeMap<String, String> = BTreeMap::new();
    let mut all: Vec<String> = Vec::new();
    for f in std::fs::read_dir(format!("{base}/html5lib-tests/tokenizer")).unwrap() {
        let p = f.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("test") { continue; }
        let j: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let Some(tests) = j.get("tests").and_then(Value::as_array) else { continue };
        for t in tests {
            let input = t["input"].as_str().unwrap();
            let data_state = t.get("initialStates").map_or(true, |s| s.as_array().unwrap().iter().any(|x| x == "Data state"));
            if !data_state || t.get("doubleEscaped").is_some() || t.get("lastStartTag").is_some() || oos(input) { *cnt.entry("tok 範囲外".into()).or_default() += 1; continue; }
            let want = tok_expected(&t["output"]);
            let r = std::panic::catch_unwind(|| tok_ours(input));
            let key = match r { Err(_) => "tok panic".to_string(), Ok(got) if got == want => "tok 一致".into(), Ok(got) => { let k = format!("tok 不一致:{}", classify(input)); ex.entry(k.clone()).or_insert(format!("{input:?}\n      期待 {want:?}\n      実際 {got:?}")); k } };
            all.push(format!("tok {input:?} => {}", key.starts_with("tok 一致")));
            *cnt.entry(key).or_default() += 1;
        }
    }
    // tree
    let dir = format!("{base}/wpt-parsing/html/syntax/parsing/resources");
    let mut slow = 0;
    let mut dump: Vec<String> = Vec::new();
    for f in std::fs::read_dir(&dir).unwrap() {
        let p = f.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("dat") { continue; }
        let txt = std::fs::read_to_string(&p).unwrap();
        for block in txt.split("\n\n#data\n").map(|b| b.trim_start_matches("#data\n")) {
            let Some((data, rest)) = block.split_once("\n#errors") else { continue };
            if rest.contains("#document-fragment") || rest.contains("#script-on") || oos(data) { *cnt.entry("tree 範囲外".into()).or_default() += 1; continue; }
            let Some((_, doc)) = rest.split_once("#document\n") else { continue };
            let want = expected_tree(doc);
            let t0 = Instant::now();
            let r = std::panic::catch_unwind(|| { let d = html::parse(data.as_bytes()); let mut o = Vec::new(); ser(&d, d.root(), 0, &mut o); o });
            if t0.elapsed().as_millis() > 200 { slow += 1; }
            let key = match r { Err(_) => "tree panic".to_string(), Ok(got) if got == want => "tree 一致".into(), Ok(got) => { let k = format!("tree 不一致:{}", classify(data)); dump.push(format!("{data:?}\n  期待 {want:?}\n  実際 {got:?}")); ex.entry(k.clone()).or_insert(format!("{data:?}\n      期待 {want:?}\n      実際 {got:?}")); k } };
            all.push(format!("tree {data:?} => {}", key.starts_with("tree 一致")));
            *cnt.entry(key).or_default() += 1;
        }
    }
    if let Some(o) = &out { std::fs::write(format!("{o}/html_all.txt"), all.join("\n")).unwrap(); }
    if let Some(o) = &out { std::fs::write(format!("{o}/html_tree_fail.txt"), dump.join("\n")).unwrap(); }
    for (k, n) in &cnt { println!("{k}: {n}"); }
    println!("200ms 超: {slow}");
    let g = |k: &str| cnt.get(k).copied().unwrap_or(0);
    println!("SCORE html_tok={} html_tree={} html_panic={} html_slow={slow}", g("tok 一致"), g("tree 一致"), g("tok panic") + g("tree panic"));
    if out.is_some() { for (k, e) in &ex { println!("[{k}] {e}"); } }
}
