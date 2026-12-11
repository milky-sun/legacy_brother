//! インライン整形（architecture/01 §レイアウト）。
//!
//! flatten → 空白正規化 → 折り返し単位（Latin 単語 / CJK 文字）→ 行詰め。
//! U+00A0（nbsp）は不可分。行幅超過の巨大単語は文字単位で強制分割。

use alloc::string::String;
use alloc::vec::Vec;

use dom::{Element, NodeId, NodeKind};

use crate::{
    is_cjk, is_no_end_char, is_no_start_char, BlockBox, ControlBox, ControlKind, Ctx, ImageBox,
    ImageRef, LayoutTree, Rect, TextRun, VideoBox, DEFAULT_IMG_H, DEFAULT_IMG_W, DEFAULT_VIDEO_H,
    DEFAULT_VIDEO_W,
};
use style::{Color, Edges};

/// 折り返し単位
struct Unit {
    text: String,
    /// スタイル参照（arena index）
    style: usize,
    link: Option<usize>,
    kind: UnitKind,
}

#[derive(PartialEq, Clone, Copy)]
enum UnitKind {
    Word,
    Space,
    Break,
    /// 置換インライン画像（表示寸法は属性・intrinsic から決定済み。
    /// コンテナ幅クランプは行詰め時——architecture/01 §レイアウト）。
    /// store=None＝未取得プレースホルダ（architecture/01 §9）。
    Image { store: Option<usize>, w: f32, h: f32 },
    /// 置換インライン動画（プラットフォームオーバーレイ矩形——roadmap/03）。
    /// poster ＝静止画ストア index（無ければ None）。表示寸法は属性・既定
    /// 300×150 から決定済み（intrinsic は持たない）。
    Video { poster: Option<usize>, w: f32, h: f32 },
    /// フォーム部品（置換インライン・architecture/01 §4 forms-get）。`Unit.text` は箱の中に
    /// 出す文字（値・ボタンの文言・選んだ選択肢）。`cols` は文字入力の幅（`size` 属性・文字数）。
    /// `placeholder`＝値が空で `placeholder` 属性を灰色で出す
    Control { kind: ControlKind, cols: f32, placeholder: bool },
}

/// フォーム部品の枠と内側の余白（CSS px。ブラウザの既定に近い値）
const CONTROL_BORDER: f32 = 1.0;
const CONTROL_PAD_X: f32 = 4.0;
const CONTROL_PAD_Y: f32 = 2.0;
/// 文字入力の既定の幅（`size` 属性が無いとき・HTML の既定 20 文字）
const DEFAULT_INPUT_COLS: f32 = 20.0;
/// 文字入力の幅の上限（敵対的な `size` 属性）
const MAX_INPUT_COLS: f32 = 200.0;

/// `input` の type（小文字・既定 text）
fn input_type(el: &Element) -> String {
    el.attr("type")
        .map(|t| t.trim().to_ascii_lowercase())
        .unwrap_or_else(|| String::from("text"))
}

/// 空白を 1 つに詰めて前後を落とす（ボタン・選択肢の文言）
fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// `select` で選ばれている `option`（`selected` 属性の最初・無ければ最初の option）
pub fn selected_option(dom: &dom::Dom, select: NodeId) -> Option<NodeId> {
    let opts = options_of(dom, select);
    opts.iter()
        .copied()
        .find(|&o| matches!(&dom.node(o).kind, NodeKind::Element(e) if e.attr("selected").is_some()))
        .or_else(|| opts.first().copied())
}

/// `select` の下の `option`（`optgroup` の中も・文書順）
pub fn options_of(dom: &dom::Dom, select: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = dom.children(select).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(e) = &dom.node(id).kind {
            match e.name.as_str() {
                "option" => out.push(id),
                "optgroup" => stack.extend(dom.children(id).iter().rev().copied()),
                _ => {}
            }
        }
    }
    out
}

/// `option` の表示文字（`label` 属性・無ければ中身の文字）
pub fn option_label(dom: &dom::Dom, opt: NodeId) -> String {
    match &dom.node(opt).kind {
        NodeKind::Element(e) => match e.attr("label") {
            Some(l) => String::from(l),
            None => collapse_ws(&dom.text_content(opt)),
        },
        _ => String::new(),
    }
}

/// フォーム部品の単位（無ければ None＝版面に出さない）。`input type=hidden`・`image`・`file`
/// は出さない（image と file は未対応）
fn control_unit(ctx: &Ctx, id: NodeId, el: &Element) -> Option<(ControlKind, String, f32, bool)> {
    match el.name.as_str() {
        "input" => {
            let ty = input_type(el);
            let value = el.attr("value").unwrap_or("");
            match ty.as_str() {
                "hidden" | "image" | "file" => None,
                "submit" => Some((
                    ControlKind::Submit,
                    String::from(if value.is_empty() { "送信" } else { value }),
                    0.0,
                    false,
                )),
                "reset" | "button" => Some((
                    ControlKind::Button,
                    String::from(if value.is_empty() && ty == "reset" { "リセット" } else { value }),
                    0.0,
                    false,
                )),
                "checkbox" => {
                    let checked = el.attr("checked").is_some();
                    Some((ControlKind::Checkbox { checked }, String::from(if checked { "✓" } else { "" }), 0.0, false))
                }
                "radio" => {
                    let checked = el.attr("checked").is_some();
                    Some((ControlKind::Radio { checked }, String::from(if checked { "●" } else { "" }), 0.0, false))
                }
                _ => {
                    let cols = el
                        .attr("size")
                        .and_then(|s| s.trim().parse::<u32>().ok())
                        .filter(|&n| n > 0)
                        .map(|n| (n as f32).min(MAX_INPUT_COLS))
                        .unwrap_or(DEFAULT_INPUT_COLS);
                    let password = ty == "password";
                    let kind = if password { ControlKind::Password } else { ControlKind::Text };
                    if value.is_empty() {
                        let ph = el.attr("placeholder").unwrap_or("");
                        Some((kind, collapse_ws(ph), cols, true))
                    } else if password {
                        Some((kind, value.chars().map(|_| '•').collect(), cols, false))
                    } else {
                        Some((kind, String::from(value), cols, false))
                    }
                }
            }
        }
        "button" => {
            let ty = el.attr("type").map(|t| t.trim().to_ascii_lowercase());
            let kind = match ty.as_deref() {
                Some("button") | Some("reset") => ControlKind::Button,
                _ => ControlKind::Submit,
            };
            Some((kind, collapse_ws(&ctx.dom.text_content(id)), 0.0, false))
        }
        "select" => {
            let label = selected_option(ctx.dom, id)
                .map(|o| option_label(ctx.dom, o))
                .unwrap_or_default();
            Some((ControlKind::Select, label, 0.0, false))
        }
        _ => None,
    }
}

/// 寸法属性（`width`/`height`）を CSS px に解決（正の整数のみ・0/不正は None）。
/// `<img>`・`<video>` の表示寸法決定で共用（parity 維持）。
fn parse_dim_attr(el: &Element, name: &str) -> Option<f32> {
    let v = el.attr(name)?.trim();
    let n: u32 = v.parse().ok()?;
    if n == 0 {
        return None;
    }
    Some(n as f32)
}

/// `<img>` の表示寸法（CSS px）。width/height 属性（正の整数のみ）
/// → 片方なら等比 → 無ければ intrinsic。
fn img_display_size(el: &Element, r: ImageRef) -> (f32, f32) {
    let iw = (r.width.max(1)) as f32;
    let ih = (r.height.max(1)) as f32;
    match (parse_dim_attr(el, "width"), parse_dim_attr(el, "height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * ih / iw),
        (None, Some(h)) => (h * iw / ih, h),
        (None, None) => (iw, ih),
    }
}

/// `<img>` プレースホルダ（未取得）の寸法予約（CSS px。architecture/01 §9）。
/// width/height 属性（正の整数のみ）> 片方なら既定アスペクト（4:3）補完 >
/// 無ければ既定 120×90。**CSS width は適用しない**——取得後の `img_display_size`
/// が属性/intrinsic のみを見る（CSS width 非対応）ため、placeholder だけ CSS
/// width を効かせるとロード時にレイアウトが跳ねる。
/// reflow の有無（architecture/01 §9）: **両属性指定時のみロード前後で不動**。片側属性
/// は placeholder が既定 4:3 で高さを補完するのに対し取得後は intrinsic 比で高さ
/// を出すため、intrinsic が 4:3 でなければ高さが変わり reflow し得る（低頻度・軽微）。
fn img_placeholder_size(el: &Element) -> (f32, f32) {
    let aspect = DEFAULT_IMG_W / DEFAULT_IMG_H; // 4:3
    match (parse_dim_attr(el, "width"), parse_dim_attr(el, "height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w / aspect),
        (None, Some(h)) => (h * aspect, h),
        (None, None) => (DEFAULT_IMG_W, DEFAULT_IMG_H),
    }
}

/// `<img src>` が遅延取得（プレースホルダ化）対象か。非空で data:/javascript:
/// でない src を持つとき true（それらは fetch 不能ゆえ従来どおり alt へ）。
/// **engine の `img_raw_source`（fetch 可否）と同一判定を共有する契約**——
/// 乖離すると「placeholder なのに click で取得不能」等の不整合が起きるため、
/// 一方を変えたら他方も追随させること（architecture/01 §9）。
fn is_lazy_img_src(el: &Element) -> bool {
    match el.attr("src") {
        Some(s) => {
            let t = s.trim_start();
            !t.is_empty()
                && !t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
                && !t
                    .get(..11)
                    .is_some_and(|p| p.eq_ignore_ascii_case("javascript:"))
        }
        None => false,
    }
}

/// `<video>` の表示寸法（CSS px）。width/height 属性（正の整数のみ・img と
/// 同じパース規則）→ 片方なら既定アスペクト（300:150＝2:1）で補完 → 無ければ
/// 既定 300×150。intrinsic は持たない（poster 寸法に箱を合わせない
/// ——roadmap/03 §3.1）。
fn video_display_size(el: &Element) -> (f32, f32) {
    let aspect = DEFAULT_VIDEO_W / DEFAULT_VIDEO_H; // 2:1
    match (parse_dim_attr(el, "width"), parse_dim_attr(el, "height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w / aspect),
        (None, Some(h)) => (h * aspect, h),
        (None, None) => (DEFAULT_VIDEO_W, DEFAULT_VIDEO_H),
    }
}

/// インライングループを整形して runs を積む。戻り値は次の y。
pub(crate) fn flush_group(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    group: &[NodeId],
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    if group.is_empty() {
        return y;
    }
    let units = collect_units(ctx, group);
    if units.iter().all(|u| u.kind == UnitKind::Space) {
        return y; // 空白のみ（ブロック間の整形改行）は高さを生まない
    }
    place_lines(ctx, tree, &units, x, y, width)
}

/// グループのサブツリーを flatten し、空白正規化済みの単位列にする
fn collect_units(ctx: &Ctx, group: &[NodeId]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut word = String::new();
    let mut word_style = 0usize;
    let mut word_link: Option<usize> = None;

    // (node, link) の明示スタック DFS（文書順）
    let mut stack: Vec<(NodeId, Option<usize>)> =
        group.iter().rev().map(|&n| (n, None)).collect();

    // クロージャの代わりのマクロ（借用を単純に保つ）
    macro_rules! finish_word {
        () => {
            if !word.is_empty() {
                units.push(Unit {
                    text: core::mem::take(&mut word),
                    style: word_style,
                    link: word_link,
                    kind: UnitKind::Word,
                });
            }
        };
    }
    macro_rules! push_space {
        ($style:expr, $link:expr) => {
            if !matches!(
                units.last().map(|u| u.kind),
                Some(UnitKind::Space) | None
            ) {
                units.push(Unit {
                    text: String::from(" "),
                    style: $style,
                    link: $link,
                    kind: UnitKind::Space,
                });
            }
        };
    }

    while let Some((id, link)) = stack.pop() {
        match &ctx.dom.node(id).kind {
            NodeKind::Text(t) => {
                let style_idx = id.index();
                for c in t.chars() {
                    if c.is_whitespace() && c != '\u{A0}' {
                        finish_word!();
                        push_space!(style_idx, link);
                    } else if is_cjk(c) {
                        finish_word!();
                        word_style = style_idx;
                        word_link = link;
                        word.push(c);
                        finish_word!(); // CJK は 1 文字 1 単位
                    } else {
                        if word.is_empty() {
                            word_style = style_idx;
                            word_link = link;
                        }
                        word.push(c);
                    }
                }
                finish_word!(); // アイテム境界（スタイル跨ぎ）で単位を切る
            }
            NodeKind::Element(el) => {
                let style = &ctx.styles[id.index()];
                if style.display == style::Display::None {
                    continue;
                }
                match el.name.as_str() {
                    "br" => {
                        finish_word!();
                        units.push(Unit {
                            text: String::new(),
                            style: id.index(),
                            link,
                            kind: UnitKind::Break,
                        });
                    }
                    "img" => {
                        if let Some(&r) = ctx.images.get(&id.index()) {
                            // 画像ストアに実体あり → 置換インライン
                            let (w, h) = img_display_size(el, r);
                            finish_word!();
                            units.push(Unit {
                                text: String::new(),
                                style: id.index(),
                                link,
                                kind: UnitKind::Image {
                                    store: Some(r.store),
                                    w,
                                    h,
                                },
                            });
                        } else if is_lazy_img_src(el)
                            && !ctx.failed.contains(&id.index())
                        {
                            // 未取得（未試行）＝プレースホルダ（枠を予約・クリック
                            // で取得——architecture/01 §9）。寸法は属性/既定で予約。
                            // 取得を試みて失敗したノードはここへ来ず alt へ落ちる。
                            let (w, h) = img_placeholder_size(el);
                            finish_word!();
                            units.push(Unit {
                                text: String::new(),
                                style: id.index(),
                                link,
                                kind: UnitKind::Image { store: None, w, h },
                            });
                        } else if let Some(alt) = el.attr("alt") {
                            // 取得失敗・fetch 不能 src（data:/javascript:）・src
                            // 無しは alt をインライン化・無ければ 0×0（従来挙動）
                            if !alt.is_empty() {
                                finish_word!();
                                units.push(Unit {
                                    text: String::from(alt),
                                    style: id.index(),
                                    link,
                                    kind: UnitKind::Word,
                                });
                            }
                        }
                    }
                    "input" | "button" | "select" => {
                        // フォーム部品は葉（button の中身・select の option は版面に流さない）
                        if let Some((kind, text, cols, placeholder)) = control_unit(ctx, id, el) {
                            finish_word!();
                            units.push(Unit {
                                text,
                                style: id.index(),
                                link,
                                kind: UnitKind::Control { kind, cols, placeholder },
                            });
                        }
                    }
                    "video" => {
                        // 置換インライン（プラットフォームオーバーレイ矩形
                        // ——roadmap/03）。子（<source>/<track>/フォールバック
                        // テキスト）は版面に流さない＝ここで葉として止め、
                        // 汎用降下（_ =>）へ落とさない。poster があれば静止画
                        // ストア index を引く（無ければ None）。
                        let poster =
                            ctx.images.get(&id.index()).map(|r| r.store);
                        let (w, h) = video_display_size(el);
                        finish_word!();
                        units.push(Unit {
                            text: String::new(),
                            style: id.index(),
                            link,
                            kind: UnitKind::Video { poster, w, h },
                        });
                    }
                    _ => {
                        let child_link = if el.name == "a" {
                            Some(id.index())
                        } else {
                            link
                        };
                        for &c in ctx.dom.children(id).iter().rev() {
                            stack.push((c, child_link));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    units
}

/// 単位列を行に詰め、TextRun を tree に積む。戻り値は次の y。
// flush_line! マクロが末尾呼び出しでも line_w をリセットするため、
// 「最後の代入が読まれない」警告が出る（マクロ共通化の代償・実害なし）
#[allow(unused_assignments)]
fn place_lines(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    units: &[Unit],
    x: f32,
    y: f32,
    width: f32,
) -> f32 {
    // 行内に置く実体: (text, style, link, w)。image は (store, 表示高)、
    // video は (poster ストア index, 表示高)
    struct Placed {
        text: String,
        style: usize,
        link: Option<usize>,
        w: f32,
        is_space: bool,
        /// (画像ストア index or None=placeholder, 表示高)
        image: Option<(Option<usize>, f32)>,
        video: Option<(Option<usize>, f32)>,
        /// フォーム部品 (種類, 表示高, placeholder か)。文字は `text`
        control: Option<(ControlKind, f32, bool)>,
    }

    // 行末追い出し（禁則・architecture/01 §2.2）: 末尾空白をスキップした実効行末から連続する
    // 「単一行末禁則文字の Word（image/video でない）」を pop し、次行へ繰り下げる carry を返す。
    // 末尾の連続禁則が非空白実体の全部を占めるなら carry しない（空行/無限ループ防止＝bounded）。
    // 末尾空白は行へ戻す（flush_line! が落とすため）。carry は元の順序（前→後）を保つ。
    // line_w は触らない: flush_line! が line_w=0 にリセットし run 生成も Placed.w 累積で line_w
    // 非依存ゆえ。呼び出し側は pop→flush→carry 再 push（line_w += p.w）の順を守ること。
    fn pop_trailing_no_end(line: &mut Vec<Placed>) -> Vec<Placed> {
        let mut end = line.len();
        while end > 0 && line[end - 1].is_space {
            end -= 1; // 実効行末（末尾空白を除いた最後の実体）
        }
        let mut start = end;
        while start > 0 {
            let p = &line[start - 1];
            let single_no_end = p.image.is_none()
                && p.video.is_none()
                && p.control.is_none()
                && !p.is_space
                && {
                let mut it = p.text.chars();
                matches!((it.next(), it.next()), (Some(c), None) if is_no_end_char(c))
            };
            if single_no_end {
                start -= 1;
            } else {
                break;
            }
        }
        let non_space_total = line.iter().filter(|p| !p.is_space).count();
        let carry_count = end - start;
        if carry_count == 0 || carry_count >= non_space_total {
            return Vec::new(); // 繰り下げ対象なし / 行全体が禁則＝bounded degradation
        }
        let trailing = line.split_off(end); // 末尾空白（flush が落とす）
        let carried = line.split_off(start); // 追い出す行末禁則文字（順序保持）
        line.extend(trailing); // 空白を行へ戻す
        carried
    }

    let mut cur_y = y;
    let mut line: Vec<Placed> = Vec::new();
    let mut line_w = 0.0f32;

    // 行を確定して runs を生成
    macro_rules! flush_line {
        ($fallback_fs:expr) => {{
            // 行末の空白を落とす（line_w はこの後リセットされるため未調整）
            while line.last().map(|p| p.is_space).unwrap_or(false) {
                line.pop();
            }
            if line.is_empty() {
                // 空行（連続 br）: fallback フォントサイズで行送り
                cur_y += $fallback_fs * 1.2;
            } else {
                let max_fs = line
                    .iter()
                    .map(|p| ctx.styles[p.style].font_size)
                    .fold(0.0f32, f32::max);
                // 行の ascent = max(テキスト ascent, 行内画像高の最大)。
                // 行の descent はテキスト metrics 由来（1.2fs − ascent）。
                // 画像下端はベースライン（architecture/01 §レイアウトの式）
                let text_ascent = ctx.measurer.line_metrics(max_fs).ascent;
                let text_descent = (max_fs * 1.2 - text_ascent).max(0.0);
                // 置換要素（画像・動画）の表示高は行 ascent に寄与する
                let max_replaced_h = line
                    .iter()
                    .filter_map(|p| {
                        p.image
                            .map(|(_, h)| h)
                            .or_else(|| p.video.map(|(_, h)| h))
                            .or_else(|| p.control.map(|(_, h, _)| h))
                    })
                    .fold(0.0f32, f32::max);
                let ascent = text_ascent.max(max_replaced_h);
                let line_h = ascent + text_descent;
                let baseline = cur_y + ascent;
                // 同一 (style, link) の連続を 1 run に統合。画像は統合せず
                // 独立の ImageBox として確定（空白フィルタの対象外）
                let mut cx = x;
                let mut i = 0;
                while i < line.len() {
                    if let Some((store, ih)) = line[i].image {
                        let p = &line[i];
                        tree.images.push(ImageBox {
                            node: p.style,
                            store,
                            rect: Rect {
                                x: cx,
                                y: baseline - ih,
                                w: p.w,
                                h: ih,
                            },
                            link: p.link,
                        });
                        cx += p.w;
                        i += 1;
                        continue;
                    }
                    if let Some((poster, vh)) = line[i].video {
                        let p = &line[i];
                        tree.videos.push(VideoBox {
                            node: p.style,
                            poster,
                            rect: Rect {
                                x: cx,
                                y: baseline - vh,
                                w: p.w,
                                h: vh,
                            },
                            link: p.link,
                        });
                        cx += p.w;
                        i += 1;
                        continue;
                    }
                    if let Some((kind, ch, placeholder)) = line[i].control {
                        let p = &line[i];
                        let rect = Rect { x: cx, y: baseline - ch, w: p.w, h: ch };
                        push_control(ctx, tree, p.style, kind, rect, &p.text, placeholder);
                        cx += p.w;
                        i += 1;
                        continue;
                    }
                    let (s, l) = (line[i].style, line[i].link);
                    let mut text = String::new();
                    let mut w = 0.0f32;
                    while i < line.len()
                        && line[i].style == s
                        && line[i].link == l
                        && line[i].image.is_none()
                        && line[i].video.is_none()
                        && line[i].control.is_none()
                    {
                        text.push_str(&line[i].text);
                        w += line[i].w;
                        i += 1;
                    }
                    let st = &ctx.styles[s];
                    // 空白のみの run は矩形だけ進めて描画しない
                    if text.trim_matches(' ').is_empty() {
                        cx += w;
                        continue;
                    }
                    tree.runs.push(TextRun {
                        text,
                        x: cx,
                        baseline,
                        size: st.font_size,
                        bold: st.bold,
                        color: st.color,
                        link: l,
                        rect: Rect {
                            x: cx,
                            y: cur_y,
                            w,
                            h: line_h,
                        },
                    });
                    cx += w;
                }
                cur_y += line_h;
            }
            line.clear();
            line_w = 0.0;
        }};
    }

    for u in units {
        let fs = ctx.styles[u.style].font_size;
        let bold = ctx.styles[u.style].bold;
        match u.kind {
            UnitKind::Break => flush_line!(fs),
            UnitKind::Space => {
                if line.is_empty() {
                    continue; // 行頭の空白は落とす
                }
                let w = ctx.measurer.char_advance(' ', fs, bold);
                line.push(Placed {
                    text: String::from(" "),
                    style: u.style,
                    link: u.link,
                    w,
                    is_space: true,
                    image: None,
                    video: None,
                    control: None,
                });
                line_w += w;
            }
            UnitKind::Image { store, w, h } => {
                // コンテナ幅クランプ（max-width:100% 相当・等比）。
                // クランプ後は必ず行幅以下＝分割は発生しない。
                // 幅 0 以下のコンテナではそのまま置く（テキストと同じ流儀）
                let (mut dw, mut dh) = (w, h);
                if width > 0.0 && dw > width {
                    let s = width / dw;
                    dw = width;
                    dh = (h * s).max(1.0);
                }
                if line_w + dw > width && !line.is_empty() {
                    // 行末禁則: 直前が開き括弧等なら次行へ追い出す（architecture/01 §2.2）。
                    let carry = pop_trailing_no_end(&mut line);
                    flush_line!(fs);
                    for p in carry {
                        line_w += p.w;
                        line.push(p);
                    }
                }
                line.push(Placed {
                    text: String::new(),
                    style: u.style,
                    link: u.link,
                    w: dw,
                    is_space: false,
                    image: Some((store, dh)),
                    video: None,
                    control: None,
                });
                line_w += dw;
            }
            UnitKind::Video { poster, w, h } => {
                // 画像と同型: コンテナ幅クランプ（等比）→ 行あふれ flush →
                // Placed.video に (poster, 表示高) を載せる。
                let (mut dw, mut dh) = (w, h);
                if width > 0.0 && dw > width {
                    let s = width / dw;
                    dw = width;
                    dh = (h * s).max(1.0);
                }
                if line_w + dw > width && !line.is_empty() {
                    // 行末禁則: 直前が開き括弧等なら次行へ追い出す（architecture/01 §2.2）。
                    let carry = pop_trailing_no_end(&mut line);
                    flush_line!(fs);
                    for p in carry {
                        line_w += p.w;
                        line.push(p);
                    }
                }
                line.push(Placed {
                    text: String::new(),
                    style: u.style,
                    link: u.link,
                    w: dw,
                    is_space: false,
                    image: None,
                    video: Some((poster, dh)),
                    control: None,
                });
                line_w += dw;
            }
            UnitKind::Control { kind, cols, placeholder } => {
                let (mut dw, dh) = control_size(ctx, kind, cols, &u.text, fs);
                if width > 0.0 && dw > width {
                    dw = width;
                }
                if line_w + dw > width && !line.is_empty() {
                    let carry = pop_trailing_no_end(&mut line);
                    flush_line!(fs);
                    for p in carry {
                        line_w += p.w;
                        line.push(p);
                    }
                }
                line.push(Placed {
                    text: u.text.clone(),
                    style: u.style,
                    link: u.link,
                    w: dw,
                    is_space: false,
                    image: None,
                    video: None,
                    control: Some((kind, dh, placeholder)),
                });
                line_w += dw;
            }
            UnitKind::Word => {
                let w: f32 = u
                    .text
                    .chars()
                    .map(|c| ctx.measurer.char_advance(c, fs, bold))
                    .sum();
                if line_w + w > width && !line.is_empty() {
                    // 行頭禁則: 次に置く文字が行頭禁則ならぶら下げ（改行せず overflow 配置）。
                    let is_hang = u.text.chars().next().is_some_and(is_no_start_char);
                    if !is_hang {
                        // 行末禁則: 末尾の行末禁則文字を次行先頭へ追い出してから改行（architecture/01 §2.2）。
                        let carry = pop_trailing_no_end(&mut line);
                        flush_line!(fs);
                        for p in carry {
                            line_w += p.w;
                            line.push(p);
                        }
                    }
                }
                if w <= width || width <= 0.0 {
                    line_w += w;
                    line.push(Placed {
                        text: u.text.clone(),
                        style: u.style,
                        link: u.link,
                        w,
                        is_space: false,
                        image: None,
                        video: None,
                        control: None,
                    });
                } else {
                    // 行幅超過の巨大単語: 文字単位で強制分割（無限ループ防止）
                    let mut part = String::new();
                    let mut part_w = 0.0f32;
                    for c in u.text.chars() {
                        let cw = ctx.measurer.char_advance(c, fs, bold);
                        if part_w + cw > width && !part.is_empty() {
                            line.push(Placed {
                                text: core::mem::take(&mut part),
                                style: u.style,
                                link: u.link,
                                w: part_w,
                                is_space: false,
                                image: None,
                                video: None,
                                control: None,
                            });
                            line_w += part_w;
                            part_w = 0.0;
                            flush_line!(fs);
                        }
                        part.push(c);
                        part_w += cw;
                    }
                    if !part.is_empty() {
                        line.push(Placed {
                            text: part,
                            style: u.style,
                            link: u.link,
                            w: part_w,
                            is_space: false,
                            image: None,
                            video: None,
                            control: None,
                        });
                        line_w += part_w;
                    }
                }
            }
        }
    }
    // 末尾: 残りがあれば確定。空行は行送りしない
    // （空行の行送りは <br> の flush でのみ発生させる）
    if !line.is_empty() {
        flush_line!(style::DEFAULT_FONT_SIZE);
    }
    cur_y
}

/// フォーム部品の箱の寸法（CSS px）。高さは文字 1 行＋余白＋枠。幅は文字入力が `cols` 文字分
/// （1 文字＝font-size の半分＝半角の目安）、ボタン・選択は文言の幅、チェックとラジオは正方形
fn control_size(ctx: &mut Ctx, kind: ControlKind, cols: f32, text: &str, fs: f32) -> (f32, f32) {
    let h = fs * 1.2 + 2.0 * (CONTROL_PAD_Y + CONTROL_BORDER);
    let frame_x = 2.0 * (CONTROL_PAD_X + CONTROL_BORDER);
    let text_w = |ctx: &mut Ctx, t: &str| -> f32 {
        t.chars().map(|c| ctx.measurer.char_advance(c, fs, false)).sum()
    };
    match kind {
        ControlKind::Text | ControlKind::Password => (cols * fs * 0.5 + frame_x, h),
        ControlKind::Submit | ControlKind::Button => {
            (text_w(ctx, text) + 2.0 * frame_x, h)
        }
        ControlKind::Select => (text_w(ctx, text) + text_w(ctx, " ▼") + frame_x, h),
        ControlKind::Checkbox { .. } | ControlKind::Radio { .. } => {
            let s = fs.max(10.0);
            (s, s)
        }
    }
}

/// フォーム部品の枠（`BlockBox`）・中の文字（`TextRun`）・当たり判定（`ControlBox`）を積む。
/// 文字は箱の幅に収まるところで切る（paint はクリップしないため）
fn push_control(
    ctx: &mut Ctx,
    tree: &mut LayoutTree,
    node: usize,
    kind: ControlKind,
    rect: Rect,
    text: &str,
    placeholder: bool,
) {
    let st = &ctx.styles[node];
    let fs = st.font_size;
    let color = st.color;
    let gray = Color::rgb(0x76, 0x76, 0x76);
    let button_like = matches!(kind, ControlKind::Submit | ControlKind::Button | ControlKind::Select);
    let background = if button_like { Color::rgb(0xEF, 0xEF, 0xEF) } else { Color::rgb(0xFF, 0xFF, 0xFF) };
    tree.blocks.push(BlockBox {
        node,
        border_rect: rect,
        background: Some(background),
        border_width: Edges { top: CONTROL_BORDER, right: CONTROL_BORDER, bottom: CONTROL_BORDER, left: CONTROL_BORDER },
        border_color: gray,
    });
    tree.controls.push(ControlBox { node, kind, rect });
    let mut label = String::from(text);
    if kind == ControlKind::Select {
        label.push_str(" ▼");
    }
    let (inner_x, inner_w) = match kind {
        ControlKind::Checkbox { .. } | ControlKind::Radio { .. } => {
            (rect.x + CONTROL_BORDER, rect.w - 2.0 * CONTROL_BORDER)
        }
        ControlKind::Submit | ControlKind::Button => {
            let pad = 2.0 * CONTROL_PAD_X + CONTROL_BORDER;
            (rect.x + pad, rect.w - 2.0 * pad)
        }
        _ => {
            let pad = CONTROL_PAD_X + CONTROL_BORDER;
            (rect.x + pad, rect.w - 2.0 * pad)
        }
    };
    // 幅に収まる所まで
    let mut shown = String::new();
    let mut w = 0.0f32;
    for c in label.chars() {
        let cw = ctx.measurer.char_advance(c, fs, false);
        if w + cw > inner_w.max(0.0) + 0.01 {
            break;
        }
        shown.push(c);
        w += cw;
    }
    if shown.trim().is_empty() {
        return;
    }
    let m = ctx.measurer.line_metrics(fs);
    let line_h = fs * 1.2;
    let top = rect.y + (rect.h - line_h) / 2.0;
    tree.runs.push(TextRun {
        text: shown,
        x: inner_x,
        baseline: top + m.ascent,
        size: fs,
        bold: false,
        color: if placeholder { gray } else { color },
        link: None,
        rect: Rect { x: inner_x, y: top, w, h: line_h },
    });
}
