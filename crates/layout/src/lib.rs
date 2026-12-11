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

pub use inline::{option_label, options_of, selected_option};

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

/// 置換インライン画像の参照（engine が「dom arena index → ImageRef」の
/// 表を構築して layout へ渡す——layout は Document・imagedec を知らない。
/// 契約は architecture/01 §レイアウト）
#[derive(Debug, Clone, Copy)]
pub struct ImageRef {
    /// Document 画像ストアの index
    pub store: usize,
    /// intrinsic 幅（デコード済み実寸 px）
    pub width: u32,
    /// intrinsic 高さ（px）
    pub height: u32,
}

/// arena index → 画像参照
pub type ImageMap = alloc::collections::BTreeMap<usize, ImageRef>;

/// 配置済み画像（置換インライン要素）
#[derive(Debug)]
pub struct ImageBox {
    /// dom arena index（img 要素）
    pub node: usize,
    /// Document 画像ストアの index。`None`＝未取得プレースホルダ
    /// （遅延リソース読込——architecture/01 §9。paint が枠＋caption を焼き、
    /// engine が hit 領域 image_area を張る。ユーザークリックで取得）
    pub store: Option<usize>,
    pub rect: Rect,
    /// 最近傍 `<a>` の arena index（テキスト run と同じ link 伝播）
    pub link: Option<usize>,
}

/// 配置済み動画（置換インライン要素・プラットフォームオーバーレイ矩形）。
/// エンジンは動画を復号せず、矩形の位置・サイズだけを出す。src/poster の
/// 解決は engine の責務（collect_videos）——契約は roadmap/03 §3。
#[derive(Debug)]
pub struct VideoBox {
    /// dom arena index（video 要素。engine が src/source を引く）
    pub node: usize,
    /// poster 静止画の画像ストア index（無ければ None）
    pub poster: Option<usize>,
    pub rect: Rect,
    /// 最近傍 `<a>` の arena index（テキスト run と同じ link 伝播）
    pub link: Option<usize>,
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

/// フォーム部品の種類（architecture/01 §4 forms-get）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// 1 行の文字入力（`input` の text・search・email・url・tel・number と未知の type）
    Text,
    /// 伏せ字の文字入力（`input type=password`）
    Password,
    /// 押すと送信する（`input type=submit`・`button`〔type 既定〕）
    Submit,
    /// 押しても何もしない（`input type=button|reset`・`button type=button|reset`）
    Button,
    Checkbox { checked: bool },
    Radio { checked: bool },
    /// 1 つ選ぶ（`select`）
    Select,
}

/// 配置済みのフォーム部品（枠と文字は `blocks`・`runs` に積む。ここは当たり判定用）
#[derive(Debug, Clone)]
pub struct ControlBox {
    /// dom arena index（input・button・select 要素）
    pub node: usize,
    pub kind: ControlKind,
    pub rect: Rect,
}

#[derive(Debug, Default)]
pub struct LayoutTree {
    /// 文書順（親が先）＝描画順
    pub blocks: Vec<BlockBox>,
    pub runs: Vec<TextRun>,
    /// 配置済み画像（描画順は背景・ボーダー→画像→テキスト）
    pub images: Vec<ImageBox>,
    /// 配置済み動画（描画順は画像と同じ層＝背景・ボーダー→画像/動画→テキスト）
    pub videos: Vec<VideoBox>,
    /// 配置済みのフォーム部品（当たり判定用。描画は blocks と runs）
    pub controls: Vec<ControlBox>,
    /// コンテンツ全体の高さ
    pub height: f32,
}

/// `<video>` の既定寸法（CSS px）。intrinsic を持たない置換要素の CSS 既定
/// （300×150。roadmap/03 §3.1）。width/height 属性が無いときの箱寸法。
pub const DEFAULT_VIDEO_W: f32 = 300.0;
pub const DEFAULT_VIDEO_H: f32 = 150.0;

/// `<img>` プレースホルダの既定寸法（CSS px。architecture/01 §9）。intrinsic 未知
/// （未取得）で width/height 属性も無いときの寸法予約。取得後は intrinsic に
/// 置き換わり得る（属性寸法があればレイアウトは跳ねない——属性優先）。
pub const DEFAULT_IMG_W: f32 = 120.0;
pub const DEFAULT_IMG_H: f32 = 90.0;

/// 再帰深さ上限（敵対的入れ子でのスタックオーバーフロー予防）
const MAX_DEPTH: usize = 256;

/// table の列数上限（敵対的 colspan 合計でのメモリ増幅を防ぐ。実レイアウト
/// table で 1024 列超は非現実的——architecture/01 §4）
const MAX_TABLE_COLS: usize = 1024;
/// colspan/rowspan の値の上限（敵対的巨大 span ガード・roadmap/14）。
/// rowspan はさらに残行数へクランプ（build_grid）される。
const MAX_TABLE_SPAN: usize = 1000;
/// `<table border>` hint の罫線色（グレー・roadmap/17）。レガシーサイトの
/// 既定罫線に寄せた単色 1 本（outset 立体は簡略）。
const TABLE_BORDER_GRAY: Color = Color::rgb(0x80, 0x80, 0x80);

/// 取得を試みたが失敗した画像ノード（arena index）の集合（architecture/01 §9）。
/// これらは placeholder でなく alt フォールバックにする（旧 eager 契約の保存）。
pub type FailedImages = alloc::collections::BTreeSet<usize>;

pub(crate) struct Ctx<'a> {
    pub dom: &'a Dom,
    pub styles: &'a [ComputedStyle],
    pub measurer: &'a mut dyn TextMeasurer,
    pub images: &'a ImageMap,
    /// 取得失敗ノード（alt へ落とす）。未取得（未試行）は placeholder
    pub failed: &'a FailedImages,
}

/// styled DOM → 幾何付き layout tree。
/// images は「arena index → 画像参照」の表（取得済み・空でよい）。
/// failed は「取得を試みて失敗した img ノード」の集合（architecture/01 §9——alt へ
/// 落とす。未取得＝どちらにも無いノードは placeholder 化する）。
pub fn layout(
    dom: &Dom,
    styles: &[ComputedStyle],
    viewport_width: f32,
    measurer: &mut dyn TextMeasurer,
    images: &ImageMap,
    failed: &FailedImages,
) -> LayoutTree {
    let mut tree = LayoutTree::default();
    let mut ctx = Ctx {
        dom,
        styles,
        measurer,
        images,
        failed,
    };
    let width = viewport_width.max(0.0);
    let f = layout_children(
        &mut ctx, &mut tree, dom.root(), 0.0, 0.0, width, 0, Collapse::default(),
    );
    tree.height = (f.end + f.pending.resolve()).max(0.0);
    tree
}

/// 相殺中の縦マージン（CSS 2.1 §8.3.1）。隣り合うマージンの正の最大と負の最小（絶対値の
/// 最大）を別々に持ち、確定値はその和（正だけなら最大・負だけなら最小・混在なら和）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Collapse {
    pos: f32,
    neg: f32,
}

impl Collapse {
    fn of(m: f32) -> Self {
        Collapse::default().join_margin(m)
    }
    fn join_margin(mut self, m: f32) -> Self {
        if m > 0.0 {
            self.pos = self.pos.max(m);
        } else {
            self.neg = self.neg.min(m);
        }
        self
    }
    fn resolve(self) -> f32 {
        self.pos + self.neg
    }
}

/// 縦に積んだ結果（[`layout_children`]・[`layout_block`]）。
struct Flow {
    /// 置いた中身の下端（相殺中のマージンを含まない）。何も置かなければ入口の y のまま
    end: f32,
    /// 下端の後ろに続く、まだ相殺できるマージン（次の兄弟の上マージン・親の下マージンと相殺する）
    pending: Collapse,
    /// 最初に中身を置いたとき、入口から持ち込んだ相殺中のマージンを確定した値。
    /// `None`＝何も置いていない（マージンはすべて `pending` へ素通りした＝空の箱）
    consumed: Option<f32>,
}

/// 子のマージンが自分のマージンと相殺しない箱（新しい block formatting context を作る）。
/// engine には float・overflow・inline-block が無いので、ルート要素（`html`）だけ
/// （表のセルは [`layout_table`] が自分で確定する）。
fn is_bfc_root(ctx: &Ctx, node: NodeId) -> bool {
    matches!(&ctx.dom.node(node).kind, NodeKind::Element(el) if el.name == "html")
}

/// 連続する inline の子を行に流す。行を 1 つでも置いたら、持ち込んだ相殺中のマージンを
/// 確定してその下から置く（空白だけのグループは何も置かず、マージンは素通りする）。
#[allow(clippy::too_many_arguments)]
fn flush_inline(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    group: &mut Vec<NodeId>,
    x: f32,
    width: f32,
    pos: &mut f32,
    pending: &mut Collapse,
    consumed: &mut Option<f32>,
) {
    if group.is_empty() {
        return;
    }
    let r = pending.resolve();
    let top = *pos + r;
    let after = inline::flush_group(ctx, tree, group, x, top, width);
    group.clear();
    if after > top {
        consumed.get_or_insert(r);
        *pos = after;
        *pending = Collapse::default();
    }
}

/// コンテナの子を縦に積む。連続する inline レベルの子はグループ化して
/// インライン整形へ。縦マージンは隣どうし・親子で相殺する（CSS 2.1 §8.3.1・[`Collapse`]）。
/// `incoming` は入口で相殺中のマージン（前の兄弟の下マージンや、上端の開いた親の上マージン）。
#[allow(clippy::too_many_arguments)]
fn layout_children(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: NodeId,
    x: f32,
    y: f32,
    width: f32,
    depth: usize,
    incoming: Collapse,
) -> Flow {
    if depth > MAX_DEPTH {
        return Flow {
            end: y,
            pending: incoming,
            consumed: None,
        };
    }
    let mut pos = y;
    let mut pending = incoming;
    let mut consumed: Option<f32> = None;
    let mut group: Vec<NodeId> = Vec::new();
    for &child in ctx.dom.children(node) {
        match &ctx.dom.node(child).kind {
            NodeKind::Comment(_) | NodeKind::Document => {}
            NodeKind::Text(_) => group.push(child),
            NodeKind::Element(el) => {
                // img/video は display:none 以外は置換インライン扱い
                // （img{display:block} reset で画像が消えない——architecture/01 の
                // 意図的簡略。ブロック画像の正式対応は将来。video も同型
                // ——roadmap/03 §3.1）
                let force_inline = el.name == "img" || el.name == "video";
                let is_table = el.name == "table";
                match ctx.styles[child.index()].display {
                    Display::None => {}
                    // table は display:none 以外は格子配置へ委譲（architecture/01）。
                    // None の後に置くことで table{display:none} は隠れる。
                    _ if is_table => {
                        flush_inline(
                            ctx, tree, &mut group, x, width, &mut pos, &mut pending,
                            &mut consumed,
                        );
                        // table のマージンは兄弟・親とは相殺するが、中身とは相殺しない
                        // （border-box の上端を確定してから格子を置く）
                        let m = ctx.styles[child.index()].margin;
                        let r = pending.join_margin(m.top).resolve();
                        let after = layout_table(
                            ctx, tree, child, x, pos + r - m.top, width, depth + 1,
                        );
                        consumed.get_or_insert(r);
                        pos = after - m.bottom;
                        pending = Collapse::of(m.bottom);
                    }
                    _ if force_inline => group.push(child),
                    Display::Inline => group.push(child),
                    Display::Block => {
                        flush_inline(
                            ctx, tree, &mut group, x, width, &mut pos, &mut pending,
                            &mut consumed,
                        );
                        let b = layout_block(
                            ctx, tree, child, x, pos, width, depth + 1, pending,
                        );
                        if let Some(c) = b.consumed {
                            consumed.get_or_insert(c);
                            pos = b.end;
                        }
                        pending = b.pending;
                    }
                }
            }
        }
    }
    flush_inline(
        ctx, tree, &mut group, x, width, &mut pos, &mut pending, &mut consumed,
    );
    Flow {
        end: pos,
        pending,
        consumed,
    }
}

/// ブロック要素 1 つのレイアウト。`y` は前の中身の下端（相殺中のマージンを含まない）、
/// `incoming` はそこで相殺中のマージン。上の border・padding が無ければ上マージンは最初の子と、
/// 下の border・padding が無ければ下マージンは最後の子と相殺する（CSS 2.1 §8.3.1。height の
/// 指定は engine に無いので、高さで相殺が止まることは無い）。中身も border・padding も無い箱は
/// 上下のマージンが素通りする（`consumed: None`）。
#[allow(clippy::too_many_arguments)]
fn layout_block(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: NodeId,
    container_x: f32,
    y: f32,
    container_width: f32,
    depth: usize,
    incoming: Collapse,
) -> Flow {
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
    let content_x = border_x + border.left + padding.left;
    let border_w =
        border.left + padding.left + content_width + padding.right + border.right;
    let bfc = is_bfc_root(ctx, node);
    let top_open = !bfc && border.top == 0.0 && padding.top == 0.0;
    let bottom_open = !bfc && border.bottom == 0.0 && padding.bottom == 0.0;
    let top = incoming.join_margin(margin.top);

    // 背景は子より先に描く必要があるため、先に枠を予約して後で矩形を確定
    let block_index = tree.blocks.len();
    tree.blocks.push(BlockBox {
        node: node.index(),
        border_rect: Rect::default(),
        background: st.background,
        border_width: border,
        border_color: st.border_color,
    });

    // 上端が開いていれば、上マージンを子へ持ち込み、最初の中身の所で確定させる
    // （border-box の上端＝最初の中身の上端）。閉じていればここで確定する。
    let (border_y, inner) = if top_open {
        let f = layout_children(ctx, tree, node, content_x, y, content_width, depth, top);
        match f.consumed {
            Some(c) => (y + c, f),
            None if bottom_open => {
                // 空の箱: 上下のマージンと子のマージンがすべて素通りする。箱の位置は
                // 「下に border があったとき」の上端＝自分の下マージンを入れる前（§8.3.1。
                // id を持つ空要素の #fragment の着地点になる）
                let pending = f.pending.join_margin(margin.bottom);
                tree.blocks[block_index].border_rect = Rect {
                    x: border_x,
                    y: y + f.pending.resolve(),
                    w: border_w,
                    h: 0.0,
                };
                return Flow {
                    end: y,
                    pending,
                    consumed: None,
                };
            }
            None => {
                // 中身は無いが下に border・padding がある: 持ち込んだマージンをここで確定
                let r = f.pending.resolve();
                (
                    y + r,
                    Flow {
                        end: y + r,
                        pending: Collapse::default(),
                        consumed: Some(r),
                    },
                )
            }
        }
    } else {
        let border_y = y + top.resolve();
        let content_y = border_y + border.top + padding.top;
        let f = layout_children(
            ctx, tree, node, content_x, content_y, content_width, depth, Collapse::default(),
        );
        (border_y, f)
    };
    let content_y = border_y + border.top + padding.top;
    // 下端が開いていれば、最後の子の下マージンは自分の下マージンと相殺して外へ出る。
    // 閉じていれば中で確定する。
    let (content_end, pending) = if bottom_open {
        (inner.end, inner.pending.join_margin(margin.bottom))
    } else {
        (inner.end + inner.pending.resolve(), Collapse::of(margin.bottom))
    };
    let content_height = (content_end - content_y).max(0.0);
    let border_h =
        border.top + padding.top + content_height + padding.bottom + border.bottom;
    tree.blocks[block_index].border_rect = Rect {
        x: border_x,
        y: border_y,
        w: border_w,
        h: border_h,
    };
    Flow {
        end: border_y + border_h,
        pending,
        consumed: Some(border_y - y),
    }
}

/// `<table>` の格子レイアウト（architecture/01 table-layout）。行×列に配置し、
/// 列幅は fixed 風（明示 CSS width を尊重し残りを未指定列へ均等配分）。
/// セルはブロック整形・行高はセル最大高で揃える。戻り値は margin 込みの次の y。
fn layout_table(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: NodeId,
    container_x: f32,
    y: f32,
    container_width: f32,
    depth: usize,
) -> f32 {
    if depth > MAX_DEPTH {
        return y;
    }
    let st = ctx.styles[node.index()].clone();
    let margin = st.margin;
    let padding = st.padding;
    // border 属性 hint（roadmap/17）: <table border=N> は CSS border 未指定時に
    // table 外周 N px・各セル 1px の罫線をデフォルト付与（presentational hint は
    // author CSS に負ける＝border_width 全 0 のときだけ差し込む）。ジオメトリ計算
    // より前に実効 border を確定する（後付けだと外周罫線がセル内容へ食い込む）。
    let hint_n = table_border_attr(ctx.dom, node);
    let (border, table_border_color) =
        if st.border_width == Edges::default() && hint_n > 0.0 {
            let e = Edges { top: hint_n, right: hint_n, bottom: hint_n, left: hint_n };
            (e, TABLE_BORDER_GRAY)
        } else {
            (st.border_width, st.border_color)
        };
    // 外周を table 枠が担うか（真＝外周セルの最外辺を落とし二重回避／偽＝外周
    // セルが最外辺を描き欠落回避——§4）
    let table_has_frame = border != Edges::default();
    let collapse = st.border_collapse;

    // table 自身のボックス幾何（layout_block と同じ規約）。
    // width が CSS auto なら presentational hint の width 属性を見る。
    let content_width = match st.width {
        Width::Auto => attr_len(ctx.dom, node, "width", container_width)
            .unwrap_or_else(|| {
                (container_width
                    - margin.left - margin.right
                    - border.left - border.right
                    - padding.left - padding.right)
                    .max(0.0)
            }),
        Width::Px(w) => w.max(0.0),
        Width::Percent(p) => (container_width * p / 100.0).max(0.0),
    };
    let border_x = container_x + margin.left;
    let border_y = y + margin.top;
    let content_x = border_x + border.left + padding.left;
    let content_y = border_y + border.top + padding.top;

    // table の BlockBox を先に予約（子セルより背面に描く）。
    // 背景は CSS background→ bgcolor 属性の順（presentational hint）。
    let table_index = tree.blocks.len();
    tree.blocks.push(BlockBox {
        node: node.index(),
        border_rect: Rect::default(),
        background: st.background.or_else(|| attr_color(ctx.dom, node, "bgcolor")),
        border_width: border,
        border_color: table_border_color,
    });

    // 行（thead/tbody/tfoot を 1 段 flatten）とセルを収集し、グリッド割り当て（rowspan/
    // colspan の占有追跡）を 1 度計算して列幅・配置で共有する（roadmap/14 §2.2）。
    let rows = collect_rows(ctx.dom, node);
    let nrows = rows.len();
    let row_cells: Vec<Vec<(NodeId, usize, usize)>> =
        rows.iter().map(|&r| collect_cells(ctx.dom, r)).collect();
    let (placed, ncols) = build_grid(&row_cells);

    if ncols == 0 {
        // セル無し: table 箱だけ確定
        let bw = border.left + padding.left + content_width + padding.right
            + border.right;
        let bh = border.top + padding.top + padding.bottom + border.bottom;
        tree.blocks[table_index].border_rect = Rect {
            x: border_x, y: border_y, w: bw, h: bh,
        };
        return border_y + bh + margin.bottom;
    }

    let col_w = compute_col_widths(ctx, &placed, ncols, content_width);
    // 列 x の開始位置（content_x からの累積）
    let mut col_x: Vec<f32> = Vec::with_capacity(ncols + 1);
    let mut acc = content_x;
    col_x.push(acc);
    for &w in &col_w {
        acc += w;
        col_x.push(acc);
    }

    // 配置: 行高を上から確定しつつ、各セル内容を最終 y に 1 度だけ置く（row_top は
    // 単調確定＝roadmap/14 §2.5）。box 高（rowspan は跨ぐ行高の和）は全行確定後に一括設定。
    struct Pend {
        bi: usize,      // セル BlockBox の index
        row: usize,     // 開始行
        rowspan: usize, // 実効 rowspan（build_grid で残行数へクランプ済）
        cell_bh: f32,   // セル内容基準の必要高（growth 判定用）
    }
    let mut row_h: Vec<f32> = Vec::new();
    row_h.resize(nrows, 0.0);
    let mut pend: Vec<Pend> = Vec::with_capacity(placed.len());
    // rowspan セルを「最終跨ぎ行」でバケツ化（growth を行あたり O(そこで終わる rowspan 数)
    // に抑える＝低速機での大表の二次コスト回避・レビュー Minor）。
    let mut ends_at: Vec<Vec<usize>> = Vec::new();
    ends_at.resize_with(nrows, Vec::new);
    let mut cur_y = content_y; // = row_top[現在行]（確定済み行の和）
    let mut pi = 0usize; // placed のカーソル（row 昇順）
    for r in 0..nrows {
        let row_node = rows[r];
        while pi < placed.len() && placed[pi].row == r {
            let node_id = placed[pi].node;
            let col = placed[pi].col;
            let colspan = placed[pi].colspan;
            let rowspan = placed[pi].rowspan;
            pi += 1;
            let end = (col + colspan).min(ncols);
            let cell_bw: f32 = col_w[col..end].iter().sum();
            let cx = col_x[col];
            let cst = ctx.styles[node_id.index()].clone();
            let cp = cst.padding;
            // セル罫線: CSS 未指定＋border 属性 N>0 なら 1px グレーを hint（roadmap/17・
            // N に依らず 1px＝HTML 規則）。collapse 辺間引きより前に実効 cb を確定。
            let (mut cb, cb_color) =
                if cst.border_width == Edges::default() && hint_n > 0.0 {
                    (Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 }, TABLE_BORDER_GRAY)
                } else {
                    (cst.border_width, cst.border_color)
                };
            // border-collapse: collapse の辺間引き（各境界はちょうど 1 辺だけ描く・§4）。
            // 内部縦境界=左セルの右辺・内部横境界=上セルの下辺が担い、外周は
            // table_has_frame なら table 枠・偽なら外周セルの最外辺が描く。
            if collapse {
                let last_row = r + rowspan - 1;
                // 右辺: 最右列かつ frame ありは table 枠に委ね 0（それ以外は描く）
                if col + colspan == ncols && table_has_frame {
                    cb.right = 0.0;
                }
                // 下辺: 最終跨ぎ行かつ frame ありは 0
                if last_row == nrows - 1 && table_has_frame {
                    cb.bottom = 0.0;
                }
                // 左辺: 最左列かつ frame 無しのときだけ描く（内部・frame 外周は 0）
                if !(col == 0 && !table_has_frame) {
                    cb.left = 0.0;
                }
                // 上辺: 最上行かつ frame 無しのときだけ描く
                if !(r == 0 && !table_has_frame) {
                    cb.top = 0.0;
                }
            }
            let cell_content_w =
                (cell_bw - cb.left - cb.right - cp.left - cp.right).max(0.0);
            let ccontent_x = cx + cb.left + cp.left;
            let ccontent_y = cur_y + cb.top + cp.top; // start 行の top（確定済）
            // 背景は CSS→ セルの bgcolor→ 行の bgcolor の順（presentational hint）。
            let cell_bg = cst
                .background
                .or_else(|| attr_color(ctx.dom, node_id, "bgcolor"))
                .or_else(|| attr_color(ctx.dom, row_node, "bgcolor"));
            let bi = tree.blocks.len();
            // y は start 行の top（cur_y）。高さは全行確定後に設定（h=0 で予約）。
            tree.blocks.push(BlockBox {
                node: node_id.index(),
                border_rect: Rect { x: cx, y: cur_y, w: cell_bw, h: 0.0 },
                background: cell_bg,
                border_width: cb,
                border_color: cb_color,
            });
            // セルは新しい block formatting context＝中のマージンはセルの外へ出ない
            let f = layout_children(
                ctx, tree, node_id, ccontent_x, ccontent_y, cell_content_w,
                depth + 1, Collapse::default(),
            );
            let after = f.end + f.pending.resolve();
            let cell_content_h = (after - ccontent_y).max(0.0);
            let cell_bh =
                cb.top + cp.top + cell_content_h + cp.bottom + cb.bottom;
            // rowspan==1 のみ当行高に寄与。rowspan>1 は最終跨ぎ行の growth で吸収。
            if rowspan == 1 {
                row_h[r] = row_h[r].max(cell_bh);
            } else {
                // 最終跨ぎ行（= r + rowspan - 1・クランプ済で <= nrows-1）で growth 対象に登録
                ends_at[r + rowspan - 1].push(pend.len());
            }
            pend.push(Pend { bi, row: r, rowspan, cell_bh });
        }
        // 行 r で終わる rowspan の不足を最終跨ぎ行（=r）へ加算（追い出し growth）。
        for &idx in &ends_at[r] {
            let p = &pend[idx];
            let available: f32 = row_h[p.row..=r].iter().sum();
            if p.cell_bh > available {
                row_h[r] += p.cell_bh - available;
            }
        }
        cur_y += row_h[r]; // row_top[r+1] 確定
    }
    // box 高の一括設定（跨ぐ行高の和・rowspan==1 は自行高。last<=nrows-1＝クランプ保証）。
    for p in &pend {
        let last = p.row + p.rowspan - 1;
        tree.blocks[p.bi].border_rect.h = row_h[p.row..=last].iter().sum();
    }

    let content_height = (cur_y - content_y).max(0.0);
    let bw = border.left + padding.left + content_width + padding.right
        + border.right;
    let bh = border.top + padding.top + content_height + padding.bottom
        + border.bottom;
    tree.blocks[table_index].border_rect = Rect {
        x: border_x, y: border_y, w: bw, h: bh,
    };
    border_y + bh + margin.bottom
}

/// table の子から `<tr>` を収集（thead/tbody/tfoot は 1 段潜って中の tr も拾う）
fn collect_rows(dom: &Dom, table: NodeId) -> Vec<NodeId> {
    let mut rows = Vec::new();
    for &c in dom.children(table) {
        if let NodeKind::Element(el) = &dom.node(c).kind {
            match el.name.as_str() {
                "tr" => rows.push(c),
                "thead" | "tbody" | "tfoot" => {
                    for &g in dom.children(c) {
                        if let NodeKind::Element(ge) = &dom.node(g).kind {
                            if ge.name == "tr" {
                                rows.push(g);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    rows
}

/// 要素の長さ属性を px に解決（`"140"`/`"140px"`→絶対・`"50%"`→basis 比）。
/// presentational hint（`width` 属性）用。値が壊れていれば None（寛容）。
fn attr_len(dom: &Dom, node: NodeId, name: &str, basis: f32) -> Option<f32> {
    if let NodeKind::Element(el) = &dom.node(node).kind {
        let raw = el.attr(name)?.trim();
        if let Some(p) = raw.strip_suffix('%') {
            let v: f32 = p.trim().parse().ok()?;
            return Some((basis * v / 100.0).max(0.0));
        }
        let num = raw.strip_suffix("px").unwrap_or(raw).trim();
        let v: f32 = num.parse().ok()?;
        return Some(v.max(0.0));
    }
    None
}

/// `<table border>` の罫線幅を解決（roadmap/17）。属性なし/`0`/不正 → 0、
/// 値なし `<table border>` → 1（HTML 規則で present＝1px 相当）、`N`/`Npx` → N。
fn table_border_attr(dom: &Dom, node: NodeId) -> f32 {
    if let NodeKind::Element(el) = &dom.node(node).kind {
        if let Some(raw) = el.attr("border") {
            let t = raw.trim();
            if t.is_empty() {
                return 1.0; // 値なし属性 <table border>
            }
            let num = t.strip_suffix("px").unwrap_or(t).trim();
            if let Ok(v) = num.parse::<f32>() {
                return v.max(0.0); // border=0 は 0（罫線なし）
            }
            // 非数（不正値）は罫線なし（HTML: 整数解釈失敗で無視）
        }
    }
    0.0
}

/// 要素の色属性（`bgcolor` 等）→ Color。presentational hint 用。
fn attr_color(dom: &Dom, node: NodeId, name: &str) -> Option<Color> {
    if let NodeKind::Element(el) = &dom.node(node).kind {
        return style::parse_color(el.attr(name)?);
    }
    None
}

/// `<tr>` の子から td/th を (NodeId, colspan, rowspan) で収集（roadmap/14）。
/// colspan/rowspan とも 0/不正は 1・`MAX_TABLE_SPAN` で頭打ち（敵対的巨大 span ガード）。
fn collect_cells(dom: &Dom, row: NodeId) -> Vec<(NodeId, usize, usize)> {
    let span_attr = |el: &dom::Element, name: &str| {
        el.attr(name)
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(1)
            .min(MAX_TABLE_SPAN)
    };
    let mut cells = Vec::new();
    for &c in dom.children(row) {
        if let NodeKind::Element(el) = &dom.node(c).kind {
            if el.name == "td" || el.name == "th" {
                cells.push((c, span_attr(el, "colspan"), span_attr(el, "rowspan")));
            }
        }
    }
    cells
}

/// グリッド割り当て後の 1 セル（roadmap/14 §2.2）。rowspan は残行数へクランプ済（eff_rs）。
struct PlacedCell {
    node: NodeId,
    row: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

/// 行×列のグリッド割り当て（rowspan/colspan の占有追跡・roadmap/14 §2.2）。
/// `occ[c]` ＝列 c が最後に占有される行 index（-1=未占有）。上の rowspan が占有中の
/// 列を下の行がスキップして正しい列に流れる。戻り＝(配置セル〔row 昇順・同 row 内 col 昇順〕, ncols)。
fn build_grid(row_cells: &[Vec<(NodeId, usize, usize)>]) -> (Vec<PlacedCell>, usize) {
    let nrows = row_cells.len();
    let mut occ: Vec<i32> = Vec::new(); // 遅延伸長（未到達列は -1 相当）
    let mut placed: Vec<PlacedCell> = Vec::new();
    let mut ncols = 0usize;
    for (r, cells) in row_cells.iter().enumerate() {
        let ri = r as i32;
        let mut c = 0usize;
        for &(node, colspan, rowspan) in cells {
            // 上の rowspan が占有中の列をスキップ（cap で無限ループ無し・境界 panic 回避）
            while c < MAX_TABLE_COLS && c < occ.len() && occ[c] >= ri {
                c += 1;
            }
            if c >= MAX_TABLE_COLS {
                break; // 残りセルを捨てる（寛容）
            }
            let end = (c + colspan.max(1)).min(MAX_TABLE_COLS);
            // 実効 rowspan＝行数を超えない（行数超過の不正 HTML でも row_h 範囲外にしない）
            let eff_rs = rowspan.max(1).min(nrows - r);
            placed.push(PlacedCell {
                node,
                row: r,
                col: c,
                colspan: end - c,
                rowspan: eff_rs,
            });
            if eff_rs > 1 {
                let last = ri + eff_rs as i32 - 1;
                if end > occ.len() {
                    occ.resize(end, -1);
                }
                for o in &mut occ[c..end] {
                    *o = last;
                }
            }
            ncols = ncols.max(end);
            c = end;
        }
    }
    (placed, ncols.min(MAX_TABLE_COLS))
}

/// 列幅（fixed 風）: 明示 CSS width を列へ配り、残りを未指定列に均等配分。
/// colspan セルの明示幅は跨る列へ均等按分（未指定列のみ・first wins）。
fn compute_col_widths(
    ctx: &Ctx,
    placed: &[PlacedCell],
    ncols: usize,
    content_width: f32,
) -> Vec<f32> {
    let mut hint: Vec<Option<f32>> = Vec::new();
    hint.resize(ncols, None);
    // placed は (row 昇順・同 row 内 col 昇順)＝first wins が保たれる。占有スキップは
    // build_grid が解決済みゆえカーソル不要（rowspan で列がずれる旧バグも消える）。
    for pc in placed {
        if pc.col >= ncols {
            continue;
        }
        let end = (pc.col + pc.colspan).min(ncols);
        let w = match ctx.styles[pc.node.index()].width {
            Width::Px(w) => Some(w.max(0.0)),
            Width::Percent(p) => Some((content_width * p / 100.0).max(0.0)),
            // CSS auto なら width 属性（presentational hint）を見る
            Width::Auto => attr_len(ctx.dom, pc.node, "width", content_width),
        };
        if let Some(w) = w {
            let per = w / (end - pc.col).max(1) as f32;
            for h in &mut hint[pc.col..end] {
                if h.is_none() {
                    *h = Some(per);
                }
            }
        }
    }
    let explicit_total: f32 = hint.iter().filter_map(|h| *h).sum();
    let unspecified = hint.iter().filter(|h| h.is_none()).count();
    let remaining = (content_width - explicit_total).max(0.0);
    let per_unspec = if unspecified > 0 {
        remaining / unspecified as f32
    } else {
        0.0
    };
    hint.iter().map(|h| h.unwrap_or(per_unspec)).collect()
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

/// 行頭禁則（行頭に置いてはいけない文字＝句読点・閉じ括弧・小書き仮名・長音・繰り返し記号）。
/// 日本語組版の JIS X 4051 主要文字の実務サブセット（architecture/01）。すべて CJK 範囲内ゆえ
/// ASCII 記号は非該当＝ラテン折り返しは不変。
pub fn is_no_start_char(c: char) -> bool {
    matches!(c,
        // 句読点・区切り
        '、' | '。' | '，' | '．' | '・' | '：' | '；' | '！' | '？'
        // 閉じ括弧
        | '）' | '」' | '』' | '】' | '〕' | '〉' | '》' | '〗' | '〙' | '〛' | '］' | '｝'
        // 長音・繰り返し
        | 'ー' | '々' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ'
        // 小書きひらがな
        | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'っ' | 'ゃ' | 'ゅ' | 'ょ' | 'ゎ' | 'ゕ' | 'ゖ'
        // 小書きカタカナ
        | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'ヮ' | 'ヵ' | 'ヶ'
        // 半角句読点・半角長音・半角閉じ括弧
        | '｡' | '､' | '｣' | '･' | 'ｰ'
        // 小書き半角カタカナ（ｧ..=ｯ）
        | 'ｧ'..='ｯ'
    )
}

/// 行末禁則（行末に残してはいけない文字＝開き括弧）。architecture/01。CJK 範囲内のみ。
pub fn is_no_end_char(c: char) -> bool {
    matches!(c,
        '（' | '「' | '『' | '【' | '〔' | '〈' | '《' | '〖' | '〘' | '〚' | '［' | '｛'
        | '｢'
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
        let tree = layout(&dom, &styles, width, &mut Fake, &Default::default(), &Default::default());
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
        // p1: margin.top 5 → 行 y=5..17。p1 の下 5 と p2 の上 5 は相殺して 5（CSS 2.1 §8.3.1）
        // → p2 は 22 開始。最後の下マージン 5 は外へ出て height = 22+12+5 = 39
        // （2026-12-12 以前は足し算で 27・44 だった）
        assert!(close(runs[0].rect.y, 5.0), "y0={}", runs[0].rect.y);
        assert!(close(runs[1].rect.y, 22.0), "y1={}", runs[1].rect.y);
        assert!(close(t.height, 39.0), "h={}", t.height);
    }

    /// 要素名 → border_rect（最初の 1 つ）
    fn rect_of(dom: &Dom, t: &LayoutTree, name: &str) -> Rect {
        let names = name_map(dom);
        t.blocks
            .iter()
            .find(|b| names.get(&b.node).map(|n| n.as_str()) == Some(name))
            .map(|b| b.border_rect)
            .unwrap_or_else(|| panic!("{name} の箱が無い"))
    }

    #[test]
    fn form_controls_are_inline_boxes_with_hit_areas() {
        // 文字入力（size=10 → 10×5+10 = 60 幅）・送信ボタン・hidden（出ない）・button の中身は流さない
        let (_, t) = lay(
            "<body><p>検<input name=q size=10 value=abc><input type=hidden name=h value=x>\
             <input type=submit value=Go><button>押す<b>X</b></button></p></body>",
            FLAT,
            400.0,
        );
        assert_eq!(t.controls.len(), 3, "{:?}", t.controls);
        assert_eq!(t.controls[0].kind, ControlKind::Text);
        assert!(close(t.controls[0].rect.w, 60.0), "{:?}", t.controls[0].rect);
        assert!(close(t.controls[0].rect.h, 10.0 * 1.2 + 6.0));
        assert_eq!(t.controls[1].kind, ControlKind::Submit);
        assert_eq!(t.controls[2].kind, ControlKind::Submit, "button の type 既定は submit");
        // 値・文言は箱の中の run として出る。button の中身（X）は別の run にならない
        let texts: Vec<&str> = t.runs.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"abc") && texts.contains(&"Go") && texts.contains(&"押すX"), "{texts:?}");
        // 横に並ぶ（同じ行）
        assert!(t.controls[1].rect.x > t.controls[0].rect.x + 59.0);
        assert!(close(t.controls[0].rect.y, t.controls[1].rect.y));
    }

    #[test]
    fn sibling_margins_collapse_to_the_larger() {
        // 下 20 と上 8 → 20（大きい方）。行の高さは 12
        let (_, t) = lay(
            "<body><p>a</p><h1>b</h1></body>",
            "body{margin:0;font-size:10px} p{margin:0 0 20px;padding:0} h1{margin:8px 0 0;padding:0;font-size:10px}",
            100.0,
        );
        assert!(close(t.runs[1].rect.y, 12.0 + 20.0), "y1={}", t.runs[1].rect.y);
    }

    #[test]
    fn negative_margins_collapse_as_max_plus_min() {
        // 下 20 と上 -5 → 15。下 -4 と上 -10 → -10
        let (_, t) = lay(
            "<body><p>a</p><h1>b</h1></body>",
            "body{margin:0;font-size:10px} p{margin:0 0 20px;padding:0} h1{margin:-5px 0 0;padding:0;font-size:10px}",
            100.0,
        );
        assert!(close(t.runs[1].rect.y, 12.0 + 15.0), "y1={}", t.runs[1].rect.y);
        let (_, t) = lay(
            "<body><p>a</p><h1>b</h1></body>",
            "body{margin:0;font-size:10px} p{margin:0 0 -4px;padding:0} h1{margin:-10px 0 0;padding:0;font-size:10px}",
            100.0,
        );
        assert!(close(t.runs[1].rect.y, 12.0 - 10.0), "y1={}", t.runs[1].rect.y);
    }

    #[test]
    fn parent_and_first_last_child_collapse_unless_border() {
        // div（上下 10）と中の p（上下 16）: 境界が無ければ相殺して 16 が div の外に出る。
        // div の border-box は p の行にぴったり（y=16・高さ 12）。後ろの h1 は 16+12+16 から
        let css = "body{margin:0;font-size:10px} div{margin:10px 0;padding:0}                    p{margin:16px 0;padding:0} h1{margin:0;padding:0;font-size:10px}";
        let (dom, t) = lay("<body><div><p>a</p></div><h1>b</h1></body>", css, 100.0);
        let d = rect_of(&dom, &t, "div");
        assert!(close(d.y, 16.0) && close(d.h, 12.0), "div={d:?}");
        assert!(close(t.runs[0].rect.y, 16.0));
        assert!(close(t.runs[1].rect.y, 44.0), "h1={}", t.runs[1].rect.y);
        // div に border があると親子は相殺しない: div は 10 から・p は 10+1+16
        let css_b = "body{margin:0;font-size:10px} div{margin:10px 0;padding:0;border:1px solid black}                      p{margin:16px 0;padding:0} h1{margin:0;padding:0;font-size:10px}";
        let (dom, t) = lay("<body><div><p>a</p></div><h1>b</h1></body>", css_b, 100.0);
        let d = rect_of(&dom, &t, "div");
        assert!(close(d.y, 10.0), "div={d:?}");
        assert!(close(t.runs[0].rect.y, 27.0), "p={}", t.runs[0].rect.y);
        // div の高さ = 1+16+12+16+1 = 46、その下に div の下マージン 10
        assert!(close(d.h, 46.0), "div={d:?}");
        assert!(close(t.runs[1].rect.y, 10.0 + 46.0 + 10.0), "h1={}", t.runs[1].rect.y);
    }

    #[test]
    fn empty_block_margins_collapse_through() {
        // 空の div（上 30・下 5）は前後の p のマージン（10）と 1 つに相殺して 30
        let (_, t) = lay(
            "<body><p>a</p><div></div><p>b</p></body>",
            "body{margin:0;font-size:10px} p{margin:10px 0;padding:0} div{margin:30px 0 5px;padding:0}",
            100.0,
        );
        assert!(close(t.runs[0].rect.y, 10.0));
        assert!(close(t.runs[1].rect.y, 10.0 + 12.0 + 30.0), "y1={}", t.runs[1].rect.y);
        // 空の箱の位置は自分の下マージンを含めない（上 10・自分の上 0・下 40 → 22+10）
        let (dom, t) = lay(
            "<body><p>a</p><div></div><p>b</p></body>",
            "body{margin:0;font-size:10px} p{margin:10px 0;padding:0} div{margin:0 0 40px;padding:0}",
            100.0,
        );
        let d = rect_of(&dom, &t, "div");
        assert!(close(d.y, 32.0), "div={d:?}");
    }

    #[test]
    fn body_margin_collapses_with_first_child_but_html_does_not() {
        // body（8）と最初の p（16）は相殺して 16。html は BFC の根＝中と相殺しない
        let (_, t) = lay(
            "<html><body><p>a</p></body></html>",
            "html{margin:0;padding:0} body{margin:8px;font-size:10px} p{margin:16px 0;padding:0}",
            100.0,
        );
        assert!(close(t.runs[0].rect.y, 16.0), "y={}", t.runs[0].rect.y);
        // 末尾も同じく 16 が出て、html で止まる: 16+12+16
        assert!(close(t.height, 44.0), "h={}", t.height);
    }

    #[test]
    fn table_margins_collapse_with_siblings_not_cell_content() {
        let css = "body{margin:0;font-size:10px} p{margin:20px 0;padding:0}                    table{margin:8px 0;padding:0;border:0} tr,td{margin:0;padding:0;border:0}";
        let (dom, t) = lay("<body><p>a</p><table><tr><td><p>b</p></td></tr></table></body>", css, 100.0);
        let tb = rect_of(&dom, &t, "table");
        // 最初の p は 20..32。p の下 20 と table の上 8 → 20。table は 32+20=52 から
        assert!(close(tb.y, 52.0), "table={tb:?}");
        // セルの中の p の上 20 はセルの外へ出ない（セルは BFC）: 52+20
        assert!(close(t.runs[1].rect.y, 72.0), "cell p={}", t.runs[1].rect.y);
        // セルの高さ = 20+12+20、table の下 8
        assert!(close(tb.h, 52.0), "table={tb:?}");
        assert!(close(t.height, 52.0 + 52.0 + 8.0), "h={}", t.height);
    }

    // table セルの padding/border を 0 にして幾何を予測可能にする
    const TCSS: &str = "body{margin:0;font-size:10px} \
        table,tr,td,th{margin:0;padding:0;border:0}";

    /// arena index → 要素名（BlockBox.node から要素名を引くため）
    fn name_map(dom: &Dom) -> alloc::collections::BTreeMap<usize, String> {
        let mut m = alloc::collections::BTreeMap::new();
        let mut stack = alloc::vec![dom.root()];
        while let Some(id) = stack.pop() {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                m.insert(id.index(), el.name.clone());
            }
            for &c in dom.children(id).iter().rev() {
                stack.push(c);
            }
        }
        m
    }

    /// td/th セルの border_rect を文書順で返す
    fn cell_rects(dom: &Dom, t: &LayoutTree) -> Vec<Rect> {
        let m = name_map(dom);
        t.blocks
            .iter()
            .filter(|b| {
                matches!(m.get(&b.node).map(|s| s.as_str()), Some("td") | Some("th"))
            })
            .map(|b| b.border_rect)
            .collect()
    }

    /// td/th セルの border_width（4 辺）を文書順で返す（roadmap/17）
    fn cell_borders(dom: &Dom, t: &LayoutTree) -> Vec<Edges> {
        let m = name_map(dom);
        t.blocks
            .iter()
            .filter(|b| {
                matches!(m.get(&b.node).map(|s| s.as_str()), Some("td") | Some("th"))
            })
            .map(|b| b.border_width)
            .collect()
    }

    /// table 要素の BlockBox（border_rect, border_width）を返す（roadmap/17）
    fn table_box(dom: &Dom, t: &LayoutTree) -> (Rect, Edges) {
        let m = name_map(dom);
        let b = t
            .blocks
            .iter()
            .find(|b| m.get(&b.node).map(|s| s.as_str()) == Some("table"))
            .expect("table block");
        (b.border_rect, b.border_width)
    }

    // border 属性 hint 検証用: CSS で border を一切指定しない（未指定＝hint 適用）
    const TB_NOCSS: &str =
        "body{margin:0;font-size:10px} table,tr,td,th{margin:0;padding:0}";

    #[test]
    fn table_2x2_grid_positions() {
        let (_, t) = lay(
            "<body><table><tr><td>a</td><td>b</td></tr>\
             <tr><td>c</td><td>d</td></tr></table></body>",
            TCSS,
            100.0,
        );
        // 4 セル分のテキスト run
        assert_eq!(t.runs.len(), 4);
        let by = |s: &str| t.runs.iter().find(|r| r.text == s).unwrap().rect;
        // 列: a/c は x≈0、b/d は x≈50（幅 100 を 2 列均等）
        assert!(close(by("a").x, 0.0), "a.x={}", by("a").x);
        assert!(close(by("b").x, 50.0), "b.x={}", by("b").x);
        assert!(close(by("c").x, 0.0));
        assert!(close(by("d").x, 50.0));
        // 行: a と b は同じ y、c/d は下の行（y が大きい）
        assert!(close(by("a").y, by("b").y));
        assert!(by("c").y > by("a").y + 1.0);
        assert!(close(by("c").y, by("d").y));
    }

    #[test]
    fn table_2x2_cell_boxes() {
        let (d, t) = lay(
            "<body><table><tr><td>a</td><td>b</td></tr>\
             <tr><td>c</td><td>d</td></tr></table></body>",
            TCSS,
            100.0,
        );
        let rects = cell_rects(&d, &t);
        assert_eq!(rects.len(), 4); // 4 セル（行優先）
        for r in &rects {
            assert!(close(r.w, 50.0), "cell w={}", r.w);
        }
        // 同一行のセルは同じ高さ（行高で揃う）
        assert!(close(rects[0].h, rects[1].h));
        assert!(close(rects[2].h, rects[3].h));
    }

    // ---- roadmap/17 テーブル罫線（border 属性 hint＋border-collapse） ----

    /// <table border=1> は CSS 未指定時に各セルへ 1px・table 外周へ N px を付与
    #[test]
    fn table_border_attr_adds_cell_borders() {
        let (d, t) = lay(
            "<body><table border=2><tr><td>a</td><td>b</td></tr></table></body>",
            TB_NOCSS,
            100.0,
        );
        let cb = cell_borders(&d, &t);
        assert_eq!(cb.len(), 2);
        for e in &cb {
            // separate（デフォルト）＝各セル 4 辺とも 1px
            assert_eq!(*e, Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 });
        }
        // table 外周は N(=2) px
        let (_, tbw) = table_box(&d, &t);
        assert_eq!(tbw, Edges { top: 2.0, right: 2.0, bottom: 2.0, left: 2.0 });
    }

    /// CSS の border 指定は hint に勝つ（border 属性があっても CSS 値を保つ）
    #[test]
    fn css_border_beats_attr_hint() {
        let (d, t) = lay(
            "<body><table border=1><tr><td>a</td></tr></table></body>",
            "body{margin:0;font-size:10px} table,tr{margin:0;padding:0} \
             td{margin:0;padding:0;border:3px}",
            100.0,
        );
        let cb = cell_borders(&d, &t);
        assert_eq!(cb[0], Edges { top: 3.0, right: 3.0, bottom: 3.0, left: 3.0 });
    }

    /// collapse＋table 枠あり: 内部セルは top/left が 0・右下のみ／外周セルの最外辺は 0
    #[test]
    fn border_collapse_thins_internal_edges() {
        let (d, t) = lay(
            "<body><table border=1><tr><td>a</td><td>b</td></tr>\
             <tr><td>c</td><td>d</td></tr></table></body>",
            "body{margin:0;font-size:10px} table,tr,td,th{margin:0;padding:0} \
             table{border-collapse:collapse}",
            100.0,
        );
        let cb = cell_borders(&d, &t);
        // [0]=r0c0: 内部の右・下のみ / top・left は 0（frame が外周担当）
        assert_eq!(cb[0], Edges { top: 0.0, right: 1.0, bottom: 1.0, left: 0.0 });
        // [3]=r1c1: 右下は最外辺で frame 担当ゆえ 0・top/left も 0 → 全 0
        assert_eq!(cb[3], Edges { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 });
    }

    /// collapse＋table 枠なし（CSS td 罫線のみ）: 外周セルの最外辺が残り枠が消えない（Major-1 回帰）
    #[test]
    fn css_collapse_no_table_border_keeps_outer_frame() {
        let (d, t) = lay(
            "<body><table><tr><td>a</td><td>b</td></tr>\
             <tr><td>c</td><td>d</td></tr></table></body>",
            "body{margin:0;font-size:10px} table,tr{margin:0;padding:0} \
             td{margin:0;padding:0;border:1px} table{border-collapse:collapse}",
            100.0,
        );
        let cb = cell_borders(&d, &t);
        // [0]=r0c0（左上角）: 外周の左・上をセルが担い、内部の右・下も 1 → 全 1
        assert_eq!(cb[0], Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 });
        // [3]=r1c1（右下角）: 外周の右・下をセルが担う（frame なしゆえ残す）・top/left は 0
        assert_eq!(cb[3], Edges { top: 0.0, right: 1.0, bottom: 1.0, left: 0.0 });
    }

    /// <table border=N> の外周罫線はセルの外側に出る（内容へ食い込まない・Major-2 回帰）
    #[test]
    fn table_border_hint_sits_outside_cells() {
        let (d, t) = lay(
            "<body><table border=3><tr><td>a</td><td>b</td></tr></table></body>",
            TB_NOCSS,
            100.0,
        );
        let (trect, tbw) = table_box(&d, &t);
        assert_eq!(tbw.left, 3.0);
        let cells = cell_rects(&d, &t);
        // 最左列セルの x が table border_rect.x より N(=3) px 外側（インセット済）
        assert!(
            close(cells[0].x - trect.x, 3.0),
            "cell.x={} table.x={}",
            cells[0].x,
            trect.x
        );
    }

    /// 値なし <table border> は 1px 相当（cell 1px・table 1px・roadmap/17 Minor-1）
    #[test]
    fn table_border_valueless_is_one() {
        let (d, t) = lay(
            "<body><table border><tr><td>a</td></tr></table></body>",
            TB_NOCSS,
            100.0,
        );
        assert_eq!(
            cell_borders(&d, &t)[0],
            Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 }
        );
        let (_, tbw) = table_box(&d, &t);
        assert_eq!(tbw, Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 });
    }

    /// collapse＋frame＋colspan: 最右まで届く colspan セルの右辺は 0（内部下辺は残る）
    #[test]
    fn collapse_colspan_rightmost_edge() {
        let (d, t) = lay(
            "<body><table border=1><tr><td colspan=2>wide</td></tr>\
             <tr><td>a</td><td>b</td></tr></table></body>",
            "body{margin:0;font-size:10px} table,tr,td,th{margin:0;padding:0} \
             table{border-collapse:collapse}",
            100.0,
        );
        let cb = cell_borders(&d, &t);
        // [0]=wide(r0,c0,colspan2): 最右(col+colspan==ncols)かつframe→右0・内部横境界の下1・top/left0
        assert_eq!(cb[0], Edges { top: 0.0, right: 0.0, bottom: 1.0, left: 0.0 });
    }

    /// collapse＋frame＋rowspan: 最終跨ぎ行まで届く rowspan セルの下辺は 0・途中行の内部横境界は残る
    #[test]
    fn collapse_rowspan_bottom_edge() {
        let (d, t) = lay(
            "<body><table border=1><tr><td rowspan=2>tall</td><td>a</td></tr>\
             <tr><td>b</td></tr></table></body>",
            "body{margin:0;font-size:10px} table,tr,td,th{margin:0;padding:0} \
             table{border-collapse:collapse}",
            100.0,
        );
        let cb = cell_borders(&d, &t);
        // [0]=tall(r0,c0,rowspan2): 最終跨ぎ行かつframe→下0・内部縦境界の右1
        assert_eq!(cb[0], Edges { top: 0.0, right: 1.0, bottom: 0.0, left: 0.0 });
        // [1]=a(r0,c1): 途中行の内部横境界（r0/r1 間）ゆえ下1・最右かつframe→右0
        assert_eq!(cb[1], Edges { top: 0.0, right: 0.0, bottom: 1.0, left: 0.0 });
    }

    /// separate（デフォルト）は間引かず 4 辺とも残る
    #[test]
    fn separate_keeps_all_edges() {
        let (d, t) = lay(
            "<body><table border=1><tr><td>a</td><td>b</td></tr>\
             <tr><td>c</td><td>d</td></tr></table></body>",
            TB_NOCSS,
            100.0,
        );
        let cb = cell_borders(&d, &t);
        for e in &cb {
            assert_eq!(*e, Edges { top: 1.0, right: 1.0, bottom: 1.0, left: 1.0 });
        }
    }

    #[test]
    fn table_colspan_spans_columns() {
        let (d, t) = lay(
            "<body><table><tr><td colspan=2>wide</td></tr>\
             <tr><td>a</td><td>b</td></tr></table></body>",
            TCSS,
            100.0,
        );
        let rects = cell_rects(&d, &t);
        // [0]=colspan セル, [1]=a, [2]=b（文書順）
        assert!(close(rects[0].w, 100.0), "colspan w={}", rects[0].w);
        assert!(close(rects[1].w, 50.0));
        assert!(close(rects[2].w, 50.0));
    }

    #[test]
    fn table_explicit_width_column() {
        // 1 列目 30px 指定 → 2 列目は残り 70px
        let (d, t) = lay(
            r#"<body><table><tr><td style="width:30px">a</td><td>b</td></tr></table></body>"#,
            TCSS,
            100.0,
        );
        let rects = cell_rects(&d, &t);
        assert!(close(rects[0].w, 30.0), "col0 w={}", rects[0].w);
        assert!(close(rects[1].w, 70.0), "col1 w={}", rects[1].w);
        // b は x=30 から
        let bx = t.runs.iter().find(|r| r.text == "b").unwrap().rect.x;
        assert!(close(bx, 30.0), "b.x={}", bx);
    }

    #[test]
    fn table_width_attr_hint() {
        // width 属性（CSS 未指定時の presentational hint）が列幅に効く
        let (d, t) = lay(
            r#"<body><table><tr><td width="30">a</td><td>b</td></tr></table></body>"#,
            TCSS,
            100.0,
        );
        let rects = cell_rects(&d, &t);
        assert!(close(rects[0].w, 30.0), "col0 w={}", rects[0].w);
        assert!(close(rects[1].w, 70.0), "col1 w={}", rects[1].w);
    }

    #[test]
    fn table_bgcolor_attr_hint() {
        // bgcolor 属性（セル・行）が背景に効く。CSS 優先も確認。
        let (d, t) = lay(
            r##"<body><table><tr bgcolor="#ffee00"><td>a</td><td bgcolor="red">b</td></tr></table></body>"##,
            TCSS,
            100.0,
        );
        let m = name_map(&d);
        // td セルの BlockBox を文書順で拾う
        let bgs: Vec<Option<Color>> = t
            .blocks
            .iter()
            .filter(|b| matches!(m.get(&b.node).map(|s| s.as_str()), Some("td")))
            .map(|b| b.background)
            .collect();
        // 1 個目: 行 bgcolor(#ffee00) を継承
        assert_eq!(bgs[0], Some(Color::rgb(0xFF, 0xEE, 0x00)));
        // 2 個目: セル bgcolor(red) が行より優先
        assert_eq!(bgs[1], Some(Color::rgb(0xFF, 0, 0)));
    }

    #[test]
    fn table_css_bg_beats_attr() {
        // CSS background が bgcolor 属性に優先
        let (d, t) = lay(
            r#"<body><table><tr><td bgcolor="red" style="background-color:#00ff00">a</td></tr></table></body>"#,
            TCSS,
            100.0,
        );
        let m = name_map(&d);
        let bg = t
            .blocks
            .iter()
            .find(|b| matches!(m.get(&b.node).map(|s| s.as_str()), Some("td")))
            .unwrap()
            .background;
        assert_eq!(bg, Some(Color::rgb(0, 0xFF, 0)));
    }

    #[test]
    fn table_tbody_flattened() {
        let (_, t) = lay(
            "<body><table><tbody><tr><td>a</td></tr></tbody>\
             <tbody><tr><td>b</td></tr></tbody></table></body>",
            TCSS,
            100.0,
        );
        // tbody を潜って 2 行 2 セルが配置される
        assert_eq!(t.runs.len(), 2);
    }

    #[test]
    fn table_hostile_colspan_capped() {
        // 巨大 colspan 合計でも列数は MAX_TABLE_COLS で頭打ち（OOM/overflow 防止）
        let (d, t) = lay(
            "<body><table><tr>\
             <td colspan=100000>a</td><td colspan=100000>b</td>\
             </tr></table></body>",
            TCSS,
            100.0,
        );
        // panic せず配置される・セルは 2 個
        let rects = cell_rects(&d, &t);
        assert_eq!(rects.len(), 2);
        assert!(t.height.is_finite());
    }

    #[test]
    fn table_rowspan_shifts_lower_cells_and_box_height() {
        // A は 2 行にまたがる。下の行の C は A の下（列0）でなく列1（B の下）に来る（列ずれ防止）。
        let (d, t) = lay(
            "<body><table><tr><td rowspan=2>A</td><td>B</td></tr>\
             <tr><td>C</td></tr></table></body>",
            TCSS,
            100.0,
        );
        let by = |s: &str| t.runs.iter().find(|r| r.text == s).unwrap().rect;
        // C は B と同じ列（x≈50）。rowspan 無視だと C.x≈0 になる。
        assert!(close(by("B").x, 50.0), "B.x={}", by("B").x);
        assert!(close(by("C").x, 50.0), "C.x={}", by("C").x);
        assert!(by("C").y > by("B").y + 1.0, "C は B の下の行");
        // 箱高: A（rowspan2）＝2 行分＝B.h＋C.h。A は列0・幅 50。
        let rects = cell_rects(&d, &t); // 配置順 = A, B, C
        assert_eq!(rects.len(), 3);
        assert!(
            close(rects[0].h, rects[1].h + rects[2].h),
            "A.h={} B.h={} C.h={}", rects[0].h, rects[1].h, rects[2].h
        );
        assert!(close(rects[0].x, 0.0));
        assert!(close(rects[0].w, 50.0));
    }

    #[test]
    fn table_rowspan_colspan_pushes_ncols() {
        // A は 2 行×2 列。下の行の C,D は占有列(0,1)を避け col2,col3 に流れ ncols=4 に拡張。
        let (_, t) = lay(
            "<body><table><tr><td rowspan=2 colspan=2>A</td></tr>\
             <tr><td>C</td><td>D</td></tr></table></body>",
            TCSS,
            120.0,
        );
        let by = |s: &str| t.runs.iter().find(|r| r.text == s).unwrap().rect;
        // ncols=4 → 各列 30px。C=col2(x=60)・D=col3(x=90)。rowspan 無視だと C.x≈0。
        assert!(close(by("C").x, 60.0), "C.x={}", by("C").x);
        assert!(close(by("D").x, 90.0), "D.x={}", by("D").x);
    }

    #[test]
    fn table_rowspan_grows_last_spanned_row() {
        // A(rowspan2)の内容が跨ぐ2行の素の高さ和を超えると、最終跨ぎ行が伸びて箱高＝内容高。
        let (d, t) = lay(
            "<body><table><tr><td rowspan=2>a<br>b<br>c</td><td>x</td></tr>\
             <tr><td>y</td></tr></table></body>",
            TCSS,
            100.0,
        );
        let rects = cell_rects(&d, &t); // 配置順 = A, X, Y
        assert_eq!(rects.len(), 3);
        // A の内容＝3 行＝36px。行0=12。growth で行1=24。A.h=12+24=36。
        assert!(close(rects[0].h, 36.0), "A.h={}", rects[0].h);
        assert!(close(rects[2].h, 24.0), "row1(Y).h={}", rects[2].h);
    }

    #[test]
    fn table_rowspan_exceeding_rows_no_panic() {
        // 行数超過 rowspan（1 行なのに rowspan=2・巨大 rowspan・最終行の rowspan）でも
        // eff_rs が残行数へクランプされ panic/OOM しない（Major 回収）。
        for html in [
            "<body><table><tr><td rowspan=2>a</td></tr></table></body>",
            "<body><table><tr><td rowspan=9999>a</td><td>b</td></tr></table></body>",
            "<body><table><tr><td>a</td></tr><tr><td rowspan=5>b</td></tr></table></body>",
        ] {
            let (d, t) = lay(html, TCSS, 100.0);
            assert!(t.height.is_finite(), "{html:?}");
            assert!(!cell_rects(&d, &t).is_empty(), "{html:?}");
        }
    }

    #[test]
    fn table_empty_no_panic() {
        let (_, t) = lay("<body><table></table></body>", TCSS, 100.0);
        assert!(t.height.is_finite());
        assert_eq!(t.runs.len(), 0);
    }

    #[test]
    fn table_display_none_hidden() {
        let (_, t) = lay(
            r#"<body><table style="display:none"><tr><td>a</td></tr></table><p>x</p></body>"#,
            TCSS,
            100.0,
        );
        // table は隠れ、p の x だけが残る
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs[0].text, "x");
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
    fn kinsoku_classify() {
        // 行頭禁則: 句読点・閉じ括弧・小書き仮名・長音（ASCII は非該当）
        assert!(is_no_start_char('。'));
        assert!(is_no_start_char('、'));
        assert!(is_no_start_char('）'));
        assert!(is_no_start_char('っ')); // 小書き仮名
        assert!(is_no_start_char('ャ'));
        assert!(is_no_start_char('ー')); // 長音
        assert!(!is_no_start_char('あ'));
        assert!(!is_no_start_char('.')); // ASCII は非該当（非回帰）
        assert!(!is_no_start_char('('));
        // 行末禁則: 開き括弧（ASCII は非該当）
        assert!(is_no_end_char('「'));
        assert!(is_no_end_char('（'));
        assert!(is_no_end_char('【'));
        assert!(!is_no_end_char('。'));
        assert!(!is_no_end_char('(')); // ASCII は非該当（非回帰）
    }

    #[test]
    fn kinsoku_no_start_hangs() {
        // CJK 1 文字 10px。幅25。"ああ、あ": 、は行頭禁則ゆえ 1 行目末にぶら下げ（overflow）。
        // 禁則無しなら "ああ"/"、あ" になる。
        let (_, t) = lay("<body><p>ああ、あ</p></body>", FLAT, 25.0);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.runs[0].text, "ああ、");
        assert_eq!(t.runs[1].text, "あ");
    }

    #[test]
    fn kinsoku_no_end_pushdown() {
        // 幅25。"あ「あ": 「は行末禁則ゆえ次行先頭へ追い出す。
        // 禁則無しなら "あ「"/"あ" になる。
        let (_, t) = lay("<body><p>あ「あ</p></body>", FLAT, 25.0);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.runs[0].text, "あ");
        assert_eq!(t.runs[1].text, "「あ");
    }

    #[test]
    fn kinsoku_all_no_end_bounded() {
        // 行全体が行末禁則文字のみ（"「「" 幅15＝2 文字入らない）。追い出すと空になるため
        // 追い出さず通常改行＝各行 1 文字・panic/空行/無限ループ無し（bounded degradation）。
        let (_, t) = lay("<body><p>「「</p></body>", FLAT, 15.0);
        assert_eq!(t.runs.len(), 2);
        assert_eq!(t.runs[0].text, "「");
        assert_eq!(t.runs[1].text, "「");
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
    fn img_alt_flows_only_without_fetchable_src() {
        // 遅延読込（architecture/01 §9）: fetch 可能 src ありは placeholder 箱＝alt は流さない
        let (_, t) = lay(
            "<body><p>a<img src=x alt=\"代替\">b</p></body>",
            FLAT,
            200.0,
        );
        let joined: alloc::string::String =
            t.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined, "ab", "src ありは placeholder ゆえ alt は流れない");
        assert_eq!(t.images.len(), 1, "placeholder 箱が 1 つ");

        // src 無しは従来どおり alt を流す（placeholder 化しない）
        let (_, t) = lay(
            "<body><p>a<img alt=\"代替\">b</p></body>",
            FLAT,
            200.0,
        );
        let joined: alloc::string::String =
            t.runs.iter().map(|r| r.text.as_str()).collect();
        assert!(joined.contains("代替"));
        assert!(t.images.is_empty());

        // src も alt も無しは何も流さず箱も作らない
        let (_, t) = lay("<body><p>a<img>b</p></body>", FLAT, 200.0);
        let joined: alloc::string::String =
            t.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined, "ab");
        assert!(t.images.is_empty());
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

    /// img の arena index に ImageRef を張ってレイアウトする
    fn lay_img(
        html_src: &str,
        width: f32,
        intrinsic: (u32, u32),
    ) -> (Dom, LayoutTree) {
        let dom = html::parse(html_src.as_bytes());
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let mut images = ImageMap::new();
        let img_idx = dom.find_first("img").unwrap().index();
        images.insert(
            img_idx,
            ImageRef {
                store: 0,
                width: intrinsic.0,
                height: intrinsic.1,
            },
        );
        let tree = layout(&dom, &styles, width, &mut Fake, &images, &Default::default());
        (dom, tree)
    }

    #[test]
    fn image_replaced_inline_with_baseline() {
        // fs10: ascent 8・descent 4（Fake は 0.8em/0.2em、行高 1.2em）。
        // 画像高 30 > ascent 8 → 行 ascent=30・行高 34・画像 y=0
        let (_, t) = lay_img(
            "<body><p>a<img src=x alt=alt>b</p></body>",
            200.0,
            (40, 30),
        );
        assert_eq!(t.images.len(), 1);
        let ib = &t.images[0];
        assert!(close(ib.rect.w, 40.0) && close(ib.rect.h, 30.0));
        assert!(close(ib.rect.y, 0.0), "y={}", ib.rect.y);
        assert!(close(t.height, 34.0), "h={}", t.height);
        // alt はストアに実体があるので流れない（画像が優先）
        assert!(t.runs.iter().all(|r| !r.text.contains("alt")));
        // テキスト a/b は画像の左右に並ぶ
        assert!(close(t.runs[0].rect.x, 0.0));
        assert!(close(t.images[0].rect.x, 5.0)); // 'a'=5px
    }

    #[test]
    fn image_attr_scaling_proportional() {
        // width=20 のみ指定 → 等比で h=15（intrinsic 40x30）
        let (_, t) = lay_img(
            "<body><p><img src=x width=\"20\"></p></body>",
            200.0,
            (40, 30),
        );
        let ib = &t.images[0];
        assert!(close(ib.rect.w, 20.0) && close(ib.rect.h, 15.0));
        // 不正属性は無視 → intrinsic
        let (_, t) = lay_img(
            "<body><p><img src=x width=\"abc\" height=\"0\"></p></body>",
            200.0,
            (40, 30),
        );
        assert!(close(t.images[0].rect.w, 40.0));
    }

    #[test]
    fn image_clamped_to_container_width() {
        // intrinsic 300 幅 → コンテナ 100 に等比縮小（h=300x60 → 100x20）
        let (_, t) = lay_img("<body><p><img src=x></p></body>", 100.0, (300, 60));
        let ib = &t.images[0];
        assert!(close(ib.rect.w, 100.0) && close(ib.rect.h, 20.0));
    }

    #[test]
    fn image_wraps_to_next_line() {
        // "aaaa"=20px + 画像 40px > 幅 50 → 画像は次行
        let (_, t) = lay_img(
            "<body><p>aaaaaa<img src=x></p></body>",
            50.0,
            (40, 10),
        );
        let ib = &t.images[0];
        assert!(ib.rect.y > 0.0, "画像が折り返されていない y={}", ib.rect.y);
        assert!(close(ib.rect.x, 0.0));
    }

    #[test]
    fn image_in_anchor_carries_link() {
        let (d, t) = lay_img(
            "<body><p><a href=\"/x\"><img src=x></a></p></body>",
            200.0,
            (10, 10),
        );
        let a_idx = d.find_first("a").unwrap().index();
        assert_eq!(t.images[0].link, Some(a_idx));
    }

    #[test]
    fn image_display_block_still_rendered() {
        // img{display:block} reset でも置換インライン扱い（architecture/01）
        let dom = html::parse(b"<body><p><img src=x></p></body>");
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(
            "body{margin:0;font-size:10px} p{margin:0} img{display:block}",
        ));
        let styles = style::compute(&dom, &sheets);
        let mut images = ImageMap::new();
        let img_idx = dom.find_first("img").unwrap().index();
        images.insert(img_idx, ImageRef { store: 0, width: 8, height: 8 });
        let tree = layout(&dom, &styles, 100.0, &mut Fake, &images, &Default::default());
        assert_eq!(tree.images.len(), 1);
    }

    #[test]
    fn unloaded_img_becomes_placeholder_box() {
        // ImageMap に ref を張らない＝未取得。src ありなら枠を予約（store=None・
        // 寸法は属性優先）。architecture/01 §9。
        let dom = html::parse(
            b"<body><p><img src=\"/a.png\" width=\"60\" height=\"40\" alt=\"x\"></p></body>",
        );
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let tree = layout(&dom, &styles, 200.0, &mut Fake, &ImageMap::new(), &Default::default());
        assert_eq!(tree.images.len(), 1, "src ありは placeholder 箱になる");
        let ib = &tree.images[0];
        assert!(ib.store.is_none(), "未取得は store=None");
        // 属性寸法で予約（CSS 非適用ゆえ属性そのまま）
        assert!(close(ib.rect.w, 60.0) && close(ib.rect.h, 40.0));
        // placeholder は alt テキストを流さない（箱が優先）
        assert!(tree.runs.iter().all(|r| !r.text.contains('x')));
    }

    #[test]
    fn placeholder_default_size_when_no_attrs() {
        // 属性なし → 既定 120×90
        let dom = html::parse(b"<body><p><img src=\"/a.png\"></p></body>");
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let tree = layout(&dom, &styles, 800.0, &mut Fake, &ImageMap::new(), &Default::default());
        assert_eq!(tree.images.len(), 1);
        let ib = &tree.images[0];
        assert!(close(ib.rect.w, DEFAULT_IMG_W) && close(ib.rect.h, DEFAULT_IMG_H));
    }

    #[test]
    fn failed_img_falls_back_to_alt_not_placeholder() {
        // 取得を試みて失敗した img（failed 集合に居る）は placeholder でなく alt
        let dom = html::parse(
            b"<body><p><img src=\"/x.png\" alt=\"broken\"></p></body>",
        );
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let img_idx = dom.find_first("img").unwrap().index();
        let mut failed = FailedImages::new();
        failed.insert(img_idx);
        let tree = layout(&dom, &styles, 200.0, &mut Fake, &ImageMap::new(), &failed);
        assert!(tree.images.is_empty(), "失敗は箱を作らない");
        assert!(tree.runs.iter().any(|r| r.text.contains("broken")), "alt を流す");
    }

    #[test]
    fn data_uri_img_falls_back_to_alt_not_placeholder() {
        // data: は fetch 不能＝placeholder にせず alt を流す（従来挙動の保存）
        let dom = html::parse(
            b"<body><p><img src=\"data:image/png;base64,AAAA\" alt=\"nope\"></p></body>",
        );
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let tree = layout(&dom, &styles, 200.0, &mut Fake, &ImageMap::new(), &Default::default());
        assert!(tree.images.is_empty(), "data: は箱を作らない");
        assert!(tree.runs.iter().any(|r| r.text.contains("nope")), "alt を流す");
    }

    /// video の poster を張ってレイアウトする（poster=Some のとき ImageMap に
    /// video 要素の arena index で ImageRef を張る）
    fn lay_video(
        html_src: &str,
        width: f32,
        poster_store: Option<usize>,
    ) -> (Dom, LayoutTree) {
        let dom = html::parse(html_src.as_bytes());
        let mut sheets = alloc::vec![style::ua_stylesheet()];
        sheets.push(css::parse_stylesheet(FLAT));
        let styles = style::compute(&dom, &sheets);
        let mut images = ImageMap::new();
        if let Some(store) = poster_store {
            let v_idx = dom.find_first("video").unwrap().index();
            images.insert(
                v_idx,
                ImageRef { store, width: 48, height: 32 },
            );
        }
        let tree = layout(&dom, &styles, width, &mut Fake, &images, &Default::default());
        (dom, tree)
    }

    #[test]
    fn video_default_size_box() {
        // 属性なし → 既定 300×150（コンテナ幅 800 で収まる）
        let (_, t) = lay_video(
            "<body><p><video src=movie.mp4></video></p></body>",
            800.0,
            None,
        );
        assert_eq!(t.videos.len(), 1);
        let vb = &t.videos[0];
        assert!(close(vb.rect.w, 300.0) && close(vb.rect.h, 150.0));
        assert_eq!(vb.poster, None);
        // 高さは動画箱が支配（150 + descent）
        assert!(t.height >= 150.0);
    }

    #[test]
    fn video_attr_size_and_one_side() {
        // width/height 両指定
        let (_, t) = lay_video(
            "<body><p><video width=240 height=135 src=x></video></p></body>",
            800.0,
            None,
        );
        assert!(close(t.videos[0].rect.w, 240.0) && close(t.videos[0].rect.h, 135.0));
        // width のみ → 既定アスペクト 2:1 で h=w/2
        let (_, t) = lay_video(
            "<body><p><video width=200 src=x></video></p></body>",
            800.0,
            None,
        );
        assert!(close(t.videos[0].rect.w, 200.0) && close(t.videos[0].rect.h, 100.0));
        // height のみ → w=h*2
        let (_, t) = lay_video(
            "<body><p><video height=80 src=x></video></p></body>",
            800.0,
            None,
        );
        assert!(close(t.videos[0].rect.w, 160.0) && close(t.videos[0].rect.h, 80.0));
    }

    #[test]
    fn video_children_not_laid_out() {
        // <source>/<track>/フォールバックテキストは版面に出ない（置換要素）
        let (_, t) = lay_video(
            "<body><p><video width=100 height=50>\
             <source src=clip.webm><source src=clip.mp4>\
             再生できません</video></p></body>",
            800.0,
            None,
        );
        assert_eq!(t.videos.len(), 1);
        // フォールバックテキストが runs に流れない
        let joined: String = t.runs.iter().map(|r| r.text.as_str()).collect();
        assert!(
            !joined.contains("再生できません"),
            "フォールバックが版面に漏れた: {joined:?}"
        );
    }

    #[test]
    fn video_poster_store_carried() {
        let (_, t) = lay_video(
            "<body><p><video width=120 height=60 poster=p.png src=x></video></p></body>",
            800.0,
            Some(3),
        );
        assert_eq!(t.videos[0].poster, Some(3));
        // poster があっても箱は属性寸法（intrinsic に合わせない）
        assert!(close(t.videos[0].rect.w, 120.0) && close(t.videos[0].rect.h, 60.0));
    }

    #[test]
    fn video_clamped_to_container_width() {
        // 既定 300 幅 → コンテナ 100 に等比縮小（300×150 → 100×50）
        let (_, t) = lay_video(
            "<body><p><video src=x></video></p></body>",
            100.0,
            None,
        );
        let vb = &t.videos[0];
        assert!(close(vb.rect.w, 100.0) && close(vb.rect.h, 50.0), "w={} h={}", vb.rect.w, vb.rect.h);
    }

    #[test]
    fn video_display_none_hidden() {
        // display:none の video は VideoBox を作らない
        let (_, t) = lay_video(
            "<body><p><video src=x style=\"display:none\"></video>後続</p></body>",
            800.0,
            None,
        );
        assert_eq!(t.videos.len(), 0);
        // 後続テキストは残る
        assert!(t.runs.iter().any(|r| r.text.contains("後続")));
    }

    #[test]
    fn video_in_anchor_carries_link() {
        let (d, t) = lay_video(
            "<body><p><a href=\"/x\"><video width=80 height=40 src=x></video></a></p></body>",
            800.0,
            None,
        );
        let a_idx = d.find_first("a").unwrap().index();
        assert_eq!(t.videos[0].link, Some(a_idx));
    }

    #[test]
    fn video_wraps_to_next_line() {
        // "aaaa"=20px + 動画 300px > 幅 50 → 動画は次行（クランプ後 50 幅）
        let (_, t) = lay_video(
            "<body><p>aaaaaa<video src=x></video></p></body>",
            50.0,
            None,
        );
        let vb = &t.videos[0];
        assert!(vb.rect.y > 0.0, "動画が折り返されていない y={}", vb.rect.y);
        assert!(close(vb.rect.x, 0.0));
    }

    #[test]
    fn nbsp_is_not_collapsed() {
        let (_, t) = lay("<body><p>a&nbsp;&nbsp;b</p></body>", FLAT, 200.0);
        assert_eq!(t.runs.len(), 1);
        assert_eq!(t.runs[0].text, "a\u{A0}\u{A0}b");
    }
}
