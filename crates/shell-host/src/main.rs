//! shell-host — ホストのブラウザ shell（winit+softbuffer・ナビ状態）。
//!
//! 契約の正準は docs/design/architecture/00_overview.md §三層構造。
//! 実装 Plan は docs/implement/07_stage7_engine_shell.md。
//!
//! - 履歴スタックは Document を保持（戻る/進む・リサイズで再フェッチ
//!   しない——契約）。エラーページは履歴に積まない
//! - リンク領域はページ座標——クリック時にスクロールを加味（契約）
//! - blit 時に RGBA→0RGB u32 変換（softbuffer の形式）
//! - HiDPI は物理ピクセル直描き・URL 入力は ASCII のみ（Plan の割り切り）
//!
//! 操作: 文字入力=アドレスバー / Enter=移動 / Backspace=削除 /
//! ホイール・↑↓・PageUp/Down=スクロール / Cmd(Ctrl)+R=リロード /
//! Cmd+[ ]=戻る/進む（Alt+←→も可）

use std::num::NonZeroU32;
use std::rc::Rc;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// ツールバー高さ（物理 px）
const TOOLBAR_H: u32 = 28;
/// スクロール 1 行分（ホイール LineDelta 用）
const SCROLL_LINE_PX: f32 = 40.0;

fn main() {
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = match App::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("起動失敗: {e}");
            std::process::exit(1);
        }
    };
    event_loop.run_app(&mut app).expect("run");
}

/// 表示中ページ（履歴に積む本体）
struct Entry {
    doc: engine::Document,
}

struct Browser {
    engine: engine::Engine,
    net: hal_host::HostNet,
    address: String,
    history: Vec<Entry>,
    pos: usize,
    /// エラーページ等・履歴に積まない表示（契約）
    overlay: Option<engine::Document>,
    frame: Option<engine::Frame>,
    scroll: f32,
}

impl Browser {
    fn new() -> Result<Self, String> {
        let mut engine = engine::Engine::new();
        let font = hal_host::HostFontProvider::new()
            .map_err(|e| format!("フォント読込失敗: {e}"))?;
        engine.ensure_font(&font).map_err(|e| e.to_string())?;
        Ok(Browser {
            engine,
            net: hal_host::HostNet::new(),
            address: String::new(),
            history: Vec::new(),
            pos: 0,
            overlay: None,
            frame: None,
            scroll: 0.0,
        })
    }

    fn display_doc(&self) -> Option<&engine::Document> {
        self.overlay
            .as_ref()
            .or_else(|| self.history.get(self.pos).map(|e| &e.doc))
    }

    /// 表示中 Document を現在幅で再レイアウト（再フェッチしない——契約）
    fn rerender(&mut self, width: u32) {
        // 借用分離のため一時的に overlay/history から参照を取る
        if let Some(doc) = self
            .overlay
            .as_ref()
            .or_else(|| self.history.get(self.pos).map(|e| &e.doc))
        {
            self.frame = Some(self.engine.render(doc, width.max(1)));
        }
    }

    /// URL へ移動。成功は履歴に push・失敗はエラーページ（積まない）
    fn navigate(&mut self, url: &str, width: u32) {
        match self.load_or_internal(url) {
            Ok(doc) => {
                self.address = doc.final_url.clone();
                self.frame = Some(self.engine.render(&doc, width.max(1)));
                self.overlay = None;
                // forward 履歴を切り捨てて push
                if !self.history.is_empty() {
                    self.history.truncate(self.pos + 1);
                }
                self.history.push(Entry { doc });
                self.pos = self.history.len() - 1;
                self.scroll = 0.0;
            }
            Err(msg) => {
                let html = error_page_html(url, &msg);
                let doc = self.engine.parse_html(html.as_bytes(), url);
                self.frame = Some(self.engine.render(&doc, width.max(1)));
                self.overlay = Some(doc);
                self.scroll = 0.0;
            }
        }
    }

    fn load_or_internal(&mut self, url: &str) -> Result<engine::Document, String> {
        if let Some(page) = internal_page(url) {
            return Ok(self.engine.parse_html(page.as_bytes(), url));
        }
        self.engine.load(url, &self.net).map_err(|e| match e {
            engine::LoadError::Net(n) => format!("通信エラー: {n:?}"),
            engine::LoadError::UnsupportedContent(ct) => {
                format!("表示できない Content-Type: {}", ct.unwrap_or_default())
            }
            engine::LoadError::InvalidUrl => String::from("不正な URL"),
        })
    }

    fn reload(&mut self, width: u32) {
        let url = self
            .display_doc()
            .map(|d| d.final_url.clone())
            .unwrap_or_else(|| self.address.clone());
        if url.is_empty() {
            return;
        }
        // リロードは履歴位置を保って差し替え
        match self.load_or_internal(&url) {
            Ok(doc) => {
                self.address = doc.final_url.clone();
                self.frame = Some(self.engine.render(&doc, width.max(1)));
                self.overlay = None;
                if self.history.is_empty() {
                    self.history.push(Entry { doc });
                    self.pos = 0;
                } else {
                    self.history[self.pos] = Entry { doc };
                }
            }
            Err(msg) => {
                let html = error_page_html(&url, &msg);
                let doc = self.engine.parse_html(html.as_bytes(), &url);
                self.frame = Some(self.engine.render(&doc, width.max(1)));
                self.overlay = Some(doc);
            }
        }
    }

    fn back(&mut self, width: u32) {
        if self.overlay.is_some() {
            // エラー表示からは現在ページへ戻る
            self.overlay = None;
        } else if self.pos > 0 {
            self.pos -= 1;
        } else {
            return;
        }
        self.after_hist_move(width);
    }

    fn forward(&mut self, width: u32) {
        if self.pos + 1 < self.history.len() {
            self.pos += 1;
            self.overlay = None;
            self.after_hist_move(width);
        }
    }

    fn after_hist_move(&mut self, width: u32) {
        if let Some(e) = self.history.get(self.pos) {
            self.address = e.doc.final_url.clone();
        }
        self.scroll = 0.0;
        self.rerender(width); // 再フェッチしない（契約）
    }

    /// アドレスバー入力の正規化（scheme 無しは https:// 補完）
    fn go(&mut self, width: u32) {
        let input = self.address.trim().to_string();
        if input.is_empty() {
            return;
        }
        let url = if input.contains("://") || input.starts_with("about:") {
            input
        } else if input.starts_with('/') {
            format!("file://{input}")
        } else {
            format!("https://{input}")
        };
        self.navigate(&url, width);
    }

    fn max_scroll(&self, view_h: u32) -> f32 {
        let fh = self.frame.as_ref().map(|f| f.height).unwrap_or(0) as f32;
        (fh - view_h as f32).max(0.0)
    }

    /// ページ座標クリックのヒットテスト → 遷移先 href
    fn hit_link(&self, page_x: f32, page_y: f32) -> Option<String> {
        let frame = self.frame.as_ref()?;
        for l in &frame.links {
            if l.rect.contains(page_x, page_y) {
                return Some(l.href.clone());
            }
        }
        None
    }

    fn title(&self) -> String {
        self.display_doc()
            .map(|d| d.title.clone())
            .unwrap_or_else(|| String::from("legacy_brother"))
    }
}

/// about: の内部ページ（Stage 8 で bookmarks/history を追加）
fn internal_page(url: &str) -> Option<String> {
    if url == "about:home" {
        return Some(String::from(
            "<html><head><title>legacy_brother</title><style>\
             body { background-color: #f5f5f5; }\
             </style></head><body>\
             <h1>legacy_brother</h1>\
             <p>自作エンジンの軽量ブラウザ（MVP）。</p>\
             <ul>\
             <li>文字入力: アドレスバー / Enter: 移動</li>\
             <li>ホイール・↑↓・PageUp/Down: スクロール</li>\
             <li>Cmd+R: リロード / Cmd+[ ]: 戻る・進む</li>\
             </ul>\
             <p><a href=\"https://example.com/\">example.com を開く</a></p>\
             </body></html>",
        ));
    }
    None
}

fn error_page_html(url: &str, msg: &str) -> String {
    format!(
        "<html><head><title>読み込みエラー</title></head><body>\
         <h1>読み込みエラー</h1><p>{}</p><p>URL: {}</p>\
         <p>Cmd+R で再試行・Cmd+[ で戻る</p></body></html>",
        engine::escape_html(msg),
        engine::escape_html(url)
    )
}

fn toolbar_html(address: &str, loading_hint: &str) -> String {
    format!(
        "<html><head><style>\
         body {{ margin: 0; background-color: #dddddd; font-size: 14px; }}\
         p {{ margin: 5px 8px; }}\
         </style></head><body><p>{}{}_</p></body></html>",
        engine::escape_html(loading_hint),
        engine::escape_html(address)
    )
}

struct App {
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    browser: Browser,
    cursor: (f32, f32),
    mods: ModifiersState,
    initial_url: String,
}

impl App {
    fn new() -> Result<Self, String> {
        let initial_url = std::env::args()
            .nth(1)
            .unwrap_or_else(|| String::from("about:home"));
        Ok(App {
            window: None,
            surface: None,
            browser: Browser::new()?,
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            initial_url,
        })
    }

    fn width(&self) -> u32 {
        self.window
            .as_ref()
            .map(|w| w.inner_size().width.max(1))
            .unwrap_or(800)
    }

    fn view_height(&self) -> u32 {
        self.window
            .as_ref()
            .map(|w| w.inner_size().height.saturating_sub(TOOLBAR_H))
            .unwrap_or(600)
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.set_title(&self.browser.title());
            w.request_redraw();
        }
    }

    fn redraw(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface)
        else {
            return;
        };
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h))
        else {
            return;
        };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        // ツールバーも自前エンジンで描画（dogfooding）
        let tb_doc = {
            let html = toolbar_html(&self.browser.address, "");
            self.browser.engine.parse_html(html.as_bytes(), "about:toolbar")
        };
        let tb = self.browser.engine.render(&tb_doc, w);

        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        // 全体を白で初期化
        buf.fill(0x00FFFFFF);
        // ツールバー帯（グレー）→ フレーム内容 → 区切り線
        for y in 0..TOOLBAR_H.min(h) {
            let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
            row.fill(0x00DDDDDD);
        }
        blit_rgba(&mut buf, w, h, &tb.pixels, tb.width, tb.height, 0, 0, TOOLBAR_H);
        if TOOLBAR_H > 0 && TOOLBAR_H <= h {
            let y = TOOLBAR_H - 1;
            buf[(y * w) as usize..((y + 1) * w) as usize].fill(0x00888888);
        }
        // ページ本体（スクロールオフセットからスライス blit）
        if let Some(frame) = &self.browser.frame {
            let scroll = self.browser.scroll.max(0.0) as u32;
            blit_rgba(
                &mut buf,
                w,
                h,
                &frame.pixels,
                frame.width,
                frame.height,
                scroll,
                TOOLBAR_H,
                h,
            );
        }
        let _ = buf.present();
    }

    fn handle_key(&mut self, key: Key, el: &ActiveEventLoop) {
        let _ = el;
        let width = self.width();
        let cmd = self.mods.super_key() || self.mods.control_key();
        let alt = self.mods.alt_key();
        match key {
            Key::Named(NamedKey::Enter) => self.browser.go(width),
            Key::Named(NamedKey::Backspace) => {
                self.browser.address.pop();
            }
            Key::Named(NamedKey::ArrowUp) => self.scroll_by(-SCROLL_LINE_PX),
            Key::Named(NamedKey::ArrowDown) => self.scroll_by(SCROLL_LINE_PX),
            Key::Named(NamedKey::PageUp) => {
                self.scroll_by(-(self.view_height() as f32) * 0.9)
            }
            Key::Named(NamedKey::PageDown) => {
                self.scroll_by(self.view_height() as f32 * 0.9)
            }
            Key::Named(NamedKey::ArrowLeft) if alt => self.browser.back(width),
            Key::Named(NamedKey::ArrowRight) if alt => {
                self.browser.forward(width)
            }
            Key::Character(s) => {
                if cmd {
                    match s.as_str() {
                        "r" => self.browser.reload(width),
                        "[" => self.browser.back(width),
                        "]" => self.browser.forward(width),
                        _ => {}
                    }
                } else {
                    // ASCII 印字文字のみアドレスバーへ（Plan の割り切り）
                    for c in s.chars() {
                        if c.is_ascii_graphic() || c == ' ' {
                            self.browser.address.push(c);
                        }
                    }
                }
            }
            _ => {}
        }
        self.request_redraw();
    }

    fn scroll_by(&mut self, dy: f32) {
        let max = self.browser.max_scroll(self.view_height());
        self.browser.scroll = (self.browser.scroll + dy).clamp(0.0, max);
    }
}

/// RGBA バッファの `src_y_off` 行目以降を、宛先の `dst_y0` 行目から
/// `dst_y_end` 行目まで 0RGB u32 で blit する
#[allow(clippy::too_many_arguments)]
fn blit_rgba(
    dst: &mut [u32],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    src_y_off: u32,
    dst_y0: u32,
    dst_y_end: u32,
) {
    let copy_w = src_w.min(dst_w);
    let dst_y_end = dst_y_end.min(dst_h);
    let mut dy = dst_y0;
    let mut sy = src_y_off;
    while dy < dst_y_end && sy < src_h {
        let src_row = ((sy * src_w) * 4) as usize;
        let dst_row = (dy * dst_w) as usize;
        for x in 0..copy_w as usize {
            let i = src_row + x * 4;
            let (r, g, b) = (src[i] as u32, src[i + 1] as u32, src[i + 2] as u32);
            dst[dst_row + x] = (r << 16) | (g << 8) | b;
        }
        dy += 1;
        sy += 1;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("legacy_brother")
            .with_inner_size(LogicalSize::new(900.0, 700.0));
        let window = Rc::new(el.create_window(attrs).expect("window"));
        let ctx = softbuffer::Context::new(window.clone()).expect("sb ctx");
        let surface =
            softbuffer::Surface::new(&ctx, window.clone()).expect("sb surface");
        self.window = Some(window);
        self.surface = Some(surface);
        // 初期ページ
        let width = self.width();
        let url = self.initial_url.clone();
        self.browser.navigate(&url, width);
        self.request_redraw();
    }

    fn window_event(
        &mut self,
        el: &ActiveEventLoop,
        _id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(_) => {
                let w = self.width();
                self.browser.rerender(w); // 再フェッチしない（契約）
                let max = self.browser.max_scroll(self.view_height());
                self.browser.scroll = self.browser.scroll.clamp(0.0, max);
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * SCROLL_LINE_PX,
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                };
                self.scroll_by(dy);
                self.request_redraw();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.cursor;
                if y >= TOOLBAR_H as f32 {
                    let page_y = y - TOOLBAR_H as f32 + self.browser.scroll;
                    if let Some(href) = self.browser.hit_link(x, page_y) {
                        let w = self.width();
                        self.browser.navigate(&href, w);
                        self.request_redraw();
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    self.handle_key(event.logical_key, el);
                }
            }
            _ => {}
        }
    }
}
