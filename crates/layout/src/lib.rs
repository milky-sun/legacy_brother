//! layout — ボックスツリー＋ブロック/インライン整形。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md
//! §レイアウト。実装 Plan は docs/implement/05_stage4_layout.md。
//!
//! - `TextMeasurer` ＝ paint と共有する計測インタフェース（契約）
//! - 空白正規化・Latin 単語/CJK 文字の混在折り返しは inline モジュール
//! - マージン相殺は非対応（意図的簡略——Plan）

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod inline;

use alloc::string::String;
use alloc::vec::Vec;

use dom::{Dom, NodeId, NodeKind};
use style::{Color, ComputedStyle, Display, Edges, Width};

/// テキスト計測（paint が fontdue で実装・テストは固定幅フェイク）
pub trait TextMeasurer {
    fn char_advance(&mut self, c: char, px: f32, bold: bool) -> f32;
    fn line_metrics(&mut self, px: f32) -> LineMetrics;
}

#[derive(Debug, Clone, Copy)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// ブロックの描画情報（背景・ボーダー。paint の入力）
#[derive(Debug)]
pub struct BlockBox {
    /// dom arena index
    pub node: usize,
    pub border_rect: Rect,
    pub background: Option<Color>,
    pub border_width: Edges,
    pub border_color: Color,
}

/// 配置済みテキスト
#[derive(Debug)]
pub struct TextRun {
    pub text: String,
    pub x: f32,
    /// ベースライン y（グリフ配置の基準）
    pub baseline: f32,
    pub size: f32,
    pub bold: bool,
    pub color: Color,
    /// 最近傍 `<a>` の arena index（href 解決は engine の責務）
    pub link: Option<usize>,
    /// 占有矩形（リンク領域・選択に使用）
    pub rect: Rect,
}

#[derive(Debug, Default)]
pub struct LayoutTree {
    /// 文書順（親が先）＝描画順
    pub blocks: Vec<BlockBox>,
    pub runs: Vec<TextRun>,
    /// コンテンツ全体の高さ
    pub height: f32,
}

/// 再帰深さ上限（敵対的入れ子でのスタックオーバーフロー予防）
const MAX_DEPTH: usize = 256;

pub(crate) struct Ctx<'a> {
    pub dom: &'a Dom,
    pub styles: &'a [ComputedStyle],
    pub measurer: &'a mut dyn TextMeasurer,
}

/// styled DOM → 幾何付き layout tree
pub fn layout(
    dom: &Dom,
    styles: &[ComputedStyle],
    viewport_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> LayoutTree {
    let mut tree = LayoutTree::default();
    let mut ctx = Ctx {
        dom,
        styles,
        measurer,
    };
    let width = viewport_width.max(0.0);
    let y = layout_children(&mut ctx, &mut tree, dom.root(), 0.0, 0.0, width, 0);
    tree.height = y.max(0.0);
    tree
}

/// コンテナの子を縦に積む。連続する inline レベルの子はグループ化して
/// インライン整形へ。戻り値は次の y。
fn layout_children(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: NodeId,
    x: f32,
    y: f32,
    width: f32,
    depth: usize,
) -> f32 {
    if depth > MAX_DEPTH {
        return y;
    }
    let mut cur_y = y;
    let mut group: Vec<NodeId> = Vec::new();
    for &child in ctx.dom.children(node) {
        match &ctx.dom.node(child).kind {
            NodeKind::Comment(_) | NodeKind::Document => {}
            NodeKind::Text(_) => group.push(child),
            NodeKind::Element(_) => {
                match ctx.styles[child.index()].display {
                    Display::None => {}
                    Display::Inline => group.push(child),
                    Display::Block => {
                        cur_y = inline::flush_group(
                            ctx, tree, &group, x, cur_y, width,
                        );
                        group.clear();
                        cur_y = layout_block(
                            ctx, tree, child, x, cur_y, width, depth + 1,
                        );
                    }
                }
            }
        }
    }
    inline::flush_group(ctx, tree, &group, x, cur_y, width)
}

/// ブロック要素 1 つのレイアウト。戻り値は margin 込みの次の y。
fn layout_block(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: NodeId,
    container_x: f32,
    y: f32,
    container_width: f32,
    depth: usize,
) -> f32 {
    let st = ctx.styles[node.index()].clone();
    let margin = st.margin;
    let border = st.border_width;
    let padding = st.padding;

    let content_width = match st.width {
        Width::Auto => (container_width
            - margin.left
            - margin.right
            - border.left
            - border.right
            - padding.left
            - padding.right)
            .max(0.0),
        Width::Px(w) => w.max(0.0),
        Width::Percent(p) => (container_width * p / 100.0).max(0.0),
    };

    let border_x = container_x + margin.left;
    let border_y = y + margin.top;
    let content_x = border_x + border.left + padding.left;
    let content_y = border_y + border.top + padding.top;

    // 背景は子より先に描く必要があるため、先に枠を予約して後で矩形を確定
    let block_index = tree.blocks.len();
    tree.blocks.push(BlockBox {
        node: node.index(),
        border_rect: Rect::default(),
        background: st.background,
        border_width: border,
        border_color: st.border_color,
    });

    let after = layout_children(
        ctx, tree, node, content_x, content_y, content_width, depth,
    );
    let content_height = (after - content_y).max(0.0);
    let border_w =
        border.left + padding.left + content_width + padding.right + border.right;
    let border_h =
        border.top + padding.top + content_height + padding.bottom + border.bottom;
    tree.blocks[block_index].border_rect = Rect {
        x: border_x,
        y: border_y,
        w: border_w,
        h: border_h,
    };
    border_y + border_h + margin.bottom
}

/// CJK 判定（文字単位で折り返してよい文字か）。
/// CJK 統合漢字・かな・CJK 記号・全角形のコードポイント範囲。
pub fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x3000..=0x303F   // CJK 記号（句読点・括弧）
        | 0x3040..=0x309F // ひらがな
        | 0x30A0..=0x30FF // カタカナ
        | 0x3400..=0x4DBF // CJK 拡張 A
        | 0x4E00..=0x9FFF // CJK 統合漢字
        | 0xF900..=0xFAFF // CJK 互換漢字
        | 0xFF00..=0xFFEF // 全角形・半角カナ
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 固定幅フェイク計測器: ASCII=0.5em・CJK=1.0em・ascent=0.8em
    struct Fake;
    impl TextMeasurer for Fake {
        fn char_advance(&mut self, c: char, px: f32, _bold: bool) -> f32 {
            if is_cjk(c) {
                px
            } else {
                px * 0.5
            }
        }
        fn line_metrics(&mut self, px: f32) -> LineMetrics {
            LineMetrics {
                ascent: px * 0.8,
                descent: px * 0.2,
            }
        }
    }

    fn lay(html_src: &str, author_css: &str, width: f32) -> (Dom, LayoutTree) {
        let dom = html::parse(html_src.as_bytes());
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(author_css));
        let styles = style::compute(&dom, &sheets);
        let tree = layout(&dom, &styles, width, &mut Fake);
        (dom, tree)
    }

    // テスト用の余白ゼロ・fs10 の基本シート
    const FLAT: &str =
        "body{margin:0;font-size:10px} p,h1,div,ul,ol,li{margin:0;padding:0}";

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn block_stacking_with_margins() {
        let (_, t) = lay(
            "<body><p>a</p><p>b</p></body>",
            "body{margin:0;font-size:10px} p{margin:5px 0;padding:0}",
            100.0,
        );
        let runs = &t.runs;
        assert_eq!(runs.len(), 2);
        // p1: margin.top 5 → 行 y=5..17、margin.bottom 5 → 22。
        // p2: 22 + margin.top 5 = 27 開始。height = 27+12+5 = 44
        assert!(close(runs[0].rect.y, 5.0), "y0={}", runs[0].rect.y);
        assert!(close(runs[1].rect.y, 27.0), "y1={}", runs[1].rect.y);
        assert!(close(t.height, 44.0), "h={}", t.height);
    }

    #[test]
    fn latin_word_wrapping() {
        // 'a'=5px。"aaaa"=20。幅 50: "aaaa aaaa"(45) + 折返し "aaaa"
        let (_, t) = lay("<body><p>aaaa aaaa aaaa</p></body>", FLAT, 50.0);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.runs[0].text, "aaaa aaaa");
        assert_eq!(t.runs[1].text, "aaaa");
        assert!(close(t.runs[1].rect.y, 12.0));
        assert!(close(t.height, 24.0));
    }

    #[test]
    fn cjk_char_wrapping() {
        // CJK 1 文字 10px。幅 35 → 3 文字/行
        let (_, t) = lay("<body><p>ああああ</p></body>", FLAT, 35.0);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.runs[0].text, "あああ");
        assert_eq!(t.runs[1].text, "あ");
    }

    #[test]
    fn mixed_latin_cjk() {
        // "ab"=10, "あ"=10, 幅 25 → "ab あ"(にスペース 5)=25 は幅内
        let (_, t) = lay("<body><p>ab あ漢</p></body>", FLAT, 25.0);
        // 1 行目: "ab あ"（10+5+10=25）、2 行目: "漢"
        assert_eq!(t.runs[0].text, "ab あ");
        assert_eq!(t.runs[1].text, "漢");
    }

    #[test]
    fn br_forces_line_break() {
        let (_, t) = lay("<body><p>aa<br>bb</p></body>", FLAT, 100.0);
        assert_eq!(t.runs.len(), 2);
        assert!(close(t.runs[0].rect.y, 0.0));
        assert!(close(t.runs[1].rect.y, 12.0));
    }

    #[test]
    fn whitespace_collapsed() {
        let (_, t) = lay("<body><p>a \n\t  b</p></body>", FLAT, 100.0);
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs[0].text, "a b");
    }

    #[test]
    fn whitespace_only_text_between_blocks_adds_no_height() {
        let (_, t) = lay("<body>\n  <p>a</p>\n  <p>b</p>\n</body>", FLAT, 100.0);
        assert_eq!(t.runs.len(), 2);
        assert!(close(t.height, 24.0), "h={}", t.height);
    }

    #[test]
    fn display_none_skipped() {
        let (_, t) = lay(
            "<head><title>t</title><style>x{}</style></head><body><p>a</p></body>",
            FLAT,
            100.0,
        );
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs[0].text, "a");
    }

    #[test]
    fn link_run_carries_anchor_index() {
        let (d, t) = lay(
            "<body><p>pre <a href=\"/x\">リンク</a> post</p></body>",
            FLAT,
            200.0,
        );
        let a_idx = d.find_first("a").unwrap().index();
        let link_runs: Vec<_> =
            t.runs.iter().filter(|r| r.link == Some(a_idx)).collect();
        assert_eq!(link_runs.len(), 1);
        assert_eq!(link_runs[0].text, "リンク");
        // 前後のテキストはリンクでない
        assert!(t.runs.iter().any(|r| r.text.contains("pre") && r.link.is_none()));
    }

    #[test]
    fn padding_and_border_offset_content() {
        let (_, t) = lay(
            "<body><div>a</div></body>",
            "body{margin:0;font-size:10px} \
             div{margin:0;padding:10px;border:2px solid black}",
            100.0,
        );
        // コンテンツ x = 0 + 2 + 10 = 12
        assert!(close(t.runs[0].rect.x, 12.0), "x={}", t.runs[0].rect.x);
        assert!(close(t.runs[0].rect.y, 12.0));
        // div の border 矩形が記録されている
        let div_box = t.blocks.iter().find(|b| b.border_width.top == 2.0).unwrap();
        assert!(close(div_box.border_rect.h, 12.0 + 12.0 + 12.0));
    }

    #[test]
    fn width_px_and_percent() {
        let (_, t) = lay(
            "<body><div>aaaaaaaaaa</div></body>",
            "body{margin:0;font-size:10px} div{margin:0;width:30px}",
            200.0,
        );
        // 幅 30 → 'a'(5px) 6 文字で折返し… 単語なので強制分割
        assert!(t.runs.len() >= 2);

        let (d, t) = lay(
            "<body><div>a</div></body>",
            "body{margin:0;font-size:10px} div{margin:0;width:50%}",
            200.0,
        );
        // div（html/body でなく）の幅が 200 の 50% = 100
        let div_idx = d.find_first("div").unwrap().index();
        let b = t.blocks.iter().find(|b| b.node == div_idx).unwrap();
        assert!(close(b.border_rect.w, 100.0), "w={}", b.border_rect.w);
    }

    #[test]
    fn overlong_word_hard_broken_no_infinite_loop() {
        // 1 単語 20 文字 × 5px = 100px。幅 30 → 6 文字/行で強制分割
        let (_, t) = lay("<body><p>aaaaaaaaaaaaaaaaaaaa</p></body>", FLAT, 30.0);
        assert!(t.runs.len() >= 3);
        for r in &t.runs {
            assert!(r.rect.w <= 30.01);
        }
    }

    #[test]
    fn img_alt_flows_inline() {
        let (_, t) = lay(
            "<body><p>a<img src=x alt=\"代替\">b</p></body>",
            FLAT,
            200.0,
        );
        let joined: alloc::string::String =
            t.runs.iter().map(|r| r.text.as_str()).collect();
        assert!(joined.contains("代替"));

        let (_, t) = lay("<body><p>a<img src=x>b</p></body>", FLAT, 200.0);
        let joined: alloc::string::String =
            t.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined, "ab");
    }

    #[test]
    fn background_block_recorded() {
        let (_, t) = lay(
            "<body><div>a</div></body>",
            "body{margin:0;font-size:10px} \
             div{margin:0;background-color:#ff0000}",
            100.0,
        );
        let bg = t.blocks.iter().find(|b| b.background.is_some()).unwrap();
        assert_eq!(bg.background.unwrap(), Color::rgb(0xFF, 0, 0));
        assert!(bg.border_rect.h > 0.0);
    }

    #[test]
    fn nbsp_is_not_collapsed() {
        let (_, t) = lay("<body><p>a&nbsp;&nbsp;b</p></body>", FLAT, 200.0);
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs[0].text, "a\u{A0}\u{A0}b");
    }
}
