//! Session — Engine＋Net＋現在の Document/Frame を束ねるハンドル本体（増分3）。
//!
//! JNI 境界（`jni.rs`）はこの `Session` を生ポインタ(`long`)で持ち回り、全メソッドを
//! **単一 engine thread** から呼ぶ（roadmap/02 §スレッド契約）。Session は Send/Sync でなく
//! Rust 側は同期プリミティブを持たない。ここ（session.rs）は JNI 型に依存しない純ロジックで、
//! `Box<dyn SessionNet>` 注入によりホストで mock net＋実フォントで決定的にテストする。
//!
//! エラーもコンテンツ: load 失敗でもエラーページを内部生成して Frame は常に有効にする
//! （hal-host/shell-host と同じ契約）。戻り値のエラーコードはログ・トースト用。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use engine::{Document, Engine, Frame, LoadError, ResourceCandidate, VideoArea};
use fetchmin::{EgressPolicy, OnceDecision};
use hal::{FontProvider, NetError};

use crate::net::SessionNet;

/// navigate/rerender のエラーコード表（roadmap/02:164-167）。0=成功・負=失敗種別。
pub const CODE_OK: i32 = 0;
pub const CODE_DNS: i32 = -1;
pub const CODE_CONNECT: i32 = -2;
pub const CODE_TLS: i32 = -3;
pub const CODE_TIMEOUT: i32 = -4;
pub const CODE_IO: i32 = -5;
pub const CODE_UNSUPPORTED_SCHEME: i32 = -6;
pub const CODE_UNSUPPORTED_CONTENT: i32 = -7;
pub const CODE_INVALID_URL: i32 = -8;
pub const CODE_INTERNAL: i32 = -9;
/// egress gate 停止（roadmap/21 §5）＝**同意ページを表示中**。`navigate` だけでなく
/// `rerender` もこの状態では本コードを返す（Java が状態を code から導出できるように）。
pub const CODE_EGRESS_BLOCKED: i32 = -10;
/// egress 同意で「やめる」（または stale な決定リンク）＝**画面は同意ページのまま**。
/// Java が gate 前ページを push 無しで再取得する（implement/35 §1.4）。
pub const CODE_EGRESS_CANCELLED: i32 = -12;

/// `about:cookies` の操作対象として憶える top-level host の上限。一覧の長さ＝タップ対象の数
/// なので、大きすぎると押せない UI になる（RAM ではなく可読性の上限）。
///
/// **FIFO（初回訪問順）であって LRU ではない**——再訪しても順序を更新しないので、
/// 32 件を超えると「よく行くが最初に訪れた host」から落ちる。落ちても **policy を設定済みなら
/// `Jar::policy_list()` 側に残って一覧に出る**ので、設定の解除ができなくなることは無い。
const MAX_VISITED_HOSTS: usize = 32;

/// フォントバイト列を貸すだけの FontProvider（create で受けた TTF を ensure_font に渡す用）。
struct FontBytes<'a>(&'a [u8]);
impl FontProvider for FontBytes<'_> {
    fn sans_font(&self) -> &[u8] {
        self.0
    }
}

/// セッション本体。Engine は FontCtx をナビゲーションを跨いで保持する。
pub struct Session {
    engine: Engine,
    /// `hal::Net`＋リロードの強制検証スイッチ（`crate::net::SessionNet`）。
    net: Box<dyn SessionNet>,
    doc: Option<Document>,
    frame: Option<Frame>,
    /// 現在 doc の画像候補 manifest（roadmap/22 §3・`loading-panel`）。doc を差し替える
    /// 全経路で `refresh_manifest` により再計算し、`frame` と同じ render epoch に揃える。
    /// `image_manifest` は doc の純関数ゆえ再計算は決定的で、count→index の 2 コールに
    /// 安定したスナップショットを与える（video の `frame.videos` と同型）。navigate 前は空。
    manifest: Vec<ResourceCandidate>,
    /// **今の Document が egress 同意ページか**（implement/35 §1.4）。`rerender` もこの間は
    /// `CODE_EGRESS_BLOCKED` を返す——回転・HOME 復帰で `notifyNavigated` が走ったとき Java が
    /// 「それ以外」枝に落ちて `currentUrl` を `about:egress` で塗り潰すのを防ぐ（塗り潰されると
    /// 「やめる」が `about:egress` をロードして行き止まりになる）。状態は「文書の事実」なので
    /// Java に複製せず文書の在処に置く。
    egress_shown: bool,
    /// gate で停止した元 URL（決定後の再ナビ起点）。
    pending_top: Option<String>,
    /// gate hop の宛先 host（`allow-always`/`strip-always` の per-site policy キー）。
    pending_host: Option<String>,
    /// 訪問した top-level の host（`about:cookies` の操作対象・implement/36 §1.4）。
    /// host shell は永続履歴から採るが Android には履歴の永続層が無いので **in-memory** で持つ。
    /// プロセス再起動で消えるが、**設定済み policy host は `Jar` 側で永続**しているため
    /// 「設定したのに一覧から消えて解除できない」は起きない。重複排除・上限 [`MAX_VISITED_HOSTS`]。
    visited_hosts: Vec<String>,
}

impl Session {
    /// フォント TTF を parse し（初回のみ）、Net を束ねて Session を作る。
    /// フォント parse 不能なら `Err`（JNI 側はハンドル 0 を返す）。TTF は fontdue が所有するため
    /// 呼び出し後に破棄してよい。
    pub fn new(font_ttf: &[u8], net: Box<dyn SessionNet>) -> Result<Self, &'static str> {
        let mut engine = Engine::new();
        engine.ensure_font(&FontBytes(font_ttf))?;
        Ok(Session {
            engine,
            net,
            doc: None,
            frame: None,
            manifest: Vec::new(),
            egress_shown: false,
            pending_top: None,
            pending_host: None,
            visited_hosts: Vec::new(),
        })
    }

    /// 保持中 doc から画像候補 manifest を再計算する（engine 無改変の read-only getter を呼ぶだけ）。
    /// doc を差し替えた直後に呼ぶ（`frame` 更新と対に）。doc 未保持なら空。
    fn refresh_manifest(&mut self) {
        self.manifest = match &self.doc {
            Some(doc) => self.engine.image_manifest(doc),
            None => Vec::new(),
        };
    }

    /// load＋render（**外部起点**＝JNI/Java からの入口）。失敗でもページを描画して Frame を有効に保つ。
    ///
    /// 順序は固定（implement/35 §1.3）:
    /// 1. `about:egress/*` の傍受→決定処理（ここで pending を `take`）
    /// 2. 実 URL のナビなら **pending をクリア**——同意ページからアドレスバー／⟳／別リンク／BACK で
    ///    離脱したときの stale を落とす。⚠️ **このクリアが外部起点側にあることが BACK-cancel の
    ///    安全性の前提**（BACK による cancel は Java が「gate 前 URL の再取得」を外部起点で行う）。
    /// 3. `navigate_inner` へ（arm→load）。
    pub fn navigate(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        if let Some(suffix) = url.strip_prefix(pagemin::EGRESS_PREFIX) {
            // 綴り→決定の解釈は pagemin が唯一の正（生成側と同じ 1 箇所・未知は Cancel）
            let decision = pagemin::EgressDecision::parse_suffix(suffix);
            return self.handle_egress_decision(decision, css_width, scale);
        }
        self.pending_top = None;
        self.pending_host = None;
        // 診断/操作ページの決定リンク（implement/36 §1.3）。**pending クリアより後**に置く
        // ——同意ページを離れる遷移なので、gate の残骸を持ち越すと次の決定が古い宛先へ飛ぶ。
        // 一覧ページ（`about:cookies`/`about:network`）とは prefix が別綴り（pagemin が正）。
        if let Some(rest) = url.strip_prefix(pagemin::COOKIE_PREFIX) {
            return self.handle_cookie_decision(rest, css_width, scale);
        }
        if let Some(rest) = url.strip_prefix(pagemin::REQUEST_PREFIX) {
            return self.handle_resend(rest, css_width, scale);
        }
        self.navigate_inner(url, css_width, scale)
    }

    /// cookie ポリシー決定（`about:cookie/<policy>/<host>` リンク由来・roadmap/21 §4）。
    /// 綴りの解釈は `pagemin` が唯一の正。不正形は設定せず一覧へ戻す（安全側）。
    fn handle_cookie_decision(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        if let Some((policy, host)) = pagemin::parse_cookie_decision(rest) {
            self.net.set_cookie_policy(host, policy);
        }
        // 再表示は **内部再ナビ**（prefix 判定を再入させない・pending は既にクリア済み）。
        self.navigate_inner(pagemin::COOKIES_PAGE_URL, css_width, scale)
    }

    /// 再送（`about:request/<action>/<idx>[/<paramidx>]` リンク由来・roadmap/23 §4.4）。
    /// ログ済み spec を `pagemin::apply_resend` で編集して再送し、帰結は一覧の新しい行で見せる。
    /// 不正形・範囲外・spec 無しは安全 no-op で一覧へ（host の `handle_resend` と同型）。
    fn handle_resend(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        if let Some((idx, kind)) = pagemin::parse_resend(rest) {
            let log = self.net.request_log();
            if let Some(spec) = log.get(idx).and_then(|rec| rec.spec.as_ref()) {
                if let Some(edited) = pagemin::apply_resend(spec, kind) {
                    // 帰結はログに残る（戻り値は破棄・再送結果の描画は範囲外）。
                    let _ = self.net.fetch_spec(&edited);
                }
            }
        }
        self.navigate_inner(pagemin::NETWORK_PAGE_URL, css_width, scale)
    }

    /// 自前生成して描く内部ページ（**net を経由しない**＝自分自身をログ汚染しない・
    /// implement/36 §1.2）。HTML は `pagemin`＝host shell と同一。
    fn internal_page_html(&self, url: &str) -> Option<String> {
        match url {
            pagemin::NETWORK_PAGE_URL => Some(pagemin::network_page(&self.net.request_log())),
            pagemin::COOKIES_PAGE_URL => Some(pagemin::cookies_page(
                &self.cookie_policy_hosts(),
                &self.net.cookie_views(),
                &self.net.cookie_policy_list(),
            )),
            _ => None,
        }
    }

    /// cookie マネージャの操作対象 host（＝enforce キー＝**request host**）。
    /// 訪問 host ∪ 設定済み policy host を重複排除・安定順で返す（host shell と同一の純関数）。
    fn cookie_policy_hosts(&self) -> Vec<String> {
        let policy_hosts: Vec<String> = self
            .net
            .cookie_policy_list()
            .into_iter()
            .map(|(h, _)| h)
            .collect();
        pagemin::merge_policy_hosts(&self.visited_hosts, &policy_hosts)
    }

    /// 成功した top-level ナビの host を憶える（重複排除・上限で古い順に捨てる）。
    fn remember_visited(&mut self, final_url: &str) {
        let Some(host) = pagemin::policy_host(final_url) else {
            return; // about: や file:// は操作対象外
        };
        if self.visited_hosts.iter().any(|h| h == &host) {
            return;
        }
        self.visited_hosts.push(host);
        if self.visited_hosts.len() > MAX_VISITED_HOSTS {
            self.visited_hosts.remove(0);
        }
    }

    /// load＋render の実体（**決定後の内部再ナビもここへ来る**＝pending をクリアしない）。
    fn navigate_inner(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        // 内部ページは net を経由せず組む（implement/36 §1.2）。**gate を arm しない**
        // ——fetch しない URL に arm すると解除漏れの窓ができる。`about:network` が
        // 自分自身をログに載せないのもここが根拠（観測が観測対象を変えない）。
        if let Some(html) = self.internal_page_html(url) {
            let doc = self.engine.parse_html(html.as_bytes(), url);
            self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
            self.doc = Some(doc);
            self.refresh_manifest();
            self.egress_shown = false;
            return CODE_OK;
        }
        // 対話 gate をこの URL にアンカーする（`engine.load` へ渡すのと byte 同一＝配線不変条件）。
        self.net.arm_egress_gate(Some(url));
        let result = self.engine.load(url, self.net.as_net());
        // arm の寿命は 1 ナビゲーション（サブリソースの `load_image` は arm しないので、
        // 残しておくと URL が偶然一致した時に gate が立ち画像だけ黙って落ちる）。
        self.net.arm_egress_gate(None);
        match result {
            Ok(doc) => {
                // 着地 host を憶える（`about:cookies` の操作対象＝roadmap/21 §4 の enforce キー）。
                self.remember_visited(&doc.final_url);
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = false;
                CODE_OK
            }
            Err(LoadError::Net(NetError::EgressBlocked)) => {
                // 停止した hop の送出記述子を回収して同意ページを描く（host と同一 HTML＝pagemin）。
                let spec = self.net.take_pending_request();
                self.pending_host = spec.as_ref().map(|s| String::from(s.url.host.as_str()));
                self.pending_top = Some(String::from(url));
                let html = pagemin::egress_consent_page(spec.as_ref());
                let doc = self.engine.parse_html(html.as_bytes(), pagemin::EGRESS_PAGE_URL);
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = true;
                CODE_EGRESS_BLOCKED
            }
            Err(e) => {
                let code = load_error_code(&e);
                let html =
                    pagemin::error_page_html(url, &error_message(&e), Some(pagemin::HINT_TOUCH));
                let doc = self.engine.parse_html(html.as_bytes(), url);
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = false;
                code
            }
        }
    }

    /// egress 同意の決定（`about:egress/<suffix>` リンク由来・roadmap/21 §5）。
    ///
    /// 全決定で pending を `take` する。allow/strip 系は元 top_url へ**内部再ナビ**（chain を
    /// 再実行し gate hop で once/policy が効く）。cancel と「揃わない」（stale リンク・二重クリック）は
    /// **画面を触らず** `CODE_EGRESS_CANCELLED` を返し、Java が gate 前ページを再取得する
    /// （Session に Document を退避しない＝architecture/01 §8 の Android 契約と整合・implement/35 §1.4）。
    fn handle_egress_decision(
        &mut self,
        decision: pagemin::EgressDecision,
        css_width: u32,
        scale: f32,
    ) -> i32 {
        let top = self.pending_top.take();
        let host = self.pending_host.take();
        let (Some(top), Some(host)) = (top, host) else {
            // 揃わない＝安全側で cancel 扱い（CODE_OK だと Java が about:egress を焼き付ける）
            self.egress_shown = false;
            return CODE_EGRESS_CANCELLED;
        };
        match decision {
            pagemin::EgressDecision::Allow => self.net.set_egress_once(OnceDecision::Allow),
            pagemin::EgressDecision::Strip => self.net.set_egress_once(OnceDecision::Strip),
            pagemin::EgressDecision::AllowAlways => {
                self.net.set_egress_policy(&host, EgressPolicy::AlwaysAllow)
            }
            pagemin::EgressDecision::StripAlways => {
                self.net.set_egress_policy(&host, EgressPolicy::AlwaysStrip)
            }
            pagemin::EgressDecision::Cancel => {
                self.egress_shown = false;
                return CODE_EGRESS_CANCELLED;
            }
        }
        self.navigate_inner(&top, css_width, scale)
    }

    /// リロード＝**キャッシュの強制検証つき** navigate（roadmap/06 §7 の `ForceRevalidate`）。
    ///
    /// フラグの寿命を**このメソッド内に閉じる**（Java へ setter を露出しない）——ナビ 1 回は
    /// ページ＋サブリソースの複数 fetch から成るため one-shot では効かず、逆に Java 側で
    /// 立てて戻す設計にすると「戻し忘れ＝以後ずっと no-cache」の漏れが起き得る。
    pub fn navigate_reload(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        self.net.set_force_revalidate(true);
        let code = self.navigate(url, css_width, scale);
        self.net.set_force_revalidate(false);
        code
    }

    /// 再フェッチせず現在の Document を再レイアウト（回転・幅変更）。Document 未保持なら内部状態エラー。
    ///
    /// **同意ページ表示中は `CODE_EGRESS_BLOCKED` を返す**（implement/35 §1.4）。回転で Java の
    /// `onNavigated` が走るため、ここで `CODE_OK` を返すと Java が「それ以外」枝で `currentUrl` を
    /// `about:egress` に塗り替えてしまう。code に状態を載せることで、Java は Activity 再生成後も
    /// 自動的に `egressShown` を復元できる。
    pub fn rerender(&mut self, css_width: u32, scale: f32) -> i32 {
        match self.doc.take() {
            Some(doc) => {
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest(); // doc 内容は不変だが frame と対に更新（冪等）
                if self.egress_shown {
                    CODE_EGRESS_BLOCKED
                } else {
                    CODE_OK
                }
            }
            None => CODE_INTERNAL,
        }
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// 現在 Frame の動画オーバーレイ矩形リスト（ページ座標・物理 px）。Frame 無しは空。
    /// JNI 側（`frameVideo*`）が index で引く。src 解決可能なものだけが載る（第1 closure の
    /// 寛容除外——src も `<source>` も無い `<video>` は collect_videos が除く）。
    pub fn frame_videos(&self) -> &[VideoArea] {
        self.frame.as_ref().map(|f| f.videos.as_slice()).unwrap_or(&[])
    }

    /// ページ座標のヒットテスト（スクロール加算は Java 側）。リンク無しは None。
    pub fn hit_link(&self, page_x: f32, page_y: f32) -> Option<&str> {
        let frame = self.frame.as_ref()?;
        // 同一ページアンカー（anchor_y=Some）は navigate 対象でない（architecture/01 §2.3）。
        // これを返すと Android で現ページ URL への navigate＝reload になるため除外し、
        // 現状の「アンカー＝no-op」を保つ（実スクロール UI は device follow-up）。
        frame
            .links
            .iter()
            .find(|l| l.anchor_y.is_none() && l.rect.contains(page_x, page_y))
            .map(|l| l.href.as_str())
    }

    /// 同一ページアンカー（`#foo`）のヒットテスト（roadmap/13→architecture/01 §7・§8）。
    /// ヒットしたアンカーリンクの目標スクロール Y（physical px・非負）を返す。JNI 側が
    /// scrollTo に渡す。`hit_link`（`anchor_y.is_none` の navigate リンクのみ）と排他で、
    /// こちらは `anchor_y.is_some` のアンカーリンクのみを見る。ホスト `hit_link`→
    /// `ClickAction::Anchor(y)`（`shell-host/src/main.rs:637`）と同じ意味。
    pub fn hit_anchor(&self, page_x: f32, page_y: f32) -> Option<i32> {
        let frame = self.frame.as_ref()?;
        frame
            .links
            .iter()
            .find(|l| l.anchor_y.is_some() && l.rect.contains(page_x, page_y))
            .and_then(|l| l.anchor_y)
            .map(floor_i32)
    }

    /// 未取得画像プレースホルダのヒットテスト（roadmap/20）。ページ座標（スクロール加算は
    /// Java 側）でヒットした `<img>` の DOM arena index を返す。リンク判定の後に呼ぶ契約
    /// （`<a><img>` は遷移が優先——shell-host `hit_image` と同型）。取得済み img は engine が
    /// `image_areas` に載せないため、hit 対象は未取得プレースホルダのみ。
    pub fn hit_image(&self, page_x: f32, page_y: f32) -> Option<usize> {
        let frame = self.frame.as_ref()?;
        frame
            .image_areas
            .iter()
            .find(|a| a.rect.contains(page_x, page_y))
            .map(|a| a.node)
    }

    /// 未取得画像プレースホルダのクリック取得（roadmap/20）。当該ノードを `load_image` し、
    /// 成否によらず再 render で反映する（成功＝画像・失敗/上限＝placeholder or alt のまま）。
    /// スクロールは Java 側が保持（`rerender` と同型・戻り＝エラーコード）。Document 未保持は
    /// 内部状態エラー。負/範囲外 node は engine 側が末尾 None→false で無害に扱う。
    pub fn load_image(&mut self, node_index: usize, css_width: u32, scale: f32) -> i32 {
        match self.doc.take() {
            Some(mut doc) => {
                self.engine.load_image(&mut doc, node_index, self.net.as_net());
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                CODE_OK
            }
            None => CODE_INTERNAL,
        }
    }

    /// 複数の未取得画像 node を **一括取得**し、最後に 1 回だけ再 render する
    /// （roadmap/22 §3.2・`loading-panel` の「全取得」／許可分バッチ取得）。per-item に
    /// `load_image` を呼ぶと n 回 reflow するため、engine の `load_image`（fetch のみ・
    /// render しない）をループしてから単一 render に畳む。空配列は fetch 無しで再 render のみ
    /// （冪等）。範囲外 node は engine 側が末尾 None→false で無害（既存契約）。スクロールは
    /// Java 側が保持（`load_image` と同型）。Document 未保持は内部状態エラー。
    pub fn load_images(&mut self, nodes: &[usize], css_width: u32, scale: f32) -> i32 {
        match self.doc.take() {
            Some(mut doc) => {
                for &node in nodes {
                    self.engine.load_image(&mut doc, node, self.net.as_net());
                }
                self.frame = Some(self.engine.render(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                CODE_OK
            }
            None => CODE_INTERNAL,
        }
    }

    /// 現在 doc の画像候補 manifest の件数（navigate 前・Frame 無しは 0）。JNI 側が index で引く。
    pub fn image_manifest_len(&self) -> usize {
        self.manifest.len()
    }

    /// index の候補ノード（`load_image`/`load_images` に渡す dom arena index）。範囲外は None。
    pub fn image_manifest_node(&self, index: usize) -> Option<usize> {
        self.manifest.get(index).map(|c| c.node)
    }

    /// index の候補 URL（絶対・表示/blacklist 用）。範囲外は None。
    pub fn image_manifest_url(&self, index: usize) -> Option<&str> {
        self.manifest.get(index).map(|c| c.url.as_str())
    }

    pub fn current_title(&self) -> &str {
        self.doc.as_ref().map(|d| d.title.as_str()).unwrap_or("")
    }

    pub fn current_url(&self) -> &str {
        self.doc.as_ref().map(|d| d.final_url.as_str()).unwrap_or("")
    }
}

/// no_std で使う f32→i32 の floor（非負クランプ）。**paint の焼き込みと同じ丸め規約**に合わせる:
/// paint は poster/プレースホルダ矩形を `r.x.max(0.0) as u32`＝truncation（floor）で焼く。
/// オーバーレイ矩形も同じ floor にし、プレースホルダ箱と TextureView 実寸の境界を一致させる
/// （レビュー Minor-1）。video 矩形はページ座標＝非負。
fn floor_i32(v: f32) -> i32 {
    if v <= 0.0 {
        0
    } else {
        v as i32 // 非負の as キャストは 0 方向切り捨て＝floor
    }
}

/// `VideoArea` の矩形（f32・ページ座標・物理 px）を `[x, y, w, h]` の i32 へ。
/// 右端・下端は `floor(x+w)-floor(x)` で導き、x/w を各々 floor した際の 1px ドリフトを避けつつ
/// paint の焼き込み（floor）と境界を一致させる（レビュー Minor-1）。JNI（`frameVideoRect`）が使う。
pub fn video_rect_px(v: &VideoArea) -> [i32; 4] {
    let r = v.rect;
    let x = floor_i32(r.x);
    let y = floor_i32(r.y);
    [x, y, floor_i32(r.x + r.w) - x, floor_i32(r.y + r.h) - y]
}

/// `LoadError` → エラーコード（roadmap/02:164-167）。
fn load_error_code(e: &LoadError) -> i32 {
    match e {
        LoadError::Net(NetError::Dns) => CODE_DNS,
        LoadError::Net(NetError::Connect) => CODE_CONNECT,
        LoadError::Net(NetError::Tls) => CODE_TLS,
        LoadError::Net(NetError::Timeout) => CODE_TIMEOUT,
        LoadError::Net(NetError::Io) => CODE_IO,
        LoadError::Net(NetError::UnsupportedScheme) => CODE_UNSUPPORTED_SCHEME,
        LoadError::Net(NetError::EgressBlocked) => CODE_EGRESS_BLOCKED,
        LoadError::UnsupportedContent(_) => CODE_UNSUPPORTED_CONTENT,
        LoadError::InvalidUrl => CODE_INVALID_URL,
    }
}

/// エラーページの本文メッセージ（shell-host と同趣旨）。
fn error_message(e: &LoadError) -> String {
    match e {
        LoadError::Net(n) => alloc::format!("通信エラー: {n:?}"),
        LoadError::UnsupportedContent(ct) => {
            alloc::format!("表示できない Content-Type: {}", ct.as_deref().unwrap_or(""))
        }
        LoadError::InvalidUrl => String::from("不正な URL"),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use alloc::rc::Rc;
    use alloc::string::ToString;
    use alloc::vec::Vec;
    use core::cell::Cell;
    use core::cell::RefCell as TestRefCell;
    use hal::{Net, Response};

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

    /// 固定応答 or 固定エラーを返す mock net。
    struct MockNet {
        result: Result<Response, NetError>,
    }

    // リロードの強制検証は既定 no-op（mock は cache を持たない）。
    impl SessionNet for MockNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
    }

    // 同上（複数ページ mock）。
    impl SessionNet for PagesNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
    }
    impl Net for MockNet {
        fn fetch(&self, _url: &str) -> Result<Response, NetError> {
            match &self.result {
                Ok(r) => Ok(Response {
                    body: r.body.clone(),
                    final_url: r.final_url.clone(),
                    content_type: r.content_type.clone(),
                }),
                Err(e) => Err(*e),
            }
        }
    }

    fn html_net(body: &str, url: &str) -> Box<dyn SessionNet> {
        Box::new(MockNet {
            result: Ok(Response {
                body: body.as_bytes().to_vec(),
                final_url: String::from(url),
                content_type: Some(String::from("text/html")),
            }),
        })
    }

    #[test]
    fn load_error_code_covers_table() {
        assert_eq!(load_error_code(&LoadError::Net(NetError::Dns)), CODE_DNS);
        assert_eq!(load_error_code(&LoadError::Net(NetError::Connect)), CODE_CONNECT);
        assert_eq!(load_error_code(&LoadError::Net(NetError::Tls)), CODE_TLS);
        assert_eq!(load_error_code(&LoadError::Net(NetError::Timeout)), CODE_TIMEOUT);
        assert_eq!(load_error_code(&LoadError::Net(NetError::Io)), CODE_IO);
        assert_eq!(
            load_error_code(&LoadError::Net(NetError::UnsupportedScheme)),
            CODE_UNSUPPORTED_SCHEME
        );
        assert_eq!(
            load_error_code(&LoadError::Net(NetError::EgressBlocked)),
            CODE_EGRESS_BLOCKED
        );
        assert_eq!(
            load_error_code(&LoadError::UnsupportedContent(None)),
            CODE_UNSUPPORTED_CONTENT
        );
        assert_eq!(load_error_code(&LoadError::InvalidUrl), CODE_INVALID_URL);
    }

    /// エラーページは pagemin 共通実装（hint は**タッチ shell 用**＝host の Cmd 案内は出さない）。
    #[test]
    fn error_page_escapes_url_and_msg() {
        let html = pagemin::error_page_html(
            "http://x/<a>",
            "通信エラー: Dns",
            Some(pagemin::HINT_TOUCH),
        );
        assert!(html.contains("&lt;a&gt;"));
        assert!(html.contains("通信エラー: Dns"));
        assert!(html.contains("読み込みエラー"));
        assert!(html.contains("⟳ で再試行"), "タッチ shell の案内");
        assert!(!html.contains("Cmd+R"), "desktop 用の案内は出さない");
    }

    // ---- egress 同意フロー（closure `egress-consent-android`・implement/35 §3-3）----

    /// gate を模す mock net: 最初の fetch だけ `EgressBlocked` を返し、決定後の再ナビは成功させる。
    /// `arm_egress_gate` の引数と各 setter の呼び出しを記録する（配線の不変条件を assert するため）。
    struct GateNet {
        blocked_once: Rc<Cell<bool>>,
        armed_urls: Rc<TestRefCell<Vec<String>>>,
        once_calls: Rc<Cell<usize>>,
        policy_calls: Rc<TestRefCell<Vec<(String, EgressPolicy)>>>,
        /// gate hop の送出記述子。**実 `EgressGuard` と同じ意味論**を模す——`on_gate` で入り、
        /// `take_pending` で 1 回だけ出て、**arm 時に clear_pending で消える**。
        /// 単に「常に Some を返す」mock にすると、arm 解除が pending を消す欠陥
        /// （同意ページが「確認対象がありません」になり 5 択が消える）を検知できない
        /// ——実機検証 2026-08-29 で実際に取り逃がした。
        pending: Rc<TestRefCell<Option<httpmin::spec::RequestSpec>>>,
    }

    fn gate_spec() -> httpmin::spec::RequestSpec {
        let url = urlmin::Url::parse("http://tracker.test/land?utm_source=ad").unwrap();
        httpmin::spec::build_spec(&url, 80, 80, Some("sid=abc"), &[])
    }

    impl Net for GateNet {
        fn fetch(&self, _url: &str) -> Result<Response, NetError> {
            if self.blocked_once.get() {
                self.blocked_once.set(false);
                // 実装と同じく gate 時に pending を積む（EgressHook::on_gate 相当）
                *self.pending.borrow_mut() = Some(gate_spec());
                return Err(NetError::EgressBlocked);
            }
            Ok(Response {
                body: "<html><body><p>着地</p></body></html>".as_bytes().to_vec(),
                final_url: String::from("http://site.test/land"),
                content_type: Some(String::from("text/html")),
            })
        }
    }

    impl SessionNet for GateNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
        fn arm_egress_gate(&self, top_url: Option<&str>) {
            if let Some(u) = top_url {
                self.armed_urls.borrow_mut().push(String::from(u));
                // arm 時だけ stale pending の窓を閉じる（実装と同じ意味論）
                *self.pending.borrow_mut() = None;
            }
        }
        fn take_pending_request(&self) -> Option<httpmin::spec::RequestSpec> {
            self.pending.borrow_mut().take()
        }
        fn set_egress_once(&self, _once: OnceDecision) {
            self.once_calls.set(self.once_calls.get() + 1);
        }
        fn set_egress_policy(&self, host: &str, policy: EgressPolicy) {
            self.policy_calls
                .borrow_mut()
                .push((String::from(host), policy));
        }
    }

    struct GateHandles {
        armed_urls: Rc<TestRefCell<Vec<String>>>,
        once_calls: Rc<Cell<usize>>,
        policy_calls: Rc<TestRefCell<Vec<(String, EgressPolicy)>>>,
    }

    fn gate_session(font: &[u8]) -> (Session, GateHandles) {
        let armed_urls = Rc::new(TestRefCell::new(Vec::new()));
        let once_calls = Rc::new(Cell::new(0));
        let policy_calls = Rc::new(TestRefCell::new(Vec::new()));
        let net: Box<dyn SessionNet> = Box::new(GateNet {
            blocked_once: Rc::new(Cell::new(true)),
            armed_urls: armed_urls.clone(),
            once_calls: once_calls.clone(),
            policy_calls: policy_calls.clone(),
            pending: Rc::new(TestRefCell::new(None)),
        });
        (
            Session::new(font, net).unwrap(),
            GateHandles {
                armed_urls,
                once_calls,
                policy_calls,
            },
        )
    }

    /// gate で停止したら**同意ページが描かれ、5 択が実際に hit できる**（roadmap/24 の
    /// 「描ける」ではなく「押せる」を固定。engine の about: リンク修理が壊れたらここで落ちる）。
    #[test]
    fn gate_renders_consent_page_with_tappable_decisions() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = gate_session(&font);
        let code = s.navigate("http://site.test/track", 320, 1.0);
        assert_eq!(code, CODE_EGRESS_BLOCKED);
        let hrefs: Vec<String> = s
            .frame()
            .expect("同意ページの Frame")
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect();
        // 5 択がすべて hit できる＝`take_pending_request` の spec が生きて届いている
        // （arm 解除が pending を消すと「確認対象がありません」になり 5 択が全部消える
        //  ＝実機検証 2026-08-29 で検出した欠陥の回帰ネット）
        for d in pagemin::EGRESS_DECISIONS {
            let want = alloc::format!("{}{}", pagemin::EGRESS_PREFIX, d.suffix());
            assert!(hrefs.iter().any(|h| h == &want), "{want} が hit できない: {hrefs:?}");
        }
        // 同意ページ表示中は rerender も BLOCKED（回転で Java が currentUrl を塗り潰さない）
        assert_eq!(s.rerender(480, 1.0), CODE_EGRESS_BLOCKED);
    }

    /// `arm_egress_gate` に渡す URL は `engine.load` に渡す URL と **byte 一致**（ずれると
    /// gate が一切立たずテストは緑のまま＝silently ineffective になる）。
    #[test]
    fn arm_url_is_byte_identical_to_navigated_url() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = gate_session(&font);
        let url = "http://site.test/track?a=1";
        s.navigate(url, 320, 1.0);
        assert_eq!(h.armed_urls.borrow().first().map(|s| s.as_str()), Some(url));
    }

    /// 「このまま行く」＝once を設定して元 URL へ内部再ナビ（着地する）。
    #[test]
    fn allow_decision_sets_once_and_renavigates() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = gate_session(&font);
        assert_eq!(s.navigate("http://site.test/track", 320, 1.0), CODE_EGRESS_BLOCKED);
        let code = s.navigate("about:egress/allow", 320, 1.0);
        assert_eq!(code, CODE_OK, "決定後に着地する");
        assert_eq!(h.once_calls.get(), 1, "once を 1 回設定");
        assert_eq!(s.current_url(), "http://site.test/land");
        // 再ナビは元 URL で arm し直す（armed は navigate ごとに張り替え）
        assert_eq!(h.armed_urls.borrow().len(), 2);
        assert_eq!(h.armed_urls.borrow()[1], "http://site.test/track");
        // 着地したら同意ページ状態は解除される＝通常ページの回転で BLOCKED を返さない
        // （解除が漏れると rerender が恒久的に BLOCKED になり、Java が同意ページ扱いに入る）
        assert_eq!(s.rerender(320, 1.0), CODE_OK);
    }

    /// 同意ページから**実 URL のナビで離脱**したら pending は落ちる（外部起点のクリア）。
    /// 落ちないと、後から踏んだ決定リンクが古い gate の URL へ飛ぶ。
    #[test]
    fn external_navigation_clears_pending() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = gate_session(&font);
        assert_eq!(s.navigate("http://site.test/track", 320, 1.0), CODE_EGRESS_BLOCKED);
        // アドレスバー/別リンク相当の離脱（成功する実 URL）
        assert_eq!(s.navigate("http://site.test/other", 320, 1.0), CODE_OK);
        // 以後の決定リンクは「揃わない」＝CANCELLED（古い gate へ飛ばない）
        assert_eq!(
            s.navigate("about:egress/allow", 320, 1.0),
            CODE_EGRESS_CANCELLED
        );
    }

    /// 「この宛先を常に許可」＝gate hop の **宛先 host** をキーに policy を永続する。
    #[test]
    fn allow_always_sets_policy_for_destination_host() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = gate_session(&font);
        s.navigate("http://site.test/track", 320, 1.0);
        assert_eq!(s.navigate("about:egress/allow-always", 320, 1.0), CODE_OK);
        let calls = h.policy_calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "tracker.test", "宛先 host がキー");
        assert_eq!(calls[0].1, EgressPolicy::AlwaysAllow);
    }

    /// 「やめる」＝画面を触らず CANCELLED を返す（Java が gate 前ページを再取得する）。
    #[test]
    fn cancel_returns_cancelled_without_touching_screen() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = gate_session(&font);
        s.navigate("http://site.test/track", 320, 1.0);
        let before = s.current_url().to_string();
        let code = s.navigate("about:egress/cancel", 320, 1.0);
        assert_eq!(code, CODE_EGRESS_CANCELLED);
        assert_eq!(s.current_url(), before, "画面（doc）は触らない");
        assert_eq!(h.once_calls.get(), 0);
        assert!(h.policy_calls.borrow().is_empty());
        // 以後 rerender は通常コード（同意ページ状態は解除済み）
        assert_eq!(s.rerender(320, 1.0), CODE_OK);
    }

    /// stale な決定リンク（pending 無し・二重クリック）も CANCELLED＝Java は必ず脱出できる。
    #[test]
    fn stale_decision_is_cancelled_not_ok() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = gate_session(&font);
        // gate していない状態で決定リンクを踏む
        assert_eq!(
            s.navigate("about:egress/allow", 320, 1.0),
            CODE_EGRESS_CANCELLED
        );
        // 二重クリック（1 回目で pending を消費）
        s.navigate("http://site.test/track", 320, 1.0);
        assert_eq!(s.navigate("about:egress/allow", 320, 1.0), CODE_OK);
        assert_eq!(
            s.navigate("about:egress/allow", 320, 1.0),
            CODE_EGRESS_CANCELLED
        );
    }

    /// 未知の綴りは Cancel 扱い（pagemin の `parse_suffix` と同じ安全側）。
    #[test]
    fn unknown_decision_suffix_is_cancel() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = gate_session(&font);
        s.navigate("http://site.test/track", 320, 1.0);
        assert_eq!(
            s.navigate("about:egress/allow2", 320, 1.0),
            CODE_EGRESS_CANCELLED
        );
        assert_eq!(h.once_calls.get(), 0, "未知の綴りで許可してはいけない");
    }

    /// `navigate_reload` のフラグ寿命（§1.6 の「戻し忘れを構造的に排除」）を実測で固定する。
    /// fetch の**最中**に true で、戻った**後**は false——どちらかを崩すと落ちる
    /// （コードレビュー m-2＝既定 no-op の mock では観測されていなかった）。
    #[test]
    fn navigate_reload_sets_force_only_during_fetch() {
        use alloc::rc::Rc;
        use core::cell::Cell;

        struct FlagNet {
            force: Rc<Cell<bool>>,
            seen_during_fetch: Rc<Cell<Option<bool>>>,
        }
        impl Net for FlagNet {
            fn fetch(&self, _url: &str) -> Result<Response, NetError> {
                self.seen_during_fetch.set(Some(self.force.get()));
                Ok(Response {
                    body: b"<html><body><p>x</p></body></html>".to_vec(),
                    final_url: String::from("http://example.com/"),
                    content_type: Some(String::from("text/html")),
                })
            }
        }
        impl SessionNet for FlagNet {
            fn as_net(&self) -> &dyn Net {
                self
            }
            fn set_force_revalidate(&self, on: bool) {
                self.force.set(on);
            }
        }

        let Some(font) = load_font_bytes() else {
            return; // フォント不在環境（CI 等）はスキップ
        };
        let force = Rc::new(Cell::new(false));
        let seen = Rc::new(Cell::new(None));
        let net: Box<dyn SessionNet> = Box::new(FlagNet {
            force: force.clone(),
            seen_during_fetch: seen.clone(),
        });
        let mut s = Session::new(&font, net).unwrap();

        // 通常 navigate は false のまま
        assert_eq!(s.navigate("http://example.com/", 320, 1.0), CODE_OK);
        assert_eq!(seen.get(), Some(false), "navigate は強制検証しない");
        assert!(!force.get());

        // reload は fetch 中だけ true
        seen.set(None);
        assert_eq!(s.navigate_reload("http://example.com/", 320, 1.0), CODE_OK);
        assert_eq!(seen.get(), Some(true), "reload の fetch 中は強制検証");
        assert!(!force.get(), "navigate_reload から戻ったら必ず false");
    }

    #[test]
    fn navigate_success_renders_frame_and_records_doc() {
        let Some(font) = load_font_bytes() else {
            return; // フォント不在環境（CI 等）はスキップ
        };
        let net = html_net(
            "<html><head><title>やあ</title></head><body><p>本文</p>\
             <a href=\"/next\">リンク</a></body></html>",
            "http://example.com/",
        );
        let mut s = Session::new(&font, net).unwrap();
        let code = s.navigate("http://example.com/", 320, 1.0);
        assert_eq!(code, CODE_OK);
        let frame = s.frame().expect("frame 有効");
        assert!(frame.width >= 1 && frame.height >= 1);
        assert_eq!(frame.pixels.len(), (frame.width * frame.height * 4) as usize);
        assert_eq!(s.current_title(), "やあ");
        assert_eq!(s.current_url(), "http://example.com/");
    }

    #[test]
    fn hit_link_skips_in_page_anchor() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        // navigate リンク（/next）と同一ページアンカー（#sec→h2 id）を 1 本ずつ。
        let net = html_net(
            "<body><p><a href=\"/next\">外</a> <a href=\"#sec\">内</a></p>\
             <h2 id=\"sec\">節</h2></body>",
            "http://e/",
        );
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let frame = s.frame().unwrap();
        let nav = frame
            .links
            .iter()
            .find(|l| l.anchor_y.is_none())
            .expect("navigate link");
        let anchor = frame
            .links
            .iter()
            .find(|l| l.anchor_y.is_some())
            .expect("anchor link");
        let (ax, ay) = (
            anchor.rect.x + anchor.rect.w / 2.0,
            anchor.rect.y + anchor.rect.h / 2.0,
        );
        let (nx, ny) = (nav.rect.x + nav.rect.w / 2.0, nav.rect.y + nav.rect.h / 2.0);
        // アンカーリンクの中心では hit_link は None（reload 退行防止・architecture/01 §7）。
        assert_eq!(s.hit_link(ax, ay), None);
        // navigate リンクの中心では href を返す（従来どおり）。
        assert_eq!(s.hit_link(nx, ny), Some("http://e/next"));
    }

    #[test]
    fn hit_anchor_returns_target_y_only_for_in_page_anchor() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        // navigate リンク（/next）と同一ページアンカー（#sec→h2 id）を 1 本ずつ。
        let net = html_net(
            "<body><p><a href=\"/next\">外</a> <a href=\"#sec\">内</a></p>\
             <h2 id=\"sec\">節</h2></body>",
            "http://e/",
        );
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let frame = s.frame().unwrap();
        let nav = frame.links.iter().find(|l| l.anchor_y.is_none()).unwrap();
        let anchor = frame.links.iter().find(|l| l.anchor_y.is_some()).unwrap();
        let (ax, ay) = (
            anchor.rect.x + anchor.rect.w / 2.0,
            anchor.rect.y + anchor.rect.h / 2.0,
        );
        let (nx, ny) = (nav.rect.x + nav.rect.w / 2.0, nav.rect.y + nav.rect.h / 2.0);
        // アンカーリンク中心では目標 Y・hit_link は None（排他）。
        let y = s.hit_anchor(ax, ay).expect("アンカーは目標 Y を返す");
        // 目標 Y は当該リンクの anchor_y を floor した pass-through（Nit 回収＝非負の自明成立でなく
        // 実際の目標値を締める）。h2 は数セクション下ゆえ正値。
        assert_eq!(y, floor_i32(anchor.anchor_y.unwrap()), "anchor_y の floor を返す");
        assert!(y > 0, "本 fixture では目標は先頭より下＝正値");
        assert_eq!(s.hit_link(ax, ay), None);
        // navigate リンク中心では hit_anchor は None・hit_link が href。
        assert_eq!(s.hit_anchor(nx, ny), None);
        assert_eq!(s.hit_link(nx, ny), Some("http://e/next"));
        // どちらでもない遥か外は両方 None。
        assert_eq!(s.hit_anchor(nx + 100000.0, ny + 100000.0), None);
    }

    #[test]
    fn navigate_error_still_has_frame_and_returns_code() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net: Box<dyn SessionNet> = Box::new(MockNet {
            result: Err(NetError::Dns),
        });
        let mut s = Session::new(&font, net).unwrap();
        let code = s.navigate("http://nope.invalid/", 320, 1.0);
        assert_eq!(code, CODE_DNS); // エラーコードは返しつつ…
        assert!(s.frame().is_some(), "…エラーページ Frame は有効"); // 「エラーもコンテンツ」
    }

    #[test]
    fn rerender_without_doc_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = Session::new(&font, net).unwrap();
        // navigate 前は Document 未保持。
        assert_eq!(s.rerender(320, 1.0), CODE_INTERNAL);
        // navigate 後は再レイアウト成功（幅変更）。
        s.navigate("http://e/", 320, 1.0);
        assert_eq!(s.rerender(480, 2.0), CODE_OK);
        assert!(s.frame().is_some());
    }

    #[test]
    fn frame_videos_exposes_rects_and_absolutized_meta() {
        let Some(font) = load_font_bytes() else {
            return; // フォント不在環境（CI 等）はスキップ
        };
        // src 属性・poster・width/height 属性・相対 URL・src 無し（<source> も無し）を混ぜる。
        let net = html_net(
            "<html><head><title>v</title></head><body>\
             <video width=\"240\" height=\"135\" poster=\"p.png\" src=\"movie.mp4\"></video>\
             <video src=\"a/clip.webm\"></video>\
             <video></video>\
             </body></html>",
            "http://example.com/dir/",
        );
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://example.com/dir/", 800, 1.0), CODE_OK);
        let vids = s.frame_videos();
        // src 無しの 3 つ目は載らない（寛容除外）＝2 件。
        assert_eq!(vids.len(), 2, "src 解決可能な video のみ");
        // 1 つ目: 相対 src/poster が基底 http://example.com/dir/ で絶対化。
        assert_eq!(vids[0].src, "http://example.com/dir/movie.mp4");
        assert_eq!(vids[0].poster.as_deref(), Some("http://example.com/dir/p.png"));
        // width/height 属性（240×135 CSS px）が矩形に反映（scale=1）。
        assert!((vids[0].rect.w - 240.0).abs() < 1.0, "w={}", vids[0].rect.w);
        assert!((vids[0].rect.h - 135.0).abs() < 1.0, "h={}", vids[0].rect.h);
        // 2 つ目: <source> 無しで src 属性の相対 URL 絶対化・poster 無し。
        assert_eq!(vids[1].src, "http://example.com/dir/a/clip.webm");
        assert_eq!(vids[1].poster, None);
    }

    #[test]
    fn frame_videos_scaled_rect_is_physical_px() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net(
            "<html><body><video width=\"100\" height=\"50\" src=\"m.mp4\"></video></body></html>",
            "http://e/",
        );
        let mut s = Session::new(&font, net).unwrap();
        // scale=2 で矩形は物理 px（links/framePixels と同じ正準）。
        assert_eq!(s.navigate("http://e/", 800, 2.0), CODE_OK);
        let v = &s.frame_videos()[0];
        assert!((v.rect.w - 200.0).abs() < 1.0, "w={}", v.rect.w); // 100 CSS × 2
        assert!((v.rect.h - 100.0).abs() < 1.0, "h={}", v.rect.h); // 50 CSS × 2
    }

    #[test]
    fn floor_i32_clamps_and_truncates() {
        assert_eq!(floor_i32(-3.7), 0); // 負値は 0 にクランプ
        assert_eq!(floor_i32(0.0), 0);
        assert_eq!(floor_i32(0.9), 0); // 切り捨て（round なら 1）
        assert_eq!(floor_i32(12.0), 12);
        assert_eq!(floor_i32(12.99), 12); // floor（round-half-up なら 13＝Minor-1 の回帰ガード）
        assert_eq!(floor_i32(899.5), 899);
    }

    #[test]
    fn video_rect_px_uses_floor_boundaries() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net(
            "<html><body><video width=\"100\" height=\"50\" src=\"m.mp4\"></video></body></html>",
            "http://e/",
        );
        let mut s = Session::new(&font, net).unwrap();
        s.navigate("http://e/", 800, 1.0);
        let r = video_rect_px(&s.frame_videos()[0]);
        assert_eq!(r[2], 100, "w"); // width 属性 100 CSS px（scale=1）
        assert_eq!(r[3], 50, "h"); // height 属性 50 CSS px
        assert!(r[0] >= 0 && r[1] >= 0, "ページ座標は非負");
    }

    #[test]
    fn frame_videos_empty_without_navigate() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let s = Session::new(&font, net).unwrap();
        assert!(s.frame_videos().is_empty(), "navigate 前は空");
    }

    #[test]
    fn new_rejects_bad_font() {
        let net = html_net("<p>x</p>", "http://e/");
        let err = Session::new(b"not a font", net);
        assert!(err.is_err());
    }

    // engine の遅延契約 fixture（roadmap/20）: 2×2 PNG。同一バイトで imagedec が decode 可能。
    const PNG_2X2: &[u8] = include_bytes!("../../imagedec/testdata/rgba_2x2.png");

    /// URL で body/content-type を出し分ける mock net（`MockNet` は単一固定応答ゆえ、
    /// load_image の成功パス〔画像 URL→PNG〕検証には不足する——設計レビュー Minor 回収）。
    /// engine テストの `BytesNet` 相当。未登録 URL は Dns エラー。
    struct PagesNet {
        pages: Vec<(&'static str, Vec<u8>, &'static str)>, // (url, body, content_type)
    }
    impl Net for PagesNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            for (u, body, ct) in &self.pages {
                if *u == url {
                    return Ok(Response {
                        body: body.clone(),
                        final_url: String::from(*u),
                        content_type: Some(String::from(*ct)),
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    #[test]
    fn hit_image_returns_node_in_placeholder_and_none_outside() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        // load 遅延ゆえ画像 fetch は不要——<img> を置くだけで image_areas が埋まる（既存 MockNet 可）。
        let net = html_net(
            "<body><img src=\"/pic.png\" width=\"120\" height=\"90\"></body>",
            "http://e/",
        );
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let areas = &s.frame().unwrap().image_areas;
        assert_eq!(areas.len(), 1, "未取得 img は placeholder hit 領域を持つ");
        let r = areas[0].rect;
        let node = areas[0].node;
        // 矩形の中心はヒット、遥か外は None。
        assert_eq!(s.hit_image(r.x + r.w / 2.0, r.y + r.h / 2.0), Some(node));
        assert_eq!(s.hit_image(r.x + r.w + 1000.0, r.y + r.h + 1000.0), None);
    }

    #[test]
    fn load_image_fetches_only_clicked_node_and_removes_placeholder() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        // 2 枚の <img>。片方だけ load_image → その placeholder だけが image_areas から外れる。
        let net: Box<dyn SessionNet> = Box::new(PagesNet {
            pages: vec![
                (
                    "http://e/",
                    b"<body><img src=\"/a.png\"><img src=\"/b.png\"></body>".to_vec(),
                    "text/html",
                ),
                ("http://e/a.png", PNG_2X2.to_vec(), "image/png"),
                ("http://e/b.png", PNG_2X2.to_vec(), "image/png"),
            ],
        });
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.frame().unwrap().image_areas.len(), 2, "load 時は両方 placeholder");
        // 1 枚目のノードを取得。
        let first = s.frame().unwrap().image_areas[0].node;
        assert_eq!(s.load_image(first, 320, 1.0), CODE_OK);
        let areas = &s.frame().unwrap().image_areas;
        assert_eq!(areas.len(), 1, "取得した 1 枚だけ placeholder から外れる");
        assert_ne!(areas[0].node, first, "残るのは未取得の方");
    }

    #[test]
    fn load_image_without_navigate_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = Session::new(&font, net).unwrap();
        // navigate 前は Document 未保持。
        assert_eq!(s.load_image(0, 320, 1.0), CODE_INTERNAL);
    }

    #[test]
    fn load_image_out_of_range_node_is_harmless() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<body><img src=\"/a.png\"></body>", "http://e/");
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        // 範囲外 node は engine 側が末尾 None→false で無害（panic せず CODE_OK・placeholder 継続）。
        assert_eq!(s.load_image(999_999, 320, 1.0), CODE_OK);
        assert_eq!(s.frame().unwrap().image_areas.len(), 1, "placeholder のまま");
    }

    #[test]
    fn image_manifest_lists_all_candidates_and_empty_before_navigate() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        // 3 枚の <img>（相対 URL）＋ src 無し（除外される）＋ data: （除外）。
        let net = html_net(
            "<body><img src=\"/a.png\"><img src=\"b.png\"><img src=\"/c.png\">\
             <img><img src=\"data:image/png;base64,AAAA\"></body>",
            "http://e/dir/",
        );
        let mut s = Session::new(&font, net).unwrap();
        // navigate 前は空。
        assert_eq!(s.image_manifest_len(), 0, "navigate 前は空");
        assert_eq!(s.image_manifest_url(0), None);
        assert_eq!(s.image_manifest_node(0), None);
        assert_eq!(s.navigate("http://e/dir/", 320, 1.0), CODE_OK);
        // 解決可能な 3 枚のみ（src 無し・data: は engine の image_manifest が除外）。
        assert_eq!(s.image_manifest_len(), 3, "解決可能な img のみ");
        // 相対 URL が doc.final_url を基底に絶対化されている。
        assert_eq!(s.image_manifest_url(0), Some("http://e/a.png"));
        assert_eq!(s.image_manifest_url(1), Some("http://e/dir/b.png"));
        assert_eq!(s.image_manifest_url(2), Some("http://e/c.png"));
        // node は image_areas の placeholder node と対応（負でない・引ける）。
        assert!(s.image_manifest_node(0).is_some());
        // 範囲外は None。
        assert_eq!(s.image_manifest_url(3), None);
        assert_eq!(s.image_manifest_node(3), None);
    }

    #[test]
    fn load_images_batch_fetches_multiple_and_removes_placeholders() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net: Box<dyn SessionNet> = Box::new(PagesNet {
            pages: vec![
                (
                    "http://e/",
                    b"<body><img src=\"/a.png\"><img src=\"/b.png\"></body>".to_vec(),
                    "text/html",
                ),
                ("http://e/a.png", PNG_2X2.to_vec(), "image/png"),
                ("http://e/b.png", PNG_2X2.to_vec(), "image/png"),
            ],
        });
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.frame().unwrap().image_areas.len(), 2, "load 時は両方 placeholder");
        // manifest の全 node をバッチ取得。
        let nodes: alloc::vec::Vec<usize> =
            (0..s.image_manifest_len()).filter_map(|i| s.image_manifest_node(i)).collect();
        assert_eq!(nodes.len(), 2);
        assert_eq!(s.load_images(&nodes, 320, 1.0), CODE_OK);
        // 両方取得済み＝placeholder が消える。manifest は候補（取得後も列挙）ゆえ 2 のまま。
        assert_eq!(s.frame().unwrap().image_areas.len(), 0, "両方 placeholder から外れる");
        assert_eq!(s.image_manifest_len(), 2, "manifest は取得後も候補を列挙");
    }

    #[test]
    fn load_images_empty_and_out_of_range_are_harmless() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<body><img src=\"/a.png\"></body>", "http://e/");
        let mut s = Session::new(&font, net).unwrap();
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        // 空配列は fetch 無しで再 render のみ（冪等・placeholder 継続）。
        assert_eq!(s.load_images(&[], 320, 1.0), CODE_OK);
        assert_eq!(s.frame().unwrap().image_areas.len(), 1, "空バッチは no-op");
        // 範囲外 node は engine 側で無害。
        assert_eq!(s.load_images(&[999_999], 320, 1.0), CODE_OK);
        assert_eq!(s.frame().unwrap().image_areas.len(), 1, "placeholder のまま");
    }

    #[test]
    fn load_images_without_navigate_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = Session::new(&font, net).unwrap();
        // navigate 前は Document 未保持。
        assert_eq!(s.load_images(&[0], 320, 1.0), CODE_INTERNAL);
    }

    // ---- 診断/操作ページ（closure `android-diagnostics`・implement/36）----

    /// 診断ページ用の mock net。fetch 回数を数え、cookie policy の set を記録し、
    /// **request_log は実 `AndroidNet` と同じく「fetch した分だけ」返す**
    /// （常に固定ログを返す mock だと「ログを書いていない」欠陥を検知できない）。
    struct DiagNet {
        fetches: Rc<Cell<usize>>,
        log: Rc<TestRefCell<Vec<fetchmin::RequestRecord>>>,
        policies: Rc<TestRefCell<Vec<(String, fetchmin::CookiePolicy)>>>,
        resends: Rc<TestRefCell<Vec<httpmin::spec::RequestSpec>>>,
    }

    fn diag_spec(url: &str) -> httpmin::spec::RequestSpec {
        let u = urlmin::Url::parse(url).unwrap();
        httpmin::spec::build_spec(&u, 80, 80, Some("sid=abc"), &[])
    }

    impl Net for DiagNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            // **実装と同じ意味論**: httpmin は http(s) 以外を UnsupportedScheme にする。
            // ここで about: を握って成功させる mock だと、傍受を消す退行が
            // 「ページは出るがリンクが無い」でなく mock 内 panic で落ち、原因が読めない。
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(NetError::UnsupportedScheme);
            }
            self.fetches.set(self.fetches.get() + 1);
            self.log.borrow_mut().push(fetchmin::RequestRecord {
                url: String::from(url),
                final_url: String::from(url),
                disposition: fetchmin::Disposition::Network,
                redirected: false,
                status: 200,
                body_len: 2,
                spec: Some(diag_spec(url)),
            });
            Ok(Response {
                body: b"<html><body><p>page</p></body></html>".to_vec(),
                final_url: String::from(url),
                content_type: Some(String::from("text/html")),
            })
        }
    }

    impl SessionNet for DiagNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
        fn request_log(&self) -> Vec<fetchmin::RequestRecord> {
            self.log.borrow().clone()
        }
        fn cookie_policy_list(&self) -> Vec<(String, fetchmin::CookiePolicy)> {
            self.policies.borrow().clone()
        }
        fn set_cookie_policy(&self, host: &str, policy: fetchmin::CookiePolicy) {
            self.policies.borrow_mut().push((String::from(host), policy));
        }
        fn fetch_spec(&self, spec: &httpmin::spec::RequestSpec) -> Result<Response, NetError> {
            self.resends.borrow_mut().push(spec.clone());
            // 実装と同じく再送の帰結もログへ載る
            self.log.borrow_mut().push(fetchmin::RequestRecord {
                url: String::from("resent"),
                final_url: String::from("resent"),
                disposition: fetchmin::Disposition::Network,
                redirected: false,
                status: 200,
                body_len: 2,
                spec: Some(spec.clone()),
            });
            Ok(Response {
                body: b"ok".to_vec(),
                final_url: String::from("resent"),
                content_type: None,
            })
        }
    }

    struct DiagHandles {
        fetches: Rc<Cell<usize>>,
        policies: Rc<TestRefCell<Vec<(String, fetchmin::CookiePolicy)>>>,
        resends: Rc<TestRefCell<Vec<httpmin::spec::RequestSpec>>>,
    }

    fn diag_session(font: &[u8]) -> (Session, DiagHandles) {
        let fetches = Rc::new(Cell::new(0));
        let log = Rc::new(TestRefCell::new(Vec::new()));
        let policies = Rc::new(TestRefCell::new(Vec::new()));
        let resends = Rc::new(TestRefCell::new(Vec::new()));
        let net: Box<dyn SessionNet> = Box::new(DiagNet {
            fetches: fetches.clone(),
            log: log.clone(),
            policies: policies.clone(),
            resends: resends.clone(),
        });
        (
            Session::new(font, net).unwrap(),
            DiagHandles {
                fetches,
                policies,
                resends,
            },
        )
    }

    fn hrefs(s: &Session) -> Vec<String> {
        s.frame()
            .expect("Frame")
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect()
    }

    /// `about:network` は **net を経由せず**組む（自分自身をログ汚染しない・§1.2）。
    #[test]
    fn internal_page_does_not_touch_net() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = diag_session(&font);
        assert_eq!(s.navigate("http://e.jp/p", 320, 1.0), CODE_OK);
        assert_eq!(h.fetches.get(), 1);
        assert_eq!(s.navigate(pagemin::NETWORK_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(h.fetches.get(), 1, "内部ページは fetch しない（ログが増えない）");
        assert_eq!(s.navigate(pagemin::COOKIES_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(h.fetches.get(), 1);
    }

    /// `about:network` の再送リンクが **hit できる**（「描ける」でなく「押せる」）。
    #[test]
    fn network_page_resend_links_are_tappable() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = diag_session(&font);
        s.navigate("http://e.jp/p?utm_source=ad", 320, 1.0);
        assert_eq!(s.navigate(pagemin::NETWORK_PAGE_URL, 320, 1.0), CODE_OK);
        let hs = hrefs(&s);
        assert!(
            hs.iter().any(|h| h == "about:request/resend/0"),
            "再送リンクが押せない: {hs:?}"
        );
        assert!(hs.iter().any(|h| h == "about:request/nocookie/0"));
    }

    /// `about:cookies` の per-host 操作リンクが **訪問 host に対して** hit できる。
    #[test]
    fn cookies_page_links_are_tappable_for_visited_host() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = diag_session(&font);
        s.navigate("http://e.jp/p", 320, 1.0);
        assert_eq!(s.navigate(pagemin::COOKIES_PAGE_URL, 320, 1.0), CODE_OK);
        let hs = hrefs(&s);
        for token in ["allow", "deny", "session"] {
            let want = alloc::format!("about:cookie/{token}/e.jp");
            assert!(hs.contains(&want), "{want} が押せない: {hs:?}");
        }
    }

    /// 決定リンクの傍受＝policy を **enforce キー（request host）** で設定し、一覧へ戻る。
    #[test]
    fn cookie_decision_sets_policy_and_returns_to_list() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = diag_session(&font);
        s.navigate("http://e.jp/p", 320, 1.0);
        assert_eq!(s.navigate("about:cookie/deny/e.jp", 320, 1.0), CODE_OK);
        assert_eq!(
            *h.policies.borrow(),
            vec![(String::from("e.jp"), fetchmin::CookiePolicy::Deny)]
        );
        // 戻り先は一覧ページ（設定が反映されて見える）
        assert!(hrefs(&s).iter().any(|x| x.starts_with("about:cookie/")));
        assert_eq!(h.fetches.get(), 1, "決定と再表示で net を叩かない");
        // 不正形は設定せず一覧へ（安全側）
        assert_eq!(s.navigate("about:cookie/bogus/e.jp", 320, 1.0), CODE_OK);
        assert_eq!(h.policies.borrow().len(), 1, "未知トークンでは設定しない");
    }

    /// 再送リンクの傍受＝ログ済み spec を編集して `fetch_spec` へ送り、一覧へ戻る。
    #[test]
    fn resend_link_edits_spec_and_returns_to_list() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = diag_session(&font);
        s.navigate("http://e.jp/p?utm_source=ad", 320, 1.0);
        assert_eq!(s.navigate("about:request/nocookie/0", 320, 1.0), CODE_OK);
        let sent = h.resends.borrow();
        assert_eq!(sent.len(), 1, "再送が発火していない");
        assert!(
            !sent[0]
                .headers
                .iter()
                .any(|x| x.name.eq_ignore_ascii_case("cookie")),
            "cookie 無し再送なのに Cookie が残っている"
        );
        drop(sent);
        // 範囲外 idx・不正形は安全 no-op（再送しない）で一覧へ
        assert_eq!(s.navigate("about:request/resend/99", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate("about:request/bogus/0", 320, 1.0), CODE_OK);
        assert_eq!(h.resends.borrow().len(), 1, "範囲外・不正形で再送しない");
    }

    /// 同意ページ表示中に診断ページの決定リンクが来ても、**gate の残骸を持ち越さない**（§1.3）。
    /// 持ち越すと次の `about:egress/allow` が古い宛先へ再ナビする。
    #[test]
    fn diagnostic_decision_clears_stale_gate_pending() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = gate_session(&font);
        assert_eq!(s.navigate("http://site.test/track", 320, 1.0), CODE_EGRESS_BLOCKED);
        // 同意ページを離れる遷移（cookie 決定）
        assert_eq!(s.navigate("about:cookie/deny/e.jp", 320, 1.0), CODE_OK);
        // **`egress_shown` も落ちている**——残ると回転（rerender）で BLOCKED を返し、Java が
        // 「同意ページ表示中」に戻ってアドレスバー更新が止まり BACK が「やめる」扱いになる
        // （コードレビュー MI-2）。code に状態が載っているのでここで観測できる。
        assert_eq!(
            s.rerender(320, 1.0),
            CODE_OK,
            "内部ページ着地後も egress_shown が立ったまま（回転で同意ページ扱いに戻る）"
        );
        // 以後の決定リンクは「揃わない」＝cancel 扱いで、古い top へ再ナビしない
        assert_eq!(
            s.navigate("about:egress/allow", 320, 1.0),
            CODE_EGRESS_CANCELLED,
            "stale な pending が残っている"
        );
    }

    /// 訪問 host は重複排除され、about:／file:// は操作対象にしない。
    #[test]
    fn visited_hosts_dedup_and_skip_non_http() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = diag_session(&font);
        s.navigate("http://e.jp/a", 320, 1.0);
        s.navigate("http://e.jp/b", 320, 1.0);
        s.navigate("http://f.jp/", 320, 1.0);
        s.navigate(pagemin::NETWORK_PAGE_URL, 320, 1.0); // about: は憶えない
        assert_eq!(s.cookie_policy_hosts(), vec!["e.jp", "f.jp"]);
    }
}
