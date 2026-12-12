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

use engine::{Document, Engine, LoadError, Page, ResourceCandidate, VideoArea};
use fetchmin::{EgressPolicy, OnceDecision};
use hal::{Clock, FontProvider, NetError, Storage};
use shellmin::{
    apply_image_policy, load_images_explicit, site_key, Bookmarks, HistoryLog, ResourcePolicy,
};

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

/// フォーム部品を押した結果（`activate_control`・`set_control_value` の戻り。architecture/01 §4
/// forms-get）。Java はこれに従うだけで、判定は engine（host shell と同じ）。
pub const FORM_NONE: i32 = 0;
/// 状態が変わって再 render した（チェック・ラジオ・選択・値の変更）。Java は再 blit する
pub const FORM_CHANGED: i32 = 1;
/// 文字入力: Java が入力ダイアログを出す（初期値は `control_payload`）
pub const FORM_EDIT: i32 = 2;
/// 伏せ字の文字入力（password）
pub const FORM_EDIT_PASSWORD: i32 = 3;
/// 送信: Java が `control_payload` の URL へ移動する（リンクと同じ経路）
pub const FORM_NAVIGATE: i32 = 4;
/// 送信できない（multipart・https から http への POST など）
pub const FORM_UNSUPPORTED: i32 = 5;
/// POST の送信: Java が `navigate_post` で送る（body は Session の中にだけ置き、Java へ渡さない。
/// `control_payload` は宛先の URL）
pub const FORM_POST: i32 = 6;

/// 送る前の POST（フォームを送ったときに置き、`navigate_post` が 1 回だけ取る）
struct PendingPost {
    url: String,
    body: Vec<u8>,
    from_doc: u32,
}
/// egress gate 停止（architecture/02 §6.3）＝**同意ページを表示中**。`navigate` だけでなく
/// `rerender` もこの状態では本コードを返す（Java が状態を code から導出できるように）。
pub const CODE_EGRESS_BLOCKED: i32 = -10;
/// egress 同意で「やめる」（または stale な決定リンク）＝**画面は同意ページのまま**。
/// Java が gate 前ページを push 無しで再取得する（implement/35 §1.4）。
pub const CODE_EGRESS_CANCELLED: i32 = -12;
/// `navigate_post` が何も送らなかった（置いた POST が無い・押した文書が替わった）＝画面は今の
/// ページのまま描き直しただけ。Java は履歴を積まない（独立レビュー m-5）
pub const CODE_NOT_SENT: i32 = -13;

/// `about:cookies` の操作対象として**表示する**訪問 host の上限（新しい順）。
/// 一覧の長さ＝タップ対象の数なので、大きすぎると押せない UI になる
/// （RAM ではなく可読性の上限＝**寿命ではなく表示予算**）。
///
/// 母集合は永続履歴（`shellmin::HistoryLog`・上限 500）で host shell と同じだが、
/// **表示予算は OS 依存の量**ゆえ共有 crate では縛らない——host shell（`shell-host` の
/// `cookie_policy_hosts`）は予算を設けず履歴全件から採る（デスクトップの画面で押せる）。
/// ログ上限を host 256 / Android 64 に分けたのと同じ判断（implement/36 §1.1）。
///
/// **設定済みの policy host は予算に関わらず全件出る**（`Jar::policy_list()` 由来）ので、
/// 「設定したのに一覧から消えて解除できない」は起きない。
const MAX_POLICY_HOSTS: usize = 32;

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
    /// 現在 doc のレイアウト（帯は `paint_band_into` で描く——architecture/01 §6）。
    page: Option<Page>,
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
    /// shell 永続状態（ブックマーク・履歴・リソースポリシー）の byte 面。
    /// **net 状態（cookie/キャッシュ/egress）とはキー空間が別**の同一ディレクトリ store
    /// （host shell も同じプロファイルに 2 インスタンス開く）。
    store: Box<dyn Storage>,
    /// 履歴のタイムスタンプ源（UNIX ms）。テストは fake を注入して決定的にする。
    clock: Box<dyn Clock>,
    /// `about:blocklist` の対象（開いた時点のページの host と画像候補・T-11）。一覧へ遷移すると
    /// `doc` は一覧に替わるので、開く瞬間に控えて決定後も使い回す（host shell と同じ）。
    block_subject: Option<pagemin::BlockSubject>,
    /// フォームの結果の文字（入力の初期値か送信の URL）。`control_payload` で Java が読む
    control_payload: String,
    /// 表示中のエラーページの文書の通し番号（その上のリンクには参照元を付けない）
    error_serial: Option<u32>,
    /// 送る前の POST（body を含む。ログ・永続に置かない。ほかの移動の入口と
    /// `drop_pending_post` で捨てる）
    pending_post: Option<PendingPost>,
}

impl Session {
    /// フォント TTF を parse し（初回のみ）、Net を束ねて Session を作る。
    /// フォント parse 不能なら `Err`（JNI 側はハンドル 0 を返す）。TTF は fontdue が所有するため
    /// 呼び出し後に破棄してよい。
    pub fn new(
        font_ttf: &[u8],
        net: Box<dyn SessionNet>,
        store: Box<dyn Storage>,
        clock: Box<dyn Clock>,
    ) -> Result<Self, &'static str> {
        let mut engine = Engine::new();
        engine.ensure_font(&FontBytes(font_ttf))?;
        Ok(Session {
            engine,
            net,
            doc: None,
            page: None,
            manifest: Vec::new(),
            egress_shown: false,
            pending_top: None,
            pending_host: None,
            store,
            clock,
            block_subject: None,
            control_payload: String::new(),
            error_serial: None,
            pending_post: None,
        })
    }

    // ---- shell 永続状態（値の形は `shellmin`＝host shell と同一コード）----

    // 読み書きの口（キー・寛容な読み・空でも put）は `shellmin::{load, save, update}`
    // ＝host shell と同一コード（T-05）。ここは型を固定する薄い別名だけ。

    fn load_bookmarks(&self) -> Bookmarks {
        shellmin::load(&*self.store)
    }

    fn load_history(&self) -> HistoryLog {
        shellmin::load(&*self.store)
    }

    fn load_policy(&self) -> ResourcePolicy {
        shellmin::load(&*self.store)
    }

    fn save_policy(&mut self, p: &ResourcePolicy) {
        shellmin::save(&mut *self.store, p);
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
        self.navigate_common(url, css_width, scale, true, None)
    }

    /// **戻る・復帰のためのナビ**（BACK／egress cancel 後の gate 前ページ再取得）。
    /// `navigate` と同一だが**閲覧履歴に記録しない**——「戻った」は新しい訪問ではない
    /// （host shell の `back()`/`forward()` が `record_history` を呼ばないのと同じ意味論）。
    /// Java は既に push 性（`pushHistory`）を知っているので、そこから振り分ける
    /// ＝**記録するかどうかを発火側で確定して渡す**（implement/36 §1.7 と同じ形）。
    pub fn navigate_restore(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        self.navigate_common(url, css_width, scale, false, None)
    }

    /// 表示中の文書の通し番号（タップしたときに控え、リンク・部品の操作と組にして返す）。
    /// 文書が無ければ 0（通し番号は 1 から）
    pub fn doc_serial(&self) -> u32 {
        self.doc.as_ref().map_or(0, |d| d.serial)
    }

    /// ページの中のリンク・フォームからの移動（履歴に記録する）。`from_doc`（タップしたときの
    /// 文書）が今も表示中なら、その最終 URL を参照元にする（Referer・architecture/02 §6.6。送るかと
    /// 何を送るかは Net の規則）。同意ページ・エラーページの上、文書が替わった後は付けない
    pub fn navigate_from_page(&mut self, url: &str, from_doc: u32, css_width: u32, scale: f32) -> i32 {
        let referrer = if self.egress_shown {
            None
        } else {
            self.doc
                .as_ref()
                .filter(|d| d.serial == from_doc && Some(d.serial) != self.error_serial)
                .map(|d| d.final_url.clone())
        };
        self.navigate_common(url, css_width, scale, true, referrer.as_deref())
    }

    fn navigate_common(
        &mut self,
        url: &str,
        css_width: u32,
        scale: f32,
        record: bool,
        referrer: Option<&str>,
    ) -> i32 {
        // ほかの移動が始まったら、送らなかった POST（body）を持ち続けない（m-4）
        self.pending_post = None;
        if let Some(suffix) = url.strip_prefix(pagemin::EGRESS_PREFIX) {
            // 綴り→決定の解釈は pagemin が唯一の正（生成側と同じ 1 箇所・未知は Cancel）
            let decision = pagemin::EgressDecision::parse_suffix(suffix);
            // **record を引き継ぐ**——gate は「中断されたナビの再開」なので、元のナビが
            // BACK/復帰（記録しない）だったなら決定後の再ナビも記録しない。Java は
            // `gatePush` で決定リンクへ push 性を引き継いでおり（implement/36 §1.7）、
            // ここで捨てると Rust 側だけが情報を落とす（独立コードレビュー MA-2）。
            return self.handle_egress_decision(decision, css_width, scale, record);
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
        // ブックマーク/履歴の決定リンク（implement/37 §2.3）。**一覧ページより後**に判定する
        // ——`about:history` は `about:history/` の prefix に該当しないが、綴りが近いので
        // 順序の意図をここに残す（一覧は `internal_page_html` が完全一致で拾う）。
        if let Some(rest) = url.strip_prefix(pagemin::BOOKMARK_PREFIX) {
            return self.handle_bookmark_decision(rest, css_width, scale);
        }
        // 一覧 `about:history` は prefix `about:history/` に**一致しない**（`/` の有無）ので
        // 傍受に食われない。確認ページ `about:history-clear` も同様（綴りを分けた理由＝
        // ハンドラ自身の着地先を prefix 配下に置かない・DEVELOPMENT §4.1-6）。
        if let Some(rest) = url.strip_prefix(pagemin::HISTORY_PREFIX) {
            return self.handle_history_decision(rest, css_width, scale);
        }
        // 画像のブロック（T-11）。一覧 `about:blocklist` は prefix `about:block/` の下に無い。
        if let Some(rest) = url.strip_prefix(pagemin::BLOCK_PREFIX) {
            return self.handle_block_decision(rest, css_width, scale);
        }
        if url == pagemin::BLOCKLIST_PAGE_URL {
            // 遷移で `doc` が一覧に替わる前に対象を控える
            let prev = self.block_subject.take();
            self.block_subject =
                pagemin::capture_block_subject(&self.engine, self.doc.as_ref(), prev);
        }
        // **新しい訪問だけ履歴に記録する**（reload・決定後の内部再ナビ・BACK 復帰は記録しない
        // ＝implement/37 §2.2。host shell の記録条件と揃える）。
        self.navigate_inner_from(url, css_width, scale, record, referrer)
    }

    /// ブックマークの決定（`about:bookmark/add` ／ `remove/<idx>`）。
    ///
    /// **追加対象は「今表示している doc」**——傍受はナビの入口で行うので `self.doc` はまだ
    /// 前ページを指す（host の `display_doc()` と同じ意味論）。`about:` の内部ページは
    /// `shellmin::Bookmarks::add` が拒否する（一覧が自分自身で埋まらない）。
    fn handle_bookmark_decision(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        match pagemin::parse_bookmark_decision(rest) {
            Some(pagemin::BookmarkAction::Add) => {
                if let Some(doc) = self.doc.as_ref() {
                    let (url, title) = (doc.final_url.clone(), doc.title.clone());
                    shellmin::update(&mut *self.store, |b: &mut Bookmarks| b.add(&url, &title));
                }
            }
            Some(pagemin::BookmarkAction::Remove(idx)) => {
                shellmin::update(&mut *self.store, |b: &mut Bookmarks| b.remove(idx));
            }
            None => {} // 不正形は何もせず一覧へ（安全側）
        }
        self.navigate_inner(pagemin::BOOKMARKS_PAGE_URL, css_width, scale, false)
    }

    /// 履歴の決定（`about:history/clear` ＝**実行**）。1 段目（確認ページ
    /// `about:history-clear`）は決定ではなく**ただのページ遷移**なのでここへは来ない
    /// ——確認ページを決定 prefix の下に置くと、ハンドラが自分自身へ再ナビして無限再帰する。
    fn handle_history_decision(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        match pagemin::parse_history_decision(rest) {
            Some(pagemin::HistoryAction::Clear) => {
                // **remove でなく空 blob を put**——キーの存在が「移行済み」の証拠
                // （消すと旧形式から復活し得る＝implement/37 §1.3・`shellmin::save`）。
                shellmin::update(&mut *self.store, |h: &mut HistoryLog| {
                    h.clear();
                    true
                });
            }
            None => {}
        }
        self.navigate_inner(pagemin::HISTORY_PAGE_URL, css_width, scale, false)
    }

    /// 画像のブロックの決定（`about:block/<add|remove|promote>/<idx>`・T-11）。解釈と適用は
    /// pagemin（host shell と同じコード）。変えたときだけ保存し、一覧へ内部再ナビで戻る。
    fn handle_block_decision(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        if let (Some(action), Some(subject)) =
            (pagemin::parse_block_decision(rest), self.block_subject.clone())
        {
            let mut policy = self.load_policy();
            if pagemin::apply_block_action(&mut policy, &subject, action) {
                self.save_policy(&policy);
            }
        }
        self.navigate_inner(pagemin::BLOCKLIST_PAGE_URL, css_width, scale, false)
    }

    /// cookie ポリシー決定（`about:cookie/<policy>/<host>` リンク由来・architecture/02 §6.2）。
    /// 綴りの解釈は `pagemin` が唯一の正。不正形は設定せず一覧へ戻す（安全側）。
    fn handle_cookie_decision(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        if let Some((policy, host)) = pagemin::parse_cookie_decision(rest) {
            self.net.set_cookie_policy(host, policy);
        } else if let Some((withheld, domain, name)) = pagemin::parse_cookie_send_decision(rest) {
            self.net.set_cookie_withheld(&domain, &name, withheld);
        }
        // 再表示は **内部再ナビ**（prefix 判定を再入させない・pending は既にクリア済み）。
        self.navigate_inner(pagemin::COOKIES_PAGE_URL, css_width, scale, false)
    }

    /// 再送（`about:request/<action>/<idx>[/<paramidx>]` リンク由来・architecture/02 §6.4）。
    /// ログ済み spec を `pagemin::apply_resend` で編集して再送し、帰結は一覧の新しい行で見せる。
    /// 不正形・範囲外・spec 無しは安全 no-op で一覧へ（host の `handle_resend` と同型）。
    fn handle_resend(&mut self, rest: &str, css_width: u32, scale: f32) -> i32 {
        // 解釈・ログ参照・編集は `pagemin::resend_spec`（host と共有・T-05）。
        if let Some(spec) = pagemin::resend_spec(rest, &self.net.request_log()) {
            // 帰結はログに残る（戻り値は破棄・再送結果の描画は範囲外）。
            let _ = self.net.fetch_spec(&spec);
        }
        self.navigate_inner(pagemin::NETWORK_PAGE_URL, css_width, scale, false)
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
            pagemin::BOOKMARKS_PAGE_URL => Some(pagemin::bookmarks_page(
                self.load_bookmarks().list(),
                pagemin::HINT_ADD_TOUCH,
            )),
            pagemin::HISTORY_PAGE_URL => Some(pagemin::history_page(self.load_history().list())),
            pagemin::BLOCKLIST_PAGE_URL => Some(pagemin::blocklist_page(
                self.block_subject.as_ref(),
                &self.load_policy(),
            )),
            pagemin::HISTORY_CLEAR_PAGE_URL => {
                Some(pagemin::history_clear_confirm_page(self.load_history().len()))
            }
            _ => None,
        }
    }

    /// cookie マネージャの操作対象 host（＝enforce キー＝**request host**）。
    /// **永続履歴**の host（新しい順・[`MAX_POLICY_HOSTS`] 件まで）∪ 設定済み policy host を
    /// 重複排除・安定順で返す（母集合の源が host shell と同じになった＝implement/37 §2.6）。
    fn cookie_policy_hosts(&self) -> Vec<String> {
        let policy_hosts: Vec<String> = self
            .net
            .cookie_policy_list()
            .into_iter()
            .map(|(h, _)| h)
            .collect();
        let visited = self.load_history().recent_hosts(MAX_POLICY_HOSTS);
        pagemin::merge_policy_hosts(&visited, &policy_hosts)
    }

    /// 成功した top-level ナビを**永続履歴**へ記録する（`about:` は記録しない・連続する
    /// 同一 URL は畳む＝`shellmin::HistoryLog::record`。host shell と同じ意味論）。
    fn record_history(&mut self, final_url: &str, title: &str) {
        let ts = self.clock.unix_millis();
        shellmin::update(&mut *self.store, |h: &mut HistoryLog| h.record(final_url, title, ts));
    }

    /// load＋render の実体（**決定後の内部再ナビもここへ来る**＝pending をクリアしない）。
    /// `record`＝**このナビを閲覧履歴に記録するか**。外部起点の navigate だけ true にする
    /// （implement/37 §2.2）——`navigate_reload`（⟳）・決定リンク後の内部再ナビ・
    /// egress cancel 後に Java が行う「gate 前ページの再取得」で行が増えるのを防ぐ。
    /// 連続同一 URL の畳み込み（`shellmin`）と二重に効かせて、履歴の実用性を守る。
    fn navigate_inner(&mut self, url: &str, css_width: u32, scale: f32, record: bool) -> i32 {
        self.navigate_inner_from(url, css_width, scale, record, None)
    }

    /// フォームの POST を送る（`FORM_POST` の後に Java が呼ぶ・履歴に記録する）。置いてある POST を
    /// 1 回だけ取る。押した文書がもう表示中でなければ送らない（描き直すだけ）。egress gate は
    /// arm しない（同意からの再ナビは GET になり body を失う。redirect の別サイトの hop は非対話の
    /// Strip 側＝host と同じ・architecture/02 §6.6）
    pub fn navigate_post(&mut self, from_doc: u32, css_width: u32, scale: f32) -> i32 {
        let Some(p) = self.pending_post.take() else {
            return self.not_sent(css_width, scale);
        };
        let referrer = if self.egress_shown || p.from_doc != from_doc {
            None
        } else {
            self.doc
                .as_ref()
                .filter(|d| d.serial == from_doc && Some(d.serial) != self.error_serial)
                .map(|d| d.final_url.clone())
        };
        let Some(referrer) = referrer else {
            return self.not_sent(css_width, scale);
        };
        self.pending_top = None;
        self.pending_host = None;
        let req = hal::Request {
            url: &p.url,
            initiator: Some(&referrer),
            top_level: true,
            post: Some((&p.body, engine::FORM_URLENCODED)),
            redirected_from: None,
        };
        let result = self.engine.load_request(&req, self.net.as_net());
        drop(p.body);
        match result {
            Ok(mut doc) => {
                let title = doc.title.clone();
                self.record_history(&doc.final_url.clone(), &title);
                self.apply_autofetch(&mut doc);
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = false;
                CODE_OK
            }
            Err(e) => {
                let code = load_error_code(&e);
                let html =
                    pagemin::error_page_html(&p.url, &error_message(&e), Some(pagemin::HINT_TOUCH));
                let mut doc = self.engine.parse_html(html.as_bytes(), &p.url);
                // 失敗の表示も取り直さない（取り直すと GET になる）
                doc.post_result = true;
                self.error_serial = Some(doc.serial);
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = false;
                code
            }
        }
    }

    /// 送らなかった: 今のページを描き直して `CODE_NOT_SENT`（同意ページの上なら同意ページの code）
    fn not_sent(&mut self, css_width: u32, scale: f32) -> i32 {
        match self.rerender(css_width, scale) {
            CODE_OK => CODE_NOT_SENT,
            other => other,
        }
    }

    /// 送らなかった POST を捨てる（Java が読込中で受け付けなかったとき・m-4）
    pub fn drop_pending_post(&mut self) {
        self.pending_post = None;
    }

    /// 表示中の文書がフォームの送信（POST）の結果（とその失敗・知らせ）か。Java は戻るの履歴の
    /// 1 件ごとにこれを持ち、戻る・再読み込みで取り直さず [`Self::show_post_notice`] を呼ぶ
    /// （URL で覚えると、同じ URL の GET のページまで戻れなくなる・独立レビュー M-2）
    pub fn current_is_post_result(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.post_result)
    }

    /// POST の結果へ戻る・再読み込みするときの知らせのページ（取り直さない・architecture/02 §6.6）。
    /// 知らせ自身も POST の結果の印を持つ（そこで再読み込みしても取り直さない）
    pub fn show_post_notice(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        self.pending_post = None;
        let html = pagemin::post_result_notice_html(url);
        let mut doc = self.engine.parse_html(html.as_bytes(), url);
        doc.post_result = true;
        self.error_serial = Some(doc.serial);
        self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
        self.doc = Some(doc);
        self.refresh_manifest();
        self.egress_shown = false;
        CODE_OK
    }

    /// [`Self::navigate_inner`] に参照元（Referer・architecture/02 §6.6）を添える
    fn navigate_inner_from(
        &mut self,
        url: &str,
        css_width: u32,
        scale: f32,
        record: bool,
        referrer: Option<&str>,
    ) -> i32 {
        // 内部ページは net を経由せず組む（implement/36 §1.2）。**gate を arm しない**
        // ——fetch しない URL に arm すると解除漏れの窓ができる。`about:network` が
        // 自分自身をログに載せないのもここが根拠（観測が観測対象を変えない）。
        if let Some(html) = self.internal_page_html(url) {
            let doc = self.engine.parse_html(html.as_bytes(), url);
            self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
            self.doc = Some(doc);
            self.refresh_manifest();
            self.egress_shown = false;
            return CODE_OK;
        }
        // 対話 gate をこの URL にアンカーする（`engine.load` へ渡すのと byte 同一＝配線不変条件）。
        self.net.arm_egress_gate(Some(url));
        let result = self.engine.load_from(url, referrer, self.net.as_net());
        // arm の寿命は 1 ナビゲーション（サブリソースの `load_image` は arm しないので、
        // 残しておくと URL が偶然一致した時に gate が立ち画像だけ黙って落ちる）。
        self.net.arm_egress_gate(None);
        match result {
            Ok(mut doc) => {
                if record {
                    // 着地 URL で記録する（`about:cookies` の操作 host もここが源）。
                    let title = doc.title.clone();
                    self.record_history(&doc.final_url.clone(), &title);
                }
                // per-site の「常に画像取得」（roadmap/22 §4）。**blacklist を尊重する経路**は
                // `shellmin::apply_image_policy` ただ 1 つ＝host shell と同一コード。
                self.apply_autofetch(&mut doc);
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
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
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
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
                self.error_serial = Some(doc.serial);
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
                self.doc = Some(doc);
                self.refresh_manifest();
                self.egress_shown = false;
                code
            }
        }
    }

    /// egress 同意の決定（`about:egress/<suffix>` リンク由来・architecture/02 §6.3）。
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
        record: bool,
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
        // 中断されたナビの**再開**なので、記録可否は元のナビ（発火側）が決めた `record` に従う。
        self.navigate_inner(&top, css_width, scale, record)
    }

    /// リロード＝**キャッシュの強制検証つき** navigate（architecture/02 §5.6 の `ForceRevalidate`）。
    ///
    /// フラグの寿命を**このメソッド内に閉じる**（Java へ setter を露出しない）——ナビ 1 回は
    /// ページ＋サブリソースの複数 fetch から成るため one-shot では効かず、逆に Java 側で
    /// 立てて戻す設計にすると「戻し忘れ＝以後ずっと no-cache」の漏れが起き得る。
    /// **閲覧履歴には記録しない**（同じページの取り直し＝新しい訪問ではない。host shell の
    /// `reload` が通常枝で `record_history` を呼ばないのと同じ意味論・implement/37 §2.2）。
    /// ⚠️ 連続重複の畳み込み（`shellmin`）に頼ってはいけない——直前が別 URL（BACK 直後など）なら
    /// 畳まれず行が増える（独立コードレビュー MA-1・2026-08-29）。
    pub fn navigate_reload(&mut self, url: &str, css_width: u32, scale: f32) -> i32 {
        self.net.set_force_revalidate(true);
        let code = self.navigate_common(url, css_width, scale, false, None);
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
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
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

    /// 当該 doc の site が「常に全取得」なら画像を載せる（blacklist 尊重）。
    /// host shell の `maybe_autofetch` と同型（判定も適用も `shellmin`）。
    fn apply_autofetch(&mut self, doc: &mut Document) {
        let Some(host) = site_key(&doc.final_url) else {
            return; // about: / file:// は site を持たない
        };
        let policy = self.load_policy();
        if policy.is_always(&host) {
            apply_image_policy(&self.engine, self.net.as_net(), doc, &host, &policy);
        }
    }

    /// 表示中ページの site が「常に画像取得」か（パネルのボタン表示用）。
    /// site を持たない（`about:`・未ナビ）ときは `None`＝**ボタンを出さない**
    /// （押しても意味が無い操作を出さない）。
    pub fn image_always_state(&self) -> Option<bool> {
        let host = site_key(&self.doc.as_ref()?.final_url)?;
        Some(self.load_policy().is_always(&host))
    }

    /// 表示中ページの site の「常に画像取得」をトグルして**永続**し、ON になったら
    /// その場で画像を取得して再 render する（host の Cmd+Shift+I と同じ意味論）。
    ///
    /// **判定・掃除・blacklist 尊重はすべて `shellmin`**——Java は真偽 1 個を受け取るだけで、
    /// ポリシーのロジックを持たない（implement/37 の禁じ手）。戻りはトグル後の状態
    /// （1=常に取得 / 0=既定 / 負=エラーコード）。
    pub fn toggle_image_always(&mut self, css_width: u32, scale: f32) -> i32 {
        let Some(mut doc) = self.doc.take() else {
            return CODE_INTERNAL;
        };
        let Some(host) = site_key(&doc.final_url) else {
            self.doc = Some(doc);
            return CODE_INTERNAL; // site を持たないページ（about: 等）
        };
        let mut policy = self.load_policy();
        let now_on = policy.toggle_image_always(&host);
        self.save_policy(&policy);
        if now_on {
            apply_image_policy(&self.engine, self.net.as_net(), &mut doc, &host, &policy);
        }
        self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
        self.doc = Some(doc);
        self.refresh_manifest();
        i32::from(now_on)
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    /// 帯の高さ（見える範囲の高さ `view_h` に対して。ページ無しは None・architecture/01 §6）。
    /// 帯の高さは scroll に依らないので、Java はこれで Bitmap を確保してから描かせる。
    pub fn band_height(&self, view_h: u32) -> Option<u32> {
        let page = self.page.as_ref()?;
        Some(shellmin::band_around(0, view_h, page.height).1)
    }

    /// 見える範囲 `[scroll, scroll + view_h)` のまわりの帯を `out`（`page.width ×
    /// band_height(view_h) × 4` バイト）へ描き、帯の上端のページ座標を返す。ページ無し・
    /// 長さ違いは None（`out` は触らない）。
    pub fn paint_band_into(&mut self, scroll: u32, view_h: u32, out: &mut [u8]) -> Option<u32> {
        let page = self.page.as_ref()?;
        let (y0, h) = shellmin::band_around(scroll, view_h, page.height);
        self.engine.paint_band_into(page, y0, h, out).then_some(y0)
    }

    /// 現在 Frame の動画オーバーレイ矩形リスト（ページ座標・物理 px）。Frame 無しは空。
    /// JNI 側（`frameVideo*`）が index で引く。src 解決可能なものだけが載る（第1 closure の
    /// 寛容除外——src も `<source>` も無い `<video>` は collect_videos が除く）。
    pub fn frame_videos(&self) -> &[VideoArea] {
        self.page.as_ref().map(|f| f.videos.as_slice()).unwrap_or(&[])
    }

    /// ページ座標のヒットテスト（スクロール加算は Java 側）。リンク無しは None。
    pub fn hit_link(&self, page_x: f32, page_y: f32) -> Option<&str> {
        let frame = self.page.as_ref()?;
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
        let frame = self.page.as_ref()?;
        frame
            .links
            .iter()
            .find(|l| l.anchor_y.is_some() && l.rect.contains(page_x, page_y))
            .and_then(|l| l.anchor_y)
            .map(floor_i32)
    }

    /// 未取得画像プレースホルダのヒットテスト（architecture/01 §9）。ページ座標（スクロール加算は
    /// Java 側）でヒットした `<img>` の DOM arena index を返す。リンク判定の後に呼ぶ契約
    /// （`<a><img>` は遷移が優先——shell-host `hit_image` と同型）。取得済み img は engine が
    /// `image_areas` に載せないため、hit 対象は未取得プレースホルダのみ。
    pub fn hit_image(&self, page_x: f32, page_y: f32) -> Option<usize> {
        self.page.as_ref()?.image_at(page_x, page_y)
    }

    /// ページ座標のフォーム部品の node（無ければ None）。当たり判定は `Page::control_at`（host と同じ）。
    /// 文書の通し番号は `doc_serial` で同じときに控える
    pub fn hit_control(&self, page_x: f32, page_y: f32) -> Option<usize> {
        self.page.as_ref()?.control_at(page_x, page_y).map(|c| c.node)
    }

    /// フォームの結果の文字（入力の初期値か送信の URL）
    pub fn control_payload(&self) -> &str {
        &self.control_payload
    }

    /// フォーム部品を押した（architecture/01 §4 forms-get）。戻りは `FORM_*`。解釈は
    /// `shellmin::press_control`（host と同じ）。`from_doc` はタップしたときの文書の通し番号で、
    /// 文書が替わっていれば何もしない（`FORM_NONE`）。送信は URL を `control_payload` に置くだけで、
    /// 移動は Java がリンクと同じ経路（履歴・egress の gate・参照元を含む）で行う
    pub fn activate_control(&mut self, from_doc: u32, node: usize, css_width: u32, scale: f32) -> i32 {
        let at = engine::ControlRef { doc: from_doc, node };
        let Some(mut doc) = self.doc.take() else {
            return CODE_INTERNAL;
        };
        let step = shellmin::press_control(&self.engine, &mut doc, at);
        self.finish_form(doc, step, css_width, scale)
    }

    /// 文字入力の値を変え（再 render）、`submit` なら form を送る URL を `control_payload` に置く。
    /// 解釈は `shellmin::commit_text`（host と同じ）
    pub fn set_control_value(
        &mut self,
        from_doc: u32,
        node: usize,
        value: &str,
        submit: bool,
        css_width: u32,
        scale: f32,
    ) -> i32 {
        let at = engine::ControlRef { doc: from_doc, node };
        let Some(mut doc) = self.doc.take() else {
            return CODE_INTERNAL;
        };
        let step = shellmin::commit_text(&self.engine, &mut doc, at, value, submit);
        self.finish_form(doc, step, css_width, scale)
    }

    /// `FormStep` を `FORM_*` に写し、描き直しが要れば layout する
    fn finish_form(
        &mut self,
        doc: Document,
        step: shellmin::FormStep,
        css_width: u32,
        scale: f32,
    ) -> i32 {
        let r = match step {
            shellmin::FormStep::Edit { value, password } => {
                self.control_payload = value;
                if password { FORM_EDIT_PASSWORD } else { FORM_EDIT }
            }
            shellmin::FormStep::Rerender => {
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
                FORM_CHANGED
            }
            shellmin::FormStep::Navigate(url) => {
                self.control_payload = url;
                FORM_NAVIGATE
            }
            shellmin::FormStep::Post { url, body } => {
                self.control_payload = url.clone();
                self.pending_post = Some(PendingPost { url, body, from_doc: doc.serial });
                FORM_POST
            }
            shellmin::FormStep::Unsupported => {
                // 値は入っているので描き直す（送れなくても欄には入れた値が見える・レビュー R-2）
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
                FORM_UNSUPPORTED
            }
            shellmin::FormStep::Nothing => FORM_NONE,
        };
        self.doc = Some(doc);
        r
    }

    /// 未取得画像プレースホルダのクリック取得（architecture/01 §9）。当該ノードを `load_image` し、
    /// 成否によらず再 render で反映する（成功＝画像・失敗/上限＝placeholder or alt のまま）。
    /// スクロールは Java 側が保持（`rerender` と同型・戻り＝エラーコード）。Document 未保持は
    /// 内部状態エラー。負/範囲外 node は engine 側が末尾 None→false で無害に扱う。
    pub fn load_image(&mut self, node_index: usize, css_width: u32, scale: f32) -> i32 {
        match self.doc.take() {
            Some(mut doc) => {
                self.engine.load_image(&mut doc, node_index, self.net.as_net());
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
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
    ///
    /// 「全取得」は blacklist を守る（T-11・`shellmin::load_images_explicit`）。1 枚のタップ取得
    /// （[`Self::load_image`]）は blacklist に関わらず取る。
    pub fn load_images(&mut self, nodes: &[usize], css_width: u32, scale: f32) -> i32 {
        let policy = self.load_policy();
        match self.doc.take() {
            Some(mut doc) => {
                load_images_explicit(&self.engine, self.net.as_net(), &mut doc, nodes, &policy);
                self.page = Some(self.engine.layout_page(&doc, css_width.max(1), scale));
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
// 呼び手の `jni` は android target でだけ build される（host では単体テストだけが使う）。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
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
    use shellmin::{BOOKMARKS_KEY, HISTORY_KEY, RESOURCE_POLICY_KEY};
    use alloc::string::ToString;
    use alloc::vec::Vec;
    use core::cell::Cell;
    use core::cell::RefCell as TestRefCell;
    use hal::{Net, Response};

    /// テスト用の in-memory Storage。**no-op の既定を作らない**——「書けたつもりで
    /// 何も残らない」store を既定にすると、永続の配線が丸ごと死んでも全テストが緑になる
    /// （前 closure の教訓＝既定が silently ineffective に倒れる形を作らない）。
    #[derive(Default, Clone)]
    struct MemStore {
        map: Rc<TestRefCell<alloc::collections::BTreeMap<String, Vec<u8>>>>,
    }

    impl Storage for MemStore {
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.map.borrow().get(key).cloned()
        }
        fn put(&mut self, key: &str, value: &[u8]) {
            self.map.borrow_mut().insert(key.to_string(), value.to_vec());
        }
        fn remove(&mut self, key: &str) {
            self.map.borrow_mut().remove(key);
        }
    }

    /// 決定的な時計（呼ぶたび 1000ms 進む＝記録順が ts で判別できる）。
    struct FakeClock {
        now: Cell<u64>,
    }

    impl Clock for FakeClock {
        fn unix_millis(&self) -> u64 {
            let t = self.now.get();
            self.now.set(t + 1000);
            t
        }
    }

    fn fake_clock() -> Box<dyn Clock> {
        Box::new(FakeClock {
            now: Cell::new(1_700_000_000_000),
        })
    }

    /// 既定の Session（store はその場限り）。永続を観測するテストは
    /// [`session_with_store`] で store を持ち出す。
    fn session(font: &[u8], net: Box<dyn SessionNet>) -> Session {
        Session::new(font, net, Box::new(MemStore::default()), fake_clock()).unwrap()
    }

    /// store を共有して持つ Session（永続の中身を検証する・再起動を模す）。
    fn session_with_store(font: &[u8], net: Box<dyn SessionNet>, store: MemStore) -> Session {
        Session::new(font, net, Box::new(store), fake_clock()).unwrap()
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
                    post_result: false,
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
                post_result: false,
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
                post_result: false,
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
            session(font, net),
            GateHandles {
                armed_urls,
                once_calls,
                policy_calls,
            },
        )
    }

    /// gate で停止したら**同意ページが描かれ、5 択が実際に hit できる**（architecture/01 §7 の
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
            .page()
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
                    post_result: false,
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
        let mut s = session(&font, net);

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
        let mut s = session(&font, net);
        let code = s.navigate("http://example.com/", 320, 1.0);
        assert_eq!(code, CODE_OK);
        let page = s.page().expect("page 有効");
        assert!(page.width >= 1 && page.height >= 1);
        let width = page.width;
        // 帯は「帯の高さ × 幅 × 4」ちょうどのバッファへ描け、長さ違いは触らない（architecture/01 §6）
        let band_h = s.band_height(100).unwrap();
        let mut out = vec![7u8; (width * band_h * 4) as usize];
        assert_eq!(s.paint_band_into(0, 100, &mut out), Some(0));
        assert!(out.iter().any(|&b| b != 7), "描かれた");
        let mut short = vec![7u8; out.len() - 1];
        assert_eq!(s.paint_band_into(0, 100, &mut short), None);
        assert!(short.iter().all(|&b| b == 7));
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
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let frame = s.page().unwrap();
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
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let frame = s.page().unwrap();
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
        let mut s = session(&font, net);
        let code = s.navigate("http://nope.invalid/", 320, 1.0);
        assert_eq!(code, CODE_DNS); // エラーコードは返しつつ…
        assert!(s.page().is_some(), "…エラーページ Frame は有効"); // 「エラーもコンテンツ」
    }

    #[test]
    fn rerender_without_doc_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = session(&font, net);
        // navigate 前は Document 未保持。
        assert_eq!(s.rerender(320, 1.0), CODE_INTERNAL);
        // navigate 後は再レイアウト成功（幅変更）。
        s.navigate("http://e/", 320, 1.0);
        assert_eq!(s.rerender(480, 2.0), CODE_OK);
        assert!(s.page().is_some());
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
        let mut s = session(&font, net);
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
        let mut s = session(&font, net);
        // scale=2 で矩形は物理 px（links/paintBand と同じ正準）。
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
        let mut s = session(&font, net);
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
        let s = session(&font, net);
        assert!(s.frame_videos().is_empty(), "navigate 前は空");
    }

    #[test]
    fn new_rejects_bad_font() {
        let net = html_net("<p>x</p>", "http://e/");
        let err = Session::new(b"not a font", net, Box::new(MemStore::default()), fake_clock());
        assert!(err.is_err());
    }

    // engine の遅延契約 fixture（architecture/01 §9）: 2×2 PNG。同一バイトで imagedec が decode 可能。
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
                        post_result: false,
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    /// 取得した URL と参照元の記録
    type Seen = Rc<core::cell::RefCell<Vec<(String, Option<String>)>>>;

    /// 参照元を記録する Net（Referer の配線の確認用。規則そのものは fetchmin のテスト）
    struct RefNet {
        pages: PagesNet,
        seen: Seen,
    }
    impl Net for RefNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.fetch_from(url, None)
        }
        fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
            self.seen.borrow_mut().push((String::from(url), referrer.map(String::from)));
            self.pages.fetch(url)
        }
    }
    impl SessionNet for RefNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
    }

    /// リンク・フォームからの移動（`navigate_from_page`）は今の文書を参照元に、入力した URL
    /// （`navigate`）は参照元なし、文書の画像は文書を参照元にして Net へ渡る（architecture/02 §6.6）
    #[test]
    fn referrer_reaches_net_for_page_moves_and_images_only() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let seen = Rc::new(core::cell::RefCell::new(Vec::new()));
        let net: Box<dyn SessionNet> = Box::new(RefNet {
            pages: PagesNet {
                pages: vec![
                    ("http://e/a", b"<body><a href=/b>b</a></body>".to_vec(), "text/html"),
                    ("http://e/b", b"<body><img src=/i.png></body>".to_vec(), "text/html"),
                ],
            },
            seen: seen.clone(),
        });
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/a", 320, 1.0), CODE_OK);
        let from_a = s.doc_serial();
        assert_eq!(s.navigate_from_page("http://e/b", from_a, 320, 1.0), CODE_OK);
        let img = s.manifest[0].node;
        s.load_image(img, 320, 1.0);
        // 古い文書（a）の通し番号での移動・エラーページの上からの移動は参照元なし
        assert_eq!(s.navigate_from_page("http://e/a", from_a, 320, 1.0), CODE_OK);
        assert!(s.navigate("http://e/missing", 320, 1.0) < 0);
        let on_error = s.doc_serial();
        assert_eq!(s.navigate_from_page("http://e/a", on_error, 320, 1.0), CODE_OK);
        assert_eq!(
            *seen.borrow(),
            vec![
                (String::from("http://e/a"), None),
                (String::from("http://e/b"), Some(String::from("http://e/a"))),
                (String::from("http://e/i.png"), Some(String::from("http://e/b"))),
                (String::from("http://e/a"), None),
                (String::from("http://e/missing"), None),
                (String::from("http://e/a"), None),
            ]
        );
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
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let areas = &s.page().unwrap().image_areas;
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
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.page().unwrap().image_areas.len(), 2, "load 時は両方 placeholder");
        // 1 枚目のノードを取得。
        let first = s.page().unwrap().image_areas[0].node;
        assert_eq!(s.load_image(first, 320, 1.0), CODE_OK);
        let areas = &s.page().unwrap().image_areas;
        assert_eq!(areas.len(), 1, "取得した 1 枚だけ placeholder から外れる");
        assert_ne!(areas[0].node, first, "残るのは未取得の方");
    }

    #[test]
    fn load_image_without_navigate_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = session(&font, net);
        // navigate 前は Document 未保持。
        assert_eq!(s.load_image(0, 320, 1.0), CODE_INTERNAL);
    }

    #[test]
    fn load_image_out_of_range_node_is_harmless() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<body><img src=\"/a.png\"></body>", "http://e/");
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        // 範囲外 node は engine 側が末尾 None→false で無害（panic せず CODE_OK・placeholder 継続）。
        assert_eq!(s.load_image(999_999, 320, 1.0), CODE_OK);
        assert_eq!(s.page().unwrap().image_areas.len(), 1, "placeholder のまま");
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
        let mut s = session(&font, net);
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
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.page().unwrap().image_areas.len(), 2, "load 時は両方 placeholder");
        // manifest の全 node をバッチ取得。
        let nodes: alloc::vec::Vec<usize> =
            (0..s.image_manifest_len()).filter_map(|i| s.image_manifest_node(i)).collect();
        assert_eq!(nodes.len(), 2);
        assert_eq!(s.load_images(&nodes, 320, 1.0), CODE_OK);
        // 両方取得済み＝placeholder が消える。manifest は候補（取得後も列挙）ゆえ 2 のまま。
        assert_eq!(s.page().unwrap().image_areas.len(), 0, "両方 placeholder から外れる");
        assert_eq!(s.image_manifest_len(), 2, "manifest は取得後も候補を列挙");
    }

    #[test]
    fn load_images_empty_and_out_of_range_are_harmless() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<body><img src=\"/a.png\"></body>", "http://e/");
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        // 空配列は fetch 無しで再 render のみ（冪等・placeholder 継続）。
        assert_eq!(s.load_images(&[], 320, 1.0), CODE_OK);
        assert_eq!(s.page().unwrap().image_areas.len(), 1, "空バッチは no-op");
        // 範囲外 node は engine 側で無害。
        assert_eq!(s.load_images(&[999_999], 320, 1.0), CODE_OK);
        assert_eq!(s.page().unwrap().image_areas.len(), 1, "placeholder のまま");
    }

    #[test]
    fn load_images_without_navigate_is_internal_error() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net = html_net("<p>x</p>", "http://e/");
        let mut s = session(&font, net);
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
        withheld: Rc<TestRefCell<Vec<(String, String, bool)>>>,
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
                later_hops: Vec::new(),
            });
            Ok(Response {
                body: b"<html><body><p>page</p></body></html>".to_vec(),
                final_url: String::from(url),
                content_type: Some(String::from("text/html")),
                post_result: false,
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
        fn set_cookie_withheld(&self, domain: &str, name: &str, withheld: bool) {
            self.withheld.borrow_mut().push((String::from(domain), String::from(name), withheld));
        }
        fn cookie_views(&self) -> Vec<fetchmin::CookieView> {
            vec![fetchmin::CookieView {
                domain: String::from("e.jp"),
                name: String::from("sid x"),
                path: String::from("/"),
                secure: false,
                http_only: true,
                session: true,
                withheld: false,
                stored: true,
            }]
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
                later_hops: Vec::new(),
            });
            Ok(Response {
                body: b"ok".to_vec(),
                final_url: String::from("resent"),
                content_type: None,
                post_result: false,
            })
        }
    }

    struct DiagHandles {
        fetches: Rc<Cell<usize>>,
        policies: Rc<TestRefCell<Vec<(String, fetchmin::CookiePolicy)>>>,
        resends: Rc<TestRefCell<Vec<httpmin::spec::RequestSpec>>>,
        withheld: Rc<TestRefCell<Vec<(String, String, bool)>>>,
    }

    fn diag_session_with_store(font: &[u8], store: MemStore) -> (Session, DiagHandles) {
        let (mut sess, h) = diag_session(font);
        // store だけ差し替える（net 側の handle はそのまま使いたいので再構築しない）
        sess.store = Box::new(store);
        (sess, h)
    }

    fn diag_session(font: &[u8]) -> (Session, DiagHandles) {
        let fetches = Rc::new(Cell::new(0));
        let log = Rc::new(TestRefCell::new(Vec::new()));
        let policies = Rc::new(TestRefCell::new(Vec::new()));
        let resends = Rc::new(TestRefCell::new(Vec::new()));
        let withheld = Rc::new(TestRefCell::new(Vec::new()));
        let net: Box<dyn SessionNet> = Box::new(DiagNet {
            fetches: fetches.clone(),
            log: log.clone(),
            policies: policies.clone(),
            resends: resends.clone(),
            withheld: withheld.clone(),
        });
        (
            session(font, net),
            DiagHandles {
                fetches,
                policies,
                resends,
                withheld,
            },
        )
    }

    fn hrefs(s: &Session) -> Vec<String> {
        s.page()
            .expect("Frame")
            .links
            .iter()
            .map(|l| l.href.clone())
            .collect()
    }

    // ---- shell 永続状態（closure `android-shell-state`・implement/37 §4.2）----

    /// fetch 回数を数える PagesNet（ポリシー適用が**実際に効いた**ことを wire で見る）。
    struct CountingPagesNet {
        pages: Vec<(&'static str, Vec<u8>, &'static str)>,
        fetched: Rc<TestRefCell<Vec<String>>>,
    }

    impl Net for CountingPagesNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            for (u, body, ct) in &self.pages {
                if *u == url {
                    self.fetched.borrow_mut().push(String::from(url));
                    return Ok(Response {
                        body: body.clone(),
                        final_url: String::from(*u),
                        content_type: Some(String::from(*ct)),
                        post_result: false,
                    });
                }
            }
            Err(NetError::Dns)
        }
    }

    impl SessionNet for CountingPagesNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
    }

    /// 画像 2 枚のページを返す net と、fetch した URL の記録。
    fn image_page_net() -> (Box<dyn SessionNet>, Rc<TestRefCell<Vec<String>>>) {
        let fetched = Rc::new(TestRefCell::new(Vec::new()));
        let net: Box<dyn SessionNet> = Box::new(CountingPagesNet {
            pages: vec![
                (
                    "http://e/",
                    b"<body><img src=\"/a.png\"><img src=\"/ads.png\"></body>".to_vec(),
                    "text/html",
                ),
                ("http://e/a.png", PNG_2X2.to_vec(), "image/png"),
                ("http://e/ads.png", PNG_2X2.to_vec(), "image/png"),
            ],
            fetched: fetched.clone(),
        });
        (net, fetched)
    }

    /// 外部起点の navigate は履歴に残り、**内部ページは残らない**（host shell と同条件）。
    #[test]
    fn navigate_records_history_but_not_internal_pages() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = {
            let (mut s, h) = diag_session_with_store(&font, store.clone());
            assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
            assert_eq!(s.navigate(pagemin::NETWORK_PAGE_URL, 320, 1.0), CODE_OK);
            (s, h)
        };
        let log = HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap());
        assert_eq!(log.len(), 1, "内部ページは記録しない: {:?}", log.list());
        assert_eq!(log.list()[0].url, "http://e/p");
        // 別ページも記録される（＝1 件で止まる実装になっていない）
        assert_eq!(s.navigate("http://e/q", 320, 1.0), CODE_OK);
        assert_eq!(
            HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap()).len(),
            2
        );
    }

    /// **⟳（reload）と決定リンク後の再表示は履歴を増やさない**（implement/37 §2.2）。
    /// 素直に `navigate_inner` へ記録を置くと、リロードのたびに 500 件枠を食い潰す。
    #[test]
    fn reload_and_internal_renav_do_not_grow_history() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate_reload("http://e/p", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate_reload("http://e/p", 320, 1.0), CODE_OK);
        // cookie 決定リンク → 一覧への内部再ナビ
        assert_eq!(s.navigate("about:cookie/deny/e", 320, 1.0), CODE_OK);
        let log = HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap());
        assert_eq!(log.len(), 1, "1 訪問＝1 行: {:?}", log.list());
    }

    /// **BACK／復帰のナビは履歴に記録しない**（`navigate_restore`）。
    /// 「戻った」は新しい訪問ではない——host shell の `back()` と同じ意味論。
    /// これが無いと BACK を繰り返すだけで 500 件枠が埋まる（実機検証 2026-08-29 で検出）。
    #[test]
    fn navigate_restore_does_not_record_history() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/a", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate("http://e/b", 320, 1.0), CODE_OK);
        // BACK 相当（Java は pushHistory=false のとき restore を呼ぶ）
        assert_eq!(s.navigate_restore("http://e/a", 320, 1.0), CODE_OK);
        let log = HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap());
        assert_eq!(log.len(), 2, "戻りで行が増えない: {:?}", log.list());
        assert_eq!(log.list()[1].url, "http://e/b");
        // 復帰でも内部ページの傍受・描画は通常どおり働く（記録だけが違う）
        assert_eq!(s.navigate_restore(pagemin::BOOKMARKS_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(
            HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap()).len(),
            2
        );
    }

    /// **Java の入口 URL と `pagemin` の定数が一致している**ことを固定する（独立コードレビュー MI-3）。
    ///
    /// 決定リンクの綴りがずれても native 側は「不正形＝安全 no-op で一覧へ」に倒すので、
    /// **押せるのに効かない**形で黙って壊れる（architecture/01 §7 で塞いだ欠陥と同形）。Java 側には
    /// テスト機構が無いため、ソースを読み込んで綴りの一致だけを機械的に見る（drift ガード）。
    #[test]
    fn java_entry_urls_match_pagemin_constants() {
        let panel = include_str!("../../../android/src/jp/legacybrother/shell/LoadingPanel.java");
        for url in [
            pagemin::BOOKMARKS_PAGE_URL,
            pagemin::HISTORY_PAGE_URL,
            pagemin::BOOKMARK_ADD_URL,
            pagemin::NETWORK_PAGE_URL,
            pagemin::COOKIES_PAGE_URL,
            pagemin::BLOCKLIST_PAGE_URL,
        ] {
            assert!(
                panel.contains(&alloc::format!("\"{url}\"")),
                "LoadingPanel.java に {url} が無い（綴りが drift した）"
            );
        }
    }

    /// **⟳（reload）は履歴を増やさない**——畳み込みに頼らない並び（BACK の直後に ⟳）で固定する。
    /// 独立コードレビュー MA-1: `navigate_reload` が `navigate`（record=true）を呼んでおり、
    /// 直前レコードが別 URL のとき実際に 1 行増えていた。
    #[test]
    fn reload_after_back_does_not_grow_history() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/a", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate("http://e/b", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate_restore("http://e/a", 320, 1.0), CODE_OK); // BACK
        assert_eq!(s.navigate_reload("http://e/a", 320, 1.0), CODE_OK); // ⟳
        let log = HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap());
        assert_eq!(log.len(), 2, "⟳ で行が増えない: {:?}", log.list());
        assert_eq!(log.list()[1].url, "http://e/b");
    }

    /// **gate 決定後の再ナビは元のナビの記録可否に従う**（独立コードレビュー MA-2）。
    ///
    /// Java は同意ページ上のリンク（＝決定リンク）に**中断中のナビの push 性を引き継がせる**
    /// （`BrowserActivity.onLink` の `gatePush`・implement/36 §1.7）ので、決定リンクは
    /// BACK 由来なら `navigate_restore` で届く。Session はその `record` を再ナビへ流すだけでよい
    /// ——**着地側で「gate 由来か」を解釈しない**（前 closure で穴になった形）。
    /// ⚠️ この対応が崩れると（Java が常に `navigate` で決定リンクを送ると）BACK のたびに履歴が増える。
    #[test]
    fn egress_decision_inherits_record_from_originating_navigation() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = gate_session(&font);
        s.store = Box::new(store.clone());
        // BACK 由来のナビが gate で止まる
        assert_eq!(
            s.navigate_restore("http://site.test/track", 320, 1.0),
            CODE_EGRESS_BLOCKED
        );
        // 「今回だけ許可」＝Java は gatePush（=false）を引き継いで restore で送る
        assert_eq!(s.navigate_restore("about:egress/allow", 320, 1.0), CODE_OK);
        let log = store
            .get(HISTORY_KEY)
            .map(|b| HistoryLog::deserialize(&b))
            .unwrap_or_default();
        assert!(log.is_empty(), "BACK 由来の gate 決定で記録しない: {:?}", log.list());

        // 対照: 新しい訪問（navigate）由来なら記録する（＝常に false に倒していない）
        let (mut s2, _h2) = gate_session(&font);
        s2.store = Box::new(store.clone());
        assert_eq!(
            s2.navigate("http://site.test/track", 320, 1.0),
            CODE_EGRESS_BLOCKED
        );
        assert_eq!(s2.navigate("about:egress/allow", 320, 1.0), CODE_OK);
        assert_eq!(
            HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap()).len(),
            1
        );
    }

    /// **トグル ON の即時取得も blacklist を尊重する**（独立コードレビュー MA-3）。
    /// navigate 着地経路だけを見ていると、トグル経路の `apply_image_policy` を
    /// `load_all_images` に置き換えても全緑で通ってしまう。判定は **wire**（fetch した URL）で。
    #[test]
    fn toggle_on_respects_blacklist_on_the_wire() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let mut policy = ResourcePolicy::default();
        policy.add_blacklist_url("e", "http://e/ads.png");
        store
            .map
            .borrow_mut()
            .insert(String::from(RESOURCE_POLICY_KEY), policy.serialize());

        let (net, fetched) = image_page_net();
        let mut s = session_with_store(&font, net, store.clone());
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        fetched.borrow_mut().clear(); // ページ取得ぶんを落として、以降は画像だけを見る
        assert_eq!(s.toggle_image_always(320, 1.0), 1);
        let got = fetched.borrow().clone();
        assert!(got.iter().any(|u| u == "http://e/a.png"), "許可分は取る: {got:?}");
        assert!(
            !got.iter().any(|u| u == "http://e/ads.png"),
            "blacklist は取らない: {got:?}"
        );
    }

    /// `about:cookies` の操作 host は**永続履歴**由来（プロセスを跨いでも同じ母集合）。
    #[test]
    fn cookie_policy_hosts_come_from_persisted_history() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        {
            let (mut s, _h) = diag_session_with_store(&font, store.clone());
            assert_eq!(s.navigate("http://a.jp/1", 320, 1.0), CODE_OK);
            assert_eq!(s.navigate("http://b.jp/1", 320, 1.0), CODE_OK);
        }
        // 別 Session（＝プロセス再起動相当）でも同じ host が出る
        let (s2, _h) = diag_session_with_store(&font, store.clone());
        let hosts = s2.cookie_policy_hosts();
        assert!(hosts.iter().any(|h| h == "a.jp"), "{hosts:?}");
        assert!(hosts.iter().any(|h| h == "b.jp"), "{hosts:?}");
    }

    /// 表示予算（[`MAX_POLICY_HOSTS`]）で一覧が青天井にならない（新しい順に残る）。
    #[test]
    fn policy_host_list_is_capped_to_display_budget() {
        let mut log = HistoryLog::default();
        for i in 0..(MAX_POLICY_HOSTS + 5) {
            log.record(&alloc::format!("http://h{i}.jp/"), "t", i as u64);
        }
        let hosts = log.recent_hosts(MAX_POLICY_HOSTS);
        assert_eq!(hosts.len(), MAX_POLICY_HOSTS);
        assert_eq!(hosts[0], alloc::format!("h{}.jp", MAX_POLICY_HOSTS + 4), "新しい順");
    }

    /// パネルの「このページを追加」＝`about:bookmark/add` が**表示中のページ**を憶え、
    /// 一覧ページに出て、**別 Session（再起動相当）でも残る**。
    #[test]
    fn bookmark_add_link_persists_current_page() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        {
            let (mut s, _h) = diag_session_with_store(&font, store.clone());
            assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
            assert_eq!(s.navigate(pagemin::BOOKMARK_ADD_URL, 320, 1.0), CODE_OK);
            // 着地は一覧ページ（結果が見える）
            assert!(hrefs(&s).iter().any(|h| h == "http://e/p"), "{:?}", hrefs(&s));
        }
        let list = Bookmarks::deserialize(&store.get(BOOKMARKS_KEY).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list.list()[0].url, "http://e/p");
        // 再起動相当でも一覧に出る
        let (mut s2, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s2.navigate(pagemin::BOOKMARKS_PAGE_URL, 320, 1.0), CODE_OK);
        assert!(hrefs(&s2).iter().any(|h| h == "http://e/p"));
    }

    /// 一覧ページ上で「追加」しても**内部ページは憶えない**（一覧が自分自身で埋まらない）。
    #[test]
    fn bookmark_add_refuses_internal_page() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate(pagemin::BOOKMARKS_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(s.navigate(pagemin::BOOKMARK_ADD_URL, 320, 1.0), CODE_OK);
        let list = store
            .get(BOOKMARKS_KEY)
            .map(|b| Bookmarks::deserialize(&b))
            .unwrap_or_default();
        assert!(list.is_empty());
    }

    /// 削除リンクは**押した行だけ**消し、範囲外は安全 no-op（stale リンクの二重タップ）。
    #[test]
    fn bookmark_remove_link_deletes_that_row_only() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://a.jp/", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate(pagemin::BOOKMARK_ADD_URL, 320, 1.0), CODE_OK);
        assert_eq!(s.navigate("http://b.jp/", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate(pagemin::BOOKMARK_ADD_URL, 320, 1.0), CODE_OK);
        assert_eq!(s.navigate("about:bookmark/remove/9", 320, 1.0), CODE_OK);
        assert_eq!(
            Bookmarks::deserialize(&store.get(BOOKMARKS_KEY).unwrap()).len(),
            2,
            "範囲外は no-op"
        );
        assert_eq!(s.navigate("about:bookmark/remove/0", 320, 1.0), CODE_OK);
        let list = Bookmarks::deserialize(&store.get(BOOKMARKS_KEY).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!(list.list()[0].url, "http://b.jp/");
    }

    /// **履歴の全消去は 2 段**——1 段目（確認ページ）では消えない。
    #[test]
    fn history_clear_requires_confirmation() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
        // 1 段目: 確認ページが出るだけ
        assert_eq!(s.navigate(pagemin::HISTORY_CLEAR_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(
            HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap()).len(),
            1,
            "確認だけでは消さない"
        );
        assert!(hrefs(&s).iter().any(|h| h == pagemin::HISTORY_CLEAR_EXEC_URL));
        // 2 段目: 実行
        assert_eq!(s.navigate(pagemin::HISTORY_CLEAR_EXEC_URL, 320, 1.0), CODE_OK);
        let blob = store.get(HISTORY_KEY).expect("キーは残す（空 blob を put）");
        assert!(HistoryLog::deserialize(&blob).is_empty());
        assert_eq!(blob, b"v1\n".to_vec(), "remove でなく空 blob（移行済みの証拠を消さない）");
    }

    /// 一覧ページ（`about:history`）が決定リンクの傍受に食われない（prefix の綴り分離）。
    /// **`navigate()` 経由で**確かめ、**一覧を開くだけでは消えない**ことまで見る
    /// （`internal_page_html` を直接呼ぶ形では傍受が一覧を食っても緑・独立コードレビュー MI-1）。
    #[test]
    fn history_list_url_is_not_eaten_by_decision_prefix() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate(pagemin::HISTORY_PAGE_URL, 320, 1.0), CODE_OK);
        // 一覧が描かれ（確認ページではない）、履歴は消えていない
        assert!(hrefs(&s).iter().any(|h| h == pagemin::HISTORY_CLEAR_PAGE_URL));
        assert!(!hrefs(&s).iter().any(|h| h == pagemin::HISTORY_CLEAR_EXEC_URL));
        assert_eq!(
            HistoryLog::deserialize(&store.get(HISTORY_KEY).unwrap()).len(),
            1
        );
        // **確認ページも傍受に食われない**（`about:history-clear` は決定 prefix の外）。
        // ここまで見ないと「prefix を `about:history` に広げる」退行が緑で通る
        // ——一覧も確認ページも「不正形→一覧へ」に倒れて同じ絵が出るため。
        assert_eq!(s.navigate(pagemin::HISTORY_CLEAR_PAGE_URL, 320, 1.0), CODE_OK);
        assert!(
            hrefs(&s).iter().any(|h| h == pagemin::HISTORY_CLEAR_EXEC_URL),
            "確認ページが出る: {:?}",
            hrefs(&s)
        );
    }

    /// 「常に画像取得」トグルは**永続**し、次のナビで自動取得が効く（配線の両端）。
    #[test]
    fn image_always_toggle_persists_and_autofetches_next_navigation() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (net, fetched) = image_page_net();
        let mut s = session_with_store(&font, net, store.clone());
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.image_always_state(), Some(false));
        assert_eq!(s.page().unwrap().image_areas.len(), 2, "既定は placeholder");
        // トグル ON＝その場で取得し、状態は store に載る
        assert_eq!(s.toggle_image_always(320, 1.0), 1);
        assert_eq!(s.image_always_state(), Some(true));
        assert!(s.page().unwrap().image_areas.is_empty(), "ON で即取得");
        let policy = ResourcePolicy::deserialize(&store.get(RESOURCE_POLICY_KEY).unwrap());
        assert!(policy.is_always("e"), "永続まで届く");

        // **別 Session（再起動相当）でも navigate 時に自動取得**
        let (net2, fetched2) = image_page_net();
        let mut s2 = session_with_store(&font, net2, store.clone());
        assert_eq!(s2.navigate("http://e/", 320, 1.0), CODE_OK);
        assert!(s2.page().unwrap().image_areas.is_empty(), "再起動後も自動取得");
        assert_eq!(fetched2.borrow().len(), 3, "ページ＋画像 2 枚");
        drop(fetched);
    }

    /// `about:blocklist` で入れたブロックが、次の自動取得で wire から消える（T-11 の配線の両端）。
    /// 一覧から 2 度目の決定でも対象（開いた時点のページ）が保たれることも見る。
    #[test]
    fn blocklist_add_is_respected_by_autofetch_on_the_wire() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (net, _fetched) = image_page_net();
        let mut s = session_with_store(&font, net, store.clone());
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate(pagemin::BLOCKLIST_PAGE_URL, 320, 1.0), CODE_OK);
        assert!(hrefs(&s).iter().any(|h| h == "about:block/add/1"), "{:?}", hrefs(&s));
        assert_eq!(s.navigate("about:block/add/1", 320, 1.0), CODE_OK);
        // 一覧へ戻った後も対象は http://e/（ads.png はブロック中・a.png はまだリンク）
        assert!(!hrefs(&s).iter().any(|h| h == "about:block/add/1"));
        assert!(hrefs(&s).iter().any(|h| h == "about:block/add/0"));
        assert!(hrefs(&s).iter().any(|h| h == "about:block/remove/0"));
        let mut policy = ResourcePolicy::deserialize(&store.get(RESOURCE_POLICY_KEY).unwrap());
        assert!(policy.is_blacklisted("e", "http://e/ads.png"));
        policy.toggle_image_always("e");
        store
            .map
            .borrow_mut()
            .insert(String::from(RESOURCE_POLICY_KEY), policy.serialize());
        // 再起動相当: 自動取得はブロックした 1 枚を取らない
        let (net2, fetched2) = image_page_net();
        let mut s2 = session_with_store(&font, net2, store.clone());
        assert_eq!(s2.navigate("http://e/", 320, 1.0), CODE_OK);
        let got = fetched2.borrow().clone();
        assert!(got.iter().any(|u| u == "http://e/a.png"), "{got:?}");
        assert!(!got.iter().any(|u| u == "http://e/ads.png"), "ブロックした画像は取らない: {got:?}");
    }

    /// **ポリシーの適用が blacklist を尊重している**ことを wire（fetch した URL）で見る。
    /// `apply_image_policy` の呼び出しを消す／`load_all_images` に置き換えると落ちる。
    #[test]
    fn autofetch_respects_blacklist_on_the_wire() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        // e を Always にし、ads.png だけ blacklist
        let mut policy = ResourcePolicy::default();
        assert!(policy.toggle_image_always("e"));
        policy.add_blacklist_url("e", "http://e/ads.png");
        store
            .map
            .borrow_mut()
            .insert(String::from(RESOURCE_POLICY_KEY), policy.serialize());

        let (net, fetched) = image_page_net();
        let mut s = session_with_store(&font, net, store.clone());
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        let got = fetched.borrow().clone();
        assert!(got.iter().any(|u| u == "http://e/a.png"), "許可分は取る: {got:?}");
        assert!(
            !got.iter().any(|u| u == "http://e/ads.png"),
            "blacklist は取らない: {got:?}"
        );
    }

    /// フォーム（forms-get）: 文字入力を押す → 初期値 → 値を入れて送る → 送信の URL。チェックは
    /// 押すと再 render。判定は engine で、Java は戻りの `FORM_*` に従うだけ（host と同じ結果）。
    #[test]
    fn form_tap_edit_and_submit_give_get_url() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let net: Box<dyn SessionNet> = Box::new(PagesNet {
            pages: vec![(
                "http://e/f",
                "<body><form action=/s><input name=q value=a><input type=checkbox name=c>\
                 <input type=submit value=Go></form></body>"
                    .as_bytes()
                    .to_vec(),
                "text/html",
            )],
        });
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/f", 320, 1.0), CODE_OK);
        let controls = s.page().unwrap().controls.clone();
        assert_eq!(controls.len(), 3);
        let (q, c, go) = (controls[0].node, controls[1].node, controls[2].node);
        let r = controls[0].rect;
        assert_eq!(s.hit_control(r.x + 1.0, r.y + 1.0), Some(q));
        let d = s.doc_serial();
        assert_eq!(s.activate_control(d, q, 320, 1.0), FORM_EDIT);
        assert_eq!(s.control_payload(), "a");
        assert_eq!(s.activate_control(d, c, 320, 1.0), FORM_CHANGED);
        assert_eq!(s.set_control_value(d, q, "日本 語", true, 320, 1.0), FORM_NAVIGATE);
        assert_eq!(s.control_payload(), "http://e/s?q=%E6%97%A5%E6%9C%AC+%E8%AA%9E&c=on");
        assert_eq!(s.activate_control(d, go, 320, 1.0), FORM_NAVIGATE);
        assert_eq!(s.activate_control(d, 999_999, 320, 1.0), FORM_NONE);
        // 文書が替わった後（同じ URL を読み直した＝同じ形の文書）の古い指し先は効かない（レビュー M-2）
        assert_eq!(s.navigate("http://e/f", 320, 1.0), CODE_OK);
        assert_ne!(s.doc_serial(), d);
        assert_eq!(s.activate_control(d, go, 320, 1.0), FORM_NONE);
        assert_eq!(s.set_control_value(d, q, "x", true, 320, 1.0), FORM_NONE);
    }

    /// POST を記録し、成功を POST の結果として返す Net（body は記録して照合する）
    type Posts = Rc<core::cell::RefCell<Vec<(String, Option<String>, Vec<u8>)>>>;
    struct PostNet {
        pages: PagesNet,
        posts: Posts,
    }
    impl Net for PostNet {
        fn fetch(&self, url: &str) -> Result<Response, NetError> {
            self.pages.fetch(url)
        }
        fn fetch_request(&self, r: &hal::Request<'_>) -> Result<Response, NetError> {
            let Some((body, ct)) = r.post else {
                return self.fetch_from(r.url, r.initiator);
            };
            assert_eq!(ct, "application/x-www-form-urlencoded");
            self.posts.borrow_mut().push((String::from(r.url), r.initiator.map(String::from), body.to_vec()));
            let mut res = self.pages.fetch(r.url)?;
            res.post_result = true;
            Ok(res)
        }
    }
    impl SessionNet for PostNet {
        fn as_net(&self) -> &dyn Net {
            self
        }
    }

    /// フォームの POST（architecture/02 §6.6）: body は Session の中だけを通り 1 回だけ送られる。
    /// 結果の文書には POST の印が付き（Java が戻るの履歴の 1 件ごとに持つ）、知らせのページは
    /// 取り直さない。押した文書が替わっていたら送らず `CODE_NOT_SENT`（Java は履歴を積まない）
    #[test]
    fn form_post_sends_once_and_marks_the_result_document() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let posts = Rc::new(core::cell::RefCell::new(Vec::new()));
        // 自分自身へ送るログインフォーム（よくある形・レビュー M-2）
        let form = b"<body><form method=post action=\"\"><input name=u><input type=submit></form></body>".to_vec();
        let net: Box<dyn SessionNet> = Box::new(PostNet {
            pages: PagesNet { pages: vec![("http://e/login", form, "text/html")] },
            posts: posts.clone(),
        });
        let mut s = session(&font, net);
        assert_eq!(s.navigate("http://e/login", 320, 1.0), CODE_OK);
        assert!(!s.current_is_post_result());
        let u = s.page().unwrap().controls[0].node;
        let d = s.doc_serial();
        assert_eq!(s.set_control_value(d, u, "me", true, 320, 1.0), FORM_POST);
        assert_eq!(s.control_payload(), "http://e/login", "Java へ渡るのは URL だけ");
        assert_eq!(s.navigate_post(d, 320, 1.0), CODE_OK);
        assert!(s.current_is_post_result(), "POST の結果の印");
        assert_eq!(
            *posts.borrow(),
            vec![(String::from("http://e/login"), Some(String::from("http://e/login")), b"u=me".to_vec())]
        );
        // 2 回目の navigate_post は送らない（置いた POST は 1 回だけ）・履歴を積まない code
        assert_eq!(s.navigate_post(s.doc_serial(), 320, 1.0), CODE_NOT_SENT);
        assert_eq!(posts.borrow().len(), 1);
        // 知らせ（Java が POST の印のある履歴へ戻る・再読み込みするとき）は取り直さない
        assert_eq!(s.show_post_notice("http://e/login", 320, 1.0), CODE_OK);
        assert_eq!(s.current_title(), pagemin::POST_RESULT_TITLE);
        assert!(s.current_is_post_result(), "知らせの上の再読み込みも取り直さない");
        assert_eq!(posts.borrow().len(), 1);
        // 同じ URL の GET のページ（POST の前のフォーム）へは戻れる（URL では覚えない）
        assert_eq!(s.navigate_restore("http://e/login", 320, 1.0), CODE_OK);
        assert!(!s.current_is_post_result());
        assert_eq!(s.page().unwrap().controls.len(), 2, "フォームが出る");
        // 押した文書が替わっていたら送らない
        let d = s.doc_serial();
        let u = s.page().unwrap().controls[0].node;
        assert_eq!(s.set_control_value(d, u, "x", true, 320, 1.0), FORM_POST);
        assert_eq!(s.navigate("http://e/login", 320, 1.0), CODE_OK);
        assert_eq!(s.navigate_post(d, 320, 1.0), CODE_NOT_SENT);
        assert_eq!(posts.borrow().len(), 1);
        // ほかの移動・drop で置いた POST（body）は消える（レビュー m-4）
        let d = s.doc_serial();
        let u = s.page().unwrap().controls[0].node;
        assert_eq!(s.set_control_value(d, u, "y", true, 320, 1.0), FORM_POST);
        s.drop_pending_post();
        assert_eq!(s.navigate_post(d, 320, 1.0), CODE_NOT_SENT);
        assert_eq!(posts.borrow().len(), 1);
    }

    /// パネルの「全取得」（`load_images`）は blacklist を守り、1 枚のタップ取得（`load_image`）は
    /// 取る（T-11・2026-12-12）。判定は wire（fetch した URL）で。`load_images_explicit` を
    /// node をそのまま `load_image` するループに戻すと落ちる。
    #[test]
    fn explicit_fetch_all_respects_blacklist_but_tap_does_not() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let mut policy = ResourcePolicy::default();
        policy.add_blacklist_url("e", "http://e/ads.png");
        store
            .map
            .borrow_mut()
            .insert(String::from(RESOURCE_POLICY_KEY), policy.serialize());
        let (net, fetched) = image_page_net();
        let mut s = session_with_store(&font, net, store.clone());
        assert_eq!(s.navigate("http://e/", 320, 1.0), CODE_OK);
        assert!(fetched.borrow().iter().all(|u| u == "http://e/"), "既定は画像を取らない");
        let nodes: alloc::vec::Vec<usize> =
            (0..s.image_manifest_len()).filter_map(|i| s.image_manifest_node(i)).collect();
        assert_eq!(nodes.len(), 2);
        assert_eq!(s.load_images(&nodes, 320, 1.0), CODE_OK);
        let got = fetched.borrow().clone();
        assert!(got.iter().any(|u| u == "http://e/a.png"), "許可分は取る: {got:?}");
        assert!(!got.iter().any(|u| u == "http://e/ads.png"), "全取得は blacklist を守る: {got:?}");
        assert_eq!(s.page().unwrap().image_areas.len(), 1, "ads.png は placeholder のまま");
        // 1 枚のタップ取得は blacklist に関わらず取る
        let ads = (0..s.image_manifest_len())
            .find(|&i| s.image_manifest_url(i) == Some("http://e/ads.png"))
            .and_then(|i| s.image_manifest_node(i))
            .unwrap();
        assert_eq!(s.load_image(ads, 320, 1.0), CODE_OK);
        assert!(fetched.borrow().iter().any(|u| u == "http://e/ads.png"), "タップは取る");
        assert_eq!(s.page().unwrap().image_areas.len(), 0);
    }

    /// `about:` や未ナビでは「常に画像取得」を出さない（押しても意味が無い操作を出さない）。
    #[test]
    fn image_always_state_is_none_without_site() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, _h) = diag_session(&font);
        assert_eq!(s.image_always_state(), None, "未ナビ");
        assert_eq!(s.navigate(pagemin::BOOKMARKS_PAGE_URL, 320, 1.0), CODE_OK);
        assert_eq!(s.image_always_state(), None, "内部ページは site を持たない");
        assert_eq!(s.toggle_image_always(320, 1.0), CODE_INTERNAL);
    }

    /// 回転（`rerender`）は**ナビでない**＝履歴もポリシーも動かさない
    /// （システム由来の再入も入口として数える＝implement/36 §3.1 の教訓）。
    #[test]
    fn rerender_does_not_touch_persisted_state() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let store = MemStore::default();
        let (mut s, _h) = diag_session_with_store(&font, store.clone());
        assert_eq!(s.navigate("http://e/p", 320, 1.0), CODE_OK);
        let before = store.get(HISTORY_KEY).unwrap();
        assert_eq!(s.rerender(480, 1.0), CODE_OK);
        assert_eq!(s.rerender(320, 1.0), CODE_OK);
        assert_eq!(store.get(HISTORY_KEY).unwrap(), before, "回転で履歴が動かない");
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

    /// 保管中の Cookie の「送らない」リンクが押せて、傍受されて Net に届き、一覧へ戻る（T-38）
    #[test]
    fn cookie_withhold_link_is_tappable_and_reaches_net() {
        let Some(font) = load_font_bytes() else {
            return;
        };
        let (mut s, h) = diag_session(&font);
        assert_eq!(s.navigate(pagemin::COOKIES_PAGE_URL, 320, 1.0), CODE_OK);
        let link = String::from("about:cookie/withhold/e.jp/sid%20x");
        assert!(hrefs(&s).contains(&link), "{:?}", hrefs(&s));
        assert_eq!(s.navigate(&link, 320, 1.0), CODE_OK);
        assert_eq!(*h.withheld.borrow(), vec![(String::from("e.jp"), String::from("sid x"), true)]);
        assert!(hrefs(&s).contains(&link), "一覧へ戻る");
        assert!(h.policies.borrow().is_empty(), "policy の決定とは別");
        assert_eq!(s.navigate("about:cookie/send/e.jp/sid%20x", 320, 1.0), CODE_OK);
        assert_eq!(h.withheld.borrow().last(), Some(&(String::from("e.jp"), String::from("sid x"), false)));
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
