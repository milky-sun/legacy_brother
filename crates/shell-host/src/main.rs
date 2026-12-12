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
//!
//! 自動操作（検証用・T-30）: 環境変数 `LB_AUTOSHOT=<命令の file>` と `LB_AUTOSHOT_OUT=<出力 dir>` を
//! 与えると、命令（[`parse_auto_script`]）を順に実行し、`shot` で**窓へ出すのと同じ画素**を PPM に書く。
//! 画面収録の権限が無い端末でも、UI の実際の経路（帯の描き直し・クリック・worker の待ち）を確かめられる。
//! 命令の例は `tools/autoshot/`。

mod legacy_state;

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use hal::Clock;
use shellmin::{
    apply_image_policy, load_all_explicit, site_key, Bookmarks, HistoryLog, ResourcePolicy,
};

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
    // 自動操作（T-30）: 命令を一定間隔の tick で 1 つずつ進める
    if app.auto.is_some() {
        let tick = event_loop.create_proxy();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(30));
            if tick.send_event(UserEvent::AutoTick).is_err() {
                break;
            }
        });
    }
    event_loop.run_app(&mut app).expect("run");
}

// ============================================================
// メッセージ契約（roadmap/10 §4）
// ============================================================

/// UI → worker。render を伴う依頼は現在の width(CSS px)・scale を毎回同梱
/// （HiDPI のモニタ跨ぎで scale が変わるため worker に状態を持たせず UI が真）。
enum Request {
    /// url は UI 正規化済みの確定 URL（scheme 補完・trim 済み）
    /// `from_doc`＝ページの中のリンクからの移動で、クリックしたときの文書の通し番号
    /// （その文書がまだ表示中なら参照元にする＝Referer・architecture/02 §6.6）。入力などは None
    Navigate { url: String, from_doc: Option<u32>, width: u32, scale: f32 },
    Reload { width: u32, scale: f32 },
    Back { width: u32, scale: f32 },
    Forward { width: u32, scale: f32 },
    /// 再フェッチせず再レイアウト（リサイズ・スケール変更）
    Rerender { width: u32, scale: f32 },
    /// 未取得画像プレースホルダのクリック → 当該ノードだけ取得して再 render
    /// （遅延リソース読込——architecture/01 §9）。node は engine の arena index。
    LoadImage { node: usize, width: u32, scale: f32 },
    /// 「今回だけ」全画像取得（現表示 Document・永続しない——architecture/02 §6.5）
    LoadAllImages { width: u32, scale: f32 },
    /// 「この site を常に全取得」を per-site でトグル（host を記憶。ON 化で
    /// 即全取得。以降 navigate 時に自動発火——architecture/02 §6.5 autofetch-policy）
    ToggleAutofetchSite { width: u32, scale: f32 },
    /// 現ページをブックマークへ（worker の display_doc identity を使う）
    AddBookmark,
    /// フォーム部品を押した（architecture/01 §4 forms-get）。node は engine の arena index
    ActivateControl { at: engine::ControlRef, width: u32, scale: f32 },
    /// 文字入力の値を変える。`submit` なら続けて form を送る（Enter）
    SetControlValue { at: engine::ControlRef, value: String, submit: bool, width: u32, scale: f32 },
}

/// worker → UI（EventLoopProxy の user event。すべて Send）
enum UserEvent {
    /// page_url/title は「常に」現表示ページの identity（record 条件付きでない）
    /// `page` はレイアウトと画像の写し。UI はこれだけで帯を描く（architecture/01 §6。worker が
    /// 次のナビの取得で塞がっていても、今のページのスクロールは止まらない）
    Rendered {
        page: engine::Page,
        page_url: String,
        title: String,
        reset_scroll: bool,
    },
    /// worker のフォント読込失敗（fatal——UI は stderr+exit）
    FontError { msg: String },
    /// 自動操作の tick（`LB_AUTOSHOT` のときだけ送られる）
    AutoTick,
    /// 文字入力を押した: UI はキー入力をこの欄へ向ける（Enter で送信・Esc で終える）
    EditControl { at: engine::ControlRef, value: String },
}

/// 自動操作の命令（1 行 1 命令・`#` 以降は注釈）。座標は物理 px。
#[derive(Debug, Clone, PartialEq)]
enum AutoCmd {
    /// 読込中でなく、ページがあるまで待つ（画像のタップ取得は「読込中」を立てないので待たない）
    WaitLoaded,
    /// ミリ秒待つ
    Sleep(u64),
    /// 相対スクロール（ホイールと同じ `scroll_by`）
    Scroll(f32),
    /// 絶対スクロール（`None`＝末尾）
    ScrollTo(Option<f32>),
    /// 同一ページアンカーのリンク（最初の 1 つ）をクリック
    ClickAnchor,
    /// href が指定の文字列で終わるリンクをクリック
    ClickHref(String),
    /// URL へ遷移（アドレスバーから移動するのと同じ）
    Nav(String),
    /// 窓へ出すのと同じ画素を `<出力 dir>/<name>.ppm` に書く
    Shot(String),
    /// n 番目（0 始まり・文書順）のフォーム部品を押す
    ClickControl(usize),
    /// 入力中の欄へ文字を打つ（キー入力と同じ経路）
    Type(String),
    /// 入力中の欄で Enter（送信）
    Enter,
    /// 再読み込み（Cmd+R と同じ）
    Reload,
    /// 戻る（Cmd+[ と同じ）
    Back,
    /// 終了
    Exit,
}

/// 有限の数（NaN・無限を拒む）
fn finite(s: &str) -> Option<f32> {
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// パスの要素 1 つだけの普通の名前か（`..`・`/`・`\\`・`C:` を拒む）
fn is_plain_file_name(s: &str) -> bool {
    let mut it = std::path::Path::new(s).components();
    matches!((it.next(), it.next()), (Some(std::path::Component::Normal(_)), None))
        && !s.contains(['/', '\\', ':'])
}

/// 自動操作の命令の file を読む。知らない命令・引数の誤りは行番号つきの Err。
fn parse_auto_script(text: &str) -> Result<Vec<AutoCmd>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        // 注釈は行頭の `#` か、空白の後の `#`（URL の fragment を切らない）
        let line = match raw.trim_start().strip_prefix('#') {
            Some(_) => "",
            None => raw
                .find(" #")
                .or_else(|| raw.find("\t#"))
                .map(|i| &raw[..i])
                .unwrap_or(raw)
                .trim(),
        };
        if line.is_empty() {
            continue;
        }
        let (cmd, arg) = match line.split_once(char::is_whitespace) {
            Some((c, a)) => (c, a.trim()),
            None => (line, ""),
        };
        let bad = || format!("{} 行目: {raw:?}", i + 1);
        let c = match cmd {
            "wait_loaded" => AutoCmd::WaitLoaded,
            "sleep" => AutoCmd::Sleep(
                arg.parse::<u64>().ok().filter(|&ms| ms <= 600_000).ok_or_else(bad)?,
            ),
            "scroll" => AutoCmd::Scroll(finite(arg).ok_or_else(bad)?),
            "scroll_to" if arg == "end" => AutoCmd::ScrollTo(None),
            "scroll_to" => AutoCmd::ScrollTo(Some(finite(arg).ok_or_else(bad)?)),
            "click_anchor" => AutoCmd::ClickAnchor,
            "click_href" if !arg.is_empty() => AutoCmd::ClickHref(arg.to_string()),
            "nav" if !arg.is_empty() => AutoCmd::Nav(arg.to_string()),
            // 名前は出力 dir の直下の 1 要素だけ（`..`・区切り・ドライブ名を拒む）
            "shot" if is_plain_file_name(arg) => AutoCmd::Shot(arg.to_string()),
            "click_control" => AutoCmd::ClickControl(arg.parse().map_err(|_| bad())?),
            "type" if !arg.is_empty() => AutoCmd::Type(arg.to_string()),
            "enter" => AutoCmd::Enter,
            "reload" => AutoCmd::Reload,
            "back" => AutoCmd::Back,
            "exit" => AutoCmd::Exit,
            _ => return Err(bad()),
        };
        out.push(c);
    }
    Ok(out)
}

/// 自動操作の進行状態
struct Auto {
    queue: VecDeque<AutoCmd>,
    out_dir: std::path::PathBuf,
    /// `Sleep` の待ち終わり
    until: Option<Instant>,
}

/// ページの帯の画素（architecture/01 §6）。UI スレッドが今のページから描く。
struct Band {
    /// 帯の上端のページ座標（物理 px）
    y0: u32,
    width: u32,
    height: u32,
    /// RGBA（width × height × 4）
    pixels: Vec<u8>,
}

/// リンククリックの結果（architecture/01）: 別ページへ navigate か、同一ページ内アンカーへ
/// 絶対スクロールか。
enum ClickAction {
    Navigate(String),
    Anchor(f32),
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
    /// egress gate で停止した hop の送出記述子（同意 overlay 表示中に保持——architecture/02 §6.3）。
    pending_egress: Option<hal_host::RequestSpec>,
    /// gate が起きた元ナビ URL（決定後に再ナビする起点＝arm した top_url と同一）。
    pending_egress_top: Option<String>,
    /// `about:blocklist` の対象（開いた時点のページの host と画像候補・T-11）。
    /// 一覧へ遷移すると表示中の doc は一覧に替わるので、開く瞬間に控えて決定後も使い回す。
    block_subject: Option<pagemin::BlockSubject>,
}

/// load_or_internal の失敗種別。egress gate は「エラー文字列」でなく同意 overlay を出す
/// ため error message と分ける（検知は NetError::EgressBlocked variant 駆動＝設計 Minor-1）。
enum LoadFail {
    /// egress gate 停止（pending_egress は Net から回収済・同意 overlay を出す）。
    Egress,
    /// 通常のロード失敗（エラーページ）。bool＝POST の失敗（再読み込みで取り直さない）
    Message(String, bool),
}

fn load_fail_message(e: engine::LoadError, post: bool) -> LoadFail {
    LoadFail::Message(
        match e {
            engine::LoadError::Net(n) => format!("通信エラー: {n:?}"),
            engine::LoadError::UnsupportedContent(ct) => {
                format!("表示できない Content-Type: {}", ct.unwrap_or_default())
            }
            engine::LoadError::InvalidUrl => String::from("不正な URL"),
        },
        post,
    )
}

impl EngineWorker {
    /// 既定プロファイル（`$LB_PROFILE_DIR` か `~/.legacy_brother/`）で起動する。
    fn new() -> Result<Self, String> {
        Self::with_profile(None)
    }

    /// プロファイルのディレクトリを**引数で**指定して起動する（`None`＝既定）。
    /// テストはプロセス環境（`LB_PROFILE_DIR`）を書き換えずにここへ専用 dir を渡す
    /// ——env はプロセス共有で、dir 名が固定だと**別プロセスのテストとも衝突する**（T-03）。
    fn with_profile(dir: Option<&std::path::Path>) -> Result<Self, String> {
        let open = || match dir {
            Some(d) => hal_host::HostStorage::with_dir(d.to_path_buf()),
            None => hal_host::HostStorage::new(),
        };
        let mut engine = engine::Engine::new();
        let font = hal_host::HostFontProvider::new()
            .map_err(|e| format!("フォント読込失敗: {e}"))?;
        engine.ensure_font(&font).map_err(|e| e.to_string())?;
        let storage = open().map_err(|e| format!("ストレージ初期化失敗: {e}"))?;
        // Net の状態層（Cookie/キャッシュ）用に同じプロファイルの Storage を注入
        // （キーは分離: bookmarks/history と cookies/cache_*——architecture/02 §5.7）
        let net_state = open().map_err(|e| format!("ストレージ初期化失敗: {e}"))?;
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
            block_subject: None,
        };
        // 旧 JSON キー → 行指向 v1 キーへの移行（起動時一度・冪等・implement/37 §1.3）
        legacy_state::migrate_legacy_state(&mut w.storage);
        Ok(w)
    }

    // --- 永続化（値の形は shellmin・byte は hal::Storage）---

    // 読み書きの口（キー・寛容な読み・空でも put）は `shellmin::{load, save, update}`
    // ＝Android shell と同一コード（T-05）。ここは型を固定する薄い別名だけ。

    fn load_bookmarks(&self) -> Bookmarks {
        shellmin::load(&self.storage)
    }

    fn load_history_log(&self) -> HistoryLog {
        shellmin::load(&self.storage)
    }

    /// リソース・フィルタのポリシー（roadmap/22 §4）。判定ロジックは `shellmin`。
    fn load_resource_policy(&self) -> ResourcePolicy {
        shellmin::load(&self.storage)
    }

    fn save_resource_policy(&mut self, p: &ResourcePolicy) {
        shellmin::save(&mut self.storage, p);
    }

    /// 当該 URL の site が「常に全取得」指定なら doc に画像を載せる（blacklist 尊重）
    /// （navigate/reload の成功パスから呼ぶ。engine 既存 API・fetchmin 非依存）。
    fn maybe_autofetch(&mut self, doc: &mut engine::Document) {
        let Some(host) = site_key(&doc.final_url) else {
            return;
        };
        let policy = self.load_resource_policy();
        if policy.is_always(&host) {
            apply_image_policy(&self.engine, &self.net, doc, &host, &policy);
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
        // 重複排除・`about:` の拒否は `shellmin`（両 shell で同じ意味論）
        shellmin::update(&mut self.storage, |b: &mut Bookmarks| b.add(&url, &title));
    }

    /// 成功 load のみ記録（`about:`・エラーは記録しない）。上限適用・内部ページの
    /// 除外は `shellmin::HistoryLog`＝Android shell と同じ意味論。
    fn record_history(&mut self, url: &str, title: &str) {
        let ts = self.clock.unix_millis();
        shellmin::update(&mut self.storage, |h: &mut HistoryLog| h.record(url, title, ts));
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
        let page = self.engine.layout_page(doc, width.max(1), scale);
        Some(UserEvent::Rendered {
            page,
            page_url: doc.final_url.clone(),
            title: doc.title.clone(),
            reset_scroll,
        })
    }

    /// フォーム部品を押した（architecture/01 §4 forms-get）。解釈は `shellmin::press_control`
    /// （Android と同じ）。`at` の文書がもう表示中でなければ何もしない（読込中・戻った後）
    fn activate_control(
        &mut self,
        at: engine::ControlRef,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        let doc = self
            .overlay
            .as_mut()
            .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
        let step = shellmin::press_control(&self.engine, doc, at);
        self.form_step(step, at, width, scale)
    }

    /// 文字入力の値を変え、`submit` なら form を送る（Enter＝implicit submission）。
    /// 値は Document の DOM に残るので、戻るで戻ったときも入力が見える
    fn set_control_value(
        &mut self,
        at: engine::ControlRef,
        value: &str,
        submit: bool,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        let doc = self
            .overlay
            .as_mut()
            .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
        let step = shellmin::commit_text(&self.engine, doc, at, value, submit);
        self.form_step(step, at, width, scale)
    }

    fn form_step(
        &mut self,
        step: shellmin::FormStep,
        at: engine::ControlRef,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        match step {
            shellmin::FormStep::Edit { value, .. } => Some(UserEvent::EditControl { at, value }),
            shellmin::FormStep::Rerender => self.make_rendered(width, scale, false),
            shellmin::FormStep::Navigate(url) => {
                self.navigate_from_page(&url, Some(at.doc), None, width, scale)
            }
            // body はこの呼び出しの中だけに置く（履歴・ログ・永続に残さない）
            shellmin::FormStep::Post { url, body } => {
                self.navigate_from_page(&url, Some(at.doc), Some(&body), width, scale)
            }
            // 送れなかった・何もしなかったときも描き直して Rendered を返す: UI の「読込中」
            // （Enter で立てる）は Rendered でしか戻らず、入れた値も描き直す必要がある
            // （レビュー R-1・R-2）
            shellmin::FormStep::Unsupported => {
                eprintln!("フォーム: この送信は未対応（POST など）");
                self.make_rendered(width, scale, false)
            }
            shellmin::FormStep::Nothing => self.make_rendered(width, scale, false),
        }
    }

    /// URL へ移動。成功は履歴に push・失敗はエラーページ（積まない）。
    /// `about:egress/*` は同意決定の傍受（リンククリック由来・architecture/02 §6.3）。
    fn navigate(&mut self, url: &str, width: u32, scale: f32) -> Option<UserEvent> {
        self.navigate_with(url, None, None, width, scale)
    }

    /// ページの中のリンク・フォームからの移動。`from_doc`（クリックしたときの文書）が今も
    /// 履歴の表示中の文書なら、その最終 URL を参照元にする（Referer・architecture/02 §6.6。送るかは
    /// Net の規則）。エラーページ・同意ページの上、読込中に文書が替わった後は付けない
    fn navigate_from_page(
        &mut self,
        url: &str,
        from_doc: Option<u32>,
        post: Option<&[u8]>,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        let referrer = match (&self.overlay, from_doc) {
            (None, Some(serial)) => self
                .history
                .get(self.pos)
                .filter(|e| e.doc.serial == serial)
                .map(|e| e.doc.final_url.clone()),
            _ => None,
        };
        // POST は文書が替わっていたら送らない（押した form の文書でない文書から送らない）
        if post.is_some() && referrer.is_none() {
            return self.make_rendered(width, scale, false);
        }
        self.navigate_with(url, referrer.as_deref(), post, width, scale)
    }

    fn navigate_with(
        &mut self,
        url: &str,
        referrer: Option<&str>,
        post: Option<&[u8]>,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        if post.is_some() {
            let loaded = self.load_or_internal(url, referrer, post);
            return self.finish_navigation(url, loaded, width, scale);
        }
        if let Some(suffix) = url.strip_prefix(pagemin::EGRESS_PREFIX) {
            // 綴り→決定の解釈は pagemin が唯一の正（生成側と同じ 1 箇所・未知は Cancel）
            let decision = pagemin::EgressDecision::parse_suffix(suffix);
            return self.handle_egress_decision(decision, width, scale);
        }
        // cookie ポリシー決定の傍受（`about:cookie/<policy>/<host>`・architecture/02 §6.2）。
        // `about:cookies`（複数形＝一覧ページ）とは prefix が異なる（綴りは pagemin が正）。
        if let Some(rest) = url.strip_prefix(pagemin::COOKIE_PREFIX) {
            return self.handle_cookie_decision(rest, width, scale);
        }
        // request-spec forward: 再送リンク傍受（`about:request/<action>/<idx>[/<paramidx>]`）。
        // `about:network`（一覧ページ）とは prefix が異なる（綴りは pagemin が正）。
        if let Some(rest) = url.strip_prefix(pagemin::REQUEST_PREFIX) {
            return self.handle_resend(rest, width, scale);
        }
        // ブックマーク/履歴の決定リンク（closure `android-shell-state`・両 shell 共通）。
        // これが無いと**共有ページの「削除」「すべて消す」が押せるのに効かない**
        // ——architecture/01 §7 で塞いだ欠陥（3 closure ぶんの UI が黙って死んでいた）と同じ形。
        if let Some(rest) = url.strip_prefix(pagemin::BOOKMARK_PREFIX) {
            return self.handle_bookmark_decision(rest, width, scale);
        }
        // 一覧 `about:history` は prefix `about:history/` に**一致しない**（`/` の有無）ので
        // 傍受に食われない。確認ページ `about:history-clear` も同様（綴りを分けた理由＝
        // ハンドラ自身の着地先を prefix 配下に置かない・DEVELOPMENT §4.1-6）。
        // 綴りの不変条件は `pagemin` の `confirm_page_url_is_not_under_decision_prefix` が固定する。
        if let Some(rest) = url.strip_prefix(pagemin::HISTORY_PREFIX) {
            return self.handle_history_decision(rest, width, scale);
        }
        // 画像のブロック（T-11）。一覧 `about:blocklist` は prefix `about:block/` の下に無い。
        if let Some(rest) = url.strip_prefix(pagemin::BLOCK_PREFIX) {
            return self.handle_block_decision(rest, width, scale);
        }
        if url == pagemin::BLOCKLIST_PAGE_URL {
            // 遷移で表示中の doc が一覧に替わる前に対象を控える
            let prev = self.block_subject.take();
            self.block_subject =
                pagemin::capture_block_subject(&self.engine, self.display_doc(), prev);
        }
        let loaded = self.load_or_internal(url, referrer, None);
        self.finish_navigation(url, loaded, width, scale)
    }

    /// 読み込みの結果を表示する（成功は履歴に push・失敗はエラーページ）
    fn finish_navigation(
        &mut self,
        url: &str,
        loaded: Result<engine::Document, LoadFail>,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        match loaded {
            Ok(mut doc) => {
                self.record_history(&doc.final_url, &doc.title);
                // 「常に全取得」site なら push 前に全画像を載せる（architecture/02 §6.5）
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
            Err(LoadFail::Message(msg, post)) => {
                let html = pagemin::error_page_html(url, &msg, Some(pagemin::HINT_DESKTOP));
                let mut doc = self.engine.parse_html(html.as_bytes(), url);
                // POST の失敗の表示も再読み込みで取り直さない（取り直すと GET になる）
                doc.post_result = post;
                self.overlay = Some(doc);
                self.make_rendered(width, scale, true)
            }
        }
    }

    fn load_or_internal(
        &mut self,
        url: &str,
        referrer: Option<&str>,
        post: Option<&[u8]>,
    ) -> Result<engine::Document, LoadFail> {
        if let Some(body) = post {
            // POST は egress gate で止めない（同意からの再ナビは GET になり body を失う・POST を
            // 再送もしない）。gate を arm しない＝redirect の別サイトの hop は非対話の Strip 側
            // （Cookie を落とす・追跡パラメータを外す）に倒れる（architecture/02 §6.6）
            let req = hal::Request {
                url,
                initiator: referrer,
                top_level: true,
                post: Some((body, engine::FORM_URLENCODED)),
                redirected_from: None,
            };
            return self.engine.load_request(&req, &self.net).map_err(|e| load_fail_message(e, true));
        }
        if let Some(page) = self.internal_page_html(url) {
            return Ok(self.engine.parse_html(page.as_bytes(), url));
        }
        // egress gate: この top-level URL をアンカー（engine.load へ渡すのと byte 同一・
        // architecture/02 §6.3 の配線不変条件）。サブリソース（CSS/画像）は別 URL ゆえ非対話。
        self.net.arm_egress_gate(Some(url));
        let loaded = self.engine.load_from(url, referrer, &self.net);
        // arm の寿命は 1 ナビゲーション（Android と同じ・T-05）。残すと、後のサブリソース取得
        // （`load_image`）の URL が偶然この top-level と一致したとき gate が立ち画像だけ黙って
        // 落ちる。解除は pending を消さない（下の EgressBlocked で回収する——NetState の契約）。
        self.net.arm_egress_gate(None);
        match loaded {
            Ok(doc) => Ok(doc),
            // 検知は take_pending の Some でなく NetError variant で駆動（stale 誤起動を防ぐ
            // ＝設計 Minor-1）。gate hop の spec をここで回収して pending へ移す。
            Err(engine::LoadError::Net(hal::NetError::EgressBlocked)) => {
                self.pending_egress = self.net.take_pending_request();
                self.pending_egress_top = Some(url.to_string());
                Err(LoadFail::Egress)
            }
            Err(e) => Err(load_fail_message(e, false)),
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

    /// cookie の決定（architecture/02 §6.2）。`rest` は `<policy_token>/<request host>`（policy・鍵は
    /// request host）か `withhold|send/<domain>/<name>`（送らない・鍵は Cookie の (domain, name)＝Jar の
    /// 照合と同じ。percent-encode）。綴りの解釈は pagemin。設定後 about:cookies を再描画する。
    fn handle_cookie_decision(
        &mut self,
        rest: &str,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        // 不正形（host 欠落・未知トークン・host 空）は設定せず一覧へ戻す（安全側）。
        // 綴りの解釈は pagemin が唯一の正（生成側と同じ 1 箇所）。
        if let Some((policy, host)) = pagemin::parse_cookie_decision(rest) {
            self.net.set_cookie_policy(host, policy);
        } else if let Some((withheld, domain, name)) = pagemin::parse_cookie_send_decision(rest) {
            self.net.set_cookie_withheld(&domain, &name, withheld);
        }
        self.navigate(pagemin::COOKIES_PAGE_URL, width, scale)
    }

    /// ブックマークの決定（`about:bookmark/add` ／ `remove/<idx>`）。
    /// **追加対象は表示中の doc**（`add_bookmark` と同経路＝Cmd+D と同じ意味論）。
    /// 不正形・範囲外は何もせず一覧へ（安全側）。綴りの解釈は pagemin が唯一の正。
    fn handle_bookmark_decision(
        &mut self,
        rest: &str,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        match pagemin::parse_bookmark_decision(rest) {
            Some(pagemin::BookmarkAction::Add) => self.add_bookmark(),
            Some(pagemin::BookmarkAction::Remove(idx)) => {
                shellmin::update(&mut self.storage, |b: &mut Bookmarks| b.remove(idx));
            }
            None => {}
        }
        self.navigate(pagemin::BOOKMARKS_PAGE_URL, width, scale)
    }

    /// 履歴の決定（`about:history/clear`＝**実行**）。1 段目（確認ページ
    /// `about:history-clear`）はただのページ遷移でここへは来ない——確認ページを決定 prefix の
    /// 下に置くと、ハンドラが自分自身へ再ナビして無限再帰する（実装中に stack overflow で検出）。
    /// 消去は `Storage::remove` でなく**空の v1 blob を put**（キーの存在＝移行済みの証拠）。
    fn handle_history_decision(
        &mut self,
        rest: &str,
        width: u32,
        scale: f32,
    ) -> Option<UserEvent> {
        match pagemin::parse_history_decision(rest) {
            Some(pagemin::HistoryAction::Clear) => {
                shellmin::update(&mut self.storage, |h: &mut HistoryLog| {
                    h.clear();
                    true // 空でも put（キーの存在＝移行済みの証拠）
                });
            }
            None => {}
        }
        self.navigate(pagemin::HISTORY_PAGE_URL, width, scale)
    }

    /// 画像のブロックの決定（`about:block/<add|remove|promote>/<idx>`・T-11）。解釈と適用は
    /// pagemin（Android と同じコード）。変えたときだけ保存し、一覧へ戻る（対象は控えを使う）。
    fn handle_block_decision(&mut self, rest: &str, width: u32, scale: f32) -> Option<UserEvent> {
        if let (Some(action), Some(subject)) =
            (pagemin::parse_block_decision(rest), self.block_subject.clone())
        {
            let mut policy = self.load_resource_policy();
            if pagemin::apply_block_action(&mut policy, &subject, action) {
                self.save_resource_policy(&policy);
            }
        }
        self.navigate(pagemin::BLOCKLIST_PAGE_URL, width, scale)
    }

    /// request-spec forward の再送（`about:request/<action>/<idx>[/<paramidx>]` リンク由来・
    /// architecture/02 §6.4）。ログ済み spec を drop/strip 編集して `fetch_spec` で再送し、帰結を
    /// about:network の新しいログ行で見せる。不正形・範囲外・spec 無しは安全 no-op で一覧へ。
    fn handle_resend(&mut self, rest: &str, width: u32, scale: f32) -> Option<UserEvent> {
        // 解釈・ログ参照・編集は `pagemin::resend_spec` が唯一の正（両 shell 共有・T-05）。
        // None＝再送しない（範囲外・spec 無し・不正形）。
        if let Some(spec) = pagemin::resend_spec(rest, &self.net.request_log()) {
            // 帰結はログに残る（戻り値は破棄・再送結果の描画は範囲外＝implement/32 §0）。
            let _ = self.net.fetch_spec(&spec);
        }
        self.navigate(pagemin::NETWORK_PAGE_URL, width, scale)
    }

    fn reload(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let (url, post_result) = self.display_doc().map(|d| (d.final_url.clone(), d.post_result))?;
        if url.is_empty() {
            return None;
        }
        // フォームの送信（POST）の結果は取り直さない（POST の再送も、黙って GET にもしない・
        // architecture/02 §6.6）。知らせを overlay で出す（戻るで結果へ戻れる）
        if post_result {
            let html = pagemin::post_result_notice_html(&url);
            let mut doc = self.engine.parse_html(html.as_bytes(), &url);
            doc.post_result = true;
            self.overlay = Some(doc);
            return self.make_rendered(width, scale, false);
        }
        // overlay 有無は成功パスのクリアより前に捕える（roadmap/15）。
        // overlay あり＝エラー表示中のため、reload 対象 URL は現在の履歴
        // エントリ（overlay 越しに隠れている別ページ）ではなく overlay（失敗
        // した別 URL）を指す。成功したら「その別 URL への navigate が成功した」
        // のと等価なので、in-place 置換せず navigate 扱いで積む（現エントリ保全）。
        let from_overlay = self.overlay.is_some();
        // リロード＝fresh でもキャッシュ検証を強制（寿命はこのナビゲーション
        // 単位・解除は shell 責務——architecture/02 §5.6）
        self.net.set_force_revalidate(true);
        let ev = match self.load_or_internal(&url, None, None) {
            Ok(mut doc) => {
                self.overlay = None;
                // reload も fresh load ゆえ「常に全取得」site を尊重（architecture/02 §6.5）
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
            Err(LoadFail::Message(msg, _)) => {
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

    /// 未取得画像プレースホルダのクリック取得（architecture/01 §9）。現表示 Document の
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

    /// 「今回だけ」全画像取得（architecture/02 §6.5）。blacklist は守る（T-11・
    /// `shellmin::load_all_explicit`）。現スクロールのまま再 render（永続しない）。
    fn load_all_now(&mut self, width: u32, scale: f32) -> Option<UserEvent> {
        let policy = self.load_resource_policy();
        let doc = self
            .overlay
            .as_mut()
            .or_else(|| self.history.get_mut(self.pos).map(|e| &mut e.doc))?;
        load_all_explicit(&self.engine, &self.net, doc, &policy);
        self.make_rendered(width, scale, false)
    }

    /// 「この site を常に全取得」をトグル（roadmap/22 §4・前身 architecture/02 §6.5）。現表示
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
            apply_image_policy(&self.engine, &self.net, doc, &host, &policy);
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
                 Cmd+Shift+I: この site を常に全取得 / Cmd+J: 画像のブロック</li>\
                 <li>Cmd+K: Cookie 設定（サイト別 許可/拒否/セッション）</li>\
                 <li><a href=\"about:network\">about:network</a>: 通信ログ（診断） / \
                 <a href=\"about:cookies\">about:cookies</a>: Cookie 設定</li>\
                 </ul>\
                 <p><a href=\"https://example.com/\">example.com を開く</a></p>\
                 </body></html>",
            )),
            pagemin::BOOKMARKS_PAGE_URL => Some(pagemin::bookmarks_page(
                self.load_bookmarks().list(),
                pagemin::HINT_ADD_DESKTOP,
            )),
            pagemin::HISTORY_PAGE_URL => Some(pagemin::history_page(self.load_history_log().list())),
            pagemin::BLOCKLIST_PAGE_URL => Some(pagemin::blocklist_page(
                self.block_subject.as_ref(),
                &self.load_resource_policy(),
            )),
            pagemin::HISTORY_CLEAR_PAGE_URL => Some(pagemin::history_clear_confirm_page(
                self.load_history_log().len(),
            )),
            // net-inspector（roadmap/22 §7.3・architecture/02 §6.4）: Net 実装内の fetch ログを
            // dogfood レンダリング。about: は net を経由せず組む（load_or_internal）ゆえ
            // 自分自身をログ汚染しない。
            pagemin::NETWORK_PAGE_URL => Some(pagemin::network_page(&self.net.request_log())),
            // cookie-policy（architecture/02 §6.2）: per-host 可否設定＋保管 cookie 一覧を
            // dogfood レンダリング。about: は net を経由しないゆえ自分自身に cookie は無い。
            pagemin::COOKIES_PAGE_URL => Some(pagemin::cookies_page(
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
        // host shell は表示予算を設けない（デスクトップの画面で押せる）。Android は
        // 一覧の長さ＝タップ対象の数ゆえ新しい順に上限を掛ける（`Session::MAX_POLICY_HOSTS`）
        // ——資源/可読性の予算は OS 依存の量なので共有 crate で縛らない（implement/37 §2.6）。
        let history_hosts: Vec<String> = self
            .load_history_log()
            .list()
            .iter()
            .filter_map(|r| site_key(&r.url))
            .collect();
        let policy_hosts: Vec<String> = self
            .net
            .cookie_policy_list()
            .into_iter()
            .map(|(h, _)| h)
            .collect();
        pagemin::merge_policy_hosts(&history_hosts, &policy_hosts)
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
            Request::Navigate { url, from_doc, width, scale } => {
                w.navigate_from_page(&url, from_doc, None, width, scale)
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
            Request::ActivateControl { at, width, scale } => w.activate_control(at, width, scale),
            Request::SetControlValue { at, value, submit, width, scale } => {
                w.set_control_value(at, &value, submit, width, scale)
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
    /// 直近ページのレイアウト（max_scroll・hit_link 用の複製。画素は持たない）
    page: Option<engine::Page>,
    /// 今のページの帯（blit 用・architecture/01 §6）。`chrome_engine` で `page` から描く
    band: Option<Band>,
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
    /// 自動操作（`LB_AUTOSHOT`・T-30）。無ければ通常の操作だけ
    auto: Option<Auto>,
    /// 入力中のフォームの文字入力（node・今の値）。Some の間、文字キーはこの欄へ行く
    editing: Option<(engine::ControlRef, String)>,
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
        let auto = match std::env::var_os("LB_AUTOSHOT") {
            None => None,
            Some(path) => {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("LB_AUTOSHOT を読めない: {e}"))?;
                let queue = parse_auto_script(&text)?.into();
                let out_dir = std::env::var_os("LB_AUTOSHOT_OUT")
                    .map(std::path::PathBuf::from)
                    .ok_or("LB_AUTOSHOT_OUT が無い")?;
                Some(Auto {
                    queue,
                    out_dir,
                    until: None,
                })
            }
        };
        Ok(App {
            window: None,
            surface: None,
            chrome_engine,
            to_worker,
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            initial_url,
            page: None,
            band: None,
            scroll: 0.0,
            address_input: String::new(),
            address_dirty: false,
            page_url: String::new(),
            title: String::from("legacy_brother"),
            loading: false,
            resize_inflight: false,
            resize_pending: false,
            auto,
            editing: None,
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
        let fh = self.page.as_ref().map(|p| p.height).unwrap_or(0) as f32;
        (fh - self.view_height() as f32).max(0.0)
    }

    /// ページ座標クリックのヒットテスト → クリック結果（navigate or 同一ページアンカー）
    fn hit_link(&self, page_x: f32, page_y: f32) -> Option<ClickAction> {
        let page = self.page.as_ref()?;
        for l in &page.links {
            if l.rect.contains(page_x, page_y) {
                return Some(match l.anchor_y {
                    Some(y) => ClickAction::Anchor(y),
                    None => ClickAction::Navigate(l.href.clone()),
                });
            }
        }
        None
    }

    /// 未取得画像プレースホルダのヒットテスト → 対象ノード（architecture/01 §9）。
    /// リンク判定の後に呼ぶ（`<a><img></a>` は遷移が優先）。
    fn hit_image(&self, page_x: f32, page_y: f32) -> Option<usize> {
        self.page.as_ref()?.image_at(page_x, page_y)
    }

    // --- worker への依頼 ---

    fn dispatch(&self, req: Request) {
        // 通常の worker 停止はプロセス終了間際だが、panic 由来の停止は
        // ここでしか気づけない（依頼が無反応化する）ので stderr へ記録
        if self.to_worker.send(req).is_err() {
            eprintln!("worker への依頼送信に失敗（worker 停止）");
        }
    }

    /// アドレスバー入力の解釈（URL なら scheme を補い、それ以外は検索＝shellmin::address）→ Navigate 送出
    fn go(&mut self) {
        if let Some(url) = shellmin::address::interpret(&self.address_input) {
            self.nav_url(url);
        }
    }

    /// 確定 URL への遷移依頼（入力・about: 遷移・go 共通。参照元なし）
    fn nav_url(&mut self, url: String) {
        self.nav_url_with(url, None);
    }

    /// `from_doc`＝ページの中のリンクから（クリックした文書の通し番号・参照元に使う）
    fn nav_url_with(&mut self, url: String, from_doc: Option<u32>) {
        self.address_dirty = false;
        self.loading = true;
        self.editing = None; // 別の文書へ移るので入力は終える
        self.dispatch(Request::Navigate {
            url,
            from_doc,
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

    /// ツールバーの Frame（chrome 専用 engine で描く＝worker の load 中も応答）
    fn toolbar_frame(&mut self) -> engine::Frame {
        let css_width = self.css_width();
        let scale = self.scale();
        let hint = if self.loading {
            "[読込中] "
        } else if self.editing.is_some() {
            "[入力中・Enter で送信・Esc で終える] "
        } else {
            ""
        };
        let html = toolbar_html(&self.address_input, hint);
        let tb_doc = self.chrome_engine.parse_html(html.as_bytes(), "about:toolbar");
        self.chrome_engine.render(&tb_doc, css_width, scale)
    }

    fn redraw(&mut self) {
        // 借用衝突を避けるため surface を借りる前に諸量を確定
        let toolbar_h = self.toolbar_h();
        let tb = self.toolbar_frame();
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
        compose_window(&mut buf, w, h, toolbar_h, &tb, self.band.as_ref(), self.scroll);
        let _ = buf.present();
    }

    /// 窓の内容をクリック（ツールバーより下＝ページ）。マウスと自動操作の共通の経路
    fn click_at(&mut self, x: f32, y: f32) {
        // 欄の外（ツールバーを含む）を押したら入力を終える（欄を押し直したら下で入り直す）
        self.editing = None;
        let tb = self.toolbar_h() as f32;
        if y < tb {
            return;
        }
        // カーソルもリンク領域も物理 px（scale 済み）で一致
        let page_y = y - tb + self.scroll;
        if let Some(action) = self.hit_link(x, page_y) {
            match action {
                ClickAction::Navigate(href) => {
                    let from = self.page.as_ref().map(|p| p.doc);
                    self.nav_url_with(href, from)
                }
                // 同一ページアンカー: 再フェッチせずその場で絶対スクロール（architecture/01）
                ClickAction::Anchor(y) => {
                    self.scroll = y.clamp(0.0, self.max_scroll());
                    self.ensure_band();
                }
            }
            self.request_redraw();
        } else if let Some(at) = self
            .page
            .as_ref()
            .and_then(|p| p.control_at(x, page_y))
            .map(|c| c.target())
        {
            // フォーム部品（architecture/01 §4 forms-get）: 判定と状態の変化は worker の engine。
            // 指し先は文書の通し番号つき＝読込中に文書が替わっていれば worker 側で効かない
            self.dispatch(Request::ActivateControl {
                at,
                width: self.css_width(),
                scale: self.scale(),
            });
            self.request_redraw();
        } else if let Some(node) = self.hit_image(x, page_y) {
            // 未取得画像プレースホルダ: 当該ノードだけ取得依頼（architecture/01 §9）
            self.dispatch(Request::LoadImage {
                node,
                width: self.css_width(),
                scale: self.scale(),
            });
        }
    }

    /// 自動操作を 1 歩進める（tick ごと）。待ちの間は何もしない
    fn auto_step(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            return;
        }
        let Some(auto) = self.auto.as_mut() else {
            return;
        };
        if let Some(t) = auto.until {
            if Instant::now() < t {
                return;
            }
            auto.until = None;
        }
        let Some(cmd) = auto.queue.front().cloned() else {
            return;
        };
        if cmd == AutoCmd::WaitLoaded && (self.loading || self.page.is_none()) {
            return;
        }
        if let Some(a) = self.auto.as_mut() {
            a.queue.pop_front();
        }
        match cmd {
            AutoCmd::WaitLoaded => {}
            AutoCmd::Sleep(ms) => {
                if let Some(a) = self.auto.as_mut() {
                    a.until = Some(Instant::now() + Duration::from_millis(ms));
                }
            }
            AutoCmd::Scroll(dy) => self.scroll_by(dy),
            AutoCmd::ScrollTo(y) => {
                let max = self.max_scroll();
                self.scroll = y.unwrap_or(max).clamp(0.0, max);
                self.ensure_band();
            }
            AutoCmd::ClickAnchor | AutoCmd::ClickHref(_) => {
                let target = self.page.as_ref().and_then(|p| {
                    p.links
                        .iter()
                        .find(|l| match &cmd {
                            AutoCmd::ClickAnchor => l.anchor_y.is_some(),
                            AutoCmd::ClickHref(h) => l.anchor_y.is_none() && l.href.ends_with(h.as_str()),
                            _ => false,
                        })
                        .map(|l| (l.rect.x + l.rect.w / 2.0, l.rect.y + l.rect.h / 2.0))
                });
                match target {
                    Some((px, py)) => {
                        // リンクが見えるところまでスクロールし、窓の座標でクリックする
                        let view_h = self.view_height() as f32;
                        if py < self.scroll || py >= self.scroll + view_h {
                            self.scroll = (py - view_h / 2.0).clamp(0.0, self.max_scroll());
                            self.ensure_band();
                        }
                        let wy = py - self.scroll + self.toolbar_h() as f32;
                        eprintln!("auto: click ({px:.0}, {wy:.0})");
                        self.click_at(px, wy);
                    }
                    None => eprintln!("auto: {cmd:?} のリンクが無い"),
                }
            }
            AutoCmd::ClickControl(n) => {
                let target = self
                    .page
                    .as_ref()
                    .and_then(|p| p.controls.get(n))
                    .map(|c| (c.rect.x + c.rect.w / 2.0, c.rect.y + c.rect.h / 2.0));
                match target {
                    Some((px, py)) => {
                        let view_h = self.view_height() as f32;
                        if py < self.scroll || py >= self.scroll + view_h {
                            self.scroll = (py - view_h / 2.0).clamp(0.0, self.max_scroll());
                            self.ensure_band();
                        }
                        let wy = py - self.scroll + self.toolbar_h() as f32;
                        eprintln!("auto: click control {n} ({px:.0}, {wy:.0})");
                        self.click_at(px, wy);
                    }
                    None => eprintln!("auto: フォーム部品 {n} が無い"),
                }
            }
            AutoCmd::Type(text) => self.field_type(&text),
            AutoCmd::Enter => self.field_enter(),
            AutoCmd::Reload if self.page.is_some() => {
                let (width, scale) = (self.css_width(), self.scale());
                self.address_dirty = false;
                self.loading = true;
                self.dispatch(Request::Reload { width, scale });
            }
            AutoCmd::Reload => eprintln!("auto: ページが無いので reload しない"),
            AutoCmd::Back => {
                let (width, scale) = (self.css_width(), self.scale());
                self.address_dirty = false;
                self.dispatch(Request::Back { width, scale });
            }
            AutoCmd::Nav(url) => {
                self.address_input = url;
                self.go();
            }
            AutoCmd::Shot(name) => self.auto_shot(&name),
            AutoCmd::Exit => el.exit(),
        }
        self.request_redraw();
    }

    /// 窓へ出すのと同じ画素（`compose_window`）を PPM に書き、状態を stderr に出す
    fn auto_shot(&mut self, name: &str) {
        let Some(window) = &self.window else {
            return;
        };
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let toolbar_h = self.toolbar_h();
        let tb = self.toolbar_frame();
        let mut buf = vec![0u32; (w * h) as usize];
        compose_window(&mut buf, w, h, toolbar_h, &tb, self.band.as_ref(), self.scroll);
        let Some(auto) = &self.auto else {
            return;
        };
        let path = auto.out_dir.join(format!("{name}.ppm"));
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        for px in &buf {
            ppm.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, *px as u8]);
        }
        match std::fs::write(&path, ppm) {
            Ok(()) => eprintln!(
                "auto: shot {name} {w}x{h} scroll={:.0} max={:.0} band={:?} page_h={} loading={} url={}",
                self.scroll,
                self.max_scroll(),
                self.band.as_ref().map(|b| (b.y0, b.height)),
                self.page.as_ref().map(|p| p.height).unwrap_or(0),
                self.loading,
                self.page_url,
            ),
            Err(e) => eprintln!("auto: shot {name} を書けない: {e}"),
        }
    }

    fn handle_key(&mut self, key: Key, el: &ActiveEventLoop) {
        let _ = el;
        let line = SCROLL_LINE_PX * self.scale();
        let cmd = self.mods.super_key() || self.mods.control_key();
        let alt = self.mods.alt_key();
        let scale = self.scale();
        let width = self.css_width();
        if self.editing.is_some() && !cmd {
            match &key {
                Key::Named(NamedKey::Enter) => self.field_enter(),
                Key::Named(NamedKey::Escape) => self.editing = None,
                Key::Named(NamedKey::Backspace) => {
                    if let Some((_, v)) = &mut self.editing {
                        v.pop();
                    }
                    self.field_send(false);
                }
                Key::Named(NamedKey::Space) => self.field_type(" "),
                Key::Character(s) => {
                    let s = s.to_string();
                    self.field_type(&s);
                }
                _ => {}
            }
            self.request_redraw();
            return;
        }
        // Cmd の操作（戻る・進む・リロードなど）は入力を終える。文書が替わり得るので
        // 古い欄へ文字を送り続けない（送っても ControlRef が効かないが、UI も揃える）
        if cmd {
            self.editing = None;
        }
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
                        "r" if self.page.is_some() => {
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
                        // 画像のブロック（T-11）。表示中のページを対象に一覧を開く
                        "j" => self.nav_url(String::from(pagemin::BLOCKLIST_PAGE_URL)),
                        // 全画像取得（architecture/02 §6.5）: Cmd+I=今回だけ /
                        // Cmd+Shift+I=この site を常に。未表示は no-op（LoadImage
                        // と同様 loading フラグは立てない＝素早い再 render）
                        "i" | "I" if self.page.is_some() => {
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

    /// 入力中の欄へ文字を足す（制御文字は落とす）
    fn field_type(&mut self, s: &str) {
        if let Some((_, v)) = &mut self.editing {
            v.extend(s.chars().filter(|c| !c.is_control()));
        }
        self.field_send(false);
    }

    /// 入力中の欄を送る（Enter）。入力は終える
    fn field_enter(&mut self) {
        self.field_send(true);
        self.editing = None;
    }

    /// 入力中の欄の値を worker へ渡す（`submit` なら form を送る）
    fn field_send(&mut self, submit: bool) {
        let Some((at, value)) = self.editing.clone() else {
            return;
        };
        if submit {
            self.loading = true;
        }
        self.dispatch(Request::SetControlValue {
            at,
            value,
            submit,
            width: self.css_width(),
            scale: self.scale(),
        });
    }

    fn scroll_by(&mut self, dy: f32) {
        let max = self.max_scroll();
        self.scroll = (self.scroll + dy).clamp(0.0, max);
        self.ensure_band();
    }

    /// 見える範囲が今の帯からはみ出していたら、見える範囲のまわりに帯を描き直す
    /// （architecture/01 §6）。描くのは UI の `chrome_engine`（同じフォント）で、worker を待たない。
    fn ensure_band(&mut self) {
        let scroll = self.scroll.max(0.0) as u32;
        let view_h = self.view_height();
        let Some(page) = &self.page else {
            return;
        };
        if self
            .band
            .as_ref()
            .is_some_and(|b| shellmin::band_covers(b.y0, b.height, scroll, view_h, page.height))
        {
            return;
        }
        let (y0, height) = shellmin::band_around(scroll, view_h, page.height);
        let pixels = self.chrome_engine.paint_band(page, y0, height);
        self.band = Some(Band {
            y0,
            width: page.width,
            height,
            pixels,
        });
    }
}

/// 窓の 1 枚を組む（白で初期化 → ツールバー → 区切り線 → 帯のうち見える範囲）。
/// 窓へ出す `redraw` と自動操作の撮影 `auto_shot` が同じこの関数を使う。
fn compose_window(
    buf: &mut [u32],
    w: u32,
    h: u32,
    toolbar_h: u32,
    tb: &engine::Frame,
    band: Option<&Band>,
    scroll: f32,
) {
    buf.fill(0x00FFFFFF);
    for y in 0..toolbar_h.min(h) {
        let row = &mut buf[(y * w) as usize..((y + 1) * w) as usize];
        row.fill(0x00DDDDDD);
    }
    blit_rgba(buf, w, h, &tb.pixels, tb.width, tb.height, 0, 0, toolbar_h);
    if toolbar_h > 0 && toolbar_h <= h {
        let y = toolbar_h - 1;
        buf[(y * w) as usize..((y + 1) * w) as usize].fill(0x00888888);
    }
    // ページ本体（帯のうち見える範囲を blit。帯の外は白のまま＝次の帯を待つ）
    if let Some(band) = band {
        let scroll = scroll.max(0.0) as u32;
        let (src_off, dst_y0) = if scroll >= band.y0 {
            (scroll - band.y0, toolbar_h)
        } else {
            (0, toolbar_h.saturating_add(band.y0 - scroll))
        };
        blit_rgba(buf, w, h, &band.pixels, band.width, band.height, src_off, dst_y0, h);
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
    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Rendered {
                page,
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
                self.page = Some(page);
                self.band = None; // 前のページの帯は捨て、下の ensure_band で描き直す
                if reset_scroll {
                    self.editing = None; // 別のページへ移った
                    self.scroll = 0.0;
                } else {
                    let max = self.max_scroll();
                    self.scroll = self.scroll.clamp(0.0, max);
                }
                self.ensure_band();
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
            UserEvent::AutoTick => self.auto_step(el),
            UserEvent::EditControl { at, value } => {
                // 表示中の文書の欄のときだけ入る（読込中に届いた古い文書の欄は無視）
                if self.page.as_ref().is_some_and(|p| p.doc == at.doc) && !self.loading {
                    self.editing = Some((at, value));
                }
                self.request_redraw();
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
                self.click_at(x, y);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.handle_key(event.logical_key, el);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal::Storage;

    #[test]
    fn auto_script_parses_and_rejects_unknown() {
        let cmds = parse_auto_script(
            "wait_loaded\n# 注釈\nsleep 100\nscroll -40.5\nscroll_to end\nscroll_to 12\n\
             click_anchor\nclick_href /second  # 行末の注釈\nnav http://127.0.0.1:8099/long\nshot a1\nexit\n",
        )
        .unwrap();
        assert_eq!(
            cmds,
            vec![
                AutoCmd::WaitLoaded,
                AutoCmd::Sleep(100),
                AutoCmd::Scroll(-40.5),
                AutoCmd::ScrollTo(None),
                AutoCmd::ScrollTo(Some(12.0)),
                AutoCmd::ClickAnchor,
                AutoCmd::ClickHref(String::from("/second")),
                AutoCmd::Nav(String::from("http://127.0.0.1:8099/long")),
                AutoCmd::Shot(String::from("a1")),
                AutoCmd::Exit,
            ]
        );
        // 知らない命令・引数の誤り・出力 dir の外へ出る名前は行番号つきで拒む
        assert!(parse_auto_script("jump 1").unwrap_err().starts_with("1 行目"));
        assert!(parse_auto_script("wait_loaded\nsleep x").unwrap_err().starts_with("2 行目"));
        assert!(parse_auto_script("shot ../x").is_err());
        assert!(parse_auto_script("shot ..").is_err());
        assert!(parse_auto_script("shot C:x").is_err());
        assert!(parse_auto_script("scroll NaN").is_err());
        assert!(parse_auto_script("sleep 18446744073709551615").is_err());
        // URL の fragment は注釈にしない（空白の後の # だけが注釈）
        assert_eq!(
            parse_auto_script("nav http://e/p#sec  # 注釈\nclick_href /x#y").unwrap(),
            vec![
                AutoCmd::Nav(String::from("http://e/p#sec")),
                AutoCmd::ClickHref(String::from("/x#y"))
            ]
        );
        assert!(parse_auto_script("nav").is_err());
    }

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

    /// テスト用の隔離 profile。**`EngineWorker` を作るテストは必ずこれを取り、
    /// `EngineWorker::with_profile(Some(&p.dir))` で開く**——`new()` は移行で store を
    /// 書き換える破壊的操作で、既定プロファイル（`~/.legacy_brother`）を汚染する。
    /// dir 名は `<name>.<pid>`: テスト名だけだと、同時に走る**別プロセス**（2 つの
    /// `cargo test`・worktree）が同じ dir を消し合う（T-03 で再現: 2 並走で 2 件落ちた）。
    /// プロセス環境は書かない（env はプロセス共有で並列テストと競合する）。drop で dir を掃除する。
    struct TestProfile {
        dir: std::path::PathBuf,
    }
    impl TestProfile {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{name}.{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            TestProfile { dir }
        }
        fn worker(&self) -> EngineWorker {
            EngineWorker::with_profile(Some(&self.dir)).expect("worker")
        }
    }
    impl Drop for TestProfile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// **内部ページのリンクは「描ける」だけでなく「押せる」**——`about:*` を基底に render して
    /// `Frame.links` に載ることを固定する（architecture/01 §7）。engine の about: フォールバックが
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
            later_hops: Vec::new(),
        };
        let doc = e.parse_html(pagemin::network_page(&[rec]).as_bytes(), "about:network");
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

        // about:cookies（per-host 操作リンク・保管中の Cookie の送らないリンク＝T-38）
        let view = hal_host::CookieView {
            domain: String::from("e.jp"),
            name: String::from("sid"),
            path: String::from("/"),
            secure: false,
            http_only: true,
            session: true,
            withheld: false,
            stored: true,
        };
        let doc = e.parse_html(
            pagemin::cookies_page(&[String::from("e.jp")], &[view], &[]).as_bytes(),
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
            "about:cookie/withhold/e.jp/sid",
        ] {
            assert!(hrefs.iter().any(|h| h == want), "{want} が押せる: {hrefs:?}");
        }

        // about:bookmarks（削除リンク）・about:history（すべて消す）
        let bm = [shellmin::Bookmark {
            url: String::from("https://a.jp/"),
            title: String::from("A"),
        }];
        let doc = e.parse_html(
            pagemin::bookmarks_page(&bm, pagemin::HINT_ADD_DESKTOP).as_bytes(),
            pagemin::BOOKMARKS_PAGE_URL,
        );
        let hrefs: Vec<String> = e
            .render(&doc, 800, 1.0)
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        assert!(hrefs.iter().any(|h| h == "about:bookmark/remove/0"), "{hrefs:?}");
        assert!(hrefs.iter().any(|h| h == "https://a.jp/"), "{hrefs:?}");

        let log = [shellmin::HistoryRecord {
            url: String::from("https://a.jp/"),
            title: String::from("A"),
            ts: 0,
        }];
        let doc = e.parse_html(
            pagemin::history_page(&log).as_bytes(),
            pagemin::HISTORY_PAGE_URL,
        );
        let hrefs: Vec<String> = e
            .render(&doc, 800, 1.0)
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        assert!(hrefs.iter().any(|h| h == pagemin::HISTORY_CLEAR_PAGE_URL), "{hrefs:?}");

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

    /// ブックマークの永続化（worker 再構築＝再起動相当でも残る）
    #[test]
    fn bookmark_persists_across_restart() {
        let _p = TestProfile::new("lb_shell_bm_test");
        {
            let mut b = _p.worker();
            let doc = b
                .engine
                .parse_html("<title>テスト頁</title>".as_bytes(), "https://t.jp/");
            b.history.push(Entry { doc });
            b.pos = 0;
            b.add_bookmark();
            let list = b.load_bookmarks();
            assert_eq!(list.len(), 1);
            assert_eq!(list.list()[0].url, "https://t.jp/");
            assert_eq!(list.list()[0].title, "テスト頁");
            // 重複追加は title 更新のみ
            b.add_bookmark();
            assert_eq!(b.load_bookmarks().len(), 1);
        }
        // 再起動相当
        let b2 = _p.worker();
        assert_eq!(b2.load_bookmarks().len(), 1);
    }

    /// 8,192px を超えるページも、UI が自分の engine で帯を描いて末尾まで表示できる
    /// （architecture/01 §6）。worker を経ないので、worker が次のナビで塞がっていても描ける。
    #[test]
    fn ui_paints_bands_to_the_end_of_a_long_page() {
        let _p = TestProfile::new("lb_shell_band");
        let mut w = _p.worker();
        let html = "<body style=\"margin:0\"><div style=\"margin:0 0 18000px 0\"></div>\
            <div style=\"background-color:#00ff00\">末尾</div></body>";
        let doc = w.engine.parse_html(html.as_bytes(), "https://t.jp/");
        w.history.push(Entry { doc });
        w.pos = 0;
        let Some(UserEvent::Rendered { page, .. }) = w.make_rendered(200, 1.0, true) else {
            panic!("expected Rendered");
        };
        assert!(page.height > 18_000, "高さ {}", page.height);
        let page_h = page.height;
        drop(w); // worker（と doc）が無くても UI は描ける

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut app = App::new(tx).expect("app");
        let view_h = app.view_height(); // 窓が無いときの既定
        app.page = Some(page);
        app.ensure_band();
        let b = app.band.as_ref().expect("帯");
        assert_eq!((b.y0, b.height), (0, 3 * view_h));

        // 1 画面以内のスクロールは描き直さない（同じ帯のまま）
        app.scroll = (view_h - 1) as f32;
        app.ensure_band();
        assert_eq!(app.band.as_ref().unwrap().y0, 0);

        // 末尾へ: 帯はページの下端に寄り、末尾の緑の箱が描かれる
        app.scroll = app.max_scroll();
        app.ensure_band();
        let b = app.band.as_ref().unwrap();
        assert_eq!(b.y0 + b.height, page_h);
        assert!(shellmin::band_covers(b.y0, b.height, app.scroll as u32, view_h, page_h));
        let row = ((b.height - 10) * 200 * 4) as usize;
        assert_eq!(&b.pixels[row..row + 3], &[0, 0xFF, 0], "末尾の緑の箱");
    }

    /// about: ナビゲーションは履歴に積み reset_scroll=true の Rendered を返す
    #[test]
    fn worker_navigate_about_pushes_history() {
        let _p = TestProfile::new("lb_shell_nav_about");
        let mut w = _p.worker();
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
        let mut w = _p.worker();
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
        let mut w = _p.worker();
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
        let mut w = _p.worker();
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
        let mut w = _p.worker();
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
        let mut w = _p.worker();
        assert!(w.rerender(800, 1.0).is_none());
        w.navigate("about:home", 800, 1.0);
        match w.rerender(800, 1.0).expect("rendered") {
            UserEvent::Rendered { reset_scroll, .. } => assert!(!reset_scroll),
            _ => panic!("expected Rendered"),
        }
    }

    // --- autofetch-policy（architecture/02 §6.5） ---

    /// **トグル ON の即時取得も blacklist を尊重する**（独立コードレビュー MA-3）。
    /// navigate 着地経路（`maybe_autofetch`）だけを見ていると、`toggle_autofetch_site` の
    /// `apply_image_policy` を `load_all_images` に置き換えても全緑で通ってしまう。
    #[test]
    fn toggle_autofetch_on_respects_blacklist() {
        let _p = TestProfile::new("lb_shell_toggle_bl");
        let mut w = _p.worker();
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/");
        let base_url = format!("file://{base}");
        let html =
            br#"<body><img src="img/stripes_48x32.png"><img src="img/photo_48x32.jpg"></body>"#;
        let doc = w.engine.parse_html(html, &base_url);
        let manifest = w.engine.image_manifest(&doc);
        assert_eq!(manifest.len(), 2);
        // 表示中ページとして積み、2 枚目だけ blacklist（host キーは file:// なので site_key は None
        // ——ここでは http scheme の doc を使う必要がある）
        let http_html = format!(
            "<body><img src=\"{}\"><img src=\"{}\"></body>",
            manifest[0].url, manifest[1].url
        );
        let doc = w.engine.parse_html(http_html.as_bytes(), "http://ex.jp/");
        w.history.push(Entry { doc });
        w.pos = 0;
        let mut policy = ResourcePolicy::default();
        policy.add_blacklist_url("ex.jp", &manifest[1].url);
        w.save_resource_policy(&policy);
        // トグル ON＝即時取得（blacklist 済みは取らない）
        w.toggle_autofetch_site(800, 1.0);
        let doc = &w.history[w.pos].doc;
        assert_eq!(doc.images.len(), 1, "blacklist した 1 枚は取得しない");
        assert!(w.load_resource_policy().is_always("ex.jp"), "永続まで届く");
    }

    /// 共有ページの決定リンクは host でも**効く**（押せるだけで no-op にしない）:
    /// 追加→削除・履歴の 2 段消去。Android と同じ綴り・同じ意味論（implement/37 §2.3）。
    #[test]
    fn bookmark_and_history_decision_links_work_on_host() {
        let _p = TestProfile::new("lb_shell_decision_links");
        let mut w = _p.worker();
        let doc = w
            .engine
            .parse_html("<title>頁</title>".as_bytes(), "https://t.jp/");
        w.history.push(Entry { doc });
        w.pos = 0;
        w.record_history("https://t.jp/", "頁");

        // 追加リンク（パネル/Cmd+D と同経路）
        w.navigate(pagemin::BOOKMARK_ADD_URL, 800, 1.0);
        assert_eq!(w.load_bookmarks().len(), 1);
        // 範囲外の削除は no-op、範囲内は消える
        w.navigate("about:bookmark/remove/9", 800, 1.0);
        assert_eq!(w.load_bookmarks().len(), 1, "範囲外は no-op");
        w.navigate("about:bookmark/remove/0", 800, 1.0);
        assert!(w.load_bookmarks().is_empty(), "削除リンクが効く");

        // 履歴の消去は 2 段（1 段目では消えない）
        assert_eq!(w.load_history_log().len(), 1);
        w.navigate(pagemin::HISTORY_CLEAR_PAGE_URL, 800, 1.0);
        assert_eq!(w.load_history_log().len(), 1, "確認だけでは消さない");
        w.navigate(pagemin::HISTORY_CLEAR_EXEC_URL, 800, 1.0);
        assert!(w.load_history_log().is_empty());
        // **remove でなく空 blob**（キーの存在＝移行済みの証拠を消さない）
        assert_eq!(
            w.storage.get(shellmin::HISTORY_KEY).as_deref(),
            Some(&b"v1\n"[..])
        );
    }

    /// `about:blocklist` の決定リンクが host で**効く**（T-11）: 開いた時点のページを対象に
    /// ブロック→一覧に戻っても対象が保たれる→外す。`navigate()` 経由で傍受まで通す。
    #[test]
    fn blocklist_links_work_on_host() {
        let _p = TestProfile::new("lb_shell_blocklist");
        let mut w = _p.worker();
        let doc = w.engine.parse_html(
            br#"<body><img src="http://ads.trk.net/a.gif"><img src="/logo.png"></body>"#,
            "http://ex.jp/",
        );
        w.history.push(Entry { doc });
        w.pos = 0;
        w.navigate(pagemin::BLOCKLIST_PAGE_URL, 800, 1.0);
        assert_eq!(w.display_doc().unwrap().final_url, pagemin::BLOCKLIST_PAGE_URL);
        w.navigate("about:block/add/0", 800, 1.0);
        assert!(w.load_resource_policy().is_blacklisted("ex.jp", "http://ads.trk.net/a.gif"));
        // 一覧から 2 度目の決定: 表示中は一覧なので控えた対象を使い回す
        w.navigate("about:block/add/1", 800, 1.0);
        assert!(w.load_resource_policy().is_blacklisted("ex.jp", "http://ex.jp/logo.png"));
        let html = w.internal_page_html(pagemin::BLOCKLIST_PAGE_URL).unwrap();
        assert!(html.contains("ブロック中: http://ex.jp/logo.png"));
        w.navigate("about:block/remove/0", 800, 1.0);
        w.navigate("about:block/remove/0", 800, 1.0);
        assert!(w.load_resource_policy().sites().is_empty(), "外すと消える");
        // 内部ページから開き直すと対象なし（前のサイトを引きずらない）
        w.navigate("about:home", 800, 1.0);
        w.navigate(pagemin::BLOCKLIST_PAGE_URL, 800, 1.0);
        w.navigate("about:block/add/0", 800, 1.0);
        assert!(w.load_resource_policy().sites().is_empty(), "対象なしでは何も変えない");
    }

    /// 一覧ページ（`about:history`）が決定リンクの傍受に食われない（綴りの分離）。
    /// **`navigate()` 経由**で確かめる——`internal_page_html` を直接呼ぶと prefix 判定を
    /// 一度も通らず、傍受が一覧を食っても緑のままになる（独立コードレビュー MI-1）。
    #[test]
    fn history_list_url_is_not_eaten_by_decision_prefix() {
        let _p = TestProfile::new("lb_shell_hist_list");
        let mut w = _p.worker();
        w.record_history("https://t.jp/", "頁");
        w.navigate(pagemin::HISTORY_PAGE_URL, 800, 1.0);
        let doc = w.display_doc().expect("一覧が描かれる");
        assert_eq!(doc.final_url, pagemin::HISTORY_PAGE_URL);
        assert!(doc.title.contains("履歴"));
        // 一覧には「すべて消す」（確認ページへのリンク）が在り、実行リンクは無い
        let html = w.internal_page_html(pagemin::HISTORY_PAGE_URL).expect("一覧");
        assert!(html.contains(pagemin::HISTORY_CLEAR_PAGE_URL));
        assert!(!html.contains("元に戻せません"), "確認ページではない");
        // **傍受に食われていない**＝一覧を開くだけでは履歴が消えない
        assert_eq!(w.load_history_log().len(), 1);
        // 確認ページも同様（`about:history-clear` は決定 prefix の外）。ここまで見ないと
        // 「prefix を `about:history` に広げる」退行が緑で通る（どちらも一覧に倒れるため）。
        w.navigate(pagemin::HISTORY_CLEAR_PAGE_URL, 800, 1.0);
        let confirm = w.display_doc().expect("確認ページ");
        assert_eq!(confirm.final_url, pagemin::HISTORY_CLEAR_PAGE_URL);
        assert!(confirm.title.contains("履歴を消す"), "確認ページが出る");
        assert_eq!(w.load_history_log().len(), 1, "確認だけでは消さない");
    }

    /// 既定（policy 空）では auto-fetch が発火せず画像は未取得のまま（非回帰）
    #[test]
    fn navigate_without_policy_does_not_autofetch() {
        let _p = TestProfile::new("lb_shell_noautofetch_test");
        let mut w = _p.worker();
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
        let mut w = _p.worker();
        // repo ルートの実画像 2 枚を指す最小 doc（file:// で解決）
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/");
        let base_url = format!("file://{base}");
        let html =
            br#"<body><img src="img/stripes_48x32.png"><img src="img/photo_48x32.jpg"></body>"#;
        let mut doc = w.engine.parse_html(html, &base_url);
        let manifest = w.engine.image_manifest(&doc);
        assert_eq!(manifest.len(), 2, "候補 2 枚を列挙");
        // host "h" を Always にし、2 枚目（photo）だけ blacklist（解決済み絶対 URL で一致）
        let mut policy = ResourcePolicy::default();
        assert!(policy.toggle_image_always("h"));
        policy.add_blacklist_url("h", &manifest[1].url);
        assert!(!policy.site_blacklist_empty("h"), "gated 経路に入る");
        apply_image_policy(&w.engine, &w.net, &mut doc, "h", &policy);
        // blacklist していない 1 枚目のみ取得（画像ストア 1・ref 1）
        assert_eq!(doc.images.len(), 1, "blacklist した 1 枚は取得しない");
        assert_eq!(doc.image_refs.len(), 1);
    }

    // --- egress-consent（architecture/02 §6.3） ---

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
        let mut w = _p.worker();
        let ev = w.handle_egress_decision(pagemin::EgressDecision::Allow, 800, 1.0);
        assert!(ev.is_some(), "home を描画");
        assert_eq!(w.display_doc().unwrap().final_url, "about:home");
    }

    #[test]
    fn worker_egress_decision_cancel_returns_to_current() {
        let _p = TestProfile::new("lb_shell_egress_cancel");
        let mut w = _p.worker();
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

    // --- cookie-policy（architecture/02 §6.2） ---

    #[test]
    fn worker_cookie_decision_sets_policy_and_shows_list() {
        let _p = TestProfile::new("lb_shell_cookie_decision");
        let mut w = _p.worker();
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

    /// 「送らない」「送る」のリンクを傍受して Net へ届け、一覧へ戻る（T-38 のレビュー M-1）
    #[test]
    fn worker_cookie_withhold_and_send_reach_net() {
        let _p = TestProfile::new("lb_shell_cookie_withhold");
        let mut w = _p.worker();
        let withheld = |w: &EngineWorker| {
            w.net.cookie_views().iter().filter(|v| v.withheld).map(|v| (v.domain.clone(), v.name.clone())).collect::<Vec<_>>()
        };
        let ev = w.handle_cookie_decision("withhold/e.com/sid%20x", 800, 1.0).expect("rendered");
        match ev {
            UserEvent::Rendered { page_url, .. } => assert_eq!(page_url, "about:cookies"),
            _ => panic!("expected Rendered"),
        }
        assert_eq!(withheld(&w), vec![(String::from("e.com"), String::from("sid x"))]);
        w.handle_cookie_decision("send/e.com/sid%20x", 800, 1.0);
        assert!(withheld(&w).is_empty(), "「送る」で戻る");
        assert!(w.net.cookie_policy_list().is_empty(), "policy の決定とは別");
    }

    #[test]
    fn worker_cookie_decision_malformed_is_noop() {
        let _p = TestProfile::new("lb_shell_cookie_malformed");
        let mut w = _p.worker();
        // host 欠落・未知トークン・空 host は設定せず一覧へ戻す（クラッシュしない）
        w.handle_cookie_decision("deny", 800, 1.0);
        w.handle_cookie_decision("bogus/e.com", 800, 1.0);
        w.handle_cookie_decision("deny/", 800, 1.0);
        assert!(w.net.cookie_policy_list().is_empty(), "不正形は無視");
    }
}
