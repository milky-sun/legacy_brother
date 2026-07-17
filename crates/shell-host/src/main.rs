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
//! Cmd+[ ]=戻る/進む（Alt+←→も可） / Cmd+D=ブックマーク追加 /
//! Cmd+B=ブックマーク一覧 / Cmd+Y=履歴

use std::num::NonZeroU32;
use std::rc::Rc;

use hal::{Clock, Storage};
use serde::{Deserialize, Serialize};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// ツールバー高さ（CSS px。物理 px は scale 倍）
const TOOLBAR_H: u32 = 28;
/// スクロール 1 行分（CSS px。ホイール LineDelta 用）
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

/// 永続化の記録型（値は shell が JSON 化——architecture/02 の契約）
#[derive(Serialize, Deserialize, Clone)]
struct Bookmark {
    url: String,
    title: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct HistoryRecord {
    url: String,
    title: String,
    /// UNIX ms（hal::Clock）
    ts: u64,
}

/// 閲覧履歴の保持上限（古い順に破棄）
const HISTORY_CAP: usize = 500;

struct Browser {
    engine: engine::Engine,
    net: hal_host::HostNet,
    storage: hal_host::HostStorage,
    clock: hal_host::HostClock,
    address: String,
    history: Vec<Entry>,
    pos: usize,
    /// エラーページ等・履歴に積まない表示（契約）
    overlay: Option<engine::Document>,
    frame: Option<engine::Frame>,
    scroll: f32,
    /// HiDPI: レイアウトは CSS px・描画は物理 px（App が更新）
    scale: f32,
}

impl Browser {
    fn new() -> Result<Self, String> {
        let mut engine = engine::Engine::new();
        let font = hal_host::HostFontProvider::new()
            .map_err(|e| format!("フォント読込失敗: {e}"))?;
        engine.ensure_font(&font).map_err(|e| e.to_string())?;
        let storage = hal_host::HostStorage::new()
            .map_err(|e| format!("ストレージ初期化失敗: {e}"))?;
        // Net の状態層（Cookie/キャッシュ）用に同じプロファイルの Storage を注入
        // （キーは分離: bookmarks/history と cookies/cache_*——roadmap/06 §8）
        let net_state = hal_host::HostStorage::new()
            .map_err(|e| format!("ストレージ初期化失敗: {e}"))?;
        Ok(Browser {
            engine,
            net: hal_host::HostNet::new(net_state),
            storage,
            clock: hal_host::HostClock,
            address: String::new(),
            history: Vec::new(),
            pos: 0,
            overlay: None,
            frame: None,
            scroll: 0.0,
            scale: 1.0,
        })
    }

    // --- 永続化（Stage 8） ---

    fn load_bookmarks(&self) -> Vec<Bookmark> {
        self.storage
            .get("bookmarks")
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default() // 壊れた JSON は空扱い（寛容）
    }

    fn save_bookmarks(&mut self, list: &[Bookmark]) {
        if let Ok(json) = serde_json::to_vec(list) {
            self.storage.put("bookmarks", &json);
        }
    }

    fn load_history_log(&self) -> Vec<HistoryRecord> {
        self.storage
            .get("history")
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// 現在ページをブックマークに追加（URL 重複は title 更新）
    fn add_bookmark(&mut self) {
        let Some((url, title)) = self
            .display_doc()
            .map(|d| (d.final_url.clone(), d.title.clone()))
        else {
            return;
        };
        if url.starts_with("about:") {
            return;
        }
        let mut list = self.load_bookmarks();
        if let Some(b) = list.iter_mut().find(|b| b.url == url) {
            b.title = title;
        } else {
            list.push(Bookmark { url, title });
        }
        self.save_bookmarks(&list);
    }

    /// 成功 load のみ記録（about:・エラーは記録しない——Plan）
    fn record_history(&mut self, url: &str, title: &str) {
        if url.starts_with("about:") {
            return;
        }
        let mut log = self.load_history_log();
        log.push(HistoryRecord {
            url: String::from(url),
            title: String::from(title),
            ts: self.clock.unix_millis(),
        });
        if log.len() > HISTORY_CAP {
            let drop = log.len() - HISTORY_CAP;
            log.drain(..drop);
        }
        if let Ok(json) = serde_json::to_vec(&log) {
            self.storage.put("history", &json);
        }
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
            self.frame = Some(self.engine.render(doc, width.max(1), self.scale));
        }
    }

    /// URL へ移動。成功は履歴に push・失敗はエラーページ（積まない）
    fn navigate(&mut self, url: &str, width: u32) {
        match self.load_or_internal(url) {
            Ok(doc) => {
                self.address = doc.final_url.clone();
                self.record_history(&doc.final_url, &doc.title);
                self.frame =
                    Some(self.engine.render(&doc, width.max(1), self.scale));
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
                self.frame =
                    Some(self.engine.render(&doc, width.max(1), self.scale));
                self.overlay = Some(doc);
                self.scroll = 0.0;
            }
        }
    }

    fn load_or_internal(&mut self, url: &str) -> Result<engine::Document, String> {
        if let Some(page) = self.internal_page_html(url) {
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
        // リロード＝fresh でもキャッシュ検証を強制（寿命はこのナビゲーション
        // 単位・解除は shell 責務——roadmap/06 §7）
        self.net.set_force_revalidate(true);
        // リロードは履歴位置を保って差し替え
        match self.load_or_internal(&url) {
            Ok(doc) => {
                self.address = doc.final_url.clone();
                self.frame =
                    Some(self.engine.render(&doc, width.max(1), self.scale));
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
                self.frame =
                    Some(self.engine.render(&doc, width.max(1), self.scale));
                self.overlay = Some(doc);
            }
        }
        // navigate 完了（Frame 確定）＝ForceRevalidate の寿命ここまで
        self.net.set_force_revalidate(false);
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

impl Browser {
    /// about: の内部ページ（自前エンジンで描画する dogfooding）
    fn internal_page_html(&self, url: &str) -> Option<String> {
        match url {
            "about:home" => Some(String::from(
                "<html><head><title>legacy_brother</title><style>\
                 body { background-color: #f5f5f5; }\
                 </style></head><body>\
                 <h1>legacy_brother</h1>\
                 <p>自作エンジンの軽量ブラウザ（MVP）。</p>\
                 <ul>\
                 <li>文字入力: アドレスバー / Enter: 移動</li>\
                 <li>ホイール・↑↓・PageUp/Down: スクロール</li>\
                 <li>Cmd+R: リロード / Cmd+[ ]: 戻る・進む</li>\
                 <li>Cmd+D: ブックマーク追加 / Cmd+B: 一覧 / Cmd+Y: 履歴</li>\
                 </ul>\
                 <p><a href=\"https://example.com/\">example.com を開く</a></p>\
                 </body></html>",
            )),
            "about:bookmarks" => Some(bookmarks_page(&self.load_bookmarks())),
            "about:history" => Some(history_page(&self.load_history_log())),
            _ => None,
        }
    }
}

fn bookmarks_page(list: &[Bookmark]) -> String {
    let mut body = String::from("<h1>ブックマーク</h1>");
    if list.is_empty() {
        body.push_str("<p>まだありません。Cmd+D で現在のページを追加。</p>");
    } else {
        body.push_str("<ul>");
        for b in list {
            body.push_str(&format!(
                "<li><a href=\"{}\">{}</a></li>",
                engine::escape_html(&b.url),
                engine::escape_html(&b.title)
            ));
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>ブックマーク</title></head><body>{body}</body></html>"
    )
}

fn history_page(log: &[HistoryRecord]) -> String {
    let mut body = String::from("<h1>履歴</h1>");
    if log.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str("<ul>");
        for r in log.iter().rev() {
            // 新しい順
            body.push_str(&format!(
                "<li>{} <a href=\"{}\">{}</a></li>",
                fmt_ts(r.ts),
                engine::escape_html(&r.url),
                engine::escape_html(&r.title)
            ));
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>履歴</title></head><body>{body}</body></html>"
    )
}

/// UNIX ms → "YYYY-MM-DD hh:mm"（UTC）
fn fmt_ts(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = civil_from_days((secs / 86400) as i64);
    let rem = secs % 86400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

/// 日数（epoch 起点）→ (年, 月, 日)。Howard Hinnant の civil_from_days
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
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

    fn scale(&self) -> f32 {
        self.window
            .as_ref()
            .map(|w| w.scale_factor() as f32)
            .unwrap_or(1.0)
    }

    /// 物理 px 幅
    fn width(&self) -> u32 {
        self.window
            .as_ref()
            .map(|w| w.inner_size().width.max(1))
            .unwrap_or(800)
    }

    /// レイアウト用の CSS px 幅（物理 ÷ scale）
    fn css_width(&self) -> u32 {
        ((self.width() as f32 / self.scale()).round() as u32).max(1)
    }

    /// ツールバー高さ（物理 px）
    fn toolbar_h(&self) -> u32 {
        (TOOLBAR_H as f32 * self.scale()).round() as u32
    }

    /// 表示領域の高さ（物理 px）
    fn view_height(&self) -> u32 {
        self.window
            .as_ref()
            .map(|w| w.inner_size().height.saturating_sub(self.toolbar_h()))
            .unwrap_or(600)
    }

    /// scale を Browser に同期（Resized / ScaleFactorChanged / 起動時）
    fn sync_scale(&mut self) {
        self.browser.scale = self.scale();
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.set_title(&self.browser.title());
            w.request_redraw();
        }
    }

    fn redraw(&mut self) {
        // 借用衝突を避けるため surface を借りる前に諸量を確定
        let toolbar_h = self.toolbar_h();
        let css_width = self.css_width();
        // ツールバーも自前エンジンで描画（dogfooding）
        let tb = {
            let html = toolbar_html(&self.browser.address, "");
            let tb_doc = self
                .browser
                .engine
                .parse_html(html.as_bytes(), "about:toolbar");
            self.browser
                .engine
                .render(&tb_doc, css_width, self.browser.scale)
        };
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
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        // 全体を白で初期化
        buf.fill(0x00FFFFFF);
        // ツールバー帯（グレー）→ フレーム内容 → 区切り線
        for y in 0..toolbar_h.min(h) {
            let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
            row.fill(0x00DDDDDD);
        }
        blit_rgba(&mut buf, w, h, &tb.pixels, tb.width, tb.height, 0, 0, toolbar_h);
        if toolbar_h > 0 && toolbar_h <= h {
            let y = toolbar_h - 1;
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
                toolbar_h,
                h,
            );
        }
        let _ = buf.present();
    }

    fn handle_key(&mut self, key: Key, el: &ActiveEventLoop) {
        let _ = el;
        let width = self.css_width();
        let line = SCROLL_LINE_PX * self.scale();
        let cmd = self.mods.super_key() || self.mods.control_key();
        let alt = self.mods.alt_key();
        match key {
            Key::Named(NamedKey::Enter) => self.browser.go(width),
            Key::Named(NamedKey::Backspace) => {
                self.browser.address.pop();
            }
            Key::Named(NamedKey::ArrowUp) => self.scroll_by(-line),
            Key::Named(NamedKey::ArrowDown) => self.scroll_by(line),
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
                        "d" => self.browser.add_bookmark(),
                        "b" => self.browser.navigate("about:bookmarks", width),
                        "y" => self.browser.navigate("about:history", width),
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
        self.sync_scale();
        let width = self.css_width();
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
                self.sync_scale();
                let w = self.css_width();
                self.browser.rerender(w); // 再フェッチしない（契約）
                let max = self.browser.max_scroll(self.view_height());
                self.browser.scroll = self.browser.scroll.clamp(0.0, max);
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.sync_scale();
                let w = self.css_width();
                self.browser.rerender(w);
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => {
                        -y * SCROLL_LINE_PX * self.scale()
                    }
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
                let tb = self.toolbar_h() as f32;
                if y >= tb {
                    // カーソルもリンク領域も物理 px（scale 済み）で一致
                    let page_y = y - tb + self.browser.scroll;
                    if let Some(href) = self.browser.hit_link(x, page_y) {
                        let w = self.css_width();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_ts_known_values() {
        assert_eq!(fmt_ts(0), "1970-01-01 00:00");
        assert_eq!(fmt_ts(31 * 86_400_000), "1970-02-01 00:00");
        // うるう年境界（2000-02-29 = epoch から 11016 日）
        assert_eq!(fmt_ts(11_016 * 86_400_000), "2000-02-29 00:00");
    }

    #[test]
    fn bookmarks_page_escapes_html() {
        let page = bookmarks_page(&[Bookmark {
            url: String::from("https://e.jp/?a=1&b=2"),
            title: String::from("A<B>"),
        }]);
        assert!(page.contains("?a=1&amp;b=2"));
        assert!(page.contains("A&lt;B&gt;"));
        assert!(!page.contains("A<B>"));
    }

    #[test]
    fn history_page_newest_first() {
        let page = history_page(&[
            HistoryRecord {
                url: String::from("https://old.jp/"),
                title: String::from("古い"),
                ts: 0,
            },
            HistoryRecord {
                url: String::from("https://new.jp/"),
                title: String::from("新しい"),
                ts: 86_400_000,
            },
        ]);
        let new_pos = page.find("新しい").unwrap();
        let old_pos = page.find("古い").unwrap();
        assert!(new_pos < old_pos);
    }

    #[test]
    fn empty_pages_render_hint() {
        assert!(bookmarks_page(&[]).contains("まだありません"));
        assert!(history_page(&[]).contains("まだありません"));
    }

    /// ブックマークの永続化（Browser 再構築＝再起動相当でも残る）
    #[test]
    fn bookmark_persists_across_browser_restart() {
        let dir = std::env::temp_dir().join("lb_shell_bm_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("LB_PROFILE_DIR", &dir);
        {
            let mut b = Browser::new().expect("browser");
            let doc = b
                .engine
                .parse_html("<title>テスト頁</title>".as_bytes(), "https://t.jp/");
            b.history.push(Entry { doc });
            b.pos = 0;
            b.add_bookmark();
            let list = b.load_bookmarks();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].url, "https://t.jp/");
            assert_eq!(list[0].title, "テスト頁");
            // 重複追加は title 更新のみ
            b.add_bookmark();
            assert_eq!(b.load_bookmarks().len(), 1);
        }
        // 再起動相当
        let b2 = Browser::new().expect("browser2");
        assert_eq!(b2.load_bookmarks().len(), 1);
        std::env::remove_var("LB_PROFILE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
