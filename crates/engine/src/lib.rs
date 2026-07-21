//! engine — パイプライン統合。二段 API: load（URL+Hal→Document）と
//! render（Document+幅→Frame）。
//!
//! 契約の正準は docs/design/architecture/01_engine_pipeline.md §engine API。
//! 実装 Plan は docs/implement/07_stage7_engine_shell.md。
//!
//! - セッションコンテキスト（FontCtx＝Font＋グリフキャッシュ）を
//!   ナビゲーションを跨いで保持する（契約）
//! - ナビ状態（履歴・ブックマーク）は持たない（shell 層の責務）

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use dom::{Dom, NodeKind};
use hal::{FontProvider, Net, NetError};
use layout::Rect;
use urlmin::Url;

/// 1 ページの画像取得試行の上限（ユニーク URL 数。architecture/01 §取得とガード）
pub const MAX_IMAGE_FETCHES: usize = 32;
/// 1 ページのデコード済み RGBA 総量上限（バイト。超過画像は破棄・以降打ち切り）
pub const MAX_DECODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// build_document の charset 扱い（architecture/01 charset-decode）。
/// `Detect` はネットワーク文書＝charset 検出（ヒント=HTTP Content-Type・None 可）、
/// `Utf8` は内部/デコード済み文書＝UTF-8 として扱い検出しない。
enum Charset<'a> {
    Detect(Option<&'a str>),
    Utf8,
}

/// load の出力（GLOSSARY: Document）
pub struct Document {
    /// リダイレクト後の最終 URL（相対解決の基底）
    pub final_url: String,
    /// `<title>`・無ければ URL
    pub title: String,
    pub dom: Dom,
    /// 文書順（link/style の出現順）の author シート
    pub sheets: Vec<css::Stylesheet>,
    /// 画像ストア本体（rasterize が借りる）
    pub images: Vec<imagedec::RgbaImage>,
    /// dom arena index → 画像参照（layout への受け渡し表）
    pub image_refs: layout::ImageMap,
}

/// render の出力（GLOSSARY: Frame）
pub struct Frame {
    /// RGBA ピクセル（幅×高さ×4）
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// リンク領域（ページ座標——shell がスクロールを加味してヒットテスト）
    pub links: Vec<LinkArea>,
    /// 動画のプラットフォームオーバーレイ矩形（ページ座標）。shell が
    /// この矩形にネイティブ動画サーフェスを重ねる（エンジンは復号しない
    /// ——roadmap/03）。本 closure では paint がプレースホルダを RGBA に焼く。
    pub videos: Vec<VideoArea>,
    /// 高さ上限で切り詰めたか
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct LinkArea {
    pub rect: Rect,
    /// 絶対 URL 解決済み
    pub href: String,
    /// 同一ページ内アンカー（`#foo`）のとき、目標スクロール Y（ページ座標・物理 px）。
    /// `Some(y)`＝shell はその Y へ絶対スクロール（navigate しない）。`None`＝従来の
    /// navigate リンク。architecture/01。
    pub anchor_y: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct VideoArea {
    pub rect: Rect,
    /// 再生元（絶対 URL 解決済み。`<video src>`・無ければ最初の `<source src>`）
    pub src: String,
    /// 静止画 poster（絶対 URL・無ければ None）
    pub poster: Option<String>,
}

#[derive(Debug)]
pub enum LoadError {
    Net(NetError),
    /// HTML でも text 系でもない Content-Type
    UnsupportedContent(Option<String>),
    InvalidUrl,
}

/// セッションコンテキスト。FontCtx をナビゲーションを跨いで保持。
pub struct Engine {
    font: Option<paint::FontCtx>,
}

impl Engine {
    pub fn new() -> Self {
        Engine { font: None }
    }

    /// FontProvider からフォントを（初回のみ）構築する。
    /// CJK グリフを含むことは供給側の契約（architecture/02）。
    pub fn ensure_font(
        &mut self,
        provider: &dyn FontProvider,
    ) -> Result<(), &'static str> {
        if self.font.is_none() {
            self.font = Some(paint::FontCtx::new(provider.sans_font())?);
        }
        Ok(())
    }

    /// フェッチ（外部 CSS 含む）＋パース。
    pub fn load(&mut self, url: &str, net: &dyn Net) -> Result<Document, LoadError> {
        let res = net.fetch(url).map_err(LoadError::Net)?;
        let ct = res.content_type.as_deref().unwrap_or("");
        let is_html = ct.contains("html") || ct.is_empty();
        let is_text = ct.starts_with("text/");
        if !is_html && !is_text {
            return Err(LoadError::UnsupportedContent(res.content_type));
        }
        if is_html {
            // ネットワーク HTML: charset 検出（ヒント=Content-Type）——architecture/01
            Ok(self.build_document(
                &res.body,
                &res.final_url,
                Some(net),
                Charset::Detect(res.content_type.as_deref()),
            ))
        } else {
            // text 系の非 HTML はプレーンテキストとして包んで描画（契約）。
            // charset は本文で検出して UTF-8 化する（Shift_JIS のプレーンテキスト
            // 対応）。包装後は UTF-8 既知なので再検出させない（二重デコード回避
            // ——architecture/01 §4）。
            let text =
                charsetmin::decode_document(&res.body, res.content_type.as_deref());
            let escaped = escape_html(&text);
            let html_src =
                format!("<html><body><pre>{escaped}</pre></body></html>");
            Ok(self.build_document(
                html_src.as_bytes(),
                &res.final_url,
                None,
                Charset::Utf8,
            ))
        }
    }

    /// エラーページ・内部ページ（about:）用のパース入口（契約で公開）。
    /// 外部 CSS の取得は行わない。入力は自前生成の UTF-8（検出しない）。
    pub fn parse_html(&mut self, bytes: &[u8], base_url: &str) -> Document {
        self.build_document(bytes, base_url, None, Charset::Utf8)
    }

    fn build_document(
        &mut self,
        bytes: &[u8],
        final_url: &str,
        net: Option<&dyn Net>,
        charset: Charset,
    ) -> Document {
        let dom = match charset {
            // ネットワーク文書は charset 検出→UTF-8 正規化（ヒント任意）
            Charset::Detect(ct) => html::parse_document(bytes, ct),
            // 内部/デコード済みは UTF-8 として扱う
            Charset::Utf8 => html::parse(bytes),
        };
        let title = extract_title(&dom, final_url);
        let sheets = collect_sheets(&dom, final_url, net);
        let (images, image_refs) = collect_images(&dom, final_url, net);
        Document {
            final_url: String::from(final_url),
            title,
            dom,
            sheets,
            images,
            image_refs,
        }
    }

    /// レイアウト＋描画。ensure_font 済みであること。
    /// レイアウトは CSS px（css_width）・ラスタライズは物理 px
    /// （×scale。HiDPI 対応——文字は物理解像度でシャープに描く）。
    /// Frame のピクセル・リンク領域は物理 px。
    pub fn render(&mut self, doc: &Document, css_width: u32, scale: f32) -> Frame {
        let font = self
            .font
            .as_mut()
            .expect("ensure_font を先に呼ぶこと（shell 起動時）");
        let scale = if scale.is_finite() && scale > 0.1 {
            scale
        } else {
            1.0
        };
        // カスケード順: UA → 文書順（契約）。compute は所有スライスを
        // 取るため文書シートを複製して並べる
        let all: Vec<css::Stylesheet> = core::iter::once(style::ua_stylesheet())
            .chain(doc.sheets.iter().map(clone_sheet))
            .collect();
        let styles = style::compute(&doc.dom, &all);
        let tree = layout::layout(
            &doc.dom,
            &styles,
            css_width as f32,
            font,
            &doc.image_refs,
        );
        let mut list = paint::build_display_list(&tree);
        if scale != 1.0 {
            scale_display_list(&mut list, scale);
        }
        let width_px = ((css_width as f32) * scale) as u32;
        let (pixels, height, truncated) = paint::rasterize(
            &list,
            width_px.max(1),
            tree.height * scale,
            font,
            &doc.images,
        );
        let anchors = collect_anchors(doc, &tree);
        let mut links = collect_links(doc, &tree, &anchors);
        let mut videos = collect_videos(doc, &tree);
        if scale != 1.0 {
            for l in &mut links {
                l.rect = scale_rect(l.rect, scale);
                // anchor_y は CSS px で載っているので rect と同じ場所で physical 化（architecture/01 観察-1）
                if let Some(y) = &mut l.anchor_y {
                    *y *= scale;
                }
            }
            for v in &mut videos {
                v.rect = scale_rect(v.rect, scale);
            }
        }
        Frame {
            pixels,
            width: width_px.max(1),
            height,
            links,
            videos,
            truncated,
        }
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn scale_rect(r: Rect, s: f32) -> Rect {
    Rect {
        x: r.x * s,
        y: r.y * s,
        w: r.w * s,
        h: r.h * s,
    }
}

/// display list を物理解像度へ拡大（座標・サイズとも）
fn scale_display_list(list: &mut paint::DisplayList, s: f32) {
    for item in &mut list.items {
        match item {
            paint::DisplayItem::Rect { rect, .. } => *rect = scale_rect(*rect, s),
            paint::DisplayItem::Text {
                x, baseline, size, ..
            } => {
                *x *= s;
                *baseline *= s;
                *size *= s;
            }
            paint::DisplayItem::Image { rect, .. } => *rect = scale_rect(*rect, s),
        }
    }
}

/// css::Stylesheet は Clone 非導出のため手動複製
fn clone_sheet(s: &css::Stylesheet) -> css::Stylesheet {
    // パース済み構造の再構築（rules を素直にコピー）
    css::Stylesheet {
        rules: s
            .rules
            .iter()
            .map(|r| css::Rule {
                selectors: r
                    .selectors
                    .iter()
                    .map(|sel| css::Selector {
                        compounds: sel
                            .compounds
                            .iter()
                            .map(|c| css::Compound {
                                tag: c.tag.clone(),
                                id: c.id.clone(),
                                classes: c.classes.clone(),
                            })
                            .collect(),
                    })
                    .collect(),
                declarations: r
                    .declarations
                    .iter()
                    .map(|d| css::Declaration {
                        name: d.name.clone(),
                        value: d.value.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn extract_title(dom: &Dom, fallback: &str) -> String {
    if let Some(t) = dom.find_first("title") {
        let text = dom.text_content(t);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return String::from(trimmed);
        }
    }
    String::from(fallback)
}

/// 文書順に <style> と <link rel=stylesheet> を回収（契約）。
/// link の取得失敗・非 CSS 応答はそのシートを無視して継続。
fn collect_sheets(
    dom: &Dom,
    base_url: &str,
    net: Option<&dyn Net>,
) -> Vec<css::Stylesheet> {
    let base = Url::parse(base_url);
    let mut sheets = Vec::new();
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            match el.name.as_str() {
                "style" => {
                    let text = dom.text_content(id);
                    if !text.trim().is_empty() {
                        sheets.push(css::parse_stylesheet(&text));
                    }
                }
                "link" => {
                    let is_sheet = el
                        .attr("rel")
                        .map(|r| {
                            r.to_ascii_lowercase().contains("stylesheet")
                        })
                        .unwrap_or(false);
                    if is_sheet {
                        if let (Some(net), Some(base), Some(href)) =
                            (net, base.as_ref(), el.attr("href"))
                        {
                            if let Some(abs) = base.resolve(href) {
                                if let Ok(res) =
                                    net.fetch(&alloc::string::ToString::to_string(&abs))
                                {
                                    let text =
                                        String::from_utf8_lossy(&res.body);
                                    sheets.push(css::parse_stylesheet(&text));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    sheets
}

/// ASCII 大文字小文字を無視した前方一致（scheme 判定用）
fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len()
        && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// 文書順に `<img src>` を回収・取得・デコードして画像ストアを作る
/// （architecture/01 §取得とガード）。同一絶対 URL は 1 回だけ取得。
/// ガード: 取得試行はユニーク URL MAX_IMAGE_FETCHES 件まで・デコード済み
/// 総量 MAX_DECODED_IMAGE_BYTES まで（超過を引き起こした画像は破棄し
/// 以降の取得を打ち切る）。失敗は無視（alt fallback は layout 側の挙動）。
fn collect_images(
    dom: &Dom,
    base_url: &str,
    net: Option<&dyn Net>,
) -> (Vec<imagedec::RgbaImage>, layout::ImageMap) {
    let mut store: Vec<imagedec::RgbaImage> = Vec::new();
    let mut refs = layout::ImageMap::new();
    let Some(net) = net else {
        return (store, refs);
    };
    let Some(base) = Url::parse(base_url) else {
        return (store, refs);
    };
    // 絶対 URL → 取得結果（None=失敗も記録し再試行しない）
    let mut by_url: alloc::collections::BTreeMap<String, Option<usize>> =
        alloc::collections::BTreeMap::new();
    let mut total: usize = 0;
    let mut budget_exhausted = false;
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            // <img src> と <video poster> を同一経路でデコード・ストアする
            // （video の poster は静止画＝画像パイプラインをそのまま再利用
            // ——roadmap/03 §3.2）。ref は要素の arena index に張る。
            let img_src = if el.name == "img" {
                el.attr("src")
            } else if el.name == "video" {
                el.attr("poster")
            } else {
                None
            };
            if let Some(raw_src) = img_src {
                // data:/javascript: は対象外（相対解決すると同一ホストへの
                // 無意味な fetch になるため resolve 前に弾く——レビュー FB）
                let src = Some(raw_src).filter(|s| {
                    let t = s.trim_start();
                    !(starts_with_ignore_case(t, "data:")
                        || starts_with_ignore_case(t, "javascript:"))
                });
                if let Some(src) = src {
                    if let Some(abs) = base.resolve(src) {
                        let url = alloc::string::ToString::to_string(&abs);
                        // 予算枯渇後も「取得」だけを打ち切る——ストア済み
                        // URL の再利用（fetch なし）は引き続き ref を張る
                        let idx = match by_url.get(&url) {
                            Some(&cached) => cached,
                            None if !budget_exhausted
                                && by_url.len() < MAX_IMAGE_FETCHES =>
                            {
                                let mut got: Option<usize> = None;
                                if let Ok(res) = net.fetch(&url) {
                                    if let Some(img) = imagedec::decode(&res.body) {
                                        let next =
                                            total.saturating_add(img.byte_len());
                                        if next <= MAX_DECODED_IMAGE_BYTES {
                                            total = next;
                                            store.push(img);
                                            got = Some(store.len() - 1);
                                        } else {
                                            budget_exhausted = true;
                                        }
                                    }
                                }
                                by_url.insert(url, got);
                                got
                            }
                            None => None, // 試行上限到達
                        };
                        if let Some(s) = idx {
                            refs.insert(
                                id.index(),
                                layout::ImageRef {
                                    store: s,
                                    width: store[s].width,
                                    height: store[s].height,
                                },
                            );
                        }
                    }
                }
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    (store, refs)
}

/// href を基底で絶対化（fragment のみ等は None＝無視。契約）
fn resolve_href(base: &Option<Url>, href: &str) -> Option<String> {
    match base {
        Some(b) => b.resolve(href).map(|u| alloc::string::ToString::to_string(&u)),
        // about: ページ等は絶対 URL のみ受ける
        None => Url::parse(href).map(|u| alloc::string::ToString::to_string(&u)),
    }
}

/// リンク領域の分類（architecture/01）: `#foo`（pure fragment）は同一ページアンカー＝目標 Y を
/// `anchor_y` に載せる（アンカー未登録/ bare `#` は None＝スキップ）。それ以外は従来どおり
/// `resolve_href`（fragment は urlmin が落とす）で絶対化し `anchor_y=None` の navigate リンク。
fn make_link(
    rect: Rect,
    raw_href: &str,
    base: &Option<Url>,
    anchors: &[(String, f32)],
) -> Option<LinkArea> {
    if let Some(name) = raw_href.strip_prefix('#') {
        // 同一ページアンカー。名前を引く（空 / 未登録は None＝スキップ）
        let y = anchors.iter().find(|(n, _)| n == name).map(|(_, y)| *y)?;
        // href は未使用（shell は anchor_y を読み、Android は anchor_y.is_some() で除外）。
        // Android フィルタ判定と debug 可視性のため現ページ URL を素直に載せる。
        // base が None（final_url がパース不能）なら丸ごと落とす（`?`）——同条件では navigate
        // リンクも resolve_href で全滅するため対称・実運用の final_url は通常パース可能。
        let href = base
            .as_ref()
            .map(|b| alloc::string::ToString::to_string(b))?;
        return Some(LinkArea {
            rect,
            href,
            anchor_y: Some(y),
        });
    }
    let abs = resolve_href(base, raw_href)?;
    Some(LinkArea {
        rect,
        href: abs,
        anchor_y: None,
    })
}

/// run・画像・動画のリンク anchor（arena index）→ LinkArea（navigate or 同一ページアンカー）。
fn collect_links(
    doc: &Document,
    tree: &layout::LayoutTree,
    anchors: &[(String, f32)],
) -> Vec<LinkArea> {
    let base = Url::parse(&doc.final_url);
    let mut out = Vec::new();
    for run in &tree.runs {
        let Some(anchor_idx) = run.link else { continue };
        // arena index から要素を引く（NodeId は index 経由でしか作れない
        // ため、runs 側の index を信頼して走査で解決する）
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(run.rect, &href, &base, anchors) {
            out.push(la);
        }
    }
    // リンク内画像（<a><img></a>）もリンク領域を持つ（architecture/01）
    for img in &tree.images {
        let Some(anchor_idx) = img.link else { continue };
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(img.rect, &href, &base, anchors) {
            out.push(la);
        }
    }
    // リンク内動画（<a><video></a>）もリンク領域を持つ（roadmap/03）。
    // 動画矩形はプラットフォームサーフェスが重なるが、poster/プレースホルダ
    // 上のクリックは shell がヒットテストで遷移に使える。
    for v in &tree.videos {
        let Some(anchor_idx) = v.link else { continue };
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        if let Some(la) = make_link(v.rect, &href, &base, anchors) {
            out.push(la);
        }
    }
    out
}

/// id 属性・`<a name>` を持つ要素 → ページ Y（CSS px）の対応（architecture/01 §2.1）。
/// 同名は先勝ち。box を持たない空 `<a>`・非 `<a>` インライン id は未解決（載せない）。
fn collect_anchors(doc: &Document, tree: &layout::LayoutTree) -> Vec<(String, f32)> {
    let dom = &doc.dom;
    let mut out: Vec<(String, f32)> = Vec::new();
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if let NodeKind::Element(el) = &dom.node(id).kind {
            let idx = id.index();
            if let Some(v) = el.attr("id") {
                if !v.is_empty() {
                    if let Some(y) = box_y(tree, idx) {
                        out.push((String::from(v), y));
                    }
                }
            }
            // <a name>（id と同値でなければ）も同一ページアンカー対象
            if el.name == "a" {
                if let Some(v) = el.attr("name") {
                    if !v.is_empty() && el.attr("id") != Some(v) {
                        if let Some(y) = box_y(tree, idx) {
                            out.push((String::from(v), y));
                        }
                    }
                }
            }
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    out
}

/// arena index の要素のページ Y（CSS px）。box（block/img/video）優先、無ければ最近傍 `<a>`
/// が idx の最初の run（内容つき `<a name>`/`<a id>` をカバー・architecture/01 §2.1）。
fn box_y(tree: &layout::LayoutTree, idx: usize) -> Option<f32> {
    if let Some(b) = tree.blocks.iter().find(|b| b.node == idx) {
        return Some(b.border_rect.y);
    }
    if let Some(i) = tree.images.iter().find(|i| i.node == idx) {
        return Some(i.rect.y);
    }
    if let Some(v) = tree.videos.iter().find(|v| v.node == idx) {
        return Some(v.rect.y);
    }
    tree.runs
        .iter()
        .find(|r| r.link == Some(idx))
        .map(|r| r.rect.y)
}

/// tree.videos → VideoArea（src/poster の絶対 URL 解決）。roadmap/03 §3.3。
/// src が解決できない video は出力に含めない（寛容）。
fn collect_videos(doc: &Document, tree: &layout::LayoutTree) -> Vec<VideoArea> {
    let base = Url::parse(&doc.final_url);
    let mut out = Vec::new();
    for v in &tree.videos {
        // src と poster を 1 回の DOM 走査で取る（低速機での per-video
        // 二重走査を避ける——レビュー Minor2）
        let (src, poster_raw) = find_video_media(&doc.dom, v.node);
        let Some(src) = src else { continue };
        let Some(abs_src) = resolve_href(&base, &src) else {
            continue;
        };
        let poster = poster_raw.and_then(|p| resolve_href(&base, &p));
        out.push(VideoArea {
            rect: v.rect,
            src: abs_src,
            poster,
        });
    }
    out
}

/// video 要素の (再生元 src, poster) を 1 走査で取得。
/// src ＝ `<video src>` 属性、無ければ src を持つ最初の子 `<source>`
/// （`<source>` は void ゆえ video の直下子——html/tree.rs）。
/// poster ＝ `<video poster>` 属性（無ければ None）。
fn find_video_media(
    dom: &Dom,
    video_index: usize,
) -> (Option<String>, Option<String>) {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == video_index {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                let poster = el.attr("poster").map(String::from);
                let src = el.attr("src").map(String::from).or_else(|| {
                    // src を持つ最初の子 <source>
                    for &c in dom.children(id) {
                        if let NodeKind::Element(ce) = &dom.node(c).kind {
                            if ce.name == "source" {
                                if let Some(s) = ce.attr("src") {
                                    return Some(String::from(s));
                                }
                            }
                        }
                    }
                    None
                });
                return (src, poster);
            }
            return (None, None);
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    (None, None)
}

/// arena index の要素の指定属性を取得（明示スタック走査。find_href の一般形）
fn find_attr(dom: &Dom, target_index: usize, name: &str) -> Option<String> {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == target_index {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                return el.attr(name).map(String::from);
            }
            return None;
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    None
}

/// arena index の要素の href を取得（find_attr の特化・明示スタック走査）
fn find_href(dom: &Dom, target_index: usize) -> Option<String> {
    find_attr(dom, target_index, "href")
}

/// 内部生成 HTML 用のエスケープ（shell のエラーページ・about: ページ用）
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal::Response;
    use std::cell::RefCell;

    /// 決め打ち応答の MockNet（fetch 履歴を記録）
    struct MockNet {
        pages: Vec<(&'static str, &'static str, &'static str)>, // url, ct, body
        log: RefCell<Vec<String>>,
    }

    impl Net for MockNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.log.borrow_mut().push(String::from(url));
            for (u, ct, body) in &self.pages {
                if *u == url {
                    return Ok(Response {
                        body: body.as_bytes().to_vec(),
                        final_url: String::from(url),
                        content_type: Some(String::from(*ct)),
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    fn load_font_bytes() -> Option<Vec<u8>> {
        for p in [
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
        ] {
            if let Ok(d) = std::fs::read(p) {
                return Some(d);
            }
        }
        None
    }

    struct BytesFont(Vec<u8>);
    impl FontProvider for BytesFont {
        fn sans_font(&self) -> &[u8] {
            &self.0
        }
    }

    #[test]
    fn load_extracts_title_and_fetches_external_css_in_order() {
        let net = MockNet {
            pages: vec![
                (
                    "https://ex.jp/",
                    "text/html",
                    r#"<html><head><title> てすと </title>
                       <link rel="stylesheet" href="/a.css">
                       <style>p { color: red }</style></head>
                       <body><p>x</p></body></html>"#,
                ),
                ("https://ex.jp/a.css", "text/css", "p { color: blue }"),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.title, "てすと");
        // link（先）→ style（後）の文書順で 2 シート
        assert_eq!(doc.sheets.len(), 2);
        assert!(net.log.borrow().contains(&String::from("https://ex.jp/a.css")));
    }

    #[test]
    fn broken_css_link_ignored() {
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<link rel="stylesheet" href="/missing.css"><p>x</p>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.sheets.len(), 0); // 失敗は無視して継続（契約）
    }

    #[test]
    fn text_plain_wrapped_as_pre() {
        let net = MockNet {
            pages: vec![("https://ex.jp/t.txt", "text/plain", "a < b & c")],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/t.txt", &net).unwrap();
        let pre = doc.dom.find_first("pre").unwrap();
        assert_eq!(doc.dom.text_content(pre), "a < b & c");
    }

    #[test]
    fn unsupported_content_type_is_error() {
        let net = MockNet {
            pages: vec![("https://ex.jp/x.png", "image/png", "....")],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        assert!(matches!(
            e.load("https://ex.jp/x.png", &net),
            Err(LoadError::UnsupportedContent(_))
        ));
    }

    #[test]
    fn render_produces_frame_with_absolute_links() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/page",
                "text/html",
                r##"<body><p><a href="../top">戻る</a>
                   <a href="https://other.jp/">外部</a>
                   <a href="#frag">無視</a></p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/page", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.width, 400);
        // HiDPI: scale=2 で物理幅・リンク座標が 2 倍
        let frame2 = e.render(&doc, 400, 2.0);
        assert_eq!(frame2.width, 800);
        assert!(frame2.height >= frame.height * 2 - 2);
        assert!(
            (frame2.links[0].rect.x - frame.links[0].rect.x * 2.0).abs() < 0.5
        );
        assert!(frame.height > 0);
        assert!(!frame.truncated);
        let hrefs: Vec<&str> =
            frame.links.iter().map(|l| l.href.as_str()).collect();
        assert!(hrefs.contains(&"https://ex.jp/top"));
        assert!(hrefs.contains(&"https://other.jp/"));
        // fragment のみは無視（契約）
        assert_eq!(frame.links.len(), 2);
        // ピクセルが白だけではない（テキストが描かれている）
        let nonwhite = frame
            .pixels
            .chunks_exact(4)
            .filter(|p| p[0] != 0xFF)
            .count();
        assert!(nonwhite > 10);
    }

    #[test]
    fn in_page_anchor_populates_anchor_y_and_scales() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/doc",
                "text/html",
                r##"<body><p><a href="#sec">節へ</a> <a href="#top">先頭</a>
                    <a href="#missing">無</a> <a href="#">bare</a></p>
                    <a name="top">アンカー</a><h2 id="sec">節</h2><p>本文</p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/doc", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);

        // #sec（h2 の id・block）と #top（<a name> 内容つき・run 経由）の 2 本だけ anchor_y を持つ。
        // #missing（未登録）と #（bare）は skip。全リンクが fragment ゆえ navigate リンクは 0。
        let anchors: Vec<f32> = frame.links.iter().filter_map(|l| l.anchor_y).collect();
        assert_eq!(anchors.len(), 2, "sec と top のみ解決");
        assert_eq!(frame.links.len(), 2, "missing/bare は載らない");
        assert!(anchors.iter().all(|y| y.is_finite() && *y >= 0.0));
        assert!((anchors[0] - anchors[1]).abs() > 0.01, "別要素ゆえ Y は異なる");

        // scale=2 で anchor_y も 2 倍（昇順に対応づけて比較）
        let frame2 = e.render(&doc, 400, 2.0);
        let mut a1 = anchors.clone();
        let mut a2: Vec<f32> = frame2.links.iter().filter_map(|l| l.anchor_y).collect();
        assert_eq!(a2.len(), 2);
        a1.sort_by(|x, y| x.partial_cmp(y).unwrap());
        a2.sort_by(|x, y| x.partial_cmp(y).unwrap());
        for (y1, y2) in a1.iter().zip(a2.iter()) {
            assert!((y2 - y1 * 2.0).abs() < 1.0, "anchor_y が scale 2 で 2 倍");
        }
    }

    #[test]
    fn cross_page_fragment_navigates_not_anchor() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/page",
                "text/html",
                r##"<body><p><a href="other#foo">別ページ</a></p></body>"##,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/page", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.links.len(), 1);
        // path#foo は fragment を落として navigate（anchor_y=None・href は path 解決先）
        assert!(frame.links[0].anchor_y.is_none());
        assert_eq!(frame.links[0].href, "https://ex.jp/dir/other");
    }

    /// バイナリボディ対応の MockNet（画像テスト用）
    struct BytesNet {
        pages: Vec<(&'static str, Vec<u8>)>,
        log: RefCell<Vec<String>>,
    }

    impl Net for BytesNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.log.borrow_mut().push(String::from(url));
            for (u, body) in &self.pages {
                if *u == url {
                    return Ok(Response {
                        body: body.clone(),
                        final_url: String::from(url),
                        content_type: None,
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    const PNG_2X2: &[u8] = include_bytes!("../../imagedec/testdata/rgba_2x2.png");

    #[test]
    fn load_fetches_decodes_and_dedups_images() {
        let html_body = br#"<html><body>
            <img src="/a.png"><img src="a.png"><img src="/broken.png">
            </body></html>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
                ("https://ex.jp/broken.png", b"not an image".to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        // 同一絶対 URL は 1 回だけ取得・ストア 1 エントリ
        assert_eq!(doc.images.len(), 1);
        assert_eq!((doc.images[0].width, doc.images[0].height), (2, 2));
        let fetches = net
            .log
            .borrow()
            .iter()
            .filter(|u| u.ends_with("/a.png"))
            .count();
        assert_eq!(fetches, 1);
        // 成功した 2 つの <img> が同じ store を指す。broken は表に載らない
        assert_eq!(doc.image_refs.len(), 2);
        assert!(doc.image_refs.values().all(|r| r.store == 0));
    }

    #[test]
    fn data_url_img_not_fetched() {
        let html_body =
            br#"<body><img src="data:image/png;base64,AAAA"></body>"#;
        let net = BytesNet {
            pages: vec![("https://ex.jp/", html_body.to_vec())],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert!(doc.images.is_empty());
        // data: が同一ホストの偽パスとして fetch されない（レビュー FB）
        assert_eq!(net.log.borrow().len(), 1); // 文書本体のみ
    }

    #[test]
    fn parse_html_fetches_no_images() {
        let mut e = Engine::new();
        let doc = e.parse_html(
            br#"<body><img src="https://ex.jp/a.png"></body>"#,
            "about:test",
        );
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
    }

    #[test]
    fn image_link_area_collected() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let html_body = br#"<body><p>
            <a href="/next"><img src="/a.png"></a></p></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/a.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert!(frame
            .links
            .iter()
            .any(|l| l.href == "https://ex.jp/next"));
    }

    #[test]
    fn video_poster_fetched_via_collect_images() {
        // <video poster> は画像パイプラインで取得・デコードされ ref が張られる
        let html_body = br#"<body><video poster="/p.png" src="m.mp4"></video></body>"#;
        let net = BytesNet {
            pages: vec![
                ("https://ex.jp/", html_body.to_vec()),
                ("https://ex.jp/p.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.images.len(), 1);
        // video 要素の arena index に poster ref が張られる
        let v_idx = doc.dom.find_first("video").unwrap().index();
        assert!(doc.image_refs.contains_key(&v_idx));
    }

    #[test]
    fn parse_html_does_not_fetch_video_poster() {
        let mut e = Engine::new();
        let doc = e.parse_html(
            br#"<body><video poster="https://ex.jp/p.png" src="m.mp4"></video></body>"#,
            "about:test",
        );
        assert!(doc.images.is_empty());
        assert!(doc.image_refs.is_empty());
    }

    #[test]
    fn render_collects_video_areas() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/dir/",
                "text/html",
                r#"<body>
                   <video width="200" height="100" src="a.mp4"></video>
                   <video width="120" height="60">
                     <source src="b.webm"><source src="c.mp4"></video>
                   </body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/dir/", &net).unwrap();
        let frame = e.render(&doc, 800, 1.0);
        assert_eq!(frame.videos.len(), 2);
        let srcs: Vec<&str> =
            frame.videos.iter().map(|v| v.src.as_str()).collect();
        // <video src> と 最初の <source src> がそれぞれ絶対化される
        assert!(srcs.contains(&"https://ex.jp/dir/a.mp4"));
        assert!(srcs.contains(&"https://ex.jp/dir/b.webm"));
        // scale=2 で矩形が 2 倍（links と同じ物理 px 契約）
        let frame2 = e.render(&doc, 800, 2.0);
        assert!(
            (frame2.videos[0].rect.w - frame.videos[0].rect.w * 2.0).abs() < 0.5
        );
        assert!(
            (frame2.videos[0].rect.x - frame.videos[0].rect.x * 2.0).abs() < 0.5
        );
    }

    #[test]
    fn render_video_poster_absolute() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = BytesNet {
            pages: vec![
                (
                    "https://ex.jp/",
                    br#"<body><video width="100" height="50" poster="/p.png" src="m.mp4"></video></body>"#.to_vec(),
                ),
                ("https://ex.jp/p.png", PNG_2X2.to_vec()),
            ],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.videos.len(), 1);
        assert_eq!(frame.videos[0].src, "https://ex.jp/m.mp4");
        assert_eq!(
            frame.videos[0].poster.as_deref(),
            Some("https://ex.jp/p.png")
        );
    }

    #[test]
    fn video_src_attr_wins_over_source_child() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<body><video width=100 height=50 src="direct.mp4">
                   <source src="child.webm"></video></body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        assert_eq!(frame.videos.len(), 1);
        // <video src> が <source> より優先
        assert_eq!(frame.videos[0].src, "https://ex.jp/direct.mp4");
    }

    #[test]
    fn video_data_poster_not_fetched() {
        // <video poster="data:..."> は img と同じ経路で fetch されない
        let net = BytesNet {
            pages: vec![(
                "https://ex.jp/",
                br#"<body><video poster="data:image/png;base64,AAAA" src="m.mp4"></video></body>"#.to_vec(),
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert!(doc.images.is_empty());
        assert_eq!(net.log.borrow().len(), 1); // 文書本体のみ
    }

    #[test]
    fn render_video_in_anchor_is_link() {
        let Some(bytes) = load_font_bytes() else {
            eprintln!("skip: フォント無し");
            return;
        };
        let net = MockNet {
            pages: vec![(
                "https://ex.jp/",
                "text/html",
                r#"<body><a href="/next"><video width="80" height="40" src="m.mp4"></video></a></body>"#,
            )],
            log: RefCell::new(vec![]),
        };
        let mut e = Engine::new();
        e.ensure_font(&BytesFont(bytes)).unwrap();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let frame = e.render(&doc, 400, 1.0);
        // 動画は矩形として videos に、リンクとして links にも出る
        assert_eq!(frame.videos.len(), 1);
        assert!(frame.links.iter().any(|l| l.href == "https://ex.jp/next"));
    }

    /// content_type を返せる SJIS バイト応答ネット（charset 結合テスト用）
    struct CtNet {
        body: Vec<u8>,
        ct: Option<&'static str>,
    }
    impl Net for CtNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            Ok(Response {
                body: self.body.clone(),
                final_url: String::from(url),
                content_type: self.ct.map(String::from),
            })
        }
    }

    /// SJIS の <title>/本文が meta 検出で正しく UTF-8 化されて DOM に載る
    #[test]
    fn load_decodes_shift_jis_via_meta() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(br#"<html><head><meta charset="shift_jis"><title>"#);
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(br#"</title></head><body><p>"#);
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(b"</p></body></html>");
        let net = CtNet { body, ct: None }; // ヘッダ無し→meta で検出
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        assert_eq!(doc.title, "日本");
        let p = doc.dom.find_first("p").unwrap();
        assert_eq!(doc.dom.text_content(p), "日本");
    }

    /// Content-Type ヘッダの charset が meta 無しでも検出に効く
    #[test]
    fn load_decodes_shift_jis_via_content_type() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"<html><body><p>");
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        body.extend_from_slice(b"</p></body></html>");
        let net = CtNet {
            body,
            ct: Some("text/html; charset=Shift_JIS"),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/", &net).unwrap();
        let p = doc.dom.find_first("p").unwrap();
        assert_eq!(doc.dom.text_content(p), "日本");
    }

    /// text/plain も charset 検出して <pre> に UTF-8 で流す（二重デコードしない）
    #[test]
    fn load_text_plain_shift_jis_decoded_once() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(&[0x93, 0xFA, 0x96, 0x7B]); // 日本
        let net = CtNet {
            body,
            ct: Some("text/plain; charset=shift_jis"),
        };
        let mut e = Engine::new();
        let doc = e.load("https://ex.jp/t.txt", &net).unwrap();
        let pre = doc.dom.find_first("pre").unwrap();
        assert_eq!(doc.dom.text_content(pre), "日本");
    }

    #[test]
    fn error_page_via_parse_html() {
        let mut e = Engine::new();
        let html_src = format!(
            "<html><head><title>エラー</title></head><body><h1>接続失敗</h1>\
             <p>{}</p></body></html>",
            escape_html("https://例.jp/?a=1&b=2")
        );
        let doc = e.parse_html(html_src.as_bytes(), "about:error");
        assert_eq!(doc.title, "エラー");
        assert!(doc.dom.find_first("h1").is_some());
    }
}
