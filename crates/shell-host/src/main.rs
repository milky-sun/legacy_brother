//! shell-host — ホストのブラウザ shell（winit+softbuffer・ナビ状態）。
//!
//! 契約の正準は docs/design/architecture/00_overview.md §三層構造。
//! 非同期化（worker スレッド化）は docs/design/roadmap/10_async_fetch.md。
//!
//! - **worker スレッド**が engine/net/storage/履歴（Document 保持）を所有し、
//!   同期 load/render を回す。**UI スレッド**は window/surface・スクロール・
//!   ツールバー描画（chrome 専用の第二 Engine）を持ち、依頼を mpsc で投げ、
//!   結果 Frame を EventLoopProxy 経由で受ける。fetch が同期でも UI は固まらない
//! - 履歴スタックは Document を保持（戻る/進む・リサイズで再フェッチしない——契約）
//! - リンク領域はページ座標——クリック時にスクロールを加味（契約）
//! - blit 時に RGBA→0RGB u32 変換（softbuffer の形式）
//! - HiDPI は物理ピクセル直描き・URL 入力は ASCII のみ（Plan の割り切り）
//!
//! 操作: 文字入力=アドレスバー / Enter=移動 / Backspace=削除 /
//! ホイール・↑↓・PageUp/Down=スクロール / Cmd(Ctrl)+R=リロード /
//! Cmd+[ ]=戻る/進む（Alt+←→も可） / Cmd+D=ブックマーク追加 /
//! Cmd+B=ブックマーク一覧 / Cmd+Y=履歴

mod resource_policy;

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};

use hal::{Clock, Storage};
use serde::{Deserialize, Serialize};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy,
};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// ツールバー高さ（CSS px。物理 px は scale 倍）
const TOOLBAR_H: u32 = 28;
/// スクロール 1 行分（CSS px。ホイール LineDelta 用）
const SCROLL_LINE_PX: f32 = 40.0;

fn main() {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    // worker へ渡す proxy と依頼チャネル
    let proxy = event_loop.create_proxy();
    let (tx, rx) = std::sync::mpsc::channel::<Request>();
    // worker は App より先に spawn（App 構築失敗でもプロセス終了で回収される）
    std::thread::spawn(move || run_worker(rx, proxy));
    let mut app = match App::new(tx) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("起動失敗: {e}");
            std::process::exit(1);
        }
    };
    event_loop.run_app(&mut app).expect("run");
}

// ============================================================
// メッセージ契約（roadmap/10 §4）
// ============================================================

/// UI → worker。render を伴う依頼は現在の width(CSS px)・scale を毎回同梱
/// （HiDPI のモニタ跨ぎで scale が変わるため worker に状態を持たせず UI が真）。
enum Request {
    /// url は UI 正規化済みの確定 URL（scheme 補完・trim 済み）
    Navigate { url: String, width: u32, scale: f32 },
    Reload { width: u32, scale: f32 },
    Back { width: u32, scale: f32 },
    Forward { width: u32, scale: f32 },
    /// 再フェッチせず再レイアウト（リサイズ・スケール変更）
    Rerender { width: u32, scale: f32 },
    /// 未取得画像プレースホルダのクリック → 当該ノードだけ取得して再 render
    /// （遅延リソース読込——roadmap/20）。node は engine の arena index。
    LoadImage { node: usize, width: u32, scale: f32 },
    /// 「今回だけ」全画像取得（現表示 Document・永続しない——roadmap/21 §6）
    LoadAllImages { width: u32, scale: f32 },
    /// 「この site を常に全取得」を per-site でトグル（host を記憶。ON 化で
    /// 即全取得。以降 navigate 時に自動発火——roadmap/21 §6 autofetch-policy）
    ToggleAutofetchSite { width: u32, scale: f32 },
    /// 現ページをブックマークへ（worker の display_doc identity を使う）
    AddBookmark,
}

/// worker → UI（EventLoopProxy の user event。すべて Send）
enum UserEvent {
    /// page_url/title は「常に」現表示ページの identity（record 条件付きでない）
    Rendered {
        frame: engine::Frame,
        page_url: String,
        title: String,
        reset_scroll: bool,
    },
    /// worker のフォント読込失敗（fatal——UI は stderr+exit）
    FontError { msg: String },
}

/// リンククリックの結果（architecture/01）: 別ページへ navigate か、同一ページ内アンカーへ
/// 絶対スクロールか。
enum ClickAction {
    Navigate(String),
    Anchor(f32),
}

// ============================================================
// 永続化の記録型（値は shell が JSON 化——architecture/02 の契約）
// ============================================================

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

// --- autofetch-policy（roadmap/21 §6）: site キーと集合遷移の純ロジック ---

/// URL から autofetch の site キー（host）を得る。`about:`・host 空（file://）・
/// parse 不能は None（記憶対象外）。auto-fetch は利便性の選択ゆえ host 近似で足りる
/// （登録ドメイン厳密性は cookie/egress の課題——roadmap/21 §2）。
fn site_key(url: &str) -> Option<String> {
    let u = urlmin::Url::parse(url)?;
    if u.host.is_empty() {
        return None;
    }
    Some(u.host)
}

/// 訪問履歴 host ∪ 設定済み policy host を重複排除・安定順（sort）で束ねる純ロジック
/// （cookie マネージャの操作対象＝request host・roadmap/21 §4・設計 Major-1）。worker から
/// 切り出して env（TestProfile）非依存で純テストできるようにする（設計レビュー Minor）。
fn merge_policy_hosts(history_hosts: &[String], policy_hosts: &[String]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for h in history_hosts.iter().chain(policy_hosts.iter()) {
        if !hosts.contains(h) {
            hosts.push(h.clone());
        }
    }
    hosts.sort();
    hosts
}

/// 表示中ページ（履歴に積む本体）
struct Entry {
    doc: engine::Document,
}

// ============================================================
// worker（engine thread）——engine/net/storage/履歴を所有
// ============================================================

struct EngineWorker {
    engine: engine::Engine,
    net: hal_host::HostNet,
    storage: hal_host::HostStorage,
    clock: hal_host::HostClock,
    history: Vec<Entry>,
    pos: usize,
    /// エラーページ等・履歴に積まない表示（契約）
    overlay: Option<engine::Document>,
    /// egress gate で停止した hop の送出記述子（同意 overlay 表示中に保持——roadmap/21 §5）。
    pending_egress: Option<hal_host::RequestSpec>,
    /// gate が起きた元ナビ URL（決定後に再ナビする起点＝arm した top_url と同一）。
    pending_egress_top: Option<String>,
}

/// load_or_internal の失敗種別。egress gate は「エラー文字列」でなく同意 overlay を出す
/// ため error message と分ける（検知は NetError::EgressBlocked variant 駆動＝設計 Minor-1）。
enum LoadFail {
    /// egress gate 停止（pending_egress は Net から回収済・同意 overlay を出す）。
    Egress,
    /// 通常のロード失敗（エラーページ）。
    Message(String),
}

impl EngineWorker {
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
        let mut w = EngineWorker {
            engine,
            net: hal_host::HostNet::new(net_state),
            storage,
            clock: hal_host::HostClock,
            history: Vec::new(),
            pos: 0,
            overlay: None,
            pending_egress: None,
            pending_egress_top: None,
        };
        // 旧 autofetch_sites → resource_policy 移行（起動時一度・冪等）
        w.migrate_autofetch_sites();
        Ok(w)
    }

    // --- 永続化 ---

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

    /// リソース・フィルタのポリシー（roadmap/22 §4）を読む（壊れ JSON は default）。
    /// 値の JSON 化は shell 責務（architecture/02）・fetchmin 非依存の別 store。
    fn load_resource_policy(&self) -> resource_policy::ResourcePolicy {
        self.storage
            .get("resource_policy")
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_resource_policy(&mut self, p: &resource_policy::ResourcePolicy) {
        if let Ok(json) = serde_json::to_vec(p) {
            self.storage.put("resource_policy", &json);
        }
    }

    /// 旧 `autofetch-policy`（roadmap/21 §6）の「常に全取得」site（host）集合。
    /// 移行読みにのみ使う（現在は書き込まない——resource_policy へ一本化）。
    fn load_autofetch_sites(&self) -> Vec<String> {
        self.storage
            .get("autofetch_sites")
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default() // 壊れた JSON は空扱い（寛容・bookmarks と同型）
    }

    /// 旧 `autofetch_sites` を `resource_policy`（画像モード=Always）へ **包含読み**で
    /// 移行し、旧キーを撤去する（roadmap/22 §4 実装契約）。起動時に一度だけ実効化
    /// （移行後は旧キーが無く冪等 no-op）。既存 resource_policy の blacklist は保持。
    fn migrate_autofetch_sites(&mut self) {
        let legacy = self.load_autofetch_sites();
        if legacy.is_empty() {
            return;
        }
        let mut p = self.load_resource_policy();
        p.merge_autofetch(&legacy);
        self.save_resource_policy(&p);
        // 旧キーの撤去は「新 store が実際に永続した」ことを **読み戻して確認**してから
        // 行う（`Storage::put` は失敗しても戻り値が無く成否を返さない——確認せず remove
        // すると put 失敗時に Always 指定が恒久喪失する）。未確認なら旧キーを残し、次回
        // 起動で再移行＝冪等にリトライ（データ喪失回避・memory: atomic-persistence-review-lens）。
        let persisted = self.load_resource_policy();
        let all_persisted = legacy
            .iter()
            .filter(|h| !h.is_empty())
            .all(|h| persisted.is_always(h));
        if all_persisted {
            self.storage.remove("autofetch_sites");
        }
    }

    /// host のポリシー（Always 前提）に従い doc へ画像を載せる。blacklist が空なら
    /// 現行どおり `load_all_images`（byte 一致・非回帰）、blacklist があれば manifest
    /// を per-item にゲートして許可分のみ既存 `load_image` で取得（roadmap/22 §3.2）。
    /// engine メソッドは全て `&self` ゆえ engine は不変借用のみ（doc は呼び手が可変
    /// 借用を分離して渡す）。
    ///
    /// 注: 解決不能 src の見え方は 2 経路でわずかに異なる（許容）。高速路
    /// （`load_all_images`）は解決不能 img を Failed 記録し alt 表示、gated 経路は
    /// `image_manifest` が解決不能候補を列挙除外するため placeholder のまま残る。
    /// blacklist を 1 件足すだけで壊れ img の表示が変わる内部差だが、既定（policy 無）
    /// 経路の非回帰ではなく実害は無い（P2 で揃えるか判断——roadmap/22 §7）。
    fn fetch_images_for(
        engine: &engine::Engine,
        net: &hal_host::HostNet,
        doc: &mut engine::Document,
        host: &str,
        policy: &resource_policy::ResourcePolicy,
    ) {
        if policy.site_blacklist_empty(host) {
            engine.load_all_images(doc, net);
        } else {
            for c in engine.image_manifest(doc) {
                if !policy.is_blacklisted(host, &c.url) {
                    engine.load_image(doc, c.node, net);
                }
            }
        }
    }

    /// 当該 URL の site が「常に全取得」指定なら doc に画像を載せる（blacklist 尊重）
    /// （navigate/reload の成功パスから呼ぶ。engine 既存 API・fetchmin 非依存）。
    fn maybe_autofetch(&mut self, doc: &mut engine::Document) {
        let Some(host) = site_key(&doc.final_url) else {
            return;
        };
        let policy = self.load_resource_policy();
        if policy.is_always(&host) {
            Self::fetch_images_for(&self.engine, &self.net, doc, &host, &policy);
        }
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

    /// 現 display_doc を render して Rendered を組む（doc 無しは None）。
    /// 借用分離: overlay/history の不変借用と engine の可変借用は別フィールド
    /// ゆえ両立する（旧 rerender と同型）。
    fn make_rendered(
        &mut self,
        width: u32,
        scale: f32,
        reset_scroll: bool,
    ) -> Option<UserEvent> {
        let doc = self
            .overlay
            .as_ref()
            .or_else(|| self.history.get(self.pos).map(|e| &e.doc))?;
        let frame = self.engine.render(doc, width.max(1), scale);
        Some(UserEvent::Rendered {
            frame,
            page_url: doc.final_url.clone(),
            title: doc.title.clone(),
            reset_scroll,
        })
    }

    /// URL へ移動。成功は履歴に push・失敗はエラーページ（積まない）。
    /// `about:egress/*` は同意決定の傍受（リンククリック由来・roadmap/21 §5）。
    fn navigate(&mut self, url: &str, width: u32, scale: f32) -> Option<UserEvent> {
        if let Some(suffix) = url.strip_prefix(pagemin::EGRESS_PREFIX) {
            // 綴り→決定の解釈は pagemin が唯一の正（生成側と同じ 1 箇所・未知は Cancel）
            let decision = pagemin::EgressDecision::parse_suffix(suffix);
            return self.handle_egress_decision(decision, width, scale);
        }
        // cookie ポリシー決定の傍受（`about:cookie/<policy>/<host>`・roadmap/21 §4）。
        // `about:cookies`（複数形＝一覧ページ）とは prefix が異なる（`about:cookie/`）。
        if let Some(rest) = url.strip_prefix("about:cookie/") {
            return self.handle_cookie_decision(rest, width, scale);
        }
        // request-spec forward: 再送リンク傍受（`about:request/<action>/<idx>[/<paramidx>]`）。
        // `about:network`（一覧ページ）とは prefix が異なる（`about:request/`）。
        if let Some(rest) = url.strip_prefix("about:request/") {
            return self.handle_resend(rest, width, scale);
        }
        match self.load_or_internal(url) {
            Ok(mut doc) => {
                self.record_history(&doc.final_url, &doc.title);
                // 「常に全取得」site なら push 前に全画像を載せる（roadmap/21 §6）
                self.maybe_autofetch(&mut doc);
                self.overlay = None;
                // forward 履歴を切り捨てて push
                if !self.history.is_empty() {
                    self.history.truncate(self.pos + 1);
                }
                self.history.push(Entry { doc });
                self.pos = self.history.len() - 1;
                self.make_rendered(width, scale, true)
            }
            Err(LoadFail::Egress) => self.show_egress_consent(width, scale),
            Err(LoadFail::Message(msg)) => {
                let html = pagemin::error_page_html(url, &msg, Some(pagemin::HINT_DESKTOP));
                let doc = self.engine.parse_html(html.as_bytes(), url);
                self.overlay = Some(doc);
                self.make_rendered(width, scale, true)
            }
        }
    }

    fn load_or_internal(&mut self, url: &str) -> Result<engine::Document, LoadFail> {
        if let Some(page) = self.internal_page_html(url) {
            return Ok(self.engine.parse_html(page.as_bytes(), url));
        }
        // egress gate: この top-level URL をアンカー（engine.load へ渡すのと byte 同一・
        // roadmap/21 §5 の配線不変条件）。サブリソース（CSS/画像）は別 URL ゆえ非対話。
        self.net.arm_egress_gate(url);
        match self.engine.load(url, &self.net) {
            Ok(doc) => Ok(doc),
            // 検知は take_pending の Some でなく NetError variant で駆動（stale 誤起動を防ぐ
            // ＝設計 Minor-1）。gate hop の spec をここで回収して pending へ移す。
            Err(engine::LoadError::Net(hal::NetError::EgressBlocked)) => {
                self.pending_egress = self.net.take_pending_request();
                self.pending_egress_top = Some(url.to_string());
                Err(LoadFail::Egress)
            }
            Err(e) => Err(LoadFail::Message(match e {
                engine::LoadError::Net(n) => format!("通信エラー: {n:?}"),
                engine::LoadError::UnsupportedContent(ct) => {
                    format!("表示できない Content-Type: {}", ct.unwrap_or_default())
                }
                engine::LoadError::InvalidUrl => String::from("不正な URL"),
            })),
        }
    }

    /// egress 同意 overlay を組んで表示（履歴に積まない・error_page と同型）。
    fn show_egress_consent(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let html = pagemin::egress_consent_page(self.pending_egress.as_ref());
        let doc = self.engine.parse_html(html.as_bytes(), pagemin::EGRESS_PAGE_URL);
        self.overlay = Some(doc);
        self.make_rendered(width, scale, true)
    }

    /// egress 同意決定（`about:egress/<decision>` リンク由来）。**全決定を元 top_url へ
    /// 再ナビ**し、gate hop の verdict を guard の once／永続 policy で制御する（in-loop
    /// Strip と対称・cookie も正しく抑止＝設計 Major-1）。
    fn handle_egress_decision(
        &mut self,
        decision: pagemin::EgressDecision,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        let top = self.pending_egress_top.take();
        let spec = self.pending_egress.take();
        // 不変条件: gate 停止時は on_gate が必ず先行するゆえ EgressBlocked 検知時の
        // take_pending_request は Some＝pending/top は対で揃う。揃わない（stale リンク・
        // 二重クリック）場合は再ナビ起点が信頼できないため home へ安全に落とす（Nit-1）。
        let (Some(top), Some(spec)) = (top, spec) else {
            return self.navigate("about:home", width, scale);
        };
        let to_host = spec.url.host.clone();
        match decision {
            pagemin::EgressDecision::Allow => {
                self.net.set_egress_once(hal_host::OnceDecision::Allow)
            }
            pagemin::EgressDecision::Strip => {
                self.net.set_egress_once(hal_host::OnceDecision::Strip)
            }
            pagemin::EgressDecision::AllowAlways => self
                .net
                .set_egress_policy(&to_host, hal_host::EgressPolicy::AlwaysAllow),
            pagemin::EgressDecision::StripAlways => self
                .net
                .set_egress_policy(&to_host, hal_host::EgressPolicy::AlwaysStrip),
            pagemin::EgressDecision::Cancel => {
                // cancel（未知も安全側で cancel 扱い）: overlay を畳んで現ページへ
                self.overlay = None;
                return if self.history.is_empty() {
                    self.navigate("about:home", width, scale)
                } else {
                    self.make_rendered(width, scale, false)
                };
            }
        }
        // 元 top_url を再ナビ（chain 再実行・gate hop で once/policy が効く）
        self.navigate(&top, width, scale)
    }

    /// cookie ポリシー決定（`about:cookie/<policy>/<host>` リンク由来・roadmap/21 §4）。
    /// `rest` = `<policy_token>/<host>`（policy token に '/' 無し・host に '/' 無し＝urlmin
    /// 検証済ゆえ split_once('/') で健全に分解できる）。設定後 about:cookies を再描画する。
    fn handle_cookie_decision(
        &mut self,
        rest: &str,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        // 不正形（host 欠落・未知トークン・host 空）は設定せず一覧へ戻す（安全側）。
        if let Some((tok, host)) = rest.split_once('/') {
            if let Some(policy) = hal_host::CookiePolicy::from_token(tok) {
                if !host.is_empty() {
                    self.net.set_cookie_policy(host, policy);
                }
            }
        }
        self.navigate("about:cookies", width, scale)
    }

    /// request-spec forward の再送（`about:request/<action>/<idx>[/<paramidx>]` リンク由来・
    /// roadmap/23 §4.4）。ログ済み spec を drop/strip 編集して `fetch_spec` で再送し、帰結を
    /// about:network の新しいログ行で見せる。不正形・範囲外・spec 無しは安全 no-op で一覧へ。
    fn handle_resend(&mut self, rest: &str, width: u32, scale: f32) -> Option<UserEvent> {
        if let Some((idx, kind)) = parse_resend(rest) {
            let log = self.net.request_log();
            if let Some(spec) = log.get(idx).and_then(|rec| rec.spec.as_ref()) {
                // 編集を適用（範囲外 param は None＝再送しない）。値は spec 由来のみ＝
                // 任意値注入面が無い（設計レビューの構造安全性）。
                let edited = match kind {
                    ResendKind::AsIs => Some(spec.clone()),
                    ResendKind::NoCookie => Some(hal_host::strip(spec.clone(), true, false)),
                    ResendKind::NoParams => Some(hal_host::strip(spec.clone(), false, true)),
                    // 位置指定削除（重複キーの片方だけ外せる）。範囲ガードは温存必須:
                    // 範囲外は「再送しない」であって「無編集で再送」ではない（DropParamAt の
                    // no-op に委ねると未編集 spec が丸ごと再送されてしまう＝設計レビュー Minor-3）。
                    ResendKind::DropParamAt(p) => (p < spec.query.params().len())
                        .then(|| hal_host::apply_edit(spec.clone(), &hal_host::Edit::DropParamAt(p))),
                };
                if let Some(e) = edited {
                    // 帰結はログに残る（戻り値は破棄・再送結果の描画は範囲外＝implement/32 §0）。
                    let _ = self.net.fetch_spec(&e);
                }
            }
        }
        self.navigate("about:network", width, scale)
    }

    fn reload(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let url = self.display_doc().map(|d| d.final_url.clone())?;
        if url.is_empty() {
            return None;
        }
        // overlay 有無は成功パスのクリアより前に捕える（roadmap/15）。
        // overlay あり＝エラー表示中のため、reload 対象 URL は現在の履歴
        // エントリ（overlay 越しに隠れている別ページ）ではなく overlay（失敗
        // した別 URL）を指す。成功したら「その別 URL への navigate が成功した」
        // のと等価なので、in-place 置換せず navigate 扱いで積む（現エントリ保全）。
        let from_overlay = self.overlay.is_some();
        // リロード＝fresh でもキャッシュ検証を強制（寿命はこのナビゲーション
        // 単位・解除は shell 責務——roadmap/06 §7）
        self.net.set_force_revalidate(true);
        let ev = match self.load_or_internal(&url) {
            Ok(mut doc) => {
                self.overlay = None;
                // reload も fresh load ゆえ「常に全取得」site を尊重（roadmap/21 §6）
                self.maybe_autofetch(&mut doc);
                if from_overlay {
                    // navigate 扱い: forward を切り捨てて push（navigate() 成功
                    // パスと同型）。エラーからの初到達なので閲覧履歴にも記録し
                    // scroll をリセットする。
                    self.record_history(&doc.final_url, &doc.title);
                    if !self.history.is_empty() {
                        self.history.truncate(self.pos + 1);
                    }
                    self.history.push(Entry { doc });
                    self.pos = self.history.len() - 1;
                    self.make_rendered(width, scale, true)
                } else {
                    // 通常リロードは履歴位置を保って差し替え（scroll 維持）
                    if self.history.is_empty() {
                        self.history.push(Entry { doc });
                        self.pos = 0;
                    } else {
                        self.history[self.pos] = Entry { doc };
                    }
                    self.make_rendered(width, scale, false)
                }
            }
            Err(LoadFail::Egress) => self.show_egress_consent(width, scale),
            Err(LoadFail::Message(msg)) => {
                let html = pagemin::error_page_html(&url, &msg, Some(pagemin::HINT_DESKTOP));
                let doc = self.engine.parse_html(html.as_bytes(), &url);
                self.overlay = Some(doc);
                self.make_rendered(width, scale, false)
            }
        };
        // navigate 完了（Frame 確定）＝ForceRevalidate の寿命ここまで
        self.net.set_force_revalidate(false);
        ev
    }

    fn back(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        if self.overlay.is_some() {
            // エラー表示からは現在ページへ戻る
            self.overlay = None;
        } else if self.pos > 0 {
            self.pos -= 1;
        } else {
            return None;
        }
        self.make_rendered(width, scale, true) // 再フェッチしない（契約）
    }

    fn forward(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        if self.pos + 1 < self.history.len() {
            self.pos += 1;
            self.overlay = None;
            self.make_rendered(width, scale, true)
        } else {
            None
        }
    }

    fn rerender(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        self.make_rendered(width, scale, false)
    }

    /// 未取得画像プレースホルダのクリック取得（roadmap/20）。現表示 Document の
    /// 当該ノードを load_image し、成否によらず現スクロールのまま再 render で
    /// 反映（成功なら画像・失敗なら placeholder のまま）。reset_scroll=false。
    fn load_image(&mut self, node: usize, width: u32, scale: f32) -> Option<UserEvent> {
        // 現表示 Document を可変借用（overlay 優先・無ければ履歴の現在位置）。
        // engine と net は別フィールドゆえ doc の可変借用と両立する。
        let doc = self
            .overlay
            .as_mut()
            .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
        self.engine.load_image(doc, node, &self.net);
        self.make_rendered(width, scale, false)
    }

    /// 「今回だけ」全画像取得（roadmap/21 §6）。現表示 Document に load_all_images
    /// し、現スクロールのまま再 render（永続しない）。
    fn load_all_now(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let doc = self
            .overlay
            .as_mut()
            .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
        self.engine.load_all_images(doc, &self.net);
        self.make_rendered(width, scale, false)
    }

    /// 「この site を常に全取得」をトグル（roadmap/22 §4・前身 roadmap/21 §6）。現表示
    /// ページの host の画像モードを Always⇄Placeholder でトグルし永続。ON 化時は即
    /// 画像取得（blacklist 尊重＝maybe_autofetch と同経路）。host 不能/`about:` は
    /// no-op（None ゆえ UI 無反応）。
    fn toggle_autofetch_site(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let host = self.display_doc().and_then(|d| site_key(&d.final_url))?;
        let mut policy = self.load_resource_policy();
        let now_on = policy.toggle_image_always(&host);
        self.save_resource_policy(&policy);
        if now_on {
            let doc = self
                .overlay
                .as_mut()
                .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
            Self::fetch_images_for(&self.engine, &self.net, doc, &host, &policy);
        }
        self.make_rendered(width, scale, false)
    }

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
                 <li>画像クリック: 個別取得 / Cmd+I: 全取得（今回だけ） / \
                 Cmd+Shift+I: この site を常に全取得</li>\
                 <li>Cmd+K: Cookie 設定（サイト別 許可/拒否/セッション）</li>\
                 <li><a href=\"about:network\">about:network</a>: 通信ログ（診断） / \
                 <a href=\"about:cookies\">about:cookies</a>: Cookie 設定</li>\
                 </ul>\
                 <p><a href=\"https://example.com/\">example.com を開く</a></p>\
                 </body></html>",
            )),
            "about:bookmarks" => Some(bookmarks_page(&self.load_bookmarks())),
            "about:history" => Some(history_page(&self.load_history_log())),
            // net-inspector（roadmap/22 §7.3・roadmap/23 §4.3）: Net 実装内の fetch ログを
            // dogfood レンダリング。about: は net を経由せず組む（load_or_internal）ゆえ
            // 自分自身をログ汚染しない。
            "about:network" => Some(network_page(&self.net.request_log())),
            // cookie-policy（roadmap/21 §4）: per-host 可否設定＋保管 cookie 一覧を
            // dogfood レンダリング。about: は net を経由しないゆえ自分自身に cookie は無い。
            "about:cookies" => Some(cookies_page(
                &self.cookie_policy_hosts(),
                &self.net.cookie_views(),
                &self.net.cookie_policy_list(),
            )),
            _ => None,
        }
    }

    /// cookie マネージャの操作対象 host（＝enforce キー＝**request host**）。
    /// 訪問履歴の host ∪ 設定済み policy host を重複排除・安定順で返す。cookie の
    /// **Domain 属性ではなく request host** でキーする（policy 評価と一致・設計 Major-1）。
    /// cookie 一覧の domain は情報表示のみで actionable にしない（別キー空間だから）。
    fn cookie_policy_hosts(&self) -> Vec<String> {
        let history_hosts: Vec<String> = self
            .load_history_log()
            .iter()
            .filter_map(|r| site_key(&r.url))
            .collect();
        let policy_hosts: Vec<String> = self
            .net
            .cookie_policy_list()
            .into_iter()
            .map(|(h, _)| h)
            .collect();
        merge_policy_hosts(&history_hosts, &policy_hosts)
    }
}

/// worker スレッドの受信ループ（FIFO・単一スレッド）
fn run_worker(rx: Receiver<Request>, proxy: EventLoopProxy<UserEvent>) {
    let mut w = match EngineWorker::new() {
        Ok(w) => w,
        Err(e) => {
            let _ = proxy.send_event(UserEvent::FontError { msg: e });
            return;
        }
    };
    while let Ok(req) = rx.recv() {
        let ev = match req {
            Request::Navigate { url, width, scale } => {
                w.navigate(&url, width, scale)
            }
            Request::Reload { width, scale } => w.reload(width, scale),
            Request::Back { width, scale } => w.back(width, scale),
            Request::Forward { width, scale } => w.forward(width, scale),
            Request::Rerender { width, scale } => w.rerender(width, scale),
            Request::LoadImage { node, width, scale } => {
                w.load_image(node, width, scale)
            }
            Request::LoadAllImages { width, scale } => {
                w.load_all_now(width, scale)
            }
            Request::ToggleAutofetchSite { width, scale } => {
                w.toggle_autofetch_site(width, scale)
            }
            Request::AddBookmark => {
                w.add_bookmark();
                None
            }
        };
        if let Some(ev) = ev {
            // 窓を閉じた直後は EventLoopClosed。握り潰し、次 recv の Err で収束
            if proxy.send_event(ev).is_err() {
                break;
            }
        }
    }
}

// ============================================================
// about: ページ・エラーページ・ツールバー HTML（自前エンジンで描画）
// ============================================================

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

/// 再送アクション（`about:request/<action>/...` の意味・roadmap/23 §4.4 forward）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResendKind {
    /// そのまま再送。
    AsIs,
    /// Cookie ヘッダを外して再送。
    NoCookie,
    /// 親注入 query param を全て外して再送。
    NoParams,
    /// 指定位置（params() 内 index）の param を外して再送。
    DropParamAt(usize),
}

/// `about:request/` の残り（`<action>/<idx>[/<paramidx>]`）を純粋にパースする。
/// 不正形・未知 action・非数値・余剰要素は None（呼び手が安全 no-op で一覧へ落とす）。
/// 純関数ゆえ net/env 非依存でテストできる（範囲判定は呼び手が実ログに対して行う）。
fn parse_resend(rest: &str) -> Option<(usize, ResendKind)> {
    let mut it = rest.split('/');
    let action = it.next()?;
    let idx: usize = it.next()?.parse().ok()?;
    let kind = match action {
        "resend" => ResendKind::AsIs,
        "nocookie" => ResendKind::NoCookie,
        "noparams" => ResendKind::NoParams,
        "dropparam" => {
            let pidx: usize = it.next()?.parse().ok()?;
            ResendKind::DropParamAt(pidx)
        }
        _ => return None,
    };
    // 余剰要素があれば不正形（末尾ゴミを弾く）。
    if it.next().is_some() {
        return None;
    }
    Some((idx, kind))
}

/// net-inspector（roadmap/22 §7.3・roadmap/23 §4.3）: fetch ログを自作エンジンで描画。
/// 各レコードの帰結（Network/キャッシュ/再検証）・status・サイズ・URL と、送出リクエストの
/// 「親注入の前提条件」（送った Cookie・query param）を由来タグ付きで見せる。読み取り専用
/// （編集・再送・エクスポート実行は後続 closure＝egress-consent／forward）。
fn network_page(log: &[hal_host::RequestRecord]) -> String {
    let mut body = String::from("<h1>通信ログ</h1>");
    if log.is_empty() {
        body.push_str("<p>まだ取得がありません。</p>");
        return format!(
            "<html><head><title>通信ログ</title></head><body>{body}</body></html>"
        );
    }
    // 新しい順（記録は古い順ゆえ逆順表示）。idx は記録順の位置＝再送リンクのキー
    // （about: は net 非経由でログ不変ゆえ、描画〜クリック間で idx は有効・§handle_resend）。
    for (idx, rec) in log.iter().enumerate().rev() {
        body.push_str("<ul>");
        let label = match rec.disposition {
            hal_host::Disposition::Network => "Network",
            hal_host::Disposition::CacheHit => "キャッシュ",
            hal_host::Disposition::NotModified => "再検証(304)",
            hal_host::Disposition::EgressBlocked => "egress 停止",
        };
        body.push_str(&format!(
            "<li>[{}] {} {}</li>",
            label,
            rec.status,
            engine::escape_html(&rec.url)
        ));
        // spec が Cookie/QueryParam を運ぶか（redirect 開示警告と再送リンク導線で共用＝
        // 判定重複を 1 箇所に集約・コードレビュー Minor-1）。
        let (has_cookie, has_param) = match &rec.spec {
            Some(s) => (
                s.headers.iter().any(|h| h.source == hal_host::Source::Cookie),
                s.query.params().iter().any(|p| p.source == hal_host::Source::QueryParam),
            ),
            None => (false, false),
        };
        // 真に redirect を辿った時のみ最終 URL を出す（判定は fetchmin が正規化して確定
        // ＝rec.redirected。生比較は末尾スラッシュ差で偽陽性になる——コードレビュー Minor）。
        if rec.redirected && !rec.final_url.is_empty() {
            // 後続 hop の送出は表示 spec（first-hop）と異なり得る。spec が Cookie/QueryParam
            // を運ぶ redirect の strip 再送は、cross-site 追跡 hop なら egress guard が実際に
            // 抑止する（enforce・fetch_spec を非対話で通す）。ただし宛先を AlwaysAllow にして
            // いれば classify は Auto ゆえ抑止されず、same-site 遷移も egress 対象外で cookie が
            // 再付与される。network_page は宛先 policy を持たないため、宛先非依存で真になる
            // hedge 文言で開示する（設計レビュー Major＝AlwaysAllow 先で断定を虚偽にしない）。
            let sensitive = has_cookie || has_param;
            let note = if sensitive {
                "（リダイレクト有り・strip 再送時 cross-site 追跡は原則 egress guard が抑止〔AlwaysAllow 指定先は除く〕／same-site は cookie 再付与）"
            } else {
                "（リダイレクト・表示 spec は元リクエスト）"
            };
            body.push_str(&format!(
                "<li>→ {}{}</li>",
                engine::escape_html(&rec.final_url),
                note
            ));
        }
        body.push_str(&format!("<li>サイズ: {} バイト</li>", rec.body_len));
        if let Some(spec) = &rec.spec {
            // 送出ヘッダ: クライアント既定（Intrinsic）は畳み、親注入/機微なもの
            // （Cookie/QueryParam/Conditional/UserEdited）を強調表示。
            let mut intrinsic = 0usize;
            for h in &spec.headers {
                match h.source {
                    hal_host::Source::Intrinsic => intrinsic += 1,
                    _ => body.push_str(&format!(
                        "<li>{}: {}: {}</li>",
                        pagemin::source_label(h.source),
                        engine::escape_html(&h.name),
                        engine::escape_html(&h.value)
                    )),
                }
            }
            if intrinsic > 0 {
                body.push_str(&format!(
                    "<li>クライアント既定ヘッダ {intrinsic} 種</li>"
                ));
            }
            for p in spec.query.params() {
                let v = p.value.as_deref().unwrap_or("");
                body.push_str(&format!(
                    "<li>param: {}={}</li>",
                    engine::escape_html(&p.key),
                    engine::escape_html(v)
                ));
            }
            body.push_str(&format!(
                "<li>curl: {}</li>",
                engine::escape_html(&hal_host::to_curl(spec))
            ));
            // 再送リンク（roadmap/23 §4.4 forward）。host は drop/strip 編集＋再送のみ
            // （任意値 Set 編集は text 入力を要し Android パネルへ・§implement/32 §0）。
            body.push_str(&format!(
                "<li><a href=\"about:request/resend/{idx}\">そのまま再送</a></li>"
            ));
            if has_cookie {
                body.push_str(&format!(
                    "<li><a href=\"about:request/nocookie/{idx}\">cookie 無しで再送</a></li>"
                ));
            }
            let params = spec.query.params();
            if has_param {
                body.push_str(&format!(
                    "<li><a href=\"about:request/noparams/{idx}\">param 無しで再送</a></li>"
                ));
                for (pidx, p) in params.iter().enumerate() {
                    if p.source == hal_host::Source::QueryParam {
                        body.push_str(&format!(
                            "<li><a href=\"about:request/dropparam/{idx}/{pidx}\">この param を外して再送: {}</a></li>",
                            engine::escape_html(&p.key)
                        ));
                    }
                }
            }
        } else {
            body.push_str("<li>（wire リクエスト無し）</li>");
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>通信ログ</title></head><body>{body}</body></html>"
    )
}

/// cookie 管理ページ（roadmap/21 §4）。per-host の可否設定（Allow/Deny/SessionOnly）と
/// 保管中の cookie 一覧（**値は出さない**——診断ページに秘密を晒さない）を dogfood 描画する。
/// 決定リンクは `about:cookie/<policy>/<host>` で shell が傍受する（handle_cookie_decision）。
///
/// **操作対象の `hosts` は request host**（訪問履歴＋設定済み policy host）で、policy 評価の
/// キーと一致する（設計 Major-1）。cookie 一覧の `domain`（Set-Cookie の Domain 属性）は
/// **情報表示のみ**で actionable にしない——別キー空間ゆえ「domain を拒否」しても実 request
/// host（サブドメイン等）へは効かず under-enforcement になるため。cross-subdomain や
/// third-party（サブリソース host）は本 closure の範囲外（roadmap/21 §4）。
fn cookies_page(
    hosts: &[String],
    views: &[hal_host::CookieView],
    policies: &[(String, hal_host::CookiePolicy)],
) -> String {
    let mut body = String::from("<h1>Cookie 設定</h1>");
    body.push_str(
        "<p>ポリシーは<strong>訪問先サイト（host）ごと</strong>に効きます。</p>",
    );
    // 設定済みポリシー（非既定のみ・既定 Allow は載らない）を先に見せる。
    body.push_str("<h2>サイト別ポリシー</h2>");
    if policies.is_empty() {
        body.push_str("<p>すべて既定（Allow）です。</p>");
    } else {
        body.push_str("<ul>");
        for (host, p) in policies {
            body.push_str(&format!(
                "<li>{}: {}</li>",
                engine::escape_html(host),
                cookie_policy_label(*p)
            ));
        }
        body.push_str("</ul>");
    }
    // ポリシー変更（訪問した request host に allow/deny/session リンク＝enforce キーと一致）。
    if hosts.is_empty() {
        body.push_str("<p>設定対象のサイトがありません（サイトを訪問すると現れます）。</p>");
    } else {
        body.push_str("<h2>ポリシー変更</h2><ul>");
        for host in hosts {
            let esc = engine::escape_html(host);
            body.push_str(&format!(
                "<li>{esc}: \
                 <a href=\"about:cookie/allow/{esc}\">許可</a> / \
                 <a href=\"about:cookie/deny/{esc}\">拒否</a> / \
                 <a href=\"about:cookie/session/{esc}\">セッションのみ</a></li>"
            ));
        }
        body.push_str("</ul>");
    }
    // 保管中の cookie 一覧（値は伏せる・domain/name/path/フラグのみ・**情報表示**）。
    body.push_str("<h2>保管中の Cookie（情報表示）</h2>");
    if views.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str("<ul>");
        for v in views {
            let mut flags = String::new();
            if v.secure {
                flags.push_str(" Secure");
            }
            if v.http_only {
                flags.push_str(" HttpOnly");
            }
            flags.push_str(if v.session { " session" } else { " 永続" });
            body.push_str(&format!(
                "<li>{} = {}（path {}）{}</li>",
                engine::escape_html(&v.domain),
                engine::escape_html(&v.name),
                engine::escape_html(&v.path),
                engine::escape_html(flags.trim())
            ));
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>Cookie 設定</title></head><body>{body}</body></html>"
    )
}

/// cookie ポリシーの表示名（roadmap/21 §4）。
fn cookie_policy_label(p: hal_host::CookiePolicy) -> &'static str {
    match p {
        hal_host::CookiePolicy::Allow => "許可",
        hal_host::CookiePolicy::Deny => "拒否",
        hal_host::CookiePolicy::SessionOnly => "セッションのみ",
    }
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

// ============================================================
// UI（winit）——window/surface・スクロール・chrome 描画を所有
// ============================================================

struct App {
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    /// ツールバー専用の第二 Engine（ページ engine は worker 所有。§3.1）
    chrome_engine: engine::Engine,
    to_worker: Sender<Request>,
    cursor: (f32, f32),
    mods: ModifiersState,
    initial_url: String,
    // --- worker から来る表示状態 ---
    /// 直近ページ Frame（blit・max_scroll・hit_link 用）
    page_frame: Option<engine::Frame>,
    scroll: f32,
    /// アドレスバー編集バッファ（表示元）
    address_input: String,
    /// バーがユーザ編集され、Rendered で上書きすべきでない
    address_dirty: bool,
    /// 現表示ページの final_url（Rendered stash・ブックマークは worker 側）
    page_url: String,
    /// 現表示ページ title（ウィンドウタイトル用）
    title: String,
    /// fetch 依頼を投げてから Rendered 到着まで（ツールバー表示用）
    loading: bool,
    // --- リサイズ coalescing ラッチ（§5） ---
    resize_inflight: bool,
    resize_pending: bool,
}

impl App {
    fn new(to_worker: Sender<Request>) -> Result<Self, String> {
        let initial_url = std::env::args()
            .nth(1)
            .unwrap_or_else(|| String::from("about:home"));
        // chrome_engine は UI 専用に Font を別ロード（worker と非共有——§3.1）
        let mut chrome_engine = engine::Engine::new();
        let font = hal_host::HostFontProvider::new()
            .map_err(|e| format!("フォント読込失敗: {e}"))?;
        chrome_engine.ensure_font(&font).map_err(|e| e.to_string())?;
        Ok(App {
            window: None,
            surface: None,
            chrome_engine,
            to_worker,
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            initial_url,
            page_frame: None,
            scroll: 0.0,
            address_input: String::new(),
            address_dirty: false,
            page_url: String::new(),
            title: String::from("legacy_brother"),
            loading: false,
            resize_inflight: false,
            resize_pending: false,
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

    fn max_scroll(&self) -> f32 {
        let fh = self.page_frame.as_ref().map(|f| f.height).unwrap_or(0) as f32;
        (fh - self.view_height() as f32).max(0.0)
    }

    /// ページ座標クリックのヒットテスト → クリック結果（navigate or 同一ページアンカー）
    fn hit_link(&self, page_x: f32, page_y: f32) -> Option<ClickAction> {
        let frame = self.page_frame.as_ref()?;
        for l in &frame.links {
            if l.rect.contains(page_x, page_y) {
                return Some(match l.anchor_y {
                    Some(y) => ClickAction::Anchor(y),
                    None => ClickAction::Navigate(l.href.clone()),
                });
            }
        }
        None
    }

    /// 未取得画像プレースホルダのヒットテスト → 対象ノード（roadmap/20）。
    /// リンク判定の後に呼ぶ（`<a><img></a>` は遷移が優先）。
    fn hit_image(&self, page_x: f32, page_y: f32) -> Option<usize> {
        let frame = self.page_frame.as_ref()?;
        frame
            .image_areas
            .iter()
            .find(|a| a.rect.contains(page_x, page_y))
            .map(|a| a.node)
    }

    // --- worker への依頼 ---

    fn dispatch(&self, req: Request) {
        // 通常の worker 停止はプロセス終了間際だが、panic 由来の停止は
        // ここでしか気づけない（依頼が無反応化する）ので stderr へ記録
        if self.to_worker.send(req).is_err() {
            eprintln!("worker への依頼送信に失敗（worker 停止）");
        }
    }

    /// アドレスバー入力の正規化（scheme 無しは https:// 補完）→ Navigate 送出
    fn go(&mut self) {
        let input = self.address_input.trim().to_string();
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
        self.nav_url(url);
    }

    /// 確定 URL への遷移依頼（リンククリック・about: 遷移・go 共通）
    fn nav_url(&mut self, url: String) {
        self.address_dirty = false;
        self.loading = true;
        self.dispatch(Request::Navigate {
            url,
            width: self.css_width(),
            scale: self.scale(),
        });
    }

    fn send_rerender(&mut self) {
        self.resize_inflight = true;
        self.dispatch(Request::Rerender {
            width: self.css_width(),
            scale: self.scale(),
        });
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.set_title(&self.title);
            w.request_redraw();
        }
    }

    fn redraw(&mut self) {
        // 借用衝突を避けるため surface を借りる前に諸量を確定
        let toolbar_h = self.toolbar_h();
        let css_width = self.css_width();
        let scale = self.scale();
        let hint = if self.loading { "[読込中] " } else { "" };
        // ツールバーは chrome 専用 engine で描画（worker の load 中も応答）
        let tb = {
            let html = toolbar_html(&self.address_input, hint);
            let tb_doc =
                self.chrome_engine.parse_html(html.as_bytes(), "about:toolbar");
            self.chrome_engine.render(&tb_doc, css_width, scale)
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
        if let Some(frame) = &self.page_frame {
            let scroll = self.scroll.max(0.0) as u32;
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
        let line = SCROLL_LINE_PX * self.scale();
        let cmd = self.mods.super_key() || self.mods.control_key();
        let alt = self.mods.alt_key();
        let scale = self.scale();
        let width = self.css_width();
        match key {
            Key::Named(NamedKey::Enter) => self.go(),
            Key::Named(NamedKey::Backspace) => {
                self.address_input.pop();
                self.address_dirty = true;
            }
            Key::Named(NamedKey::ArrowUp) => self.scroll_by(-line),
            Key::Named(NamedKey::ArrowDown) => self.scroll_by(line),
            Key::Named(NamedKey::PageUp) => {
                self.scroll_by(-(self.view_height() as f32) * 0.9)
            }
            Key::Named(NamedKey::PageDown) => {
                self.scroll_by(self.view_height() as f32 * 0.9)
            }
            Key::Named(NamedKey::ArrowLeft) if alt => {
                self.address_dirty = false;
                self.dispatch(Request::Back { width, scale });
            }
            Key::Named(NamedKey::ArrowRight) if alt => {
                self.address_dirty = false;
                self.dispatch(Request::Forward { width, scale });
            }
            Key::Character(s) => {
                if cmd {
                    match s.as_str() {
                        // ページ未表示での reload は worker 側 no-op で Rendered が
                        // 返らず loading が張りっぱなしになるため、guard で弾く
                        "r" if self.page_frame.is_some() => {
                            self.address_dirty = false;
                            self.loading = true;
                            self.dispatch(Request::Reload { width, scale });
                        }
                        "[" => {
                            self.address_dirty = false;
                            self.dispatch(Request::Back { width, scale });
                        }
                        "]" => {
                            self.address_dirty = false;
                            self.dispatch(Request::Forward { width, scale });
                        }
                        "d" => self.dispatch(Request::AddBookmark),
                        "b" => self.nav_url(String::from("about:bookmarks")),
                        "y" => self.nav_url(String::from("about:history")),
                        "k" => self.nav_url(String::from("about:cookies")),
                        // 全画像取得（roadmap/21 §6）: Cmd+I=今回だけ /
                        // Cmd+Shift+I=この site を常に。未表示は no-op（LoadImage
                        // と同様 loading フラグは立てない＝素早い再 render）
                        "i" | "I" if self.page_frame.is_some() => {
                            if self.mods.shift_key() {
                                self.dispatch(Request::ToggleAutofetchSite {
                                    width,
                                    scale,
                                });
                            } else {
                                self.dispatch(Request::LoadAllImages {
                                    width,
                                    scale,
                                });
                            }
                        }
                        _ => {}
                    }
                } else {
                    // ASCII 印字文字のみアドレスバーへ（Plan の割り切り）
                    for c in s.chars() {
                        if c.is_ascii_graphic() || c == ' ' {
                            self.address_input.push(c);
                            self.address_dirty = true;
                        }
                    }
                }
            }
            _ => {}
        }
        self.request_redraw();
    }

    fn scroll_by(&mut self, dy: f32) {
        let max = self.max_scroll();
        self.scroll = (self.scroll + dy).clamp(0.0, max);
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

impl ApplicationHandler<UserEvent> for App {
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
        // 初期ページ（worker へ依頼。結果は user_event で受ける）
        let url = self.initial_url.clone();
        self.nav_url(url);
        self.request_redraw();
    }

    /// worker からの結果（Frame・identity）を UI 状態へ反映
    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Rendered {
                frame,
                page_url,
                title,
                reset_scroll,
            } => {
                self.page_url = page_url;
                self.title = title;
                // 編集中でなければアドレスバーへ現ページ URL を反映
                if !self.address_dirty {
                    self.address_input = self.page_url.clone();
                }
                self.page_frame = Some(frame);
                if reset_scroll {
                    self.scroll = 0.0;
                } else {
                    let max = self.max_scroll();
                    self.scroll = self.scroll.clamp(0.0, max);
                }
                self.loading = false;
                // リサイズ latch: 結果が来たので解除、保留があれば最新幅で再送
                self.resize_inflight = false;
                if self.resize_pending {
                    self.resize_pending = false;
                    self.send_rerender();
                }
                self.request_redraw();
            }
            UserEvent::FontError { msg } => {
                eprintln!("フォント読込失敗（worker）: {msg}");
                std::process::exit(1);
            }
        }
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
                // 再フェッチせず再レイアウト（coalescing ラッチで flood 抑制）
                if self.resize_inflight {
                    self.resize_pending = true;
                } else {
                    self.send_rerender();
                }
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if self.resize_inflight {
                    self.resize_pending = true;
                } else {
                    self.send_rerender();
                }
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
                    let page_y = y - tb + self.scroll;
                    if let Some(action) = self.hit_link(x, page_y) {
                        match action {
                            ClickAction::Navigate(href) => self.nav_url(href),
                            // 同一ページアンカー: 再フェッチせずその場で絶対スクロール（architecture/01）
                            ClickAction::Anchor(y) => {
                                self.scroll = y.clamp(0.0, self.max_scroll());
                            }
                        }
                        self.request_redraw();
                    } else if let Some(node) = self.hit_image(x, page_y) {
                        // 未取得画像プレースホルダ: 当該ノードだけ取得依頼（roadmap/20）
                        self.dispatch(Request::LoadImage {
                            node,
                            width: self.css_width(),
                            scale: self.scale(),
                        });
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

    /// `LB_PROFILE_DIR` はプロセス全体で共有されるため、これを設定して固有の
    /// profile dir を使うテストは直列化する（並列だと互いの dir を踏む）。poison は
    /// 無視（前テストの panic でロック対象データは壊れない）。
    static PROFILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// システムフォント（無い環境ではテストを skip する）。
    fn font_bytes_for_test() -> Option<Vec<u8>> {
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

    /// テスト用の隔離 profile。**`EngineWorker::new()`（= `HostStorage::new()`）を呼ぶ
    /// テストは必ずこれを先頭で取る**——`new()` は移行で store を書き換える破壊的操作
    /// ゆえ、env 未設定だと開発者の実プロファイル（`~/.legacy_brother`）を汚染する。
    /// ロックを保持して直列化し、専用 temp dir を `LB_PROFILE_DIR` に向け、drop で
    /// env と temp を掃除する（panic 時も Drop で復旧）。
    struct TestProfile {
        _guard: std::sync::MutexGuard<'static, ()>,
        dir: std::path::PathBuf,
    }
    impl TestProfile {
        fn new(name: &str) -> Self {
            let guard = PROFILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::env::set_var("LB_PROFILE_DIR", &dir);
            TestProfile { _guard: guard, dir }
        }
    }
    impl Drop for TestProfile {
        fn drop(&mut self) {
            std::env::remove_var("LB_PROFILE_DIR");
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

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

    // --- net-inspector: about:network（roadmap/22 §7.3・roadmap/23 §4.3） ---

    #[test]
    fn network_page_empty_hint() {
        assert!(network_page(&[]).contains("まだ取得がありません"));
    }

    #[test]
    fn network_page_renders_record_with_spec() {
        // Cookie と query param を持つ RequestSpec を build_spec 経由で組み、
        // Network レコードを 1 件描く。
        let u = urlmin::Url::parse("http://e.jp/p?utm=x&b=1").unwrap();
        // build_spec(url, port, default_port, cookie, extra)——http 既定ポート
        let spec = hal_host::build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/p?utm=x&b=1"),
            final_url: String::from("http://e.jp/p?utm=x&b=1"),
            disposition: hal_host::Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 42,
            spec: Some(spec),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("[Network] 200"));
        assert!(page.contains("e.jp/p"));
        assert!(page.contains("42 バイト"));
        // 送った Cookie が強調表示される
        assert!(page.contains("Cookie: Cookie: sid=abc"));
        // query param が列挙される
        assert!(page.contains("param: utm=x"));
        assert!(page.contains("param: b=1"));
        // curl エクスポート文字列（読み取り）
        assert!(page.contains("curl:"));
        assert!(page.contains("curl -H"));
    }

    #[test]
    fn network_page_cache_hit_and_escaping() {
        // キャッシュヒット（spec=None）＋ URL に & を含む→エスケープ確認
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/?a=1&b=2"),
            final_url: String::from("http://e.jp/?a=1&b=2"),
            disposition: hal_host::Disposition::CacheHit,
            redirected: false,
            status: 200,
            body_len: 0,
            spec: None,
        };
        let page = network_page(&[rec]);
        assert!(page.contains("[キャッシュ]"));
        assert!(page.contains("wire リクエスト無し"));
        assert!(page.contains("?a=1&amp;b=2"), "URL の & がエスケープされる");
        assert!(!page.contains("?a=1&b=2"));
        // spec 無しレコードには再送リンクが出ない
        assert!(!page.contains("about:request/"));
    }

    /// **内部ページのリンクは「描ける」だけでなく「押せる」**——`about:*` を基底に render して
    /// `Frame.links` に載ることを固定する（roadmap/24）。engine の about: フォールバックが
    /// 壊れると、about:network の再送・about:cookies の per-host 操作・egress の 5 択が
    /// **黙ってクリック不能に戻る**（実際に 3 closure がその状態で「実装済み」と称していた）。
    #[test]
    fn internal_pages_links_are_hit_testable() {
        let Some(font) = font_bytes_for_test() else {
            eprintln!("skip: フォント無し");
            return;
        };
        struct F(Vec<u8>);
        impl hal::FontProvider for F {
            fn sans_font(&self) -> &[u8] {
                &self.0
            }
        }
        let mut e = engine::Engine::new();
        e.ensure_font(&F(font)).unwrap();

        // about:network（再送リンク）
        let u = urlmin::Url::parse("http://e.jp/p?utm=x").unwrap();
        let spec = hal_host::build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/p?utm=x"),
            final_url: String::from("http://e.jp/p?utm=x"),
            disposition: hal_host::Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 3,
            spec: Some(spec.clone()),
        };
        let doc = e.parse_html(network_page(&[rec]).as_bytes(), "about:network");
        let hrefs: Vec<String> = e
            .render(&doc, 800, 1.0)
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        assert!(
            hrefs.iter().any(|h| h == "about:request/resend/0"),
            "再送リンクが押せる: {hrefs:?}"
        );
        assert!(hrefs.iter().any(|h| h == "about:request/nocookie/0"));

        // about:cookies（per-host 操作リンク）
        let doc = e.parse_html(
            cookies_page(&[String::from("e.jp")], &[], &[]).as_bytes(),
            "about:cookies",
        );
        let hrefs: Vec<String> = e
            .render(&doc, 800, 1.0)
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        for want in [
            "about:cookie/allow/e.jp",
            "about:cookie/deny/e.jp",
            "about:cookie/session/e.jp",
        ] {
            assert!(hrefs.iter().any(|h| h == want), "{want} が押せる: {hrefs:?}");
        }

        // about:egress（同意 5 択）
        let doc = e.parse_html(
            pagemin::egress_consent_page(Some(&spec)).as_bytes(),
            pagemin::EGRESS_PAGE_URL,
        );
        let hrefs: Vec<String> = e
            .render(&doc, 800, 1.0)
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        for d in pagemin::EGRESS_DECISIONS {
            let want = format!("{}{}", pagemin::EGRESS_PREFIX, d.suffix());
            assert!(hrefs.iter().any(|h| h == &want), "{want} が押せる: {hrefs:?}");
        }
    }

    #[test]
    fn network_page_renders_resend_links() {
        // Cookie＋QueryParam を持つ spec には resend/nocookie/noparams/dropparam リンクが出る。
        let u = urlmin::Url::parse("http://e.jp/p?utm=x&b=1").unwrap();
        let spec = hal_host::build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/p?utm=x&b=1"),
            final_url: String::from("http://e.jp/p?utm=x&b=1"),
            disposition: hal_host::Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 3,
            spec: Some(spec),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("about:request/resend/0"), "そのまま再送リンク");
        assert!(page.contains("about:request/nocookie/0"), "cookie 無し再送（Cookie あり）");
        assert!(page.contains("about:request/noparams/0"), "param 無し再送（QueryParam あり）");
        assert!(page.contains("about:request/dropparam/0/0"), "param 個別除去（1 個目）");
        assert!(page.contains("about:request/dropparam/0/1"), "param 個別除去（2 個目）");
    }

    #[test]
    fn network_page_redirect_warns_when_sensitive() {
        // redirect＋Cookie を運ぶ spec には enforce/残余の明示開示（Major-1 恒久解の開示＝
        // cross-site 抑止・AlwaysAllow 除外・same-site 再付与を宛先非依存で真になる文言で出す）。
        let u = urlmin::Url::parse("http://e.jp/start").unwrap();
        let spec = hal_host::build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/start"),
            final_url: String::from("http://other.jp/dest"),
            disposition: hal_host::Disposition::Network,
            redirected: true,
            status: 200,
            body_len: 3,
            spec: Some(spec),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("egress guard が抑止"), "sensitive redirect は enforce/残余を開示");
        assert!(page.contains("AlwaysAllow 指定先は除く"), "AlwaysAllow 例外を hedge 開示（Major）");
    }

    #[test]
    fn network_page_redirect_plain_note_when_not_sensitive() {
        // Cookie/QueryParam を運ばない redirect は弱注記のみ（強警告は出さない）。
        let u = urlmin::Url::parse("http://e.jp/start").unwrap();
        let spec = hal_host::build_spec(&u, 80, 80, None, &[]); // cookie/param 無し
        let rec = hal_host::RequestRecord {
            url: String::from("http://e.jp/start"),
            final_url: String::from("http://e.jp/dest"),
            disposition: hal_host::Disposition::Network,
            redirected: true,
            status: 200,
            body_len: 3,
            spec: Some(spec),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("表示 spec は元リクエスト"), "弱注記は出る");
        assert!(!page.contains("egress guard が抑止"), "非 sensitive では enforce 開示を出さない");
    }

    #[test]
    fn parse_resend_forms() {
        assert_eq!(parse_resend("resend/3"), Some((3, ResendKind::AsIs)));
        assert_eq!(parse_resend("nocookie/0"), Some((0, ResendKind::NoCookie)));
        assert_eq!(parse_resend("noparams/12"), Some((12, ResendKind::NoParams)));
        assert_eq!(parse_resend("dropparam/2/5"), Some((2, ResendKind::DropParamAt(5))));
        // 不正形は None（呼び手が安全 no-op で一覧へ）
        assert_eq!(parse_resend("resend"), None, "idx 欠落");
        assert_eq!(parse_resend("resend/x"), None, "非数値 idx");
        assert_eq!(parse_resend("bogus/0"), None, "未知 action");
        assert_eq!(parse_resend("dropparam/0"), None, "paramidx 欠落");
        assert_eq!(parse_resend("dropparam/0/y"), None, "非数値 paramidx");
        assert_eq!(parse_resend("resend/0/extra"), None, "余剰要素");
        assert_eq!(parse_resend(""), None, "空");
    }

    /// ブックマークの永続化（worker 再構築＝再起動相当でも残る）
    #[test]
    fn bookmark_persists_across_restart() {
        let _p = TestProfile::new("lb_shell_bm_test");
        {
            let mut b = EngineWorker::new().expect("worker");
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
        let b2 = EngineWorker::new().expect("worker2");
        assert_eq!(b2.load_bookmarks().len(), 1);
    }

    /// about: ナビゲーションは履歴に積み reset_scroll=true の Rendered を返す
    #[test]
    fn worker_navigate_about_pushes_history() {
        let _p = TestProfile::new("lb_shell_nav_about");
        let mut w = EngineWorker::new().expect("worker");
        let ev = w.navigate("about:home", 800, 1.0).expect("rendered");
        match ev {
            UserEvent::Rendered { reset_scroll, .. } => assert!(reset_scroll),
            _ => panic!("expected Rendered"),
        }
        assert_eq!(w.history.len(), 1);
        assert_eq!(w.pos, 0);
        // 履歴先頭で back は不可（None）
        assert!(w.back(800, 1.0).is_none());
    }

    /// back/forward は pos を動かし、端では None
    #[test]
    fn worker_back_forward_moves_pos() {
        let _p = TestProfile::new("lb_shell_back_fwd");
        let mut w = EngineWorker::new().expect("worker");
        w.navigate("about:home", 800, 1.0);
        w.navigate("about:bookmarks", 800, 1.0);
        assert_eq!(w.pos, 1);
        assert!(w.back(800, 1.0).is_some());
        assert_eq!(w.pos, 0);
        assert!(w.forward(800, 1.0).is_some());
        assert_eq!(w.pos, 1);
        // 履歴末尾で forward は不可
        assert!(w.forward(800, 1.0).is_none());
    }

    /// navigate 失敗はエラーページを overlay に置き履歴へ積まない（reset_scroll=true）
    #[test]
    fn worker_navigate_failure_sets_overlay_not_history() {
        let _p = TestProfile::new("lb_shell_nav_fail");
        let mut w = EngineWorker::new().expect("worker");
        // 存在しない file:// はネット不要で即エラー（DNS/接続を伴わない）
        let ev = w
            .navigate("file:///lb_no_such_file_xyz.html", 800, 1.0)
            .expect("rendered");
        match ev {
            UserEvent::Rendered { reset_scroll, .. } => assert!(reset_scroll),
            _ => panic!("expected Rendered"),
        }
        assert!(w.overlay.is_some(), "エラーは overlay に載る");
        assert_eq!(w.history.len(), 0, "エラーは履歴へ積まない");
    }

    /// reload は履歴位置を保って in-place 置換（len/pos 不変）
    #[test]
    fn worker_reload_replaces_in_place() {
        let _p = TestProfile::new("lb_shell_reload_inplace");
        let mut w = EngineWorker::new().expect("worker");
        w.navigate("about:home", 800, 1.0);
        w.navigate("about:bookmarks", 800, 1.0);
        assert_eq!(w.history.len(), 2);
        assert_eq!(w.pos, 1);
        let ev = w.reload(800, 1.0).expect("rendered");
        match ev {
            // reload は scroll を維持（reset_scroll=false）
            UserEvent::Rendered { reset_scroll, .. } => assert!(!reset_scroll),
            _ => panic!("expected Rendered"),
        }
        assert_eq!(w.history.len(), 2, "reload は履歴を増やさない");
        assert_eq!(w.pos, 1, "履歴位置を保つ");
    }

    /// エラー overlay からの reload 成功は in-place 置換でなく navigate 扱い
    /// （現在の履歴エントリを別 URL で破壊しない——データ損失回帰・roadmap/15）
    #[test]
    fn worker_error_overlay_reload_pushes_not_replaces() {
        let _p = TestProfile::new("lb_shell_overlay_reload");
        let mut w = EngineWorker::new().expect("worker");
        w.navigate("about:home", 800, 1.0); // history=[home], pos=0
        assert_eq!(w.history.len(), 1);
        assert_eq!(w.pos, 0);
        // B への navigate 失敗を模す: final_url=about:bookmarks を指すエラー doc を
        // overlay に載せる（about:bookmarks は reload で internal ページとして成功
        // load でき、ネット不要）。navigate() Err パスと同じ形。
        let err = w.engine.parse_html(
            pagemin::error_page_html("about:bookmarks", "通信エラー", Some(pagemin::HINT_DESKTOP)).as_bytes(),
            "about:bookmarks",
        );
        w.overlay = Some(err);
        // reload 成功 → 現エントリ(home) を壊さず push
        let ev = w.reload(800, 1.0).expect("rendered");
        match ev {
            // 新規到達なので scroll リセット
            UserEvent::Rendered { reset_scroll, .. } => assert!(reset_scroll),
            _ => panic!("expected Rendered"),
        }
        assert!(w.overlay.is_none(), "成功で overlay 解消");
        assert_eq!(w.history.len(), 2, "置換でなく push");
        assert_eq!(w.pos, 1);
        assert_eq!(
            w.history[0].doc.final_url, "about:home",
            "元ページ(A) が履歴に生存する"
        );
        assert_eq!(w.history[1].doc.final_url, "about:bookmarks");
    }

    /// rerender は doc 無しで None・doc ありで reset_scroll=false
    #[test]
    fn worker_rerender_needs_doc() {
        let _p = TestProfile::new("lb_shell_rerender");
        let mut w = EngineWorker::new().expect("worker");
        assert!(w.rerender(800, 1.0).is_none());
        w.navigate("about:home", 800, 1.0);
        match w.rerender(800, 1.0).expect("rendered") {
            UserEvent::Rendered { reset_scroll, .. } => assert!(!reset_scroll),
            _ => panic!("expected Rendered"),
        }
    }

    // --- autofetch-policy（roadmap/21 §6） ---

    /// site_key は http(s) の host を返し、host を持たない URL は None
    #[test]
    fn site_key_extracts_host_only() {
        assert_eq!(site_key("https://example.com/a/b?x=1").as_deref(), Some("example.com"));
        assert_eq!(site_key("http://Sub.Example.COM:8080/").as_deref(), Some("sub.example.com")); // urlmin が host を小文字化
        assert_eq!(site_key("about:home"), None);
        assert_eq!(site_key("file:///tmp/x.html"), None); // file:// は host 空
        assert_eq!(site_key("not a url"), None);
    }

    /// 旧 autofetch_sites → resource_policy 移行: Always 写像・旧キー撤去・
    /// 既存 resource_policy の blacklist を壊さない（roadmap/22 §4）
    #[test]
    fn migrate_autofetch_sites_to_resource_policy() {
        let _p = TestProfile::new("lb_shell_migrate_test");
        {
            // 旧キー autofetch_sites を仕込み、resource_policy には別 site の
            // blacklist を先置き（移行が壊さないことの確認用）
            let mut seed = hal_host::HostStorage::new().expect("storage");
            let legacy = vec![String::from("keep.jp"), String::from("ex.jp")];
            seed.put("autofetch_sites", &serde_json::to_vec(&legacy).unwrap());
            let mut pol = resource_policy::ResourcePolicy::default();
            pol.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
            seed.put("resource_policy", &serde_json::to_vec(&pol).unwrap());
        }
        // worker 構築で移行が走る
        let w = EngineWorker::new().expect("worker");
        let p = w.load_resource_policy();
        assert!(p.is_always("keep.jp"), "移行で Always");
        assert!(p.is_always("ex.jp"), "移行で Always");
        // 既存 blacklist が保持されている（包含読み）
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        // 旧キーは撤去済み（再移行しない）
        assert!(w.load_autofetch_sites().is_empty(), "旧キー撤去");
    }

    /// 既定（policy 空）では auto-fetch が発火せず画像は未取得のまま（非回帰）
    #[test]
    fn navigate_without_policy_does_not_autofetch() {
        let _p = TestProfile::new("lb_shell_noautofetch_test");
        let mut w = EngineWorker::new().expect("worker");
        // 画像付き HTML を about: 経由でなく file:// で読ませるのは面倒なので、
        // parse_html で直接 doc を組み maybe_autofetch を通す（純粋な wiring 確認）
        let mut doc = w.engine.parse_html(
            br#"<body><img src="/a.png"></body>"#,
            "https://ex.jp/",
        );
        w.maybe_autofetch(&mut doc);
        assert!(doc.images.is_empty(), "policy 未設定なら取得しない");
    }

    /// Always＋blacklist の gated 経路（roadmap/22 §3.2）: blacklist した URL だけ
    /// 取得されず、他の候補は取得される。実ファイル（file://）で end-to-end に確認。
    #[test]
    fn always_with_blacklist_fetches_only_allowed() {
        let _p = TestProfile::new("lb_shell_bl_fetch");
        let mut w = EngineWorker::new().expect("worker");
        // repo ルートの実画像 2 枚を指す最小 doc（file:// で解決）
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/");
        let base_url = format!("file://{base}");
        let html =
            br#"<body><img src="img/stripes_48x32.png"><img src="img/photo_48x32.jpg"></body>"#;
        let mut doc = w.engine.parse_html(html, &base_url);
        let manifest = w.engine.image_manifest(&doc);
        assert_eq!(manifest.len(), 2, "候補 2 枚を列挙");
        // host "h" を Always にし、2 枚目（photo）だけ blacklist（解決済み絶対 URL で一致）
        let mut policy = resource_policy::ResourcePolicy::default();
        assert!(policy.toggle_image_always("h"));
        policy.add_blacklist_url("h", &manifest[1].url);
        assert!(!policy.site_blacklist_empty("h"), "gated 経路に入る");
        EngineWorker::fetch_images_for(&w.engine, &w.net, &mut doc, "h", &policy);
        // blacklist していない 1 枚目のみ取得（画像ストア 1・ref 1）
        assert_eq!(doc.images.len(), 1, "blacklist した 1 枚は取得しない");
        assert_eq!(doc.image_refs.len(), 1);
    }

    // --- egress-consent（roadmap/21 §5） ---

    #[test]
    fn egress_consent_page_renders_spec_and_decisions() {
        let u =
            urlmin::Url::parse("https://tracker.example/collect?utm_source=ad&id=9").unwrap();
        let spec = hal_host::build_spec(&u, 443, 443, Some("sid=abc"), &[]);
        let page = pagemin::egress_consent_page(Some(&spec));
        assert!(page.contains("tracker.example"), "遷移先を表示");
        assert!(page.contains("sid=abc"), "運ばれる Cookie を表示");
        assert!(page.contains("utm_source"), "tracking param を表示");
        // 決定リンク 5 種
        assert!(page.contains("about:egress/allow\""));
        assert!(page.contains("about:egress/strip\""));
        assert!(page.contains("about:egress/allow-always"));
        assert!(page.contains("about:egress/strip-always"));
        assert!(page.contains("about:egress/cancel"));
    }

    #[test]
    fn egress_consent_page_empty_is_safe() {
        assert!(pagemin::egress_consent_page(None).contains("確認対象がありません"));
    }

    #[test]
    fn worker_egress_decision_without_pending_falls_back_home() {
        // stale リンク・二重クリック（pending 無し）は home へ安全に落とす（クラッシュしない）
        let _p = TestProfile::new("lb_shell_egress_stale");
        let mut w = EngineWorker::new().expect("worker");
        let ev = w.handle_egress_decision(pagemin::EgressDecision::Allow, 800, 1.0);
        assert!(ev.is_some(), "home を描画");
        assert_eq!(w.display_doc().unwrap().final_url, "about:home");
    }

    #[test]
    fn worker_egress_decision_cancel_returns_to_current() {
        let _p = TestProfile::new("lb_shell_egress_cancel");
        let mut w = EngineWorker::new().expect("worker");
        w.navigate("about:home", 800, 1.0); // 現ページ = home
        // gate 中を模す: pending を積み overlay に consent を載せる
        let u = urlmin::Url::parse("https://b.com/x?utm_source=a").unwrap();
        w.pending_egress = Some(hal_host::build_spec(&u, 443, 443, None, &[]));
        w.pending_egress_top = Some(String::from("https://a.com/"));
        w.overlay = Some(
            w.engine
                .parse_html(pagemin::egress_consent_page(w.pending_egress.as_ref()).as_bytes(), pagemin::EGRESS_PAGE_URL),
        );
        let ev = w.handle_egress_decision(pagemin::EgressDecision::Cancel, 800, 1.0).expect("rendered");
        match ev {
            UserEvent::Rendered { page_url, .. } => assert_eq!(page_url, "about:home"),
            _ => panic!("expected Rendered"),
        }
        assert!(w.overlay.is_none(), "cancel で overlay を畳む");
        assert!(w.pending_egress.is_none(), "pending を消費");
        assert!(w.pending_egress_top.is_none());
    }

    // --- cookie-policy（roadmap/21 §4） ---

    #[test]
    fn cookies_page_renders_policies_cookies_and_links() {
        // 操作 host（request host）は cookie domain と別に渡す（Major-1）
        let hosts = vec![String::from("www.shop.example"), String::from("ads.example")];
        let views = vec![hal_host::CookieView {
            domain: String::from("shop.example"), // Domain 属性＝情報表示のみ
            name: String::from("cart"),
            path: String::from("/"),
            secure: true,
            http_only: false,
            session: false,
        }];
        let policies = vec![(String::from("ads.example"), hal_host::CookiePolicy::Deny)];
        let page = cookies_page(&hosts, &views, &policies);
        // 設定済みポリシー
        assert!(page.contains("ads.example"), "ポリシー済み host を表示");
        assert!(page.contains("拒否"));
        // 保管 cookie（値は出さない・domain は情報表示）
        assert!(page.contains("shop.example"));
        assert!(page.contains("cart"));
        assert!(page.contains("Secure"));
        // 変更リンクは request host に付く（cookie domain には付かない）
        assert!(page.contains("about:cookie/deny/www.shop.example"));
        assert!(page.contains("about:cookie/allow/ads.example"));
        assert!(page.contains("about:cookie/session/www.shop.example"));
        // cookie の Domain 属性（shop.example）を actionable キーにしない（Major-1）
        assert!(!page.contains("about:cookie/deny/shop.example"));
    }

    #[test]
    fn cookies_page_empty_hint() {
        let page = cookies_page(&[], &[], &[]);
        assert!(page.contains("すべて既定"), "ポリシー無しの hint");
        assert!(page.contains("設定対象のサイトがありません"), "操作 host 無しの hint");
        assert!(page.contains("まだありません"), "cookie 無しの hint");
    }

    #[test]
    fn cookies_page_escapes_html() {
        // domain/name は urlmin で衛生化されるが、描画側の escape を防御的に検証
        let views = vec![hal_host::CookieView {
            domain: String::from("e.com"),
            name: String::from("<script>"),
            path: String::from("/"),
            secure: false,
            http_only: false,
            session: true,
        }];
        let page = cookies_page(&[], &views, &[]);
        assert!(!page.contains("<script>"), "cookie 名を escape");
        assert!(page.contains("&lt;script&gt;"));
    }

    #[test]
    fn merge_policy_hosts_dedups_and_sorts() {
        // 操作 host は request host（履歴）∪ 設定済み policy host（Major-1）。純ロジックゆえ
        // env（TestProfile）非依存でテストする（並列フレーク回避＝設計レビュー Minor）。
        let history = vec![
            String::from("www.a.com"),
            String::from("b.com"),
            String::from("www.a.com"), // 重複
        ];
        let policy = vec![String::from("c.com"), String::from("b.com")]; // b.com は履歴と重複
        assert_eq!(
            merge_policy_hosts(&history, &policy),
            vec![String::from("b.com"), String::from("c.com"), String::from("www.a.com")],
            "履歴 host ∪ policy host を重複排除・安定順"
        );
    }

    #[test]
    fn worker_cookie_decision_sets_policy_and_shows_list() {
        let _p = TestProfile::new("lb_shell_cookie_decision");
        let mut w = EngineWorker::new().expect("worker");
        let ev = w.handle_cookie_decision("deny/e.com", 800, 1.0).expect("rendered");
        match ev {
            UserEvent::Rendered { page_url, .. } => assert_eq!(page_url, "about:cookies"),
            _ => panic!("expected Rendered"),
        }
        assert_eq!(
            w.net.cookie_policy_list(),
            vec![(String::from("e.com"), hal_host::CookiePolicy::Deny)],
            "policy が設定される"
        );
    }

    #[test]
    fn worker_cookie_decision_malformed_is_noop() {
        let _p = TestProfile::new("lb_shell_cookie_malformed");
        let mut w = EngineWorker::new().expect("worker");
        // host 欠落・未知トークン・空 host は設定せず一覧へ戻す（クラッシュしない）
        w.handle_cookie_decision("deny", 800, 1.0);
        w.handle_cookie_decision("bogus/e.com", 800, 1.0);
        w.handle_cookie_decision("deny/", 800, 1.0);
        assert!(w.net.cookie_policy_list().is_empty(), "不正形は無視");
    }
}
