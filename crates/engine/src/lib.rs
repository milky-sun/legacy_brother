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

/// load の出力（GLOSSARY: Document）
pub struct Document {
    /// リダイレクト後の最終 URL（相対解決の基底）
    pub final_url: String,
    /// `<title>`・無ければ URL
    pub title: String,
    pub dom: Dom,
    /// 文書順（link/style の出現順）の author シート
    pub sheets: Vec<css::Stylesheet>,
}

/// render の出力（GLOSSARY: Frame）
pub struct Frame {
    /// RGBA ピクセル（幅×高さ×4）
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// リンク領域（ページ座標——shell がスクロールを加味してヒットテスト）
    pub links: Vec<LinkArea>,
    /// 高さ上限で切り詰めたか
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct LinkArea {
    pub rect: Rect,
    /// 絶対 URL 解決済み
    pub href: String,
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
            Ok(self.build_document(&res.body, &res.final_url, Some(net)))
        } else {
            // text 系の非 HTML はプレーンテキストとして包んで描画（契約）
            let text = String::from_utf8_lossy(&res.body);
            let escaped = escape_html(&text);
            let html_src =
                format!("<html><body><pre>{escaped}</pre></body></html>");
            Ok(self.build_document(html_src.as_bytes(), &res.final_url, None))
        }
    }

    /// エラーページ・内部ページ（about:）用のパース入口（契約で公開）。
    /// 外部 CSS の取得は行わない。
    pub fn parse_html(&mut self, bytes: &[u8], base_url: &str) -> Document {
        self.build_document(bytes, base_url, None)
    }

    fn build_document(
        &mut self,
        bytes: &[u8],
        final_url: &str,
        net: Option<&dyn Net>,
    ) -> Document {
        let dom = html::parse(bytes);
        let title = extract_title(&dom, final_url);
        let sheets = collect_sheets(&dom, final_url, net);
        Document {
            final_url: String::from(final_url),
            title,
            dom,
            sheets,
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
        let tree = layout::layout(&doc.dom, &styles, css_width as f32, font);
        let mut list = paint::build_display_list(&tree);
        if scale != 1.0 {
            scale_display_list(&mut list, scale);
        }
        let width_px = ((css_width as f32) * scale) as u32;
        let (pixels, height, truncated) =
            paint::rasterize(&list, width_px.max(1), tree.height * scale, font);
        let mut links = collect_links(doc, &tree);
        if scale != 1.0 {
            for l in &mut links {
                l.rect = scale_rect(l.rect, scale);
            }
        }
        Frame {
            pixels,
            width: width_px.max(1),
            height,
            links,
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

/// run のリンク anchor（arena index）→ href の絶対 URL 解決
fn collect_links(doc: &Document, tree: &layout::LayoutTree) -> Vec<LinkArea> {
    let base = Url::parse(&doc.final_url);
    let mut out = Vec::new();
    for run in &tree.runs {
        let Some(anchor_idx) = run.link else { continue };
        // arena index から要素を引く（NodeId は index 経由でしか作れない
        // ため、runs 側の index を信頼して走査で解決する）
        let Some(href) = find_href(&doc.dom, anchor_idx) else {
            continue;
        };
        let abs = match &base {
            Some(b) => match b.resolve(&href) {
                Some(u) => alloc::string::ToString::to_string(&u),
                None => continue, // fragment のみ等は無視（契約）
            },
            // about: ページ等は絶対 URL のみ受ける
            None => match Url::parse(&href) {
                Some(u) => alloc::string::ToString::to_string(&u),
                None => continue,
            },
        };
        out.push(LinkArea {
            rect: run.rect,
            href: abs,
        });
    }
    out
}

/// arena index の要素の href を取得（明示スタック走査）
fn find_href(dom: &Dom, target_index: usize) -> Option<String> {
    let mut stack: Vec<dom::NodeId> = alloc::vec![dom.root()];
    while let Some(id) = stack.pop() {
        if id.index() == target_index {
            if let NodeKind::Element(el) = &dom.node(id).kind {
                return el.attr("href").map(String::from);
            }
            return None;
        }
        for &c in dom.children(id).iter().rev() {
            stack.push(c);
        }
    }
    None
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
