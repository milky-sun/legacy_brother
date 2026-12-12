//! AndroidNet — `hal::Net` 実装（増分2）。
//!
//! 経路: DNS(`getaddrinfo`)→ libc TCP(`SO_RCVTIMEO`/`SO_SNDTIMEO` 15s)→ TLS(rustls unbuffered)
//! → `httpmin::fetch` → `hal::Response`。redirect/gzip/framing/上限は httpmin 契約
//! （roadmap/02 §httpmin・§エラー写像）。`FetchError`→`NetError` は機械写像。
//!
//! **HTTP 状態層（closure `android-http-state`・architecture/02 §5.7）**: fetch は `fetchmin::fetch`
//! を通り、Cookie jar・HTTP キャッシュ・egress guard を host（hal-host）と**同一ロジック**で
//! 通す（永続先は [`crate::AndroidStorage`]）。`file://` は非対応で httpmin が `UnsupportedScheme`。
//!
//! **egress の対話 gate（closure `egress-consent-android`）**: `interactive` は **URL アンカー方式**で
//! fetch ごとに決まる——`Session` が `arm_egress_gate` した top-level URL と **byte 一致**する fetch
//! だけが対話（＝cross-site 追跡 hop で停止して同意ページを出す）で、サブリソースや再送は非対話
//! （silent strip）。host（`HostNet`）と同じ分界（architecture/02 §6.3・implement/35 §1.3）。
//!
//! **診断/操作ページの読み口（closure `android-diagnostics`）**: fetch ログ・cookie の一覧/policy・
//! spec 再送を inherent メソッドで開ける（`hal::Net` trait は無改変）。`Session` は `SessionNet`
//! 経由で読む（implement/36 §1.1・§1.5）。
//!
//! net-probe-api19 の socket/tls_stream/TimeProvider 雛形（実機 E2E 済み）からの移植。
//! 本実装での改良（コードレビュー注意 2 点・roadmap/02:59-61）:
//! ① encode/encrypt の `InsufficientSize` はバッファ拡張で再試行（雛形は固定 16KiB で一律エラー）
//! ② read ループに進捗ゼロ検出（空ペイロードレコード連発への防御）
//!
//! **unsafe 例外領域**（DEVELOPMENT §4）: libc/JNI 直叩き。全 unsafe に `// SAFETY:`。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;

use hal::{Net, NetError, Response};

use crate::os_errno;
use crate::storage::AndroidStorage;
use fetchmin::{
    CookiePolicy, CookieView, Disposition, EgressGuard, EgressPolicy, Jar, NetState, OnceDecision,
    RequestRecord,
};
use httpmin::spec::RequestSpec;
use httpmin::{Connector, Deadline, FetchError, FetchResponse, Stream, StreamError};

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};

/// syscall 単位のアイドルタイムアウト（roadmap/02 の機能スコープ表・hal-host とパリティ）。
const SOCK_TIMEOUT_SECS: i64 = 15;

/// fetch ログ保持上限（リングバッファ・超過は先頭 drain）。
///
/// **host（`hal_host::MAX_REQUEST_LOG` = 256）と意図的に別値**——これは「壊れ方」ではなく
/// **OS 依存の資源予算**（レガシー端末 RAM 512MB 級・DEVELOPMENT §1.2「取得も保持も最小限」）
/// なので共有 crate で両者を縛らない。Android は tap-to-load（architecture/01 §9）で画像を自動取得
/// しないため 1 ナビが生む record は数件で、64 なら直近数ページ分が残る。
/// ⚠️ これは同時に「`about:network` で遡れる深さ」の上限でもある（implement/36 §1.1）。
pub const MAX_REQUEST_LOG: usize = 64;

// ============================================================================
// hal::Net 実装
// ============================================================================

/// `hal::Net` 実装。TLS 設定（webpki-roots ＋ ring）を 1 度だけ構築して保持し、
/// **HTTP 状態層（Cookie jar・キャッシュ・egress policy）を内包する**（architecture/02 §5.1＝
/// 状態はエンジン外・Net 実装の内側）。
///
/// `Net::fetch(&self)` の trait 面を保つため内部可変性（`RefCell`）を使う——native は
/// **単一 engine thread** からのみ呼ぶ契約（roadmap/02 §スレッド契約）ゆえ並行アクセスは
/// 構造的に無い（hal-host が単一イベントループで同じ流儀を採るのと対称）。
pub struct AndroidNet {
    tls_config: Arc<ClientConfig>,
    /// Cookie/キャッシュ/egress policy/fetch ログ/gate のアンカー（永続先は `<filesDir>/state`）。
    /// 解釈と適用は `fetchmin::NetState`（`HostNet` と共有・T-04）。fetch ログは logcat にも
    /// 出す——観測窓が違う（アプリが落ちた後に読めるのは logcat だけ）。
    net: NetState<AndroidStorage>,
    /// 1 回の取得の全体の期限（ms・既定 `httpmin::FETCH_DEADLINE_MS`。テストは縮める）
    deadline_ms: u64,
}

impl AndroidNet {
    /// 取得 1 回ぶんの Connector（全体の期限はここで始まる＝redirect の連鎖ぜんぶで 1 つ）
    fn connector(&self) -> AndroidConnector {
        AndroidConnector {
            tls_config: self.tls_config.clone(),
            deadline: Deadline::new(monotonic_ms, self.deadline_ms),
        }
    }

    /// TLS 設定を構築し、永続層から Cookie jar と egress policy を復元する
    /// （Session 生成時に 1 度・JNI create から呼ぶ）。
    pub fn new(store: AndroidStorage) -> Self {
        AndroidNet {
            tls_config: build_tls_config(),
            net: NetState::new(store, now_unix(), MAX_REQUEST_LOG),
            deadline_ms: httpmin::FETCH_DEADLINE_MS,
        }
    }
}

/// `Session` が借りる Net の面＝`hal::Net`＋**リロードの強制検証スイッチ**。
///
/// `hal::Net` trait は無改変のまま（エンジンが見る面は変えない）、Android shell が要る
/// 追加操作だけを hal-android 内部の trait で足す——host が `HostNet` の inherent メソッド
/// （`set_force_revalidate`）で同じことをしているのと同じ分界（architecture/02 §5.6）。
/// `set_force_revalidate` の既定は no-op ゆえ、リロードを持たない Net（テストの mock）は
/// `as_net` だけ書けば実装できる。
///
/// **`as_net` を明示に持つ理由**（コードレビュー n-1）: `&dyn SessionNet` → `&dyn Net` の
/// 暗黙変換（trait upcasting）は **Rust 1.86 以降**の言語機能で、MSRV の暗黙の床になる。
/// 移植性最上位の方針では言語機能への依存を増やしたくないので、1 行の明示変換で置き換える。
pub trait SessionNet: Net {
    /// エンジンへ渡す `hal::Net` 面（実装は `self` を返すだけ）。
    fn as_net(&self) -> &dyn Net;

    /// リロード時のキャッシュ強制検証（既定 no-op）。
    fn set_force_revalidate(&self, _on: bool) {}

    /// 対話 gate 対象の top-level URL をアンカー／解除する（既定 no-op）。
    fn arm_egress_gate(&self, _top_url: Option<&str>) {}

    /// gate 停止した hop の送出記述子を回収する（既定 None＝同意ページは「確認対象がありません」）。
    fn take_pending_request(&self) -> Option<RequestSpec> {
        None
    }

    /// consent 決定の 1-fetch オーバーライド（既定 no-op）。
    fn set_egress_once(&self, _once: OnceDecision) {}

    /// per-destination policy を設定して永続（既定 no-op）。
    fn set_egress_policy(&self, _host: &str, _policy: EgressPolicy) {}

    /// 直近 fetch ログのスナップショット（既定は空＝`about:network` が「まだ取得がありません」）。
    fn request_log(&self) -> Vec<RequestRecord> {
        Vec::new()
    }

    /// 非既定 cookie ポリシーの一覧（既定は空）。
    fn cookie_policy_list(&self) -> Vec<(String, CookiePolicy)> {
        Vec::new()
    }

    /// 保管 cookie のサマリ（既定は空・値は含めない）。
    fn cookie_views(&self) -> Vec<CookieView> {
        Vec::new()
    }

    /// per-host cookie ポリシーを設定して永続（既定 no-op）。
    fn set_cookie_policy(&self, _host: &str, _policy: CookiePolicy) {}

    /// Cookie（domain, name）を送るか送らないかを選んで永続（既定 no-op・T-38）。
    fn set_cookie_withheld(&self, _domain: &str, _name: &str, _withheld: bool) {}

    /// ログ済み／編集済み spec の再送（既定は「再送できない」＝Io）。
    fn fetch_spec(&self, _spec: &RequestSpec) -> Result<Response, NetError> {
        Err(NetError::Io)
    }
}

impl SessionNet for AndroidNet {
    fn as_net(&self) -> &dyn Net {
        self
    }
    /// リロード時の強制検証（1 ナビゲーションの間だけ true＝`Session::navigate_reload`）。
    fn set_force_revalidate(&self, on: bool) {
        self.net.set_force_revalidate(on);
    }
    /// `Session` が `engine.load` へ渡すのと **byte 同一**の URL で arm し、load 後に `None` で
    /// 解除する（arm の寿命は 1 ナビゲーション）。解除時に pending を消さない理由は
    /// `fetchmin::NetState::arm_egress_gate`。
    fn arm_egress_gate(&self, top_url: Option<&str>) {
        self.net.arm_egress_gate(top_url);
    }
    fn take_pending_request(&self) -> Option<RequestSpec> {
        self.net.take_pending_request()
    }
    fn set_egress_once(&self, once: OnceDecision) {
        self.net.set_egress_once(once);
    }
    fn set_egress_policy(&self, host: &str, policy: EgressPolicy) {
        self.net.set_egress_policy(host, policy);
    }
    fn request_log(&self) -> Vec<RequestRecord> {
        self.net.request_log()
    }
    fn cookie_policy_list(&self) -> Vec<(String, CookiePolicy)> {
        self.net.cookie_policy_list()
    }
    fn cookie_views(&self) -> Vec<CookieView> {
        self.net.cookie_views()
    }
    fn set_cookie_policy(&self, host: &str, policy: CookiePolicy) {
        self.net.set_cookie_policy(host, policy);
    }
    fn set_cookie_withheld(&self, domain: &str, name: &str, withheld: bool) {
        self.net.set_cookie_withheld(domain, name, withheld);
    }
    /// 再送（architecture/02 §6.4・意味論は `fetchmin::NetState::fetch_spec`＝`HostNet` と同一）。
    fn fetch_spec(&self, spec: &RequestSpec) -> Result<Response, NetError> {
        let mut connector = self.connector();
        let res = self.net.fetch_spec(&mut connector, now_unix(), spec);
        Ok(to_hal_response(res.map_err(map_err)?))
    }
}

impl Net for AndroidNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        self.fetch_from(url, None)
    }

    fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
        self.fetch_request(&hal::Request { url, initiator: referrer, top_level: true, post: None, redirected_from: None })
    }

    /// 要求を送る（Referer・Origin・SameSite・POST・architecture/02 §6.6。規則は fetchmin）
    fn fetch_request(&self, r: &hal::Request<'_>) -> Result<Response, NetError> {
        let url = r.url;
        let req = fetchmin::Req { url, initiator: r.initiator, top_level: r.top_level, post: r.post, redirected_from: r.redirected_from };
        // URL のクエリ以降は logcat に載せない（token 等の機微情報漏れ防止・レビュー Minor）。
        log::debug!("AndroidNet::fetch url={}", redact_query(url));
        let mut connector = self.connector();
        // このチェーンの起点 URL が arm 済み top_url と **byte 一致**するときだけ対話 gate を
        // 有効化する（architecture/02 §6.3）。`engine.load` は同じ url を `net.fetch` へ素通しするので
        // top-level のみに効き、サブリソース（CSS/画像・`load_image`）は非対話 strip になる。
        // ここが唯一の choke point（テストが直接呼ぶ `run_fetch` に置くと引数が全テストへ波及する）。
        self.net.begin_fetch(url);
        // state / jar / egress / log は別 RefCell ゆえ同時 borrow_mut で衝突しない。
        let r = fetch_with_state(
            &mut self.net.state.borrow_mut(),
            &mut self.net.jar.borrow_mut(),
            &mut self.net.egress.borrow_mut(),
            &mut self.net.log.borrow_mut(),
            &mut connector,
            &req,
            self.net.mode(),
        );
        match &r {
            Ok(resp) => log::debug!(
                "AndroidNet::fetch ok final_url={} body_len={}",
                redact_query(&resp.final_url),
                resp.body.len()
            ),
            Err(e) => log::warn!("AndroidNet::fetch error={:?}", e),
        }
        // once のリセット（1-fetch 限定）とログの詰め。
        self.net.end_fetch();
        r
    }
}

/// connector と状態層を注入して合成 fetch する内部関数
/// （ホストは mock connector＋一時ディレクトリの**実** store で決定的にテストする）。
///
/// `interactive` は**呼び手（`AndroidNet::fetch`）が fetch ごとに設定**する（top-level のみ対話＝
/// URL アンカー方式・implement/35 §1.3）。`interactive=false` の hop は cross-site 追跡でも
/// 停止せず silent strip され、その回数を `take_stripped` で回収して logcat へ出す
/// （strip は黙って起きるので、これが enforce の唯一の観測点）。
///
/// 記録は `log` へ**追記**しつつ logcat にも 1 行出す（implement/36 §1.1）——観測窓が違う
/// （`about:network` はアプリ内・logcat はアプリが落ちた後も読める）。上限は呼び手が `cap_log` で詰める。
#[allow(clippy::too_many_arguments)]
fn fetch_with_state(
    state: &mut AndroidStorage,
    jar: &mut Jar,
    egress: &mut EgressGuard,
    log: &mut Vec<RequestRecord>,
    connector: &mut dyn Connector,
    req: &fetchmin::Req<'_>,
    mode: fetchmin::Mode,
) -> Result<Response, NetError> {
    let (res, records, stripped) = run_fetch_req(state, jar, egress, connector, req, mode);
    log_records(&records, stripped);
    log.extend(records);
    Ok(to_hal_response(res.map_err(map_err)?))
}

/// 合成 fetch の生の帰結（ログ用の記録と strip 回数を**返す**＝ホストテストが
/// enforce の発火を assert できる。logcat しか観測点が無いと退行を検知できない）。
#[allow(clippy::type_complexity)]
#[cfg(test)]
fn run_fetch(
    state: &mut AndroidStorage,
    jar: &mut Jar,
    egress: &mut EgressGuard,
    connector: &mut dyn Connector,
    url: &str,
    mode: fetchmin::Mode,
) -> (
    Result<FetchResponse, FetchError>,
    Vec<RequestRecord>,
    u32,
) {
    let req = fetchmin::Req { url, initiator: None, top_level: true, post: None, redirected_from: None };
    run_fetch_req(state, jar, egress, connector, &req, mode)
}

/// [`run_fetch`] の要求つき（Referer・Origin・SameSite・POST・architecture/02 §6.6）
#[allow(clippy::type_complexity)]
fn run_fetch_req(
    state: &mut AndroidStorage,
    jar: &mut Jar,
    egress: &mut EgressGuard,
    connector: &mut dyn Connector,
    req: &fetchmin::Req<'_>,
    mode: fetchmin::Mode,
) -> (
    Result<FetchResponse, FetchError>,
    Vec<RequestRecord>,
    u32,
) {
    let mut records: Vec<RequestRecord> = Vec::new();
    let res = fetchmin::fetch_req(
        state,
        jar,
        connector,
        now_unix(),
        req,
        mode,
        Some(&mut records),
        Some(egress),
    );
    let stripped = egress.take_stripped();
    (res, records, stripped)
}

/// fetch ログ（通常 1 件）を logcat へ出す。URL はクエリ以降を落とす。
/// `stripped`＝この fetch で egress guard が cookie/tracking を剥がした hop 数
/// （0 なら strip 無し）。redirect を辿った fetch のログ 1 行に併記する。
fn log_records(records: &[RequestRecord], stripped: u32) {
    for r in records {
        log::info!(
            "net {} -> {} disp={} redirected={} status={} len={} egress_strip={}",
            redact_query(&r.url),
            redact_query(&r.final_url),
            disposition_str(r.disposition),
            r.redirected,
            r.status,
            r.body_len,
            stripped
        );
    }
}

/// `Disposition` の短い表示名（no_std で `{:?}` を使わず安定した文字列を出す）。
fn disposition_str(d: Disposition) -> &'static str {
    match d {
        Disposition::Network => "network",
        Disposition::CacheHit => "cache-hit",
        Disposition::NotModified => "not-modified",
        Disposition::EgressBlocked => "egress-blocked",
    }
}

/// 取得の全体の期限に使う単調な時計（ms・`clock_gettime(CLOCK_MONOTONIC)`）。壁時計（`time()`）だと
/// 取得の途中の時刻合わせで期限が飛ぶ（2026-12-12 のレビュー Minor-2）。`clock_gettime` は bionic に
/// API 1 からあり、API19 の sysroot でリンクして確かめた（下限 API19 の担保＝ビルド＋シンボル照合）
fn monotonic_ms() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: &mut ts は有効な timespec。clock_gettime は書き込むのみ。
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } != 0 {
        return 0;
    }
    (ts.tv_sec as u64).saturating_mul(1000).saturating_add(ts.tv_nsec as u64 / 1_000_000)
}

/// unix 秒（fetchmin へ注入する時刻・rustls の TimeProvider と同一の源）。
/// **壁時計の時刻源はこの 1 つ**（`AndroidClock` もこれを ms 化して使う・implement/37 §2.1）。
/// 取得の期限の単調な時計は別（`monotonic_ms`）。
pub(crate) fn now_unix() -> u64 {
    // SAFETY: time(NULL) は現在の unix 時刻を返す（引数 NULL で戻り値のみ使用）。
    let t = unsafe { libc::time(core::ptr::null_mut()) };
    if t <= 0 {
        0
    } else {
        t as u64
    }
}

/// `FetchResponse` → `hal::Response`。Content-Type は**ヘッダ名の大小無視**で取り出し生値のまま渡す
/// （hal-host と同型・`crates/hal-host/src/net.rs`）。
fn to_hal_response(res: FetchResponse) -> Response {
    let content_type = res.header("content-type").map(String::from);
    Response {
        body: res.body,
        final_url: res.final_url,
        content_type,
        post_result: res.post_result,
    }
}

/// ログ用に URL のクエリ・フラグメント以降を落とす（token 等の logcat 漏れ防止）。
fn redact_query(url: &str) -> &str {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    &url[..end]
}

/// `FetchError` → `NetError` の機械写像（roadmap/02 §エラー写像・hal-host と同一）。
fn map_err(e: FetchError) -> NetError {
    match e {
        FetchError::Dns => NetError::Dns,
        FetchError::Connect => NetError::Connect,
        FetchError::Tls => NetError::Tls,
        FetchError::Timeout => NetError::Timeout,
        FetchError::Io => NetError::Io,
        FetchError::UnsupportedScheme => NetError::UnsupportedScheme,
        // top-level ナビ（arm 済み）で cross-site 追跡 hop が Stop したときに到達する。
        // `Session::navigate_inner` がこれを見て同意ページを描く（implement/35 §1.4）。
        FetchError::EgressBlocked => NetError::EgressBlocked,
    }
}

// ============================================================================
// TLS 設定（webpki-roots ＋ ring ＋ libc time）
// ============================================================================

/// libc `time()` を包む時刻源（no_std は自前供給が必須——roadmap/02。hal-android は OS adapter
/// そのものなので OS 直依存は逆流でない）。
#[derive(Debug)]
struct LibcTimeProvider;

impl TimeProvider for LibcTimeProvider {
    fn current_time(&self) -> Option<UnixTime> {
        // 時刻源は fetchmin へ渡すものと同一（`now_unix`）＝2 箇所で取り方が食い違わない。
        let t = now_unix();
        if t == 0 {
            return None;
        }
        Some(UnixTime::since_unix_epoch(core::time::Duration::from_secs(t)))
    }
}

fn build_tls_config() -> Arc<ClientConfig> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    // with_safe_default_protocol_versions は tls12+tls13 がコンパイルインされていれば必ず Ok。
    let config = ClientConfig::builder_with_details(provider, Arc::new(LibcTimeProvider))
        .with_safe_default_protocol_versions()
        .expect("rustls: 既定プロトコルバージョン（tls12/tls13）がコンパイルインされていること")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

// ============================================================================
// AndroidConnector（httpmin::Connector 実装・DNS＋TCP＋TLS）
// ============================================================================

struct AndroidConnector {
    tls_config: Arc<ClientConfig>,
    /// この取得（redirect の連鎖ぜんぶ）の全体の期限。TCP の層の 1 回ごとの recv・send・connect で見る
    deadline: Deadline,
}

impl Connector for AndroidConnector {
    fn connect(
        &mut self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        log::debug!("connect host={} port={} tls={}", host, port, tls);
        let fd = resolve_and_connect(host, port, &self.deadline)?;
        let tcp = TcpStream { fd, deadline: self.deadline };
        if tls {
            Ok(Box::new(TlsStream::new(tcp, host, self.tls_config.clone())?))
        } else {
            Ok(Box::new(tcp))
        }
    }
}

/// recv/send が返した非正値を StreamError へ写像する。SO_*TIMEO 起因（EAGAIN/EWOULDBLOCK）は
/// Timeout、それ以外は Io（設計: syscall 単位のアイドルタイムアウト）。
fn classify_socket_error() -> StreamError {
    let e = os_errno();
    if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
        StreamError::Timeout
    } else {
        StreamError::Io
    }
}

/// host を解決し、返ったアドレスへ順に TCP 接続する。最初に成功した fd を返す。
fn resolve_and_connect(host: &str, port: u16, deadline: &Deadline) -> Result<i32, StreamError> {
    // getaddrinfo の node/service は NUL 終端 C 文字列。service=ポート 10 進文字列で
    // 解決後の sockaddr にポートが載る（family ごとの手動パッチを避ける）。
    let host_c = to_cstring(host).ok_or(StreamError::Dns)?;
    let service_c = to_cstring(&alloc::format!("{port}")).ok_or(StreamError::Dns)?;

    // SAFETY: hints は zeroed の addrinfo に有効な family/socktype を設定するのみ。
    let mut hints: libc::addrinfo = unsafe { core::mem::zeroed() };
    hints.ai_family = libc::AF_UNSPEC;
    hints.ai_socktype = libc::SOCK_STREAM;

    let mut res: *mut libc::addrinfo = core::ptr::null_mut();
    // SAFETY: host_c/service_c は生存中の NUL 終端 C 文字列、hints は有効な addrinfo、
    // res は書き込み先ポインタ。成功時 res は freeaddrinfo で解放する。
    let rc = unsafe {
        libc::getaddrinfo(
            host_c.as_ptr() as *const libc::c_char,
            service_c.as_ptr() as *const libc::c_char,
            &hints,
            &mut res,
        )
    };
    if rc != 0 || res.is_null() {
        return Err(StreamError::Dns);
    }

    let mut ai = res;
    let mut last_err = StreamError::Connect;
    while !ai.is_null() {
        // SAFETY: ai は getaddrinfo が張ったリンクリストの有効なノード（null 判定済み）。
        let node = unsafe { &*ai };
        match try_connect(node, deadline) {
            Ok(fd) => {
                // SAFETY: res は getaddrinfo 由来の有効なリスト先頭。
                unsafe { libc::freeaddrinfo(res) };
                return Ok(fd);
            }
            Err(e) => last_err = e,
        }
        ai = node.ai_next;
    }
    // SAFETY: res は getaddrinfo 由来の有効なリスト先頭（未解放）。
    unsafe { libc::freeaddrinfo(res) };
    Err(last_err)
}

/// 1 つの addrinfo に socket を作り、15 秒と全体の期限の残りの短い方で connect する（recv・send の
/// timeout は TcpStream が 1 回ごとに設定する）。
fn try_connect(node: &libc::addrinfo, deadline: &Deadline) -> Result<i32, StreamError> {
    // SAFETY: node のフィールドは getaddrinfo が設定した有効な値。
    let fd = unsafe { libc::socket(node.ai_family, node.ai_socktype, node.ai_protocol) };
    if fd < 0 {
        return Err(StreamError::Connect);
    }
    let timeout_ms = match deadline.io_timeout_ms(SOCK_TIMEOUT_SECS as u64 * 1000) {
        Ok(ms) => ms,
        Err(e) => {
            // SAFETY: fd は close 前の有効な socket。
            unsafe { libc::close(fd) };
            return Err(e);
        }
    };
    match connect_with_timeout(fd, node.ai_addr, node.ai_addrlen, timeout_ms) {
        Ok(()) => Ok(fd),
        Err(e) => {
            // SAFETY: fd は close 前の有効な socket。
            unsafe { libc::close(fd) };
            Err(e)
        }
    }
}

/// connect を 15s デッドラインで縛る（`SO_*TIMEO` は recv/send のみで connect を縛らないため
/// hal-host の `connect_timeout` と非パリティになる——レビュー Major 回収）。
/// non-blocking connect → `EINPROGRESS` → `poll(POLLOUT, 15s)` → `SO_ERROR` 確認 → blocking へ戻す。
/// 期限超過は `Timeout`、拒否・エラーは `Connect`（分類も hal-host と揃える）。
fn connect_with_timeout(
    fd: i32,
    addr: *const libc::sockaddr,
    addrlen: libc::socklen_t,
    timeout_ms: u64,
) -> Result<(), StreamError> {
    // SAFETY: fd は有効な socket。F_GETFL/F_SETFL はフラグの取得・設定のみ。
    let orig_flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
    if orig_flags < 0 {
        return Err(StreamError::Connect);
    }
    // SAFETY: 同上。O_NONBLOCK を立てる。
    if unsafe { libc::fcntl(fd, libc::F_SETFL, orig_flags | libc::O_NONBLOCK) } < 0 {
        return Err(StreamError::Connect);
    }

    // SAFETY: fd は socket、addr/addrlen は getaddrinfo が設定した対の値。
    let rc = unsafe { libc::connect(fd, addr, addrlen) };
    if rc != 0 {
        // 非ブロッキング connect は通常 EINPROGRESS。それ以外（ECONNREFUSED 等）は即失敗。
        if os_errno() != libc::EINPROGRESS {
            return Err(StreamError::Connect);
        }
        // POLLOUT を 15s 待つ。
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: pfd は 1 要素の有効な pollfd 配列。poll は revents を書き込むのみ。
        let prc = unsafe { libc::poll(&mut pfd, 1, timeout_ms.min(i32::MAX as u64) as libc::c_int) };
        if prc == 0 {
            return Err(StreamError::Timeout); // 期限超過（到達不能ホスト）
        }
        if prc < 0 {
            return Err(StreamError::Connect);
        }
        // SO_ERROR で接続結果を確認（POLLERR/POLLHUP でもここで拾える）。
        let mut soerr: libc::c_int = 0;
        let mut len = core::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: fd は socket、&mut soerr は c_int・len はそのサイズ。getsockopt は書き込むのみ。
        let grc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_ERROR,
                &mut soerr as *mut libc::c_int as *mut c_void,
                &mut len,
            )
        };
        if grc != 0 || soerr != 0 {
            return Err(StreamError::Connect);
        }
    }

    // blocking へ戻す（元フラグ復元＝O_NONBLOCK を落とす）。以降は SO_*TIMEO が効く。
    // SAFETY: fd は有効な socket。F_SETFL はフラグ設定のみ。
    if unsafe { libc::fcntl(fd, libc::F_SETFL, orig_flags) } < 0 {
        return Err(StreamError::Connect);
    }
    Ok(())
}

/// 次の 1 回の recv（`SO_RCVTIMEO`）・send（`SO_SNDTIMEO`）の timeout を「15 秒と全体の期限の残りの
/// 短い方」にする（期限を過ぎていれば Timeout）。設定の失敗は Io（timeout 無しで待ち続けない）
fn set_io_timeout(fd: i32, opt: libc::c_int, deadline: &Deadline) -> Result<(), StreamError> {
    let ms = deadline.io_timeout_ms(SOCK_TIMEOUT_SECS as u64 * 1000)?;
    let tv = libc::timeval {
        tv_sec: (ms / 1000) as libc::time_t,
        tv_usec: ((ms % 1000) * 1000) as libc::suseconds_t,
    };
    let len = core::mem::size_of::<libc::timeval>() as libc::socklen_t;
    // SAFETY: fd は有効な socket、&tv は timeval・len はそのサイズ。setsockopt は値を読むのみ。
    let rc = unsafe {
        libc::setsockopt(fd, libc::SOL_SOCKET, opt, &tv as *const libc::timeval as *const c_void, len)
    };
    if rc != 0 {
        return Err(StreamError::Io);
    }
    Ok(())
}

/// 文字列を NUL 終端 C 文字列バイト列へ（内部 NUL があれば None＝不正 host）。
fn to_cstring(s: &str) -> Option<Vec<u8>> {
    if s.as_bytes().contains(&0) {
        return None;
    }
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    Some(v)
}

// ============================================================================
// TcpStream（平文・libc 直叩き）
// ============================================================================

struct TcpStream {
    fd: i32,
    deadline: Deadline,
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        // SAFETY: fd は有効な socket（Drop は 1 度だけ）。
        unsafe { libc::close(self.fd) };
    }
}

impl Stream for TcpStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        set_io_timeout(self.fd, libc::SO_RCVTIMEO, &self.deadline)?;
        // SAFETY: buf は有効な可変スライス、len はその長さ。recv は buf へ書き込むのみ。
        let n = unsafe {
            libc::recv(
                self.fd,
                buf.as_mut_ptr() as *mut c_void,
                buf.len(),
                0,
            )
        };
        if n < 0 {
            return Err(classify_socket_error());
        }
        Ok(n as usize) // n==0 は EOF（対向クローズ）
    }

    fn write_all(&mut self, mut data: &[u8]) -> Result<(), StreamError> {
        while !data.is_empty() {
            set_io_timeout(self.fd, libc::SO_SNDTIMEO, &self.deadline)?;
            // SAFETY: data は有効なスライス、len はその長さ。send は data を読むのみ。
            let n = unsafe {
                libc::send(self.fd, data.as_ptr() as *const c_void, data.len(), 0)
            };
            if n < 0 {
                return Err(classify_socket_error());
            }
            if n == 0 {
                // send==0 は errno を更新しないため classify で誤判定し得る→無条件 Io（レビュー Minor）。
                return Err(StreamError::Io);
            }
            data = &data[n as usize..];
        }
        Ok(())
    }
}

// ============================================================================
// TlsStream（rustls unbuffered を httpmin::Stream に包む）
// ============================================================================

/// TLS レコードのやり取り用初期バッファ（不足時は InsufficientSize で拡張＝レビュー注意①）。
const TLS_BUF_INIT: usize = 16 * 1024;
/// read の進捗ゼロ検出の上限（空ペイロードレコード連発への防御＝レビュー注意②）。
const MAX_EMPTY_DRIVES: u32 = 64;

struct TlsStream {
    tcp: TcpStream,
    conn: UnbufferedClientConnection,
    incoming: Vec<u8>,
    plaintext: Vec<u8>,
    peer_closed: bool,
}

impl TlsStream {
    fn new(tcp: TcpStream, host: &str, config: Arc<ClientConfig>) -> Result<Self, StreamError> {
        let name = ServerName::try_from(String::from(host)).map_err(|_| StreamError::Tls)?;
        let conn = UnbufferedClientConnection::new(config, name).map_err(|_| StreamError::Tls)?;
        let mut s = TlsStream {
            tcp,
            conn,
            incoming: Vec::new(),
            plaintext: Vec::new(),
            peer_closed: false,
        };
        s.drive(true)?; // ハンドシェイク完了まで
        Ok(s)
    }

    /// unbuffered 状態機械を進める。until_writable=true はハンドシェイク完了（WriteTraffic 到達）まで、
    /// false は平文が取れる or EOF まで。
    fn drive(&mut self, until_writable: bool) -> Result<(), StreamError> {
        // outgoing はループ外で 1 本確保して再利用する（Encode ごとの再確保を避ける・レビュー Minor）。
        let mut outgoing = vec![0u8; TLS_BUF_INIT];
        loop {
            let UnbufferedStatus { discard, state } =
                self.conn.process_tls_records(&mut self.incoming);
            let state = state.map_err(|_| StreamError::Tls)?;
            let mut done = false;
            match state {
                ConnectionState::EncodeTlsData(mut e) => {
                    // レビュー注意①: InsufficientSize はバッファ拡張で再試行。
                    let n = loop {
                        match e.encode(&mut outgoing) {
                            Ok(n) => break n,
                            Err(EncodeError::InsufficientSize(is)) => {
                                if outgoing.len() < is.required_size {
                                    outgoing.resize(is.required_size, 0);
                                }
                            }
                            Err(_) => return Err(StreamError::Tls),
                        }
                    };
                    self.tcp.write_all(&outgoing[..n])?;
                }
                ConnectionState::TransmitTlsData(t) => t.done(),
                ConnectionState::BlockedHandshake => {
                    self.fill_incoming(true)?;
                }
                ConnectionState::WriteTraffic(_) => {
                    if until_writable {
                        done = true;
                    } else if !self.fill_incoming(false)? {
                        // close_notify 無しの切断＝truncation → Io（設計）
                        return Err(StreamError::Io);
                    }
                }
                ConnectionState::ReadTraffic(mut r) => {
                    while let Some(rec) = r.next_record() {
                        let rec = rec.map_err(|_| StreamError::Tls)?;
                        self.plaintext.extend_from_slice(rec.payload);
                    }
                    if !until_writable {
                        done = true;
                    }
                }
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    self.peer_closed = true;
                    done = true;
                }
                _ => return Err(StreamError::Tls),
            }
            if discard > 0 {
                self.incoming.drain(..discard);
            }
            if done {
                return Ok(());
            }
        }
    }

    /// socket から incoming へ読み足す。Ok(false)=EOF（must=true なら Io エラー）。
    fn fill_incoming(&mut self, must: bool) -> Result<bool, StreamError> {
        let mut chunk = [0u8; 4096];
        let n = self.tcp.read(&mut chunk)?;
        if n == 0 {
            if must {
                return Err(StreamError::Io);
            }
            return Ok(false);
        }
        self.incoming.extend_from_slice(&chunk[..n]);
        Ok(true)
    }
}

impl Stream for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        // レビュー注意②: 進捗ゼロ検出。空ペイロードレコード連発で無限ループしないよう上限を設ける。
        let mut empty = 0u32;
        while self.plaintext.is_empty() {
            if self.peer_closed {
                return Ok(0); // close_notify 受領済みの正常 EOF
            }
            self.drive(false)?;
            if self.plaintext.is_empty() {
                empty += 1;
                if empty > MAX_EMPTY_DRIVES {
                    return Err(StreamError::Io);
                }
            }
        }
        let n = buf.len().min(self.plaintext.len());
        buf[..n].copy_from_slice(&self.plaintext[..n]);
        self.plaintext.drain(..n);
        Ok(n)
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        let UnbufferedStatus { discard, state } = self.conn.process_tls_records(&mut self.incoming);
        let state = state.map_err(|_| StreamError::Tls)?;
        let result = match state {
            ConnectionState::WriteTraffic(mut w) => {
                // レビュー注意①: encrypt も InsufficientSize でバッファ拡張して再試行。
                let mut outgoing = vec![0u8; data.len() + 1024];
                let n = loop {
                    match w.encrypt(data, &mut outgoing) {
                        Ok(n) => break n,
                        Err(EncryptError::InsufficientSize(is)) => {
                            outgoing.resize(is.required_size, 0);
                        }
                        Err(_) => return Err(StreamError::Tls),
                    }
                };
                self.tcp.write_all(&outgoing[..n])
            }
            _ => Err(StreamError::Tls),
        };
        if discard > 0 {
            self.incoming.drain(..discard);
        }
        result
    }
}

// ============================================================================
// ホスト単体テスト（純粋写像＋mock connector で httpmin 統合を決定的に検証）
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_err_is_mechanical() {
        assert_eq!(map_err(FetchError::Dns), NetError::Dns);
        assert_eq!(map_err(FetchError::Connect), NetError::Connect);
        assert_eq!(map_err(FetchError::Tls), NetError::Tls);
        assert_eq!(map_err(FetchError::Timeout), NetError::Timeout);
        assert_eq!(map_err(FetchError::Io), NetError::Io);
        assert_eq!(
            map_err(FetchError::UnsupportedScheme),
            NetError::UnsupportedScheme
        );
        assert_eq!(map_err(FetchError::EgressBlocked), NetError::EgressBlocked);
    }

    #[test]
    fn to_hal_response_extracts_content_type_case_insensitive() {
        let res = FetchResponse {
            status: 200,
            headers: vec![
                (String::from("Content-Type"), String::from("text/html; charset=utf-8")),
                (String::from("X-Other"), String::from("v")),
            ],
            body: b"<p>hi</p>".to_vec(),
            final_url: String::from("https://example.com/"),
            post_result: false,
        };
        let hal_res = to_hal_response(res);
        assert_eq!(hal_res.body, b"<p>hi</p>");
        assert_eq!(hal_res.final_url, "https://example.com/");
        assert_eq!(
            hal_res.content_type.as_deref(),
            Some("text/html; charset=utf-8")
        );
    }

    #[test]
    fn to_hal_response_content_type_none_when_absent() {
        let res = FetchResponse {
            status: 200,
            headers: vec![],
            body: Vec::new(),
            final_url: String::from("https://example.com/"),
            post_result: false,
        };
        assert_eq!(to_hal_response(res).content_type, None);
    }

    #[test]
    fn to_cstring_rejects_interior_nul() {
        assert_eq!(to_cstring("ok"), Some(b"ok\0".to_vec()));
        assert_eq!(to_cstring("a\0b"), None);
    }

    #[test]
    fn redact_query_strips_query_and_fragment() {
        assert_eq!(redact_query("https://ex.com/p"), "https://ex.com/p");
        assert_eq!(redact_query("https://ex.com/p?token=secret"), "https://ex.com/p");
        assert_eq!(redact_query("https://ex.com/p#frag"), "https://ex.com/p");
        assert_eq!(redact_query("https://ex.com/p?a=1#f"), "https://ex.com/p");
    }

    // ---- 実 socket 経路（DNS 数値解決＋non-blocking connect＋poll）をホストで決定的に検証 ----

    #[test]
    fn resolve_and_connect_localhost_succeeds() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // getaddrinfo("127.0.0.1") は数値解決（DNS 不要）→ connect_with_timeout 成功経路。
        let fd = resolve_and_connect("127.0.0.1", port, &Deadline::new(monotonic_ms, 60_000)).expect("listener へ接続成功");
        assert!(fd >= 0);
        // SAFETY: fd は resolve_and_connect が返した有効な socket。
        unsafe { libc::close(fd) };
    }

    #[test]
    fn resolve_and_connect_refused_port_is_error() {
        use std::net::TcpListener;
        // bind してポート番号を得てから drop＝そのポートは閉じている→接続拒否。
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        // 拒否は即時（ECONNREFUSED）で Timeout でなく Connect 側に落ちる。
        let r = resolve_and_connect("127.0.0.1", port, &Deadline::new(monotonic_ms, 60_000));
        assert!(r.is_err(), "閉じたポートは Err");
    }

    // ---- HTTP 状態層（closure `android-http-state`）: 実 store（一時 dir）＋記録つき
    // mock connector で cookie/キャッシュ/egress enforce をホストで決定的に検証する ----

    use alloc::rc::Rc;
    use core::cell::RefCell as TestRefCell;

    /// 応答列を順に返し、**送出した request バイト列を記録する** connector。
    struct SeqConnector {
        responses: Vec<Vec<u8>>,
        idx: usize,
        requests: Vec<Rc<TestRefCell<Vec<u8>>>>,
    }

    impl SeqConnector {
        fn new(responses: &[&str]) -> Self {
            SeqConnector {
                responses: responses.iter().map(|r| r.as_bytes().to_vec()).collect(),
                idx: 0,
                requests: Vec::new(),
            }
        }
        fn request_text(&self, i: usize) -> String {
            String::from_utf8(self.requests[i].borrow().clone()).unwrap()
        }
        fn hits(&self) -> usize {
            self.requests.len()
        }
    }

    struct RecordingStream {
        data: Vec<u8>,
        pos: usize,
        written: Rc<TestRefCell<Vec<u8>>>,
    }

    impl Stream for RecordingStream {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
            let remaining = &self.data[self.pos..];
            let n = buf.len().min(remaining.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
        fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
            self.written.borrow_mut().extend_from_slice(data);
            Ok(())
        }
    }

    impl Connector for SeqConnector {
        fn connect(
            &mut self,
            _host: &str,
            _port: u16,
            _tls: bool,
        ) -> Result<Box<dyn Stream>, StreamError> {
            if self.idx >= self.responses.len() {
                return Err(StreamError::Connect); // 想定外のネット接続＝テスト失敗として見える
            }
            let data = self.responses[self.idx].clone();
            self.idx += 1;
            let written = Rc::new(TestRefCell::new(Vec::new()));
            self.requests.push(written.clone());
            Ok(Box::new(RecordingStream {
                data,
                pos: 0,
                written,
            }))
        }
    }

    /// 一時ディレクトリの実 store（テストごとに一意名＝並列実行でも干渉しない）。
    fn test_store(tag: &str) -> AndroidStorage {
        let dir = alloc::format!("{}/lb_android_net_{tag}.{}", std::env::temp_dir().display(), std::process::id());
        let _ = std::fs::remove_dir_all(&dir);
        AndroidStorage::new(&dir).expect("state dir")
    }

    fn do_fetch(
        store: &mut AndroidStorage,
        jar: &mut Jar,
        egress: &mut EgressGuard,
        c: &mut SeqConnector,
        url: &str,
        mode: fetchmin::Mode,
    ) -> (Result<FetchResponse, FetchError>, Vec<RequestRecord>, u32) {
        run_fetch(store, jar, egress, c, url, mode)
    }

    #[test]
    fn fetch_with_state_maps_canned_http_response() {
        // EOF 終端（CL 明示）の素朴な 200 応答が hal::Response へ写ること（旧 fetch_via の後継）。
        let mut store = test_store("canned");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        let mut c = SeqConnector::new(&["HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 11\r\n\r\nhello world"]);
        let mut log = Vec::new();
        let res = fetch_with_state(
            &mut store,
            &mut jar,
            &mut egress,
            &mut log,
            &mut c,
            &fetchmin::Req { url: "http://example.com/", initiator: None, top_level: true, post: None, redirected_from: None },
            fetchmin::Mode::Normal,
        )
        .unwrap();
        assert_eq!(res.body, b"hello world");
        assert_eq!(res.content_type.as_deref(), Some("text/html"));
        assert_eq!(res.final_url, "http://example.com/");
        // 記録が log へ積まれる（`about:network` の材料＝reader 側の前提）。
        assert_eq!(log.len(), 1, "fetch 1 回で record 1 件");
        assert_eq!(log[0].status, 200);
    }

    #[test]
    fn fetch_with_state_unsupported_scheme() {
        let mut store = test_store("scheme");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        let mut c = SeqConnector::new(&[]);
        // httpmin が http(s) 以外を UnsupportedScheme にする→ map_err で NetError::UnsupportedScheme。
        let mut log = Vec::new();
        let err = fetch_with_state(
            &mut store,
            &mut jar,
            &mut egress,
            &mut log,
            &mut c,
            &fetchmin::Req { url: "gopher://example.com/", initiator: None, top_level: true, post: None, redirected_from: None },
            fetchmin::Mode::Normal,
        )
        .unwrap_err();
        assert_eq!(err, NetError::UnsupportedScheme);
    }

    #[test]
    fn cookie_is_stored_persisted_and_sent_on_second_fetch() {
        // Android で「ログインが維持できない」を塞いだことの証明＝Set-Cookie 受理→次 fetch で送出。
        let mut store = test_store("cookie");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        let mut c = SeqConnector::new(&[
            "HTTP/1.1 200 OK\r\nSet-Cookie: sid=abc; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        do_fetch(&mut store, &mut jar, &mut egress, &mut c, "http://site.com/a", fetchmin::Mode::Normal).0.unwrap();
        do_fetch(&mut store, &mut jar, &mut egress, &mut c, "http://site.com/b", fetchmin::Mode::Normal).0.unwrap();
        assert!(
            c.request_text(1).contains("Cookie: sid=abc"),
            "2 回目に Cookie を送る: {}",
            c.request_text(1)
        );
        // 永続層に blob が落ちている＝プロセス kill をまたいで生き残る（実機の再起動検証の根拠）
        assert!(
            hal::Storage::get(&store, "cookies").is_some(),
            "cookies blob が state dir に書かれる"
        );
        // 別プロセス相当（同じ dir から load_jar し直す）でも cookie が復元される
        let dir = alloc::format!("{}/lb_android_net_cookie.{}", std::env::temp_dir().display(), std::process::id());
        let reopened = AndroidStorage::new(&dir).expect("reopen");
        let jar2 = fetchmin::load_jar(&reopened, now_unix());
        let mut c2 = SeqConnector::new(&["HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok"]);
        let mut store2 = reopened;
        let mut jar2 = jar2;
        do_fetch(&mut store2, &mut jar2, &mut egress, &mut c2, "http://site.com/c", fetchmin::Mode::Normal).0.unwrap();
        assert!(
            c2.request_text(0).contains("Cookie: sid=abc"),
            "再起動後も永続 cookie を送る: {}",
            c2.request_text(0)
        );
    }

    #[test]
    fn fresh_cache_entry_is_served_without_network() {
        // 「再訪で毎回フル取得」を塞いだことの証明＝2 回目はネットへ出ない（CacheHit）。
        let mut store = test_store("cache");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        let mut c = SeqConnector::new(&[
            "HTTP/1.1 200 OK\r\nCache-Control: max-age=1000\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\nhi",
        ]);
        let (r1, rec1, _) = do_fetch(&mut store, &mut jar, &mut egress, &mut c, "http://site.com/p", fetchmin::Mode::Normal);
        r1.unwrap();
        assert_eq!(rec1[0].disposition, Disposition::Network);
        let (r2, rec2, _) = do_fetch(&mut store, &mut jar, &mut egress, &mut c, "http://site.com/p", fetchmin::Mode::Normal);
        let r2 = r2.unwrap();
        assert_eq!(r2.body, b"hi");
        assert_eq!(rec2[0].disposition, Disposition::CacheHit);
        assert_eq!(c.hits(), 1, "2 回目は wire へ出ない");
    }

    #[test]
    fn reload_mode_revalidates_fresh_entry() {
        // リロード導線（⟳ ボタン→JNI reload→ForceRevalidate）が fresh でも検証に出ること
        // ＝キャッシュを掴んだまま直せない罠を塞ぐ回復経路の検証。
        let mut store = test_store("reload");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        let mut c = SeqConnector::new(&[
            "HTTP/1.1 200 OK\r\nCache-Control: max-age=1000\r\nETag: \"v1\"\r\nContent-Length: 2\r\n\r\nhi",
            "HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\n\r\n",
        ]);
        do_fetch(&mut store, &mut jar, &mut egress, &mut c, "http://site.com/p", fetchmin::Mode::Normal).0.unwrap();
        let (r2, rec2, _) = do_fetch(
            &mut store, &mut jar, &mut egress, &mut c, "http://site.com/p",
            fetchmin::Mode::ForceRevalidate,
        );
        let r2 = r2.unwrap();
        assert_eq!(r2.body, b"hi", "304 で保存 body を再利用");
        assert_eq!(rec2[0].disposition, Disposition::NotModified);
        assert_eq!(c.hits(), 2, "fresh でも検証に出る");
        assert!(
            c.request_text(1).contains("If-None-Match: \"v1\""),
            "条件付き GET を送る: {}",
            c.request_text(1)
        );
    }

    #[test]
    fn cross_site_tracking_redirect_strips_cookie_and_params() {
        // Android の privacy enforce（implement/34 §1.3）＝cross-site 追跡 redirect の
        // cookie/tracking param を silent strip し、その回数が観測できる（設計レビュー M-4）。
        let mut store = test_store("egress");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        // 先に tracker.com の cookie を jar へ入れる
        let mut c0 = SeqConnector::new(&[
            "HTTP/1.1 200 OK\r\nSet-Cookie: tid=9; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        do_fetch(&mut store, &mut jar, &mut egress, &mut c0, "http://tracker.com/", fetchmin::Mode::Normal).0.unwrap();
        // site.com → cross-site tracker.com へ tracking param つき redirect
        let mut c = SeqConnector::new(&[
            "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land?utm_source=ad&keep=1\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        let (r, _rec, stripped) = do_fetch(
            &mut store, &mut jar, &mut egress, &mut c, "http://site.com/go", fetchmin::Mode::Normal,
        );
        r.unwrap();
        let hop1 = c.request_text(1);
        assert!(!hop1.contains("Cookie:"), "cross-site 先へ cookie を運ばない: {hop1}");
        assert!(!hop1.contains("utm_source"), "tracking param を落とす: {hop1}");
        assert!(hop1.contains("keep=1"), "非追跡 param は温存: {hop1}");
        assert_eq!(stripped, 1, "strip 回数が観測できる（logcat の egress_strip）");
    }

    // ---- 対話 gate（closure `egress-consent-android`）: **分類器を実際に通す**層で固定する。
    // session 層に置くと mock net が EgressBlocked を返すか否かを決めるだけで
    // `fetchmin::policy::classify` を 1 度も通らず「尋ねすぎ退行」を検知できない ----

    #[test]
    fn interactive_gate_stops_cross_site_tracking_and_captures_spec() {
        let mut store = test_store("gate_stop");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        // jar に localhost 相当（tracker.com）の cookie を入れておく
        let mut c0 = SeqConnector::new(&[
            "HTTP/1.1 200 OK\r\nSet-Cookie: tid=9; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        egress.interactive = false;
        do_fetch(&mut store, &mut jar, &mut egress, &mut c0, "http://tracker.com/", fetchmin::Mode::Normal).0.unwrap();
        // top-level（arm 済み）＝interactive: cross-site 追跡 hop で停止する
        let mut c = SeqConnector::new(&[
            "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land?utm_source=ad\r\nContent-Length: 0\r\n\r\n",
        ]);
        egress.interactive = true;
        let (r, _rec, _stripped) = run_fetch(
            &mut store, &mut jar, &mut egress, &mut c, "http://site.com/go", fetchmin::Mode::Normal,
        );
        assert_eq!(r.unwrap_err(), FetchError::EgressBlocked, "top-level は停止する");
        let spec = egress.take_pending().expect("gate hop の spec を回収できる");
        assert_eq!(spec.url.host, "tracker.com", "同意ページに出す宛先");
        assert_eq!(c.hits(), 1, "gate hop は wire へ出さない（302 のみ）");
    }

    #[test]
    fn interactive_gate_does_not_ask_for_benign_transitions() {
        // 「尋ねすぎ退行」の負テスト: same-site redirect と、cookie も tracking param も無い
        // cross-site redirect は **gate しない**（architecture/02 §6.3 の Auto）。
        let mut store = test_store("gate_benign");
        let mut jar = Jar::new();
        let mut egress = EgressGuard::default();
        egress.interactive = true;
        // same-site
        let mut c1 = SeqConnector::new(&[
            "HTTP/1.1 302 Found\r\nLocation: http://site.com/next\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        run_fetch(&mut store, &mut jar, &mut egress, &mut c1, "http://site.com/go", fetchmin::Mode::Normal)
            .0
            .expect("same-site は gate しない");
        assert!(egress.take_pending().is_none());
        // cross-site だが cookie 無し・tracking param 無し
        egress.interactive = true;
        let mut c2 = SeqConnector::new(&[
            "HTTP/1.1 302 Found\r\nLocation: http://other.com/plain?keep=1\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        run_fetch(&mut store, &mut jar, &mut egress, &mut c2, "http://site.com/go", fetchmin::Mode::Normal)
            .0
            .expect("良性 cross-site は gate しない");
        assert!(egress.take_pending().is_none());
    }

    // ---- `AndroidNet` の end-to-end（実 loopback TCP＋実 store）----
    // `AndroidNet::fetch` は connector を内製するので mock を差し込めない。∴ host が
    // `HostNet` を実 loopback で守っているのと同じ方式で、**arm→interactive の写像・
    // once のリセット**という配線そのものを端から端まで通す（コードレビュー MA-1）。
    // これが無いと「interactive を false に固定し直す」「once を消さない」等の退行が
    // **テスト全緑のまま**通ってしまう（＝同意機能が丸ごと死ぬ）。

    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// 1 接続 1 応答のハンドラ（リクエスト文字列→応答文字列）。
    type Handler = Box<dyn Fn(&str) -> String + Send>;

    /// 応答ハンドラ列を順に返すミニサーバ。戻り＝(port, 受けた接続数)。
    fn spawn_server(make: impl FnOnce(u16) -> Vec<Handler>) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handlers = make(port);
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for handler in handlers {
                let Ok((mut sock, _)) = listener.accept() else {
                    return;
                };
                seen.fetch_add(1, Ordering::SeqCst);
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let req = String::from_utf8_lossy(&req).into_owned();
                let _ = sock.write_all(handler(&req).as_bytes());
            }
        });
        (port, count)
    }

    fn android_net(tag: &str) -> AndroidNet {
        AndroidNet::new(test_store(tag))
    }

    /// 少しずつ送り続けるサーバ（slow-drip）: `head` の後 20ms ごとに 1 バイト（相手が切るか 20 秒まで）
    fn drip_server(head: &'static [u8]) -> u16 {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                std::thread::spawn(move || {
                    let start = std::time::Instant::now();
                    if s.write_all(head).is_err() {
                        return;
                    }
                    while start.elapsed() < std::time::Duration::from_secs(20) {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        if s.write_all(b"x").is_err() {
                            return;
                        }
                    }
                });
            }
        });
        port
    }

    /// TLS の handshake を少しずつ送られても全体の期限で切れる（期限は TLS の下の TcpStream で見る＝
    /// 2026-12-12 のレビュー Major-1）
    #[test]
    fn tls_handshake_drip_is_cut_by_the_deadline() {
        let port = drip_server(b"\x16\x03\x03\x40\x00");
        let mut c = AndroidConnector { tls_config: build_tls_config(), deadline: Deadline::new(monotonic_ms, 300) };
        let t = std::time::Instant::now();
        assert_eq!(c.connect("127.0.0.1", port, true).err(), Some(StreamError::Timeout));
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        // 期限を過ぎてからの connect は試みない
        let mut c = AndroidConnector { tls_config: build_tls_config(), deadline: Deadline::new(monotonic_ms, 0) };
        assert_eq!(c.connect("127.0.0.1", port, false).err(), Some(StreamError::Timeout));
    }

    /// 受け取らないサーバへの大きな送信も期限で切れる（SO_SNDTIMEO も縮める）
    #[test]
    fn write_to_a_stalled_reader_is_cut_by_the_deadline() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let s = l.accept();
            std::thread::sleep(std::time::Duration::from_secs(20));
            drop(s);
        });
        let mut c = AndroidConnector { tls_config: build_tls_config(), deadline: Deadline::new(monotonic_ms, 300) };
        let mut st = c.connect("127.0.0.1", port, false).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(st.write_all(&alloc::vec![b'x'; 64 << 20]).err(), Some(StreamError::Timeout));
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
    }

    /// AndroidNet の取得は全体の期限で包まれている（slow-drip の HTTP 応答を切る）
    #[test]
    fn android_net_fetch_is_cut_by_the_deadline() {
        let port = drip_server(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n");
        let mut net = android_net("deadline");
        net.deadline_ms = 300;
        let t = std::time::Instant::now();
        let r = net.fetch(&alloc::format!("http://127.0.0.1:{port}/"));
        assert!(matches!(r, Err(NetError::Timeout)), "{r:?}");
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
    }

    /// 既存の state ディレクトリを**消さずに**開き直す（force-stop→再起動 相当）。
    fn reopen_android_net(tag: &str) -> AndroidNet {
        let dir = alloc::format!("{}/lb_android_net_{tag}.{}", std::env::temp_dir().display(), std::process::id());
        AndroidNet::new(AndroidStorage::new(&dir).expect("state dir"))
    }

    /// cross-site 追跡 redirect の応答列（`127.0.0.1` → `localhost` は IP と名前で cross-site）。
    fn tracking_redirect(port: u16) -> Vec<Handler> {
        vec![
            Box::new(move |_r: &str| {
                alloc::format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/land?utm_source=ad\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
            }),
            Box::new(|_r: &str| {
                String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            }),
        ]
    }

    /// refresh の hop（`redirected_from`）は Net を通って egress の分類に掛かる（cross-site の
    /// tracking param を落とす）。hal-android が redirected_from を fetchmin へ渡す線の回帰
    /// （T-37 の 3 回目のレビュー Minor-1）
    #[test]
    fn refresh_hop_through_android_net_strips_tracking() {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let rec = seen.clone();
        let (port, _) = spawn_server(move |_p| {
            vec![Box::new(move |req: &str| {
                *rec.lock().unwrap() = String::from(req.lines().next().unwrap_or(""));
                String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            }) as Handler]
        });
        let net = android_net("refresh_hop");
        let url = alloc::format!("http://127.0.0.1:{port}/land?utm_source=ad&keep=1");
        let from = "http://relay.test/l/";
        net.fetch_request(&hal::Request {
            url: &url,
            initiator: Some(from),
            top_level: true,
            post: None,
            redirected_from: Some(from),
        })
        .unwrap();
        assert_eq!(*seen.lock().unwrap(), "GET /land?keep=1 HTTP/1.1");
    }

    /// **arm した URL の fetch だけ**が対話 gate になり、停止して spec を回収できる。
    #[test]
    fn armed_top_level_fetch_stops_at_cross_site_tracking() {
        let (port, hits) = spawn_server(tracking_redirect);
        let net = android_net("arm_stop");
        let url = alloc::format!("http://127.0.0.1:{port}/track");
        net.arm_egress_gate(Some(&url));
        let err = net.fetch(&url).unwrap_err();
        assert_eq!(err, NetError::EgressBlocked, "top-level は停止する");
        // **実フローと同じ順序**: `Session::navigate_inner` は fetch 後に arm を解除してから
        // spec を回収する。解除が pending も消す実装だと、ここで spec が消えて同意ページが
        // 「確認対象がありません」になる（実機で検出した欠陥の回帰ネット）。
        net.arm_egress_gate(None);
        let spec = net.take_pending_request().expect("gate hop の spec を回収できる");
        assert_eq!(spec.url.host, "localhost", "同意ページに出す宛先");
        assert_eq!(hits.load(Ordering::SeqCst), 1, "gate hop は wire へ出さない");
    }

    /// **arm していない URL**（サブリソース相当）は停止せず silent strip で追従する。
    #[test]
    fn unarmed_fetch_strips_instead_of_stopping() {
        let (port, hits) = spawn_server(tracking_redirect);
        let net = android_net("arm_strip");
        let url = alloc::format!("http://127.0.0.1:{port}/track");
        // 別 URL を arm＝この fetch は非対話（byte 一致しない）
        net.arm_egress_gate(Some("http://other.invalid/"));
        let res = net.fetch(&url).expect("停止せず追従する");
        assert!(res.final_url.contains("/land"), "追従先: {}", res.final_url);
        assert!(!res.final_url.contains("utm_source"), "tracking param を落とす");
        assert_eq!(hits.load(Ordering::SeqCst), 2, "2 hop とも wire へ出る");
        assert!(net.take_pending_request().is_none(), "停止していないので pending 無し");
    }

    /// `once` は **1 fetch 限定**（fetch 末尾でリセット）。残ると次の gate を黙って通してしまう。
    #[test]
    fn once_decision_does_not_leak_to_next_fetch() {
        let (port, _hits) = spawn_server(|p| {
            let mut v: Vec<Handler> = vec![Box::new(|_r: &str| {
                String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            })];
            v.extend(tracking_redirect(p));
            v
        });
        let net = android_net("once_leak");
        // 「今回だけ許可」を立ててから **無関係な fetch** を 1 回行う（ここで once が失効する）
        net.set_egress_once(OnceDecision::Allow);
        let benign = alloc::format!("http://127.0.0.1:{port}/plain");
        net.fetch(&benign).unwrap();
        // 次に gate 対象を arm して fetch＝once は残っていないので**停止する**
        let url = alloc::format!("http://127.0.0.1:{port}/track");
        net.arm_egress_gate(Some(&url));
        assert_eq!(
            net.fetch(&url).unwrap_err(),
            NetError::EgressBlocked,
            "once が漏れていれば素通ししてしまう"
        );
    }

    #[test]
    fn disposition_str_covers_all_variants() {
        assert_eq!(disposition_str(Disposition::Network), "network");
        assert_eq!(disposition_str(Disposition::CacheHit), "cache-hit");
        assert_eq!(disposition_str(Disposition::NotModified), "not-modified");
        assert_eq!(disposition_str(Disposition::EgressBlocked), "egress-blocked");
    }

    // ---- 診断/操作ページの読み口（closure `android-diagnostics`）----
    // `about:network`/`about:cookies` は Net 実装内の状態を読むだけなので、**読み口が
    // 実 fetch で本当に埋まるか**を端から端まで通す（reader だけ足して writer が書いて
    // いない、の skew は「ページが常に空」で黙って死ぬ）。

    /// 平文の応答 1 本を返すサーバ（診断ページの材料を作るだけ）。
    fn plain_ok(_p: u16) -> Vec<Handler> {
        vec![Box::new(|_r: &str| {
            String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        })]
    }

    /// 実 fetch の記録が `request_log()` に載る（`about:network` の材料）。
    #[test]
    fn fetch_lands_in_request_log() {
        let (port, _hits) = spawn_server(plain_ok);
        let net = android_net("log_fill");
        assert!(net.request_log().is_empty(), "初期は空");
        let url = alloc::format!("http://127.0.0.1:{port}/p?utm_source=ad&keep=1");
        net.fetch(&url).unwrap();
        let log = net.request_log();
        assert_eq!(log.len(), 1, "fetch 1 回で record 1 件");
        assert_eq!(log[0].status, 200);
        // 送出記述子が載る＝再送リンクが出せる（spec が None だとページはリンクを出さない）
        let spec = log[0].spec.as_ref().expect("first-hop の spec");
        assert!(spec.query.params().iter().any(|q| q.key == "utm_source"));
    }

    /// リングバッファは**先頭から**捨てる（新しい記録を残す）。
    /// 再送（`about:request/nocookie/*` 相当）が **実際に wire を変える**＋ログが増える。
    /// 編集の適用は `pagemin::apply_resend`＝host と同一実装を通す。
    #[test]
    fn fetch_spec_resends_edited_and_appends_log() {
        let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (port, _hits) = spawn_server({
            let seen = seen.clone();
            move |_p| {
                // 3 接続ぶん（fetch×2＋再送×1）。1 本目だけ Set-Cookie を返す。
                (0..3)
                    .map(|i| {
                        let seen = seen.clone();
                        let h: Handler = Box::new(move |r: &str| {
                            seen.lock().unwrap().push(String::from(r));
                            if i == 0 {
                                String::from("HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                            } else {
                                String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                            }
                        });
                        h
                    })
                    .collect()
            }
        });
        let net = android_net("resend");
        let url = alloc::format!("http://127.0.0.1:{port}/p?utm_source=ad&keep=1");
        net.fetch(&url).unwrap(); // 1 回目で cookie を受ける
        net.fetch(&url).unwrap(); // 2 回目は Cookie を送る（再送の元 spec になる）
        let log = net.request_log();
        assert_eq!(log.len(), 2);
        let spec = log[1].spec.clone().expect("2 回目の spec");
        assert!(
            spec.headers.iter().any(|h| h.name.eq_ignore_ascii_case("cookie")),
            "元 spec は Cookie を運ぶ"
        );

        // 「cookie 無しで再送」＝pagemin の編集を通す（host と同じ意味）
        let edited = pagemin::apply_resend(&spec, pagemin::ResendKind::NoCookie).unwrap();
        net.fetch_spec(&edited).unwrap();
        assert_eq!(net.request_log().len(), 3, "再送の帰結もログに残る");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert!(reqs[1].to_ascii_lowercase().contains("cookie:"), "2 回目は Cookie 有り");
        assert!(
            !reqs[2].to_ascii_lowercase().contains("cookie:"),
            "再送は Cookie を外している: {}",
            reqs[2]
        );
    }

    /// per-host cookie ポリシーが読め、**永続**する（force-stop 跨ぎ＝store 再オープン相当）。
    #[test]
    fn cookie_policy_is_readable_and_persisted() {
        let net = android_net("cookie_policy");
        assert!(net.cookie_policy_list().is_empty(), "初期は既定のみ");
        net.set_cookie_policy("e.jp", CookiePolicy::Deny);
        assert_eq!(
            net.cookie_policy_list(),
            vec![(String::from("e.jp"), CookiePolicy::Deny)]
        );
        // 同じ state ディレクトリを消さずに開き直す＝force-stop→再起動 相当
        let again = reopen_android_net("cookie_policy");
        assert_eq!(
            again.cookie_policy_list(),
            vec![(String::from("e.jp"), CookiePolicy::Deny)],
            "policy が永続していない（再起動で設定が消える）"
        );
    }

    /// 送らない選択が Jar へ届き、開き直しても残る（保管していない Cookie も一覧に出る。T-38）
    #[test]
    fn cookie_withhold_is_forwarded_and_persisted() {
        let net = android_net("cookie_withhold");
        net.set_cookie_withheld("e.jp", "sid", true);
        let again = reopen_android_net("cookie_withhold");
        assert!(again.cookie_views().iter().any(|v| v.domain == "e.jp" && v.name == "sid" && v.withheld));
        again.set_cookie_withheld("e.jp", "sid", false);
        assert!(reopen_android_net("cookie_withhold").cookie_views().is_empty(), "「送る」も永続する");
    }

    /// 保管 cookie のサマリが読める（`about:cookies` の情報表示・**値は含めない**）。
    #[test]
    fn cookie_views_expose_metadata_without_values() {
        let (port, _hits) = spawn_server(|_p| {
            vec![Box::new(|_r: &str| {
                String::from("HTTP/1.1 200 OK\r\nSet-Cookie: sid=secretvalue; Max-Age=1000; HttpOnly\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            })]
        });
        let net = android_net("cookie_views");
        net.fetch(&alloc::format!("http://127.0.0.1:{port}/")).unwrap();
        let views = net.cookie_views();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].name, "sid");
        assert!(views[0].http_only);
        // CookieView は値のフィールドを持たない（型で保証）＝ページに秘密が出ない
    }

    /// **`SessionNet` の転送そのもの**を締める（設計レビュー MA-2）。`Session` は
    /// `Box<dyn SessionNet>` 越しにしか `AndroidNet` を触らないが、trait 既定は
    /// 「no-op／空／`Err(Io)`」＝**silently ineffective に倒れる**。∴ inherent を呼ぶテストだけでは
    /// `impl SessionNet for AndroidNet` の 1 行削除が全緑で通り、実機で機能が丸ごと死ぬ。
    /// ここは **必ず `&dyn SessionNet` 越しに**呼ぶ（本番＝`jni.rs` の生成箇所と同じ seam）。
    ///
    /// ⚠️ **効果まで assert する**こと。`arm_egress_gate` は戻り値が無いので「呼べた」だけでは
    /// 転送を締められない（既定が no-op なので削除しても呼べてしまう）＝コードレビュー MA-2 で
    /// 実測された穴。gate が実際に停止し spec が回収できるところまで見る。
    #[test]
    fn session_net_forwarding_is_wired() {
        let (port, _hits) = spawn_server(|_p| {
            (0..2)
                .map(|_| -> Handler {
                    Box::new(|_r: &str| {
                        String::from("HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    })
                })
                .collect()
        });
        let boxed: Box<dyn SessionNet> = Box::new(android_net("forward"));
        let net: &dyn SessionNet = boxed.as_ref();

        let url = alloc::format!("http://127.0.0.1:{port}/p?utm_source=ad");
        net.arm_egress_gate(Some(&url));
        net.as_net().fetch(&url).unwrap();
        net.arm_egress_gate(None);

        // request_log の転送（既定 Vec::new() なら空のまま＝ページが恒久的に空になる）
        let log = net.request_log();
        assert_eq!(log.len(), 1, "SessionNet::request_log が転送されていない");

        // cookie 系の転送（既定は空／no-op）
        assert_eq!(net.cookie_views().len(), 1, "cookie_views が転送されていない");
        net.set_cookie_policy("e.jp", CookiePolicy::Deny);
        assert_eq!(
            net.cookie_policy_list(),
            vec![(String::from("e.jp"), CookiePolicy::Deny)],
            "set_cookie_policy / cookie_policy_list が転送されていない"
        );

        // fetch_spec の転送（既定は Err(Io)＝再送リンクが黙って無反応になる）
        let spec = log[0].spec.clone().unwrap();
        net.fetch_spec(&spec).expect("fetch_spec が転送されていない");
        assert_eq!(net.request_log().len(), 2, "再送の帰結がログに載らない");

        // set_force_revalidate は戻り値を持たないので、ここでは呼べることだけ確認する
        net.set_force_revalidate(false);
    }

    /// **egress 4 転送（`arm_egress_gate`／`take_pending_request`／`set_egress_once`／
    /// `set_egress_policy`）を `&dyn SessionNet` 越しに、効果まで**締める（コードレビュー MA-2）。
    ///
    /// これらは既定が no-op／`None` なので、転送を丸ごと削っても「呼べる」テストは全緑になる
    /// ——実測で 4 転送を削除しても 79 本すべて通った。本番で壊れると Android の対話 egress gate が
    /// **常時 silent strip へ無音で回帰**する（closure `egress-consent-android` が丸ごと死ぬ）。
    #[test]
    fn session_net_egress_forwarding_has_effect() {
        // ⚠️ ハンドラ列は**接続順**に消費されるので、gate で停止する回（hop1 を出さない）が
        // 混ざると以降の対応がずれる。∴ ここは**パスで応答を決める**ハンドラを並べる。
        let (port, _hits) = spawn_server(|p| {
            (0..5)
                .map(|_| -> Handler {
                    Box::new(move |r: &str| {
                        if r.starts_with("GET /track") {
                            alloc::format!(
                                "HTTP/1.1 302 Found\r\nLocation: http://localhost:{p}/land?utm_source=ad\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            )
                        } else {
                            String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        }
                    })
                })
                .collect()
        });
        let boxed: Box<dyn SessionNet> = Box::new(android_net("forward_egress"));
        let net: &dyn SessionNet = boxed.as_ref();
        let url = alloc::format!("http://127.0.0.1:{port}/track");

        // ① arm_egress_gate の転送: arm した URL の fetch は **停止する**
        //    （転送が無い＝既定 no-op なら interactive にならず素通りする）
        net.arm_egress_gate(Some(&url));
        assert_eq!(
            net.as_net().fetch(&url).unwrap_err(),
            NetError::EgressBlocked,
            "arm_egress_gate の転送が効いていない（gate が立たない）"
        );
        // ② take_pending_request の転送: 停止した hop の spec が回収できる
        //    （既定 None なら同意ページが「確認対象がありません」になり 5 択が消える）
        net.arm_egress_gate(None);
        let spec = net
            .take_pending_request()
            .expect("take_pending_request の転送が効いていない（spec が回収できない）");
        assert_eq!(spec.url.host, "localhost");

        // ③ set_egress_once の転送: 「今回だけ許可」で同じ chain が通る
        //    （既定 no-op なら再び EgressBlocked になる）
        net.set_egress_once(OnceDecision::Allow);
        net.arm_egress_gate(Some(&url));
        let res = net
            .as_net()
            .fetch(&url)
            .expect("set_egress_once の転送が効いていない（once で許可されない）");
        assert!(res.final_url.contains("utm_source"), "許可なので param が残る");
        net.arm_egress_gate(None);

        // ④ set_egress_policy の転送: 「常に許可」を入れると once 無しでも通る
        //    （既定 no-op なら EgressBlocked のまま）
        net.set_egress_policy("localhost", EgressPolicy::AlwaysAllow);
        net.arm_egress_gate(Some(&url));
        net.as_net()
            .fetch(&url)
            .expect("set_egress_policy の転送が効いていない（AlwaysAllow が入らない）");
        net.arm_egress_gate(None);
    }

    /// `fetch_spec` も**上限まで詰める**（`Net::fetch` 経路だけ cap すると、再送を繰り返した
    /// ときにログが無制限に伸びる＝§1.1 の資源予算が効かなくなる・コードレビュー MI-3）。
    #[test]
    fn fetch_spec_respects_log_cap() {
        let n = MAX_REQUEST_LOG + 6;
        let (port, _hits) = spawn_server(move |_p| {
            (0..n + 1)
                .map(|_| -> Handler {
                    Box::new(|_r: &str| {
                        String::from("HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    })
                })
                .collect()
        });
        let net = android_net("spec_cap");
        let url = alloc::format!("http://127.0.0.1:{port}/p");
        net.fetch(&url).unwrap();
        let spec = net.request_log()[0].spec.clone().unwrap();
        for _ in 0..n {
            net.fetch_spec(&spec).unwrap();
        }
        assert_eq!(
            net.request_log().len(),
            MAX_REQUEST_LOG,
            "fetch_spec が cap_log を通っていない（再送でログが無制限に伸びる）"
        );
    }
}
