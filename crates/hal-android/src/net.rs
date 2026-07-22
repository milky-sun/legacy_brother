//! AndroidNet — `hal::Net` 実装（増分2）。
//!
//! 経路: DNS(`getaddrinfo`)→ libc TCP(`SO_RCVTIMEO`/`SO_SNDTIMEO` 15s)→ TLS(rustls unbuffered)
//! → `httpmin::fetch` → `hal::Response`。redirect/gzip/framing/上限は httpmin 契約
//! （roadmap/02 §httpmin・§エラー写像）。`FetchError`→`NetError` は機械写像。
//!
//! Cookie/キャッシュ（fetchmin）は Storage HAL スロット未実装のため増分2 範囲外
//! （roadmap/06 の「hal-android 配線」残）。`file://` は非対応で httpmin が `UnsupportedScheme`。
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
use httpmin::{Connector, FetchError, FetchResponse, Stream, StreamError};

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};

/// syscall 単位のアイドルタイムアウト（roadmap/02 の機能スコープ表・hal-host とパリティ）。
const SOCK_TIMEOUT_SECS: i64 = 15;

// ============================================================================
// hal::Net 実装
// ============================================================================

/// `hal::Net` 実装。TLS 設定（webpki-roots ＋ ring）を 1 度だけ構築して保持する。
pub struct AndroidNet {
    tls_config: Arc<ClientConfig>,
}

impl AndroidNet {
    /// TLS 設定を構築する（Session 生成時に 1 度・JNI create から呼ぶ想定＝増分3）。
    pub fn new() -> Self {
        AndroidNet {
            tls_config: build_tls_config(),
        }
    }
}

impl Default for AndroidNet {
    fn default() -> Self {
        Self::new()
    }
}

impl Net for AndroidNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        // URL のクエリ以降は logcat に載せない（token 等の機微情報漏れ防止・レビュー Minor）。
        log::debug!("AndroidNet::fetch url={}", redact_query(url));
        let mut connector = AndroidConnector {
            tls_config: self.tls_config.clone(),
        };
        let r = fetch_via(&mut connector, url);
        match &r {
            Ok(resp) => log::debug!(
                "AndroidNet::fetch ok final_url={} body_len={}",
                redact_query(&resp.final_url),
                resp.body.len()
            ),
            Err(e) => log::warn!("AndroidNet::fetch error={:?}", e),
        }
        r
    }
}

/// connector を注入して fetch する内部関数（ホストは mock connector で決定的にテストする）。
fn fetch_via(connector: &mut dyn Connector, url: &str) -> Result<Response, NetError> {
    let res = httpmin::fetch(connector, url).map_err(map_err)?;
    Ok(to_hal_response(res))
}

/// `FetchResponse` → `hal::Response`。Content-Type は**ヘッダ名の大小無視**で取り出し生値のまま渡す
/// （hal-host と同型・`crates/hal-host/src/net.rs`）。
fn to_hal_response(res: FetchResponse) -> Response {
    let content_type = res.header("content-type").map(String::from);
    Response {
        body: res.body,
        final_url: res.final_url,
        content_type,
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
        // hal-android は httpmin::fetch を egress hook 無しで直呼び（fetchmin 非経由）
        // ゆえ EgressBlocked は発生しない防御的腕（enforce 配線は roadmap/06 §8 後）。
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
        // SAFETY: time(NULL) は現在の unix 時刻を返す（引数 NULL で戻り値のみ使用）。
        let t = unsafe { libc::time(core::ptr::null_mut()) };
        if t <= 0 {
            return None;
        }
        Some(UnixTime::since_unix_epoch(core::time::Duration::from_secs(
            t as u64,
        )))
    }
}

fn build_tls_config() -> Arc<ClientConfig> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect(),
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
}

impl Connector for AndroidConnector {
    fn connect(
        &mut self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        log::debug!("connect host={} port={} tls={}", host, port, tls);
        let fd = resolve_and_connect(host, port)?;
        let tcp = TcpStream { fd };
        if tls {
            Ok(Box::new(TlsStream::new(tcp, host, self.tls_config.clone())?))
        } else {
            Ok(Box::new(tcp))
        }
    }
}

/// 直近の errno（recv/send のタイムアウト判定）。OS ごとにアクセス方法が違う。
#[cfg(target_os = "android")]
fn os_errno() -> i32 {
    // SAFETY: __errno() は bionic の有効な errno ポインタを返す。
    unsafe { *libc::__errno() }
}
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn os_errno() -> i32 {
    // SAFETY: __error() は Darwin の有効な errno ポインタを返す。
    unsafe { *libc::__error() }
}
#[cfg(target_os = "linux")]
fn os_errno() -> i32 {
    // SAFETY: __errno_location() は glibc/musl の有効な errno ポインタを返す。
    unsafe { *libc::__errno_location() }
}
#[cfg(not(any(
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "linux"
)))]
fn os_errno() -> i32 {
    compile_error!("os_errno: 未対応ターゲット（android/darwin/linux のみ）");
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
fn resolve_and_connect(host: &str, port: u16) -> Result<i32, StreamError> {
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
        match try_connect(node) {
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

/// 1 つの addrinfo に socket を作り、15s デッドラインで connect し、成否で recv/send タイムアウトを設定。
fn try_connect(node: &libc::addrinfo) -> Result<i32, StreamError> {
    // SAFETY: node のフィールドは getaddrinfo が設定した有効な値。
    let fd = unsafe { libc::socket(node.ai_family, node.ai_socktype, node.ai_protocol) };
    if fd < 0 {
        return Err(StreamError::Connect);
    }
    match connect_with_timeout(fd, node.ai_addr, node.ai_addrlen) {
        Ok(()) => {
            set_socket_timeouts(fd);
            Ok(fd)
        }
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
        let prc = unsafe { libc::poll(&mut pfd, 1, (SOCK_TIMEOUT_SECS * 1000) as libc::c_int) };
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

/// SO_RCVTIMEO / SO_SNDTIMEO を 15s に設定する（失敗は握り潰す＝タイムアウト無しで続行）。
fn set_socket_timeouts(fd: i32) {
    let tv = libc::timeval {
        tv_sec: SOCK_TIMEOUT_SECS as libc::time_t,
        tv_usec: 0,
    };
    let len = core::mem::size_of::<libc::timeval>() as libc::socklen_t;
    for opt in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        // SAFETY: fd は有効な socket、&tv は timeval・len はそのサイズ。setsockopt は値を読むのみ。
        unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                opt,
                &tv as *const libc::timeval as *const c_void,
                len,
            );
        }
    }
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
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        // SAFETY: fd は有効な socket（Drop は 1 度だけ）。
        unsafe { libc::close(self.fd) };
    }
}

impl Stream for TcpStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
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
        let fd = resolve_and_connect("127.0.0.1", port).expect("listener へ接続成功");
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
        let r = resolve_and_connect("127.0.0.1", port);
        assert!(r.is_err(), "閉じたポートは Err");
    }

    // ---- mock connector で httpmin 統合を決定的に検証（ネット不要）----

    /// 1 応答を返す固定 Stream（read は canned バイト列を分割で返し、以後 EOF）。
    struct MockStream {
        data: Vec<u8>,
        pos: usize,
    }

    impl Stream for MockStream {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
            let remaining = &self.data[self.pos..];
            let n = buf.len().min(remaining.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n) // remaining が尽きれば n==0＝EOF
        }
        fn write_all(&mut self, _data: &[u8]) -> Result<(), StreamError> {
            Ok(()) // リクエストは捨てる
        }
    }

    struct MockConnector {
        response: Vec<u8>,
    }

    impl Connector for MockConnector {
        fn connect(
            &mut self,
            _host: &str,
            _port: u16,
            _tls: bool,
        ) -> Result<Box<dyn Stream>, StreamError> {
            Ok(Box::new(MockStream {
                data: self.response.clone(),
                pos: 0,
            }))
        }
    }

    #[test]
    fn fetch_via_maps_canned_http_response() {
        // EOF 終端（Connection: close・CL 明示）の素朴な 200 応答。
        let mut connector = MockConnector {
            response: b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 11\r\n\r\nhello world".to_vec(),
        };
        let res = fetch_via(&mut connector, "http://example.com/").unwrap();
        assert_eq!(res.body, b"hello world");
        assert_eq!(res.content_type.as_deref(), Some("text/html"));
        assert_eq!(res.final_url, "http://example.com/");
    }

    #[test]
    fn fetch_via_unsupported_scheme() {
        let mut connector = MockConnector {
            response: Vec::new(),
        };
        // httpmin が http(s) 以外を UnsupportedScheme にする→ map_err で NetError::UnsupportedScheme。
        let err = fetch_via(&mut connector, "gopher://example.com/").unwrap_err();
        assert_eq!(err, NetError::UnsupportedScheme);
    }
}
