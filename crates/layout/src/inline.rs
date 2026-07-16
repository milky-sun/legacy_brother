//! インライン整形（architecture/01 §レイアウト）。
//!
//! flatten → 空白正規化 → 折り返し単位（Latin 単語 / CJK 文字）→ 行詰め。
//! U+00A0（nbsp）は不可分。行幅超過の巨大単語は文字単位で強制分割。

use alloc::string::String;
use alloc::vec::Vec;

use dom::{NodeId, NodeKind};

use crate::{is_cjk, Ctx, LayoutTree, Rect, TextRun};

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
                        // alt をインライン化・無ければ 0×0（契約）
                        if let Some(alt) = el.attr("alt") {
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
    // 行内に置く実体: (text, style, link, w)
    struct Placed {
        text: String,
        style: usize,
        link: Option<usize>,
        w: f32,
        is_space: bool,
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
                let line_h = max_fs * 1.2;
                let ascent = ctx.measurer.line_metrics(max_fs).ascent;
                let baseline = cur_y + ascent;
                // 同一 (style, link) の連続を 1 run に統合
                let mut cx = x;
                let mut i = 0;
                while i < line.len() {
                    let (s, l) = (line[i].style, line[i].link);
                    let mut text = String::new();
                    let mut w = 0.0f32;
                    while i < line.len()
                        && line[i].style == s
                        && line[i].link == l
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
                });
                line_w += w;
            }
            UnitKind::Word => {
                let w: f32 = u
                    .text
                    .chars()
                    .map(|c| ctx.measurer.char_advance(c, fs, bold))
                    .sum();
                if line_w + w > width && !line.is_empty() {
                    flush_line!(fs);
                }
                if w <= width || width <= 0.0 {
                    line_w += w;
                    line.push(Placed {
                        text: u.text.clone(),
                        style: u.style,
                        link: u.link,
                        w,
                        is_space: false,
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
