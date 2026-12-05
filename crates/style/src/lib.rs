//! style — カスケード/継承/計算値（dom + css → styled tree）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! §CSS とスタイル解決。実装 Plan は docs/implement/04_stage3_css_style.md。
//!
//! `compute(&Dom, &[Stylesheet])` — シート順は呼び手が UA → 文書順で渡す。
//! 出力は arena index 整列の `Vec<ComputedStyle>`。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod ua;
mod value;

use alloc::vec::Vec;

use css::{Compound, Selector, Stylesheet};
use dom::{Dom, NodeId, NodeKind};

pub use ua::ua_stylesheet;
pub use value::{parse_color, Color};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    None,
}

/// 四辺の値（px 解決済み）
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    Auto,
    Px(f32),
    Percent(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub color: Color,
    pub background: Option<Color>,
    /// px。継承
    pub font_size: f32,
    /// font-weight: bold（UA シートの h1〜h6・b/strong）。継承。
    /// 描画は paint の疑似ボールド（契約 §UA シートの「太字」）
    pub bold: bool,
    pub margin: Edges,
    pub padding: Edges,
    pub border_width: Edges,
    pub border_color: Color,
    pub width: Width,
    /// border-collapse: collapse（table 要素に指定・非継承の簡易実装。
    /// layout_table が table ノードの値のみ見る——roadmap/17）
    pub border_collapse: bool,
}

pub const DEFAULT_FONT_SIZE: f32 = 16.0;

impl ComputedStyle {
    /// ルート用の初期値。初期 display は inline（CSS 仕様——
    /// ブロック性は UA シートが与える）
    pub fn initial() -> Self {
        ComputedStyle {
            display: Display::Inline,
            color: Color::BLACK,
            background: None,
            font_size: DEFAULT_FONT_SIZE,
            bold: false,
            margin: Edges::default(),
            padding: Edges::default(),
            border_width: Edges::default(),
            border_color: Color::BLACK,
            width: Width::Auto,
            border_collapse: false,
        }
    }

    /// 親から継承した初期状態（color・font_size・bold のみ継承）
    fn inherited_from(parent: &ComputedStyle) -> Self {
        ComputedStyle {
            color: parent.color,
            font_size: parent.font_size,
            bold: parent.bold,
            ..ComputedStyle::initial()
        }
    }
}

/// dom 全ノードの計算済みスタイル（arena index 整列）。
/// 非要素ノード（Text 等）には親のスタイルが入る（layout が参照）。
pub fn compute(dom: &Dom, sheets: &[Stylesheet]) -> Vec<ComputedStyle> {
    let mut styles: Vec<ComputedStyle> =
        alloc::vec![ComputedStyle::initial(); dom.node_count()];

    // (ノード, 親 style の index) を明示スタックで DFS
    let root = dom.root();
    let mut stack: Vec<(NodeId, usize)> = alloc::vec![(root, root.index())];
    while let Some((id, parent_idx)) = stack.pop() {
        let parent_style = styles[parent_idx].clone();
        let style = match &dom.node(id).kind {
            NodeKind::Element(el) => {
                compute_element(dom, id, el, &parent_style, sheets)
            }
            // Text/Comment/Document は親スタイルを引き継ぐ
            _ => parent_style,
        };
        styles[id.index()] = style;
        for &c in dom.children(id).iter().rev() {
            stack.push((c, id.index()));
        }
    }
    styles
}

/// カスケードの並べ替えキー（origin, 詳細度, 出現順）。origin: UA=0・author=1・inline=2。
type CascadeKey = (u8, (u32, u32, u32), u32);

fn compute_element(
    dom: &Dom,
    id: NodeId,
    el: &dom::Element,
    parent: &ComputedStyle,
    sheets: &[Stylesheet],
) -> ComputedStyle {
    let mut style = ComputedStyle::inherited_from(parent);

    // インラインスタイル（`style` 属性）は関数スコープで先に確保し、matched が
    // 借用しても生存させる（architecture/01 inline-style）。属性値は html tokenizer で
    // 文字参照デコード済み・parse_declarations は非デコードのため二重処理はない。
    let inline_decls: Vec<css::Declaration> = el
        .attr("style")
        .map(css::parse_declarations)
        .unwrap_or_default();

    // マッチする宣言を (origin, 詳細度, 出現順) で収集して安定ソート
    // origin: UA=0（sheets[0]）・author=1（以降）・inline=2（最優先）
    let mut matched: Vec<(CascadeKey, &css::Declaration)> = Vec::new();
    let mut order: u32 = 0;
    for (si, sheet) in sheets.iter().enumerate() {
        let origin = if si == 0 { 0u8 } else { 1u8 };
        for rule in &sheet.rules {
            // グループ内でマッチしたセレクタのうち最も高い詳細度を使う（CSS2.1 §6.4.3）
            let spec = rule
                .selectors
                .iter()
                .filter(|sel| selector_matches(dom, id, el, sel))
                .map(Selector::specificity)
                .max();
            if let Some(spec) = spec {
                for d in &rule.declarations {
                    matched.push(((origin, spec, order), d));
                }
            }
            order += 1;
        }
    }
    // インライン宣言を origin=2 で注入。順序値 order を各宣言に振り、key 自体で
    // ソース左→右を保証する（安定ソートの副作用に依存しない——例
    // `style="margin:0;margin-left:5px"` は左 5px）。詳細度は origin が支配。
    for d in &inline_decls {
        matched.push(((2, (0, 0, 0), order), d));
        order += 1;
    }
    matched.sort_by_key(|m| m.0);

    // font-size を先に確定（em 解決の基準になるため 2 パス）
    for (_, d) in &matched {
        if d.name == "font-size" {
            value::apply_font_size(&d.value, parent.font_size, &mut style);
        }
    }
    for (_, d) in &matched {
        if d.value.eq_ignore_ascii_case("inherit") {
            inherit_property(&d.name, parent, &mut style);
        } else {
            value::apply_declaration(&d.name, &d.value, &mut style);
        }
    }
    style
}

/// `inherit` は対応プロパティすべてで親の計算値を写す（CSS2.1 §6.2.1）。継承しない
/// プロパティ（margin・width 等）にも明示の `inherit` は効く。font-size は先行パスの
/// `apply_font_size` が扱う（ここで写すと後勝ちの順が崩れる）。
fn inherit_property(name: &str, parent: &ComputedStyle, style: &mut ComputedStyle) {
    match name {
        "color" => style.color = parent.color,
        "font-weight" => style.bold = parent.bold,
        "display" => style.display = parent.display,
        "background-color" | "background" => style.background = parent.background,
        "width" => style.width = parent.width,
        "margin" => style.margin = parent.margin,
        "margin-top" => style.margin.top = parent.margin.top,
        "margin-right" => style.margin.right = parent.margin.right,
        "margin-bottom" => style.margin.bottom = parent.margin.bottom,
        "margin-left" => style.margin.left = parent.margin.left,
        "padding" => style.padding = parent.padding,
        "padding-top" => style.padding.top = parent.padding.top,
        "padding-right" => style.padding.right = parent.padding.right,
        "padding-bottom" => style.padding.bottom = parent.padding.bottom,
        "padding-left" => style.padding.left = parent.padding.left,
        "border-width" => style.border_width = parent.border_width,
        "border-color" => style.border_color = parent.border_color,
        "border" => {
            style.border_width = parent.border_width;
            style.border_color = parent.border_color;
        }
        "border-collapse" => style.border_collapse = parent.border_collapse,
        _ => {}
    }
}

/// 子孫チェーンのマッチング。末尾 compound が対象要素、
/// 前方は祖先を上へ辿って探す。
fn selector_matches(dom: &Dom, id: NodeId, el: &dom::Element, sel: &Selector) -> bool {
    let Some((last, rest)) = sel.compounds.split_last() else {
        return false;
    };
    if !compound_matches(el, last) {
        return false;
    }
    // rest を右から左へ、祖先チェーンで貪欲に探す
    let mut node = dom.node(id).parent;
    let mut ci = rest.len();
    while ci > 0 {
        let Some(anc) = node else {
            return false;
        };
        if let NodeKind::Element(anc_el) = &dom.node(anc).kind {
            if compound_matches(anc_el, &rest[ci - 1]) {
                ci -= 1;
            }
        }
        node = dom.node(anc).parent;
    }
    true
}

fn compound_matches(el: &dom::Element, c: &Compound) -> bool {
    if let Some(tag) = &c.tag {
        if el.name != *tag {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if el.attr("id") != Some(id.as_str()) {
            return false;
        }
    }
    for class in &c.classes {
        let has = el
            .attr("class")
            .map(|v| v.split_ascii_whitespace().any(|c2| c2 == class))
            .unwrap_or(false);
        if !has {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn styled(html_src: &str, author_css: &str) -> (Dom, Vec<ComputedStyle>) {
        let dom = html::parse(html_src.as_bytes());
        let mut sheets = alloc::vec![ua_stylesheet()];
        if !author_css.is_empty() {
            sheets.push(css::parse_stylesheet(author_css));
        }
        let styles = compute(&dom, &sheets);
        (dom, styles)
    }

    fn style_of<'a>(
        dom: &Dom,
        styles: &'a [ComputedStyle],
        name: &str,
    ) -> &'a ComputedStyle {
        let id = dom.find_first(name).expect(name);
        &styles[id.index()]
    }

    #[test]
    fn ua_defaults_h1_a_head() {
        let (d, s) = styled(
            "<head><title>t</title></head><body><h1>x</h1><a href=y>z</a></body>",
            "",
        );
        assert_eq!(style_of(&d, &s, "h1").font_size, 32.0);
        assert!(style_of(&d, &s, "h1").bold);
        assert_eq!(style_of(&d, &s, "h1").display, Display::Block);
        assert_eq!(style_of(&d, &s, "a").color, Color::rgb(0x00, 0x00, 0xEE));
        assert_eq!(style_of(&d, &s, "a").display, Display::Inline);
        assert_eq!(style_of(&d, &s, "head").display, Display::None);
        assert_eq!(style_of(&d, &s, "body").margin.left, 8.0);
    }

    #[test]
    fn border_collapse_parsed() {
        // collapse → true・separate/未指定 → false（roadmap/17）
        let (d, s) = styled(
            "<table><tr><td>x</td></tr></table>",
            "table { border-collapse: collapse }",
        );
        assert!(style_of(&d, &s, "table").border_collapse);
        assert!(!style_of(&d, &s, "td").border_collapse, "非継承（td は false）");

        let (d2, s2) = styled(
            "<table><tr><td>x</td></tr></table>",
            "table { border-collapse: separate }",
        );
        assert!(!style_of(&d2, &s2, "table").border_collapse);

        // 未指定はデフォルト false
        let (d3, s3) = styled("<table><tr><td>x</td></tr></table>", "");
        assert!(!style_of(&d3, &s3, "table").border_collapse);
    }

    #[test]
    fn author_beats_ua_and_specificity_wins() {
        let (d, s) = styled(
            r#"<p id="i" class="c">x</p>"#,
            "p { color: red } .c { color: blue } #i { color: green } ",
        );
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0, 0x80, 0));
    }

    #[test]
    fn later_rule_wins_same_specificity() {
        let (d, s) = styled("<p>x</p>", "p { color: red } p { color: blue }");
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0, 0, 0xFF));
    }

    #[test]
    fn inline_style_beats_selector_and_ua() {
        // inline(origin=2) が author セレクタ(origin=1) に勝つ
        let (d, s) = styled(
            r#"<p style="color:red">x</p>"#,
            "p { color: blue }",
        );
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0xFF, 0, 0));
        // inline が UA(origin=0) にも勝つ（UA: a{color:#00EE}）
        let (d2, s2) = styled(r#"<a href=y style="color:black">z</a>"#, "");
        assert_eq!(style_of(&d2, &s2, "a").color, Color::rgb(0, 0, 0));
    }

    #[test]
    fn inline_display_none() {
        let (d, s) = styled(r#"<p style="display:none">x</p>"#, "");
        assert_eq!(style_of(&d, &s, "p").display, Display::None);
    }

    #[test]
    fn inline_font_size_percent_on_parent() {
        // 親 div の font-size 20px に対し inline 150% → 30px（em 基準 2 パス）
        let (d, s) = styled(
            r#"<div style="font-size:20px"><p style="font-size:150%">x</p></div>"#,
            "",
        );
        assert_eq!(style_of(&d, &s, "p").font_size, 30.0);
    }

    #[test]
    fn inline_same_property_last_wins() {
        // 同一プロパティ二重指定はソース後方が勝つ（M1: order で保証）
        let (d, s) = styled(r#"<p style="color:red;color:blue">x</p>"#, "");
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0, 0, 0xFF));
    }

    #[test]
    fn inline_shorthand_then_longhand_order() {
        // margin ショートハンド → margin-left ロングハンドの順で左 5px（M1）
        let (d, s) = styled(r#"<p style="margin:0;margin-left:5px">x</p>"#, "");
        let p = style_of(&d, &s, "p");
        assert_eq!(p.margin.left, 5.0);
        assert_eq!(p.margin.top, 0.0);
    }

    #[test]
    fn inline_multiple_and_unknown_ignored() {
        let (d, s) = styled(
            r#"<p style="color:red;background-color:silver;position:absolute">x</p>"#,
            "",
        );
        let p = style_of(&d, &s, "p");
        assert_eq!(p.color, Color::rgb(0xFF, 0, 0));
        assert_eq!(p.background, Some(Color::rgb(0xC0, 0xC0, 0xC0)));
        // position は未対応で無視（panic せず・display 既定 block のまま）
        assert_eq!(p.display, Display::Block);
    }

    #[test]
    fn no_style_attr_unchanged() {
        // style 無し要素は従来どおり（selector 由来のみ）
        let (d, s) = styled("<p>x</p>", "p { color: green }");
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0, 0x80, 0));
    }

    #[test]
    fn inheritance_color_and_font_size() {
        let (d, s) = styled(
            "<div><p><b>x</b></p></div>",
            "div { color: #112233; font-size: 20px }",
        );
        let b = style_of(&d, &s, "b");
        assert_eq!(b.color, Color::rgb(0x11, 0x22, 0x33));
        assert_eq!(b.font_size, 20.0);
        assert!(b.bold); // UA シートの b { font-weight: bold }
    }

    /// 明示の `inherit` は後勝ちの順で親の値に戻す（UA の b{bold} より詳細度の高い inherit）。
    #[test]
    fn explicit_inherit_takes_parent_value() {
        let (d, s) = styled(
            "<div><b>x</b></div>",
            "div { font-size: 30px; margin: 7px } div b { font-weight: inherit; font-size: inherit; margin: inherit } b { font-size: 10px }",
        );
        let b = style_of(&d, &s, "b");
        assert!(!b.bold);
        assert_eq!(b.font_size, 30.0);
        assert_eq!(b.margin.left, 7.0);
    }

    /// グループの詳細度はマッチしたうちの最大（先頭のセレクタではない）。
    #[test]
    fn group_uses_highest_matching_specificity() {
        let (d, s) = styled(
            "<p id=\"x\" class=\"c\">t</p>",
            "p, #x { color: green } .c { color: red }",
        );
        assert_eq!(style_of(&d, &s, "p").color, Color::rgb(0, 0x80, 0));
    }

    #[test]
    fn em_resolution_font_size_vs_box() {
        let (d, s) = styled(
            "<div><p>x</p></div>",
            "div { font-size: 20px } p { font-size: 1.5em; margin: 1em }",
        );
        let p = style_of(&d, &s, "p");
        // font-size の em は親基準: 20 × 1.5 = 30
        assert_eq!(p.font_size, 30.0);
        // box 系の em は自要素基準: 30 × 1 = 30
        assert_eq!(p.margin.top, 30.0);
    }

    #[test]
    fn margin_shorthand_expansion() {
        let (d, s) = styled("<p>x</p>", "p { margin: 1px 2px 3px 4px }");
        let m = style_of(&d, &s, "p").margin;
        assert_eq!((m.top, m.right, m.bottom, m.left), (1.0, 2.0, 3.0, 4.0));
        let (d, s) = styled("<p>x</p>", "p { margin: 5px 10px }");
        let m = style_of(&d, &s, "p").margin;
        assert_eq!((m.top, m.right, m.bottom, m.left), (5.0, 10.0, 5.0, 10.0));
    }

    #[test]
    fn border_and_background_shorthands() {
        let (d, s) = styled(
            "<p>x</p>",
            "p { border: 2px solid red; background: #abcdef url(x.png) }",
        );
        let st = style_of(&d, &s, "p");
        assert_eq!(st.border_width.top, 2.0);
        assert_eq!(st.border_color, Color::rgb(0xFF, 0, 0));
        assert_eq!(st.background, Some(Color::rgb(0xAB, 0xCD, 0xEF)));
    }

    #[test]
    fn width_percent_and_px() {
        let (d, s) = styled("<div>x</div>", "div { width: 50% }");
        assert_eq!(style_of(&d, &s, "div").width, Width::Percent(50.0));
        let (d, s) = styled("<div>x</div>", "div { width: 300px }");
        assert_eq!(style_of(&d, &s, "div").width, Width::Px(300.0));
    }

    #[test]
    fn unknown_display_falls_back_to_block() {
        let (d, s) = styled("<div>x</div>", "div { display: flex }");
        assert_eq!(style_of(&d, &s, "div").display, Display::Block);
        let (d, s) = styled("<div>x</div>", "div { display: none }");
        assert_eq!(style_of(&d, &s, "div").display, Display::None);
    }

    #[test]
    fn descendant_selector_matches_deep() {
        let (d, s) = styled(
            "<div class=outer><ul><li><a href=x>y</a></li></ul></div>",
            ".outer a { color: red }",
        );
        assert_eq!(style_of(&d, &s, "a").color, Color::rgb(0xFF, 0, 0));
    }

    #[test]
    fn text_node_carries_parent_style() {
        let (d, s) = styled("<p>text</p>", "p { color: red }");
        let p = d.find_first("p").unwrap();
        let text_id = d.children(p)[0];
        assert_eq!(s[text_id.index()].color, Color::rgb(0xFF, 0, 0));
    }
}
