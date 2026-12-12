//! Net 実装 — httpmin（redirect/gzip/上限は httpmin 契約）＋ file://。
//!
//! 経路は Android（hal-android 予定）と同一: httpmin＋rustls＋webpki-roots
//! （一本化——docs/design/architecture/02_hal_contract.md §5.2）。
//! 4xx/5xx もボディを返す（契約: コンテンツとして描画）。timeout・上限の
//! 実効値は connector.rs と httpmin の定数が正準。

use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hal::{Net, NetError, Response};

use crate::connector::{build_tls_config, HostConnector};
use crate::storage::HostStorage;

use fetchmin::{
    CookiePolicy, CookieView, Disposition, EgressPolicy, NetState, OnceDecision, RequestRecord,
};
use httpmin::spec::RequestSpec;

/// fetch ログ保持上限（リングバッファ・超過は先頭 drain。メモリ上限の明示宣言＝DEVELOPMENT §4）。
///
/// ⚠️ **Android は意図的に別値**（`hal_android::MAX_REQUEST_LOG` = 64）。これは「壊れ方」ではなく
/// **OS 依存の資源予算**（レガシー端末 RAM 512MB 級）なので共有 crate で両者を縛らない
/// ——統一しようとしないこと（implement/36 §1.1）。
pub const MAX_REQUEST_LOG: usize = 256;

/// Net 実装。HTTP 状態層（Cookie jar・キャッシュ・egress・fetch ログ）を内包する（architecture/02 §5.1）。
/// 状態の解釈と適用は `fetchmin::NetState`（`AndroidNet` と共有・T-04）。ここに残るのは
/// OS 依存（rustls の connector・時刻・file:// の読み出し・ログの上限値）だけ。
/// shell-host は単一イベントループで並行アクセスは構造的に無い（architecture/02 §5.7）。
pub struct HostNet {
    tls_config: Arc<rustls::ClientConfig>,
    net: NetState<HostStorage>,
    /// 1 回の取得の全体の期限（ms・既定 `httpmin::FETCH_DEADLINE_MS`。テストは縮める）
    deadline_ms: u64,
}

impl HostNet {
    /// state＝Cookie/キャッシュの永続化先（プロファイルディレクトリ。
    /// shell 起動時に注入——architecture/02 §5.7）
    pub fn new(state: HostStorage) -> Self {
        HostNet {
            tls_config: build_tls_config(),
            net: NetState::new(state, now_unix(), MAX_REQUEST_LOG),
            deadline_ms: httpmin::FETCH_DEADLINE_MS,
        }
    }

    /// 取得 1 回ぶんの Connector（全体の期限はここで始まる＝redirect の連鎖ぜんぶで 1 つ）
    fn connector(&self) -> HostConnector {
        HostConnector::new(
            self.tls_config.clone(),
            httpmin::Deadline::new(monotonic_ms, self.deadline_ms),
        )
    }

    /// リロード（fresh でも検証を強制）。navigate 完了で shell が false に戻す
    pub fn set_force_revalidate(&self, on: bool) {
        self.net.set_force_revalidate(on);
    }

    /// egress gate: 対話 gate 対象の top-level URL をアンカーする（architecture/02 §6.3・`None` で解除）。
    /// shell が engine.load 直前に load へ渡すのと **byte 同一** の URL で呼び、load 後に `None` で
    /// 解除する（arm の寿命は 1 ナビゲーション＝Android と同じ・T-05）。
    pub fn arm_egress_gate(&self, top_url: Option<&str>) {
        self.net.arm_egress_gate(top_url);
    }

    /// egress gate: 停止した hop の送出記述子を回収（architecture/02 §6.3 の契約名・1 回）。
    pub fn take_pending_request(&self) -> Option<RequestSpec> {
        self.net.take_pending_request()
    }

    /// egress gate: per-destination policy を設定して永続（AlwaysAllow/AlwaysStrip/Prompt）。
    pub fn set_egress_policy(&self, host: &str, policy: EgressPolicy) {
        self.net.set_egress_policy(host, policy);
    }

    /// egress gate: consent 決定の 1-fetch オーバーライドを set（再ナビ前に呼ぶ）。
    pub fn set_egress_once(&self, once: OnceDecision) {
        self.net.set_egress_once(once);
    }

    /// cookie-policy: per-host cookie ポリシーを設定して永続（Allow/Deny/SessionOnly——
    /// architecture/02 §6.2）。trait 面でなく inherent（`set_egress_policy` 前例と同型）。
    pub fn set_cookie_policy(&self, host: &str, policy: CookiePolicy) {
        self.net.set_cookie_policy(host, policy);
    }

    /// Cookie（domain, name）を送るか送らないかを選んで永続（T-38・`about:cookies`）
    pub fn set_cookie_withheld(&self, domain: &str, name: &str, withheld: bool) {
        self.net.set_cookie_withheld(domain, name, withheld);
    }

    /// cookie-policy: 非既定ポリシーの一覧（UI 用・host 昇順）。
    pub fn cookie_policy_list(&self) -> Vec<(String, CookiePolicy)> {
        self.net.cookie_policy_list()
    }

    /// cookie-policy: 保管 cookie のサマリ（UI 用・値は含めない）。
    pub fn cookie_views(&self) -> Vec<CookieView> {
        self.net.cookie_views()
    }

    /// net-inspector: 直近 fetch ログのスナップショット（記録順・shell が並べ替え）。
    /// trait 面でなく inherent（`set_force_revalidate` 前例と同型）＝hal::Net は無改変。
    pub fn request_log(&self) -> Vec<RequestRecord> {
        self.net.request_log()
    }

    /// net-inspector: ログを空にする（呼び手は後続——本 closure では UI 導線を出さない）。
    pub fn clear_request_log(&self) {
        self.net.clear_request_log();
    }

    /// request-spec forward: ログ済み/編集済み spec を再送する（architecture/02 §6.4・意味論は
    /// `fetchmin::NetState::fetch_spec`）。connector は実装内で調達（引数へ露出しない）。
    pub fn fetch_spec(&self, spec: &RequestSpec) -> Result<Response, NetError> {
        let mut connector = self.connector();
        let res = self
            .net
            .fetch_spec(&mut connector, now_unix(), spec)
            .map_err(map_err)?;
        let content_type = res.header("content-type").map(String::from);
        Ok(Response {
            body: res.body,
            final_url: res.final_url,
            content_type,
            post_result: false,
        })
    }
}

impl Net for HostNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        self.fetch_from(url, None)
    }

    fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
        self.fetch_request(&hal::Request { url, initiator: referrer, top_level: true, post: None, redirected_from: None })
    }

    /// 要求を送る（Referer・Origin・SameSite・POST・architecture/02 §6.6。規則は fetchmin）
    fn fetch_request(&self, r: &hal::Request<'_>) -> Result<Response, NetError> {
        let url = r.url;
        if let Some(path) = url.strip_prefix("file://") {
            // file:// は wire request が無い（spec=None）。inspector が全リソース取得を
            // honest に見せるため、成否ともに Network 記録として残す。
            let r = fetch_file(path);
            let (status, body_len) = match &r {
                Ok(resp) => (200, resp.body.len()),
                Err(_) => (0, 0),
            };
            self.net.log.borrow_mut().push(RequestRecord {
                url: url.to_string(),
                final_url: r.as_ref().map(|x| x.final_url.clone()).unwrap_or_default(),
                disposition: Disposition::Network,
                redirected: false, // file:// は redirect を辿らない
                status,
                body_len,
                spec: None,
                later_hops: Vec::new(),
            });
            self.net.cap_log();
            return r;
        }
        let mut connector = self.connector();
        // 起点 URL が arm 済み top_url と byte 一致するときだけ対話 gate（architecture/02 §6.3）。
        self.net.begin_fetch(url);
        let req = fetchmin::Req { url, initiator: r.initiator, top_level: r.top_level, post: r.post, redirected_from: r.redirected_from };
        let res = fetchmin::fetch_req(
            &mut *self.net.state.borrow_mut(),
            &mut self.net.jar.borrow_mut(),
            &mut connector,
            now_unix(),
            &req,
            self.net.mode(),
            Some(&mut self.net.log.borrow_mut()),
            Some(&mut self.net.egress.borrow_mut()),
        )
        .map_err(map_err);
        // strip カウンタは 1-fetch 限定で回収する（読まないと累積する契約——fetchmin
        // `take_stripped`）。**host は現状これを表示しない**: top-level は Stop→同意 overlay で
        // ユーザーに見えており、silent strip はサブリソースだけ。about:network に strip 列を
        // 出すのは net-inspector の後続 follow-up（コードレビュー m-4）。
        let _stripped = self.net.egress.borrow_mut().take_stripped();
        // once のリセット（1-fetch 限定）とログの詰め。
        self.net.end_fetch();
        let res = res?;
        let content_type = res.header("content-type").map(String::from);
        Ok(Response {
            body: res.body,
            final_url: res.final_url,
            content_type,
            post_result: res.post_result,
        })
    }
}

/// 単調な時計（ms・プロセスの中での経過）。取得の全体の期限に使う
fn monotonic_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fetch_file(path: &str) -> Result<Response, NetError> {
    let body = std::fs::read(path).map_err(|_| NetError::Io)?;
    let content_type = guess_content_type(path);
    Ok(Response {
        body,
        final_url: format!("file://{path}"),
        content_type,
        post_result: false,
    })
}

fn guess_content_type(path: &str) -> Option<String> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    let ct = match ext.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "txt" => "text/plain",
        _ => return None,
    };
    Some(String::from(ct))
}

/// FetchError → NetError の機械写像（roadmap/02 §エラー写像）
fn map_err(e: httpmin::FetchError) -> NetError {
    match e {
        httpmin::FetchError::Dns => NetError::Dns,
        httpmin::FetchError::Connect => NetError::Connect,
        httpmin::FetchError::Tls => NetError::Tls,
        httpmin::FetchError::Timeout => NetError::Timeout,
        httpmin::FetchError::Io => NetError::Io,
        httpmin::FetchError::UnsupportedScheme => NetError::UnsupportedScheme,
        httpmin::FetchError::EgressBlocked => NetError::EgressBlocked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用 HostNet（状態層は一時ディレクトリ＝実行間で干渉しない）
    fn test_net(tag: &str) -> HostNet {
        let dir = std::env::temp_dir().join(format!("lb_net_state_{tag}.{}", std::process::id()));
        HostNet::new(HostStorage::with_dir(dir).unwrap())
    }

    /// HostNet の取得は全体の期限で包まれている（slow-drip の HTTP 応答を期限で切る）
    #[test]
    fn host_net_fetch_is_cut_by_the_deadline() {
        let port = crate::connector::tests::drip_server(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\n",
            std::time::Duration::from_millis(20),
        );
        let dir = std::env::temp_dir().join(format!("lb_net_state_deadline.{}", std::process::id()));
        let mut net = HostNet::new(HostStorage::with_dir(dir.clone()).unwrap());
        net.deadline_ms = 300;
        let t = std::time::Instant::now();
        let r = net.fetch(&format!("http://127.0.0.1:{port}/"));
        assert!(matches!(r, Err(NetError::Timeout)), "{r:?}");
        assert!(t.elapsed() < std::time::Duration::from_secs(3), "{:?}", t.elapsed());
        let _ = std::fs::remove_dir_all(&dir); // このテストが作った dir だけ
    }

    /// refresh の hop（`redirected_from`）は Net を通って egress の分類に掛かる（cross-site の
    /// tracking param を落とす）。hal-host が redirected_from を fetchmin へ渡す線の回帰
    /// （T-37 の 3 回目のレビュー Minor-1）
    #[test]
    fn refresh_hop_through_host_net_strips_tracking() {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let rec = seen.clone();
        let (base, _) = spawn_server(vec![Box::new(move |req: &str| {
            *rec.lock().unwrap() = String::from(req.lines().next().unwrap_or(""));
            body_resp("Cache-Control: no-store\r\n", "ok")
        })]);
        let net = test_net("refresh_hop");
        let url = format!("{base}/land?utm_source=ad&keep=1");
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

    #[test]
    fn file_scheme_reads_local_html() {
        let dir = std::env::temp_dir();
        let p = dir.join(format!("lb_net_test.{}.html", std::process::id()));
        std::fs::write(&p, "<p>ローカル</p>").unwrap();
        let net = test_net("file_scheme");
        let url = format!("file://{}", p.display());
        let res = net.fetch(&url).unwrap();
        assert_eq!(res.body, "<p>ローカル</p>".as_bytes());
        assert_eq!(res.content_type.as_deref(), Some("text/html"));
        assert!(res.final_url.starts_with("file://"));
    }

    #[test]
    fn missing_file_is_io_error() {
        let net = test_net("missing");
        let err = net.fetch("file:///no/such/file.html").unwrap_err();
        assert_eq!(err, NetError::Io);
    }

    #[test]
    fn unsupported_scheme_rejected() {
        let net = test_net("unsupported");
        let err = net.fetch("gopher://example.com/").unwrap_err();
        assert_eq!(err, NetError::UnsupportedScheme);
    }

    // ---- ローカル HTTP サーバでの状態層 E2E（外部ネット不要・決定的） ----

    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// 1 接続 1 応答のミニサーバ。応答はリクエスト文字列から生成する
    /// ハンドラ列。戻り＝(ベース URL, 受けた接続数)
    /// リクエスト文字列から応答を作るハンドラ（1 接続 1 つ）。
    type Handler = Box<dyn Fn(&str) -> String + Send>;

    fn spawn_server(handlers: Vec<Handler>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for handler in handlers {
                let (mut sock, _) = match listener.accept() {
                    Ok(x) => x,
                    Err(_) => return,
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
        (format!("http://{addr}"), count)
    }

    fn body_resp(headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\n{}Content-Length: {}\r\n\r\n{}",
            headers,
            body.len(),
            body
        )
    }

    #[test]
    fn e2e_cache_second_fetch_skips_network() {
        // max-age=60 の応答 → 2 回目はネット不発（接続数 1 のまま）が機械的証拠
        let (base, count) = spawn_server(vec![
            Box::new(|_| body_resp("Cache-Control: max-age=60\r\nContent-Type: text/html\r\n", "cached!")),
            Box::new(|_| body_resp("", "SHOULD NOT BE SERVED")),
        ]);
        let net = test_net("e2e_cache");
        let url = format!("{base}/page");
        let r1 = net.fetch(&url).unwrap();
        assert_eq!(r1.body, b"cached!");
        let r2 = net.fetch(&url).unwrap();
        assert_eq!(r2.body, b"cached!");
        assert_eq!(r2.content_type.as_deref(), Some("text/html"));
        assert_eq!(count.load(Ordering::SeqCst), 1, "2 回目はキャッシュヒット");
    }

    #[test]
    fn e2e_force_revalidate_conditional_304() {
        let (base, count) = spawn_server(vec![
            Box::new(|_| {
                body_resp("Cache-Control: max-age=600\r\nETag: \"e1\"\r\n", "v1")
            }),
            Box::new(|req: &str| {
                assert!(req.contains("If-None-Match: \"e1\""), "条件付き GET になる");
                String::from("HTTP/1.1 304 Not Modified\r\n\r\n")
            }),
        ]);
        let net = test_net("e2e_reval");
        let url = format!("{base}/page");
        net.fetch(&url).unwrap();
        net.set_force_revalidate(true); // リロード相当（shell が立てる）
        let r = net.fetch(&url).unwrap();
        net.set_force_revalidate(false);
        assert_eq!(r.body, b"v1", "304 で保存 body を使う");
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn e2e_cookie_roundtrip_via_redirect() {
        // ログイン 302 型: Set-Cookie 付き redirect → 遷移先がリクエストの
        // Cookie ヘッダをそのまま body に映す（jar の送受を E2E で確認）
        let (base, _) = spawn_server(vec![
            Box::new(|_| {
                String::from(
                    "HTTP/1.1 302 Found\r\nSet-Cookie: lb=1; Path=/\r\n\
                     Location: /echo\r\nContent-Length: 0\r\n\r\n",
                )
            }),
            Box::new(|req: &str| {
                let cookie = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                    .unwrap_or("(no cookie)")
                    .to_string();
                body_resp("Cache-Control: no-store\r\n", &cookie)
            }),
        ]);
        let net = test_net("e2e_cookie");
        let res = net.fetch(&format!("{base}/set")).unwrap();
        let body = String::from_utf8_lossy(&res.body);
        assert!(body.contains("lb=1"), "302 で受けた Cookie が次 hop に載る: {body}");
        assert!(res.final_url.ends_with("/echo"));
    }

    /// 実ネットワーク検証（cargo test -p hal-host -- --ignored）
    #[test]
    #[ignore]
    fn https_example_com_via_rustls() {
        let net = test_net("https");
        let res = net.fetch("https://example.com/").unwrap();
        assert!(!res.body.is_empty());
        assert!(res.final_url.starts_with("https://"));
        let ct = res.content_type.unwrap_or_default();
        assert!(ct.contains("text/html"));
    }

    /// リダイレクト後の最終 URL（相対解決の基底）の実測
    #[test]
    #[ignore]
    fn redirect_reports_final_url() {
        let net = test_net("redirect");
        // http → https へのリダイレクトが最終 URL に反映される
        let res = net.fetch("http://example.com/").unwrap();
        assert!(!res.body.is_empty());
    }

    // ---- net-inspector: request_log の充填（roadmap/22 §7.3・architecture/02 §6.4） ----

    #[test]
    fn request_log_records_http_fetches() {
        let (base, _) = spawn_server(vec![
            Box::new(|_| body_resp("Cache-Control: no-store\r\n", "one")),
            Box::new(|_| body_resp("Cache-Control: no-store\r\n", "two")),
        ]);
        let net = test_net("log_http");
        net.fetch(&format!("{base}/a")).unwrap();
        net.fetch(&format!("{base}/b")).unwrap();
        let log = net.request_log();
        assert_eq!(log.len(), 2);
        assert!(log[0].url.ends_with("/a"));
        assert_eq!(log[0].disposition, Disposition::Network);
        assert_eq!(log[0].status, 200);
        assert_eq!(log[0].body_len, 3);
        assert!(log[0].spec.is_some(), "HTTP fetch は first-hop spec を持つ");
        assert!(log[1].url.ends_with("/b"));
    }

    #[test]
    fn request_log_records_cache_hit() {
        let (base, count) = spawn_server(vec![Box::new(|_| {
            body_resp("Cache-Control: max-age=60\r\n", "cached")
        })]);
        let net = test_net("log_cache");
        let url = format!("{base}/p");
        net.fetch(&url).unwrap();
        net.fetch(&url).unwrap(); // 2 回目は fresh ヒット（ネット不発）
        let log = net.request_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].disposition, Disposition::Network);
        assert_eq!(log[1].disposition, Disposition::CacheHit);
        assert!(log[1].spec.is_none());
        assert_eq!(count.load(Ordering::SeqCst), 1, "cache hit はネット不発");
    }

    #[test]
    fn request_log_records_file_scheme() {
        let dir = std::env::temp_dir();
        let p = dir.join(format!("lb_net_log_file.{}.html", std::process::id()));
        std::fs::write(&p, "<p>x</p>").unwrap();
        let net = test_net("log_file");
        net.fetch(&format!("file://{}", p.display())).unwrap();
        // 存在しない file も記録（status 0）
        let _ = net.fetch("file:///no/such/lb_xyz.html");
        let log = net.request_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].disposition, Disposition::Network);
        assert_eq!(log[0].status, 200);
        assert!(log[0].spec.is_none(), "file:// は wire request が無い");
        assert_eq!(log[1].status, 0, "存在しない file は status 0");
    }

    #[test]
    fn clear_request_log_empties() {
        let dir = std::env::temp_dir();
        let p = dir.join(format!("lb_net_log_clear.{}.html", std::process::id()));
        std::fs::write(&p, "<p>x</p>").unwrap();
        let net = test_net("log_clear");
        net.fetch(&format!("file://{}", p.display())).unwrap();
        assert_eq!(net.request_log().len(), 1);
        net.clear_request_log();
        assert!(net.request_log().is_empty());
    }

    #[test]
    fn request_log_capped_at_max() {
        let dir = std::env::temp_dir();
        let p = dir.join(format!("lb_net_log_cap.{}.html", std::process::id()));
        std::fs::write(&p, "<p>x</p>").unwrap();
        let net = test_net("log_cap");
        let url = format!("file://{}", p.display());
        for _ in 0..(MAX_REQUEST_LOG + 5) {
            net.fetch(&url).unwrap();
        }
        assert_eq!(net.request_log().len(), MAX_REQUEST_LOG, "上限で頭から drain");
    }

    // ---- egress-consent（architecture/02 §6.3）E2E ----

    /// ポートを先取りしてハンドラへ渡せる版（cross-site の絶対 Location 用）。
    fn spawn_server_p(
        make_handlers: impl FnOnce(u16) -> Vec<Box<dyn Fn(&str) -> String + Send>>,
    ) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handlers = make_handlers(port);
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for handler in handlers {
                let (mut sock, _) = match listener.accept() {
                    Ok(x) => x,
                    Err(_) => return,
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

    #[test]
    fn egress_arm_gates_cross_site_tracking_redirect() {
        // 127.0.0.1 -> localhost（別 host 文字列＝cross-site）＋tracking param・arm 済み
        // ＝top-level interactive ゆえ Stop（EgressBlocked）。
        let (port, count) = spawn_server_p(|port| {
            vec![
                Box::new(move |_| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/dest?utm_source=x\r\n\
                         Content-Length: 0\r\n\r\n"
                    )
                }),
                Box::new(|_| body_resp("", "SHOULD NOT REACH")),
            ]
        });
        let net = test_net("egress_gate");
        let url = format!("http://127.0.0.1:{port}/start");
        net.arm_egress_gate(Some(&url));
        let err = net.fetch(&url).unwrap_err();
        assert_eq!(err, NetError::EgressBlocked);
        let spec = net.take_pending_request().expect("gate hop の spec を回収");
        assert_eq!(spec.url.host, "localhost", "gate spec は宛先");
        assert_eq!(count.load(Ordering::SeqCst), 1, "gate 対象 hop へは接続しない");
        assert!(net.take_pending_request().is_none(), "take は 1 回で消費");
        let log = net.request_log();
        assert_eq!(log.last().unwrap().disposition, Disposition::EgressBlocked);
    }

    #[test]
    fn egress_arm_allows_same_site_redirect() {
        // arm 済みでも same-site（相対 Location＝同一 host）は素通し（非回帰＝良性 redirect）
        let (port, _) = spawn_server_p(|_port| {
            vec![
                Box::new(|_| {
                    String::from(
                        "HTTP/1.1 302 Found\r\nLocation: /dest\r\nContent-Length: 0\r\n\r\n",
                    )
                }),
                Box::new(|_| body_resp("Cache-Control: no-store\r\n", "arrived")),
            ]
        });
        let net = test_net("egress_same_site");
        let url = format!("http://127.0.0.1:{port}/start");
        net.arm_egress_gate(Some(&url));
        let res = net.fetch(&url).unwrap();
        assert_eq!(res.body, b"arrived", "same-site redirect は arm 済みでも Auto");
        assert!(net.take_pending_request().is_none());
    }

    #[test]
    fn egress_subresource_strips_cross_site_cookie() {
        // Major-1 の実証: cross-site へ運ばれる cookie が strip で実際に抑止される。
        // 1) localhost に cookie を仕込む 2) 127.0.0.1 -> localhost の cross-site redirect を
        //    arm せず（サブリソース＝非対話）辿らせ、/echo が受けた Cookie 行を確認。
        let (port, _) = spawn_server_p(|port| {
            vec![
                Box::new(|_| {
                    String::from(
                        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=secret; Path=/\r\n\
                         Cache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
                    )
                }),
                Box::new(move |_| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/echo\r\n\
                         Content-Length: 0\r\n\r\n"
                    )
                }),
                Box::new(|req: &str| {
                    let cookie = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                        .unwrap_or("(no cookie)")
                        .to_string();
                    body_resp("Cache-Control: no-store\r\n", &cookie)
                }),
            ]
        });
        let net = test_net("egress_strip_cookie");
        net.fetch(&format!("http://localhost:{port}/set")).unwrap(); // cookie 保存
        let res = net.fetch(&format!("http://127.0.0.1:{port}/start")).unwrap();
        let body = String::from_utf8_lossy(&res.body);
        assert!(!body.contains("sid=secret"), "cross-site cookie は抑止される: {body}");
    }

    #[test]
    fn egress_once_allow_lets_gate_hop_through() {
        // consent「今回だけ許可」＝arm＋once=Allow で、cross-site tracking redirect でも
        // Stop でなく追従する（統一再ナビ方式で gate hop の verdict を振り替える・Major-1）。
        let (port, _) = spawn_server_p(|port| {
            vec![
                Box::new(move |_| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/dest?utm_source=x\r\n\
                         Content-Length: 0\r\n\r\n"
                    )
                }),
                Box::new(|_| body_resp("Cache-Control: no-store\r\n", "arrived")),
            ]
        });
        let net = test_net("egress_once_allow");
        let url = format!("http://127.0.0.1:{port}/start");
        net.arm_egress_gate(Some(&url));
        net.set_egress_once(OnceDecision::Allow);
        let res = net.fetch(&url).unwrap();
        assert_eq!(res.body, b"arrived", "once=Allow で gate hop を通す");
    }

    // ---- cookie-policy（architecture/02 §6.2）E2E ----

    #[test]
    fn cookie_deny_suppresses_send() {
        // 1) cookie を仕込む 2) その host を Deny 3) 再取得で Cookie ヘッダが載らない。
        // /echo は受けた Cookie 行を body に映す（jar の送出を E2E で確認）。
        let (base, _) = spawn_server(vec![
            Box::new(|_| {
                String::from(
                    "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Path=/\r\n\
                     Cache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
                )
            }),
            Box::new(|req: &str| {
                let cookie = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                    .unwrap_or("(no cookie)")
                    .to_string();
                body_resp("Cache-Control: no-store\r\n", &cookie)
            }),
        ]);
        // 前回実行の永続ポリシーを消す（残っていると /set が store 段階で拒否され
        // 「送出抑止」でなく「未保存」で緑になり弁別力が落ちる＝コードレビュー Nit-1）。
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("lb_net_state_cookie_deny.{}", std::process::id())));
        let net = test_net("cookie_deny");
        // 送出先 host（127.0.0.1）で Deny（spawn_server は 127.0.0.1 bind）
        net.fetch(&format!("{base}/set")).unwrap();
        net.set_cookie_policy("127.0.0.1", CookiePolicy::Deny);
        let res = net.fetch(&format!("{base}/echo")).unwrap();
        let body = String::from_utf8_lossy(&res.body);
        assert!(!body.contains("sid=1"), "Deny host へ cookie を送らない: {body}");
    }

    #[test]
    fn cookie_policy_persists_across_new_net() {
        // set_cookie_policy → 同じ state dir で新 HostNet を建てても Deny が復元される。
        let dir = std::env::temp_dir().join(format!("lb_net_state_cookie_persist.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // 前回実行の残骸を消して決定的に（Nit-1 と同旨）
        {
            let net = HostNet::new(HostStorage::with_dir(dir.clone()).unwrap());
            net.set_cookie_policy("e.com", CookiePolicy::Deny);
            assert_eq!(net.cookie_policy_list(), vec![(String::from("e.com"), CookiePolicy::Deny)]);
        }
        let net2 = HostNet::new(HostStorage::with_dir(dir).unwrap());
        assert_eq!(
            net2.cookie_policy_list(),
            vec![(String::from("e.com"), CookiePolicy::Deny)],
            "policy が別プロセス相当で復元される"
        );
    }

    /// 送らない選択は Net を建て直しても残り、通常の取得にも再送（fetch_spec）にも付かない（T-38）
    #[test]
    fn withheld_cookie_persists_and_is_not_resent() {
        let echo = || -> Handler {
            Box::new(|req: &str| {
                let cookie = req.lines().find(|l| l.to_ascii_lowercase().starts_with("cookie:")).unwrap_or("(no cookie)");
                body_resp("Cache-Control: no-store\r\n", cookie)
            })
        };
        let (base, _) = spawn_server(vec![
            Box::new(|_| {
                String::from(
                    "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Path=/; Max-Age=3600\r\n\
                     Cache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
                )
            }),
            echo(),
            echo(),
            echo(),
            echo(),
        ]);
        let dir = std::env::temp_dir().join(format!("lb_net_state_cookie_withhold.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let spec = {
            let net = HostNet::new(HostStorage::with_dir(dir.clone()).unwrap());
            net.fetch(&format!("{base}/set")).unwrap();
            let res = net.fetch(&format!("{base}/echo")).unwrap();
            assert!(String::from_utf8_lossy(&res.body).contains("sid=1"));
            net.set_cookie_withheld("127.0.0.1", "sid", true);
            net.request_log().last().unwrap().spec.clone().unwrap()
        };
        let net2 = HostNet::new(HostStorage::with_dir(dir).unwrap());
        assert!(net2.cookie_views().iter().any(|v| v.name == "sid" && v.withheld), "選択が永続する");
        let res = net2.fetch(&format!("{base}/echo")).unwrap();
        assert_eq!(String::from_utf8_lossy(&res.body), "(no cookie)");
        let res = net2.fetch_spec(&spec).unwrap();
        assert_eq!(String::from_utf8_lossy(&res.body), "(no cookie)", "記録した時点の写しの再送でも送らない");
        // Deny の host への再送も写しの Cookie を送らない（送らないを解いても）
        net2.set_cookie_withheld("127.0.0.1", "sid", false);
        net2.set_cookie_policy("127.0.0.1", CookiePolicy::Deny);
        let res = net2.fetch_spec(&spec).unwrap();
        assert_eq!(String::from_utf8_lossy(&res.body), "(no cookie)", "Deny も再送に効く");
    }

    // ---- request-spec forward（architecture/02 §6.4）: fetch_spec 再送 E2E ----

    #[test]
    fn fetch_spec_resends_and_bypasses_cache() {
        // fresh キャッシュ（max-age=60）があっても fetch_spec はネットへ出る＝2 接続目。
        let (base, count) = spawn_server(vec![
            Box::new(|_| body_resp("Cache-Control: max-age=60\r\n", "one")),
            Box::new(|_| body_resp("Cache-Control: no-store\r\n", "two")),
        ]);
        let net = test_net("fetch_spec_resend");
        let url = format!("{base}/p");
        net.fetch(&url).unwrap();
        let spec = net.request_log()[0].spec.clone().expect("HTTP fetch は spec を持つ");
        let r = net.fetch_spec(&spec).unwrap();
        assert_eq!(r.body, b"two");
        assert_eq!(count.load(Ordering::SeqCst), 2, "fetch_spec は cache 迂回でネットへ出る");
        let log = net.request_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[1].disposition, Disposition::Network);
    }

    #[test]
    fn fetch_spec_strip_cookie_suppresses_send() {
        // cookie を含む spec を strip して fetch_spec → echo が受けた Cookie 行に載らない。
        let (base, _) = spawn_server(vec![
            Box::new(|_| {
                String::from(
                    "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Path=/\r\n\
                     Cache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
                )
            }),
            Box::new(|req: &str| {
                let cookie = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                    .unwrap_or("(no cookie)")
                    .to_string();
                body_resp("Cache-Control: no-store\r\n", &cookie)
            }),
            Box::new(|req: &str| {
                let cookie = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("cookie:"))
                    .unwrap_or("(no cookie)")
                    .to_string();
                body_resp("Cache-Control: no-store\r\n", &cookie)
            }),
        ]);
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("lb_net_state_fetch_spec_strip.{}", std::process::id())));
        let net = test_net("fetch_spec_strip");
        net.fetch(&format!("{base}/set")).unwrap(); // cookie 保存
        let res = net.fetch(&format!("{base}/echo")).unwrap();
        assert!(String::from_utf8_lossy(&res.body).contains("sid=1"), "2 回目は cookie を送る");
        let spec = net.request_log().last().unwrap().spec.clone().unwrap();
        let stripped = httpmin::spec::strip(spec, true, false);
        let echo = net.fetch_spec(&stripped).unwrap();
        assert!(
            !String::from_utf8_lossy(&echo.body).contains("sid=1"),
            "strip 再送で cookie は送出されない: {}",
            String::from_utf8_lossy(&echo.body)
        );
    }

    #[test]
    fn fetch_spec_cross_site_redirect_strips_tracking_on_resend() {
        // HostNet::fetch_spec が egress guard を **非対話で実配線** することの E2E（follow-up (1)・
        // 設計レビュー Major-1 の恒久解）。再送の cross-site redirect 先で tracking param が実際に
        // 落ちる（旧 egress=None のままなら utm が残り本テストは落ちる＝退行検知）。
        let (port, _) = spawn_server_p(|port| {
            vec![
                // 初回 net.fetch: hop0=/start が 302 で cross-site（localhost）の tracking へ
                Box::new(move |_| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/dest?utm_source=x&keep=1\r\n\
                         Content-Length: 0\r\n\r\n"
                    )
                }),
                Box::new(|_| body_resp("Cache-Control: no-store\r\n", "first")),
                // fetch_spec 再送: hop0=/start 再び 302 → hop1 echo で送出リクエスト行を返す
                Box::new(move |_| {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/dest?utm_source=x&keep=1\r\n\
                         Content-Length: 0\r\n\r\n"
                    )
                }),
                Box::new(|req: &str| {
                    let line = req.lines().next().unwrap_or("").to_string();
                    body_resp("Cache-Control: no-store\r\n", &line)
                }),
            ]
        });
        let net = test_net("fetch_spec_xsite");
        let url = format!("http://127.0.0.1:{port}/start");
        net.fetch(&url).unwrap(); // 非 arm＝interactive=false ゆえ redirect は silent strip で追従
        let spec = net.request_log().last().unwrap().spec.clone().expect("hop0 spec");
        let echo = net.fetch_spec(&spec).unwrap();
        let body = String::from_utf8_lossy(&echo.body);
        assert!(!body.contains("utm_source"), "再送の cross-site redirect 先で tracking を落とす: {body}");
        assert!(body.contains("keep=1"), "非追跡 param は温存: {body}");
    }
}
