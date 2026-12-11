//! dom — DOM ノード/ツリー型（arena 方式）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md。
//! no_std で `Rc<RefCell>` を避けるため `Vec<Node>` + `NodeId` の
//! arena で持つ（実装 Plan: docs/implement/02_stage2_html_parse.md）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// arena 内のノード参照。`Dom` を跨いで使わないこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

impl NodeId {
    /// arena index（style/layout が並列配列を張るために公開）
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug)]
pub enum NodeKind {
    /// 文書ルート（合成ノード。arena の先頭に必ず 1 つ）
    Document,
    Element(Element),
    Text(String),
    Comment(String),
}

#[derive(Debug)]
pub struct Element {
    /// ASCII 小文字化済みのタグ名
    pub name: String,
    /// (小文字化済み属性名, デコード済み値) の出現順リスト
    pub attrs: Vec<(String, String)>,
}

impl Element {
    /// 属性値の取得（同名重複は最初の 1 つ）
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub kind: NodeKind,
}

/// DOM ツリー本体。生成時に Document ルートを 1 つ持つ。
pub struct Dom {
    nodes: Vec<Node>,
}

impl Dom {
    pub fn new() -> Self {
        let root = Node {
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Document,
        };
        Dom {
            nodes: alloc::vec![root],
        }
    }

    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0]
    }

    pub fn create(&mut self, kind: NodeKind) -> NodeId {
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            kind,
        });
        NodeId(self.nodes.len() - 1)
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.nodes[child.0].parent = Some(parent);
        self.nodes[parent.0].children.push(child);
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id.0].children
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// arena index（shell が受け取った `usize`）から NodeId を作る。範囲外は None。
    pub fn id(&self, index: usize) -> Option<NodeId> {
        (index < self.nodes.len()).then_some(NodeId(index))
    }

    /// 要素の属性を設定する（同名が在れば最初の 1 つを書き換え・無ければ末尾に足す）。
    /// 要素でなければ何もしない。フォーム部品の値の保持に使う（architecture/01 §4 forms-get）。
    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        if let NodeKind::Element(el) = &mut self.nodes[id.0].kind {
            match el.attrs.iter_mut().find(|(n, _)| n == name) {
                Some((_, v)) => *v = String::from(value),
                None => el.attrs.push((String::from(name), String::from(value))),
            }
        }
    }

    /// 要素の属性を取り除く（同名はすべて）。要素でなければ何もしない。
    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        if let NodeKind::Element(el) = &mut self.nodes[id.0].kind {
            el.attrs.retain(|(n, _)| n != name);
        }
    }

    /// 子孫の Text を文書順に連結（`<title>` の取り出し等）。
    /// 敵対的な深い入れ子でのスタックオーバーフローを避けるため
    /// 再帰でなく明示スタックで走査する。
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        let mut stack: Vec<NodeId> = alloc::vec![id];
        while let Some(n) = stack.pop() {
            match &self.nodes[n.0].kind {
                NodeKind::Text(t) => out.push_str(t),
                _ => {
                    // 文書順を保つため子を逆順に積む
                    for &c in self.nodes[n.0].children.iter().rev() {
                        stack.push(c);
                    }
                }
            }
        }
        out
    }

    /// 名前一致する最初の要素を文書順で探す（`<title>`・`<style>` 等）
    pub fn find_first(&self, name: &str) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = alloc::vec![self.root()];
        while let Some(n) = stack.pop() {
            if let NodeKind::Element(el) = &self.nodes[n.0].kind {
                if el.name == name {
                    return Some(n);
                }
            }
            for &c in self.nodes[n.0].children.iter().rev() {
                stack.push(c);
            }
        }
        None
    }
}

impl Default for Dom {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn el(name: &str) -> NodeKind {
        NodeKind::Element(Element {
            name: name.to_string(),
            attrs: Vec::new(),
        })
    }

    #[test]
    fn tree_construction_and_text_content() {
        let mut dom = Dom::new();
        let p = dom.create(el("p"));
        dom.append_child(dom.root(), p);
        let t1 = dom.create(NodeKind::Text("こんにちは".to_string()));
        let b = dom.create(el("b"));
        let t2 = dom.create(NodeKind::Text("世界".to_string()));
        dom.append_child(p, t1);
        dom.append_child(p, b);
        dom.append_child(b, t2);
        assert_eq!(dom.text_content(dom.root()), "こんにちは世界");
        assert_eq!(dom.children(p).len(), 2);
        assert_eq!(dom.node(t1).parent, Some(p));
    }

    #[test]
    fn attr_lookup() {
        let e = Element {
            name: "a".to_string(),
            attrs: alloc::vec![
                ("href".to_string(), "/x".to_string()),
                ("class".to_string(), "big".to_string()),
            ],
        };
        assert_eq!(e.attr("href"), Some("/x"));
        assert_eq!(e.attr("id"), None);
    }

    #[test]
    fn find_first_in_document_order() {
        let mut dom = Dom::new();
        let head = dom.create(el("head"));
        dom.append_child(dom.root(), head);
        let title = dom.create(el("title"));
        dom.append_child(head, title);
        let t = dom.create(NodeKind::Text("見出し".to_string()));
        dom.append_child(title, t);
        let found = dom.find_first("title").unwrap();
        assert_eq!(dom.text_content(found), "見出し");
        assert!(dom.find_first("video").is_none());
    }
}
