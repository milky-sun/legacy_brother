//! socket 経路＋rustls no_std の実機実測 probe（implement/12・N1/N2）。
//!
//! - `probe_http`: libc socket 直叩きで 127.0.0.1:8080 へ HTTP/1.0 GET（N1）。
//! - `probe_tls`: rustls 0.23 no_std（UnbufferedClientConnection）＋ring＋webpki-roots＋
//!   自前 TimeProvider で 127.0.0.1:8443（adb reverse → 実サーバ）と TLS ハンドシェイク（N2）。
//!
//! 戻り値の規約: 正=受信バイト数 / 負=失敗段階コード（loader が表示）。
#![no_std]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;

// ---- bionic libc 委譲アロケータ（engine-so-api19 と同じ）----

extern "C" {
    fn memalign(alignment: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

struct BionicAlloc;

// SAFETY: memalign は要求アライメント・サイズを満たすブロックを返し（失敗時 null）、
// free は memalign 由来のポインタを解放できる（bionic の保証）。
unsafe impl core::alloc::GlobalAlloc for BionicAlloc {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        memalign(layout.align(), layout.size()) as *mut u8
    }
    unsafe fn dealloc(&self, ptr: *mut u8, _layout: core::alloc::Layout) {
        free(ptr as *mut c_void)
    }
}

#[global_allocator]
static ALLOC: BionicAlloc = BionicAlloc;

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    // hang させず即死させる（probe はエラー段階コードで観測する）
    unsafe { libc::abort() }
}

// ---- unwind シンボルのスタブ（panic=abort でも precompiled core が参照を残す）----

#[no_mangle]
extern "C" fn rust_eh_personality() {}

#[no_mangle]
extern "C" fn _Unwind_Resume() -> ! {
    unsafe { libc::abort() }
}

// ---- TCP（libc 直叩き・127.0.0.1 固定）----

/// 127.0.0.1:port へ TCP 接続。成功で fd、失敗で負の段階コード。
fn tcp_connect_local(port: u16) -> Result<i32, i32> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(-11);
        }
        let mut addr: libc::sockaddr_in = core::mem::zeroed();
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        addr.sin_addr.s_addr = u32::from_be_bytes([127, 0, 0, 1]).to_be();
        let rc = libc::connect(
            fd,
            &addr as *const libc::sockaddr_in as *const libc::sockaddr,
            core::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        );
        if rc != 0 {
            libc::close(fd);
            return Err(-12);
        }
        Ok(fd)
    }
}

fn send_all(fd: i32, mut data: &[u8]) -> Result<(), i32> {
    while !data.is_empty() {
        let n = unsafe { libc::send(fd, data.as_ptr() as *const c_void, data.len(), 0) };
        if n <= 0 {
            return Err(-13);
        }
        data = &data[n as usize..];
    }
    Ok(())
}

fn recv_some(fd: i32, buf: &mut [u8]) -> isize {
    unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut c_void, buf.len(), 0) }
}

/// 出力バッファへ先頭バイトをコピー（loader 側表示用）
fn copy_out(out: *mut u8, cap: i32, data: &[u8]) {
    if out.is_null() || cap <= 0 {
        return;
    }
    let n = core::cmp::min(cap as usize, data.len());
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), out, n) };
}

// ---- N1: HTTP/1.0 GET（平文・adb reverse tcp:8080 経由）----

#[no_mangle]
pub extern "C" fn probe_http(out: *mut u8, cap: i32) -> i32 {
    let fd = match tcp_connect_local(8080) {
        Ok(fd) => fd,
        Err(e) => return e,
    };
    let req = b"GET / HTTP/1.0\r\nHost: probe\r\nConnection: close\r\n\r\n";
    if let Err(e) = send_all(fd, req) {
        unsafe { libc::close(fd) };
        return e;
    }
    let mut resp: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = recv_some(fd, &mut chunk);
        if n < 0 {
            unsafe { libc::close(fd) };
            return -14;
        }
        if n == 0 {
            break;
        }
        resp.extend_from_slice(&chunk[..n as usize]);
        if resp.len() > 64 * 1024 {
            break;
        }
    }
    unsafe { libc::close(fd) };
    copy_out(out, cap, &resp);
    resp.len() as i32
}

// ---- N5: httpmin E2E（rustls Stream ラッパ＝hal-android の雛形） ----

mod tls_stream {
    //! rustls unbuffered を httpmin::Stream に包む（roadmap/02 §境界の実証）。
    //! close_notify（PeerClosed）のみ Ok(0)、それ以外の切断は Io（truncation 検出）。
    use super::{recv_some, send_all, tcp_connect_local, LibcTimeProvider};
    use alloc::boxed::Box;
    use alloc::sync::Arc;
    use alloc::vec;
    use alloc::vec::Vec;
    use httpmin::{Connector, Stream, StreamError};
    use rustls::client::UnbufferedClientConnection;
    use rustls::pki_types::ServerName;
    use rustls::unbuffered::{ConnectionState, UnbufferedStatus};
    use rustls::{ClientConfig, RootCertStore};

    /// 平文 TCP（libc 直叩き）
    pub struct TcpStream {
        fd: i32,
    }

    impl Drop for TcpStream {
        fn drop(&mut self) {
            unsafe { libc::close(self.fd) };
        }
    }

    impl Stream for TcpStream {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
            let n = recv_some(self.fd, buf);
            if n < 0 {
                return Err(StreamError::Io);
            }
            Ok(n as usize)
        }
        fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
            send_all(self.fd, data).map_err(|_| StreamError::Io)
        }
    }

    /// TLS（rustls unbuffered）。connect 時にハンドシェイクまで完了させる
    pub struct TlsStream {
        tcp: TcpStream,
        conn: UnbufferedClientConnection,
        incoming: Vec<u8>,
        plaintext: Vec<u8>,
        peer_closed: bool,
    }

    impl TlsStream {
        fn new(tcp: TcpStream, host: &str) -> Result<Self, StreamError> {
            let roots = RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect(),
            };
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_details(provider, Arc::new(LibcTimeProvider))
                .with_safe_default_protocol_versions()
                .map_err(|_| StreamError::Tls)?
                .with_root_certificates(roots)
                .with_no_client_auth();
            let name =
                ServerName::try_from(alloc::string::String::from(host)).map_err(|_| StreamError::Tls)?;
            let conn = UnbufferedClientConnection::new(Arc::new(config), name)
                .map_err(|_| StreamError::Tls)?;
            let mut s = TlsStream {
                tcp,
                conn,
                incoming: Vec::new(),
                plaintext: Vec::new(),
                peer_closed: false,
            };
            s.drive(true)?;
            Ok(s)
        }

        /// unbuffered 状態機械を進める。until_writable=true はハンドシェイク完了
        /// （WriteTraffic 到達）まで、false は平文が取れる or EOF まで。
        fn drive(&mut self, until_writable: bool) -> Result<(), StreamError> {
            let mut outgoing = vec![0u8; 16 * 1024];
            loop {
                let UnbufferedStatus { discard, state } =
                    self.conn.process_tls_records(&mut self.incoming);
                let state = state.map_err(|_| StreamError::Tls)?;
                let mut done = false;
                match state {
                    ConnectionState::EncodeTlsData(mut e) => {
                        let n = e.encode(&mut outgoing).map_err(|_| StreamError::Tls)?;
                        self.tcp.write_all(&outgoing[..n])?;
                    }
                    ConnectionState::TransmitTlsData(t) => t.done(),
                    ConnectionState::BlockedHandshake => {
                        self.fill_incoming(true)?;
                    }
                    ConnectionState::WriteTraffic(_) => {
                        if until_writable {
                            done = true;
                        } else {
                            // 読みたい: 追加の暗号化バイトを待つ
                            if !self.fill_incoming(false)? {
                                // close_notify 無しの切断＝truncation → Io（設計）
                                return Err(StreamError::Io);
                            }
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

        /// socket から incoming へ読み足す。Ok(false)=EOF（must=true なら Io エラー）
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
            while self.plaintext.is_empty() {
                if self.peer_closed {
                    return Ok(0); // close_notify 受領済みの正常 EOF
                }
                self.drive(false)?;
            }
            let n = buf.len().min(self.plaintext.len());
            buf[..n].copy_from_slice(&self.plaintext[..n]);
            self.plaintext.drain(..n);
            Ok(n)
        }
        fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
            let mut outgoing = vec![0u8; data.len() + 1024];
            let UnbufferedStatus { discard, state } =
                self.conn.process_tls_records(&mut self.incoming);
            let state = state.map_err(|_| StreamError::Tls)?;
            let result = match state {
                ConnectionState::WriteTraffic(mut w) => {
                    let n = w.encrypt(data, &mut outgoing).map_err(|_| StreamError::Tls)?;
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

    /// adb reverse 前提の Connector: tls は 127.0.0.1:8443、平文は 127.0.0.1:8080 へ
    /// 張り、TLS の検証名には本物の host を使う（実機で本物の証明書検証が走る）。
    pub struct ReverseTunnelConnector;

    impl Connector for ReverseTunnelConnector {
        fn connect(
            &mut self,
            host: &str,
            _port: u16,
            tls: bool,
        ) -> Result<Box<dyn Stream>, StreamError> {
            let local_port = if tls { 8443 } else { 8080 };
            let fd = tcp_connect_local(local_port).map_err(|_| StreamError::Connect)?;
            let tcp = TcpStream { fd };
            if tls {
                Ok(Box::new(TlsStream::new(tcp, host)?))
            } else {
                Ok(Box::new(tcp))
            }
        }
    }
}

/// N5: httpmin＋rustls Stream ラッパで https://letsencrypt.org/ を fetch。
/// 戻り値: 正=1000*HTTP status + min(body KiB, 999) / 負=FetchError 段階コード。
#[no_mangle]
pub extern "C" fn probe_httpmin(out: *mut u8, cap: i32) -> i32 {
    let mut connector = tls_stream::ReverseTunnelConnector;
    match httpmin::fetch(&mut connector, "https://letsencrypt.org/") {
        Ok(r) => {
            // 表示用: status 行相当＋Content-Type＋body 先頭
            let mut note = alloc::format!(
                "status={} ct={} ce={} te={} final={} body_len={}\n",
                r.status,
                r.header("Content-Type").unwrap_or("?"),
                r.header("Content-Encoding").unwrap_or("-"),
                r.header("Transfer-Encoding").unwrap_or("-"),
                r.final_url,
                r.body.len()
            )
            .into_bytes();
            note.extend_from_slice(&r.body[..r.body.len().min(160)]);
            copy_out(out, cap, &note);
            1000 * r.status as i32 + (r.body.len() / 1024).min(999) as i32
        }
        Err(e) => {
            let code = match e {
                httpmin::FetchError::Dns => -61,
                httpmin::FetchError::Connect => -62,
                httpmin::FetchError::Tls => -63,
                httpmin::FetchError::Timeout => -64,
                httpmin::FetchError::Io => -65,
                httpmin::FetchError::UnsupportedScheme => -66,
            };
            copy_out(out, cap, alloc::format!("fetch error: {e:?}").as_bytes());
            code
        }
    }
}

// ---- N4: no_std HTTP 層の委譲候補（httparse・miniz_oxide）のリンク・動作確認 ----

/// httparse でヘッダ parse・miniz_oxide で deflate 伸長が no_std/API19 で動くか。
/// 戻り値: 100*ヘッダ数 + 伸長バイト数（期待値 205 = 2 ヘッダ・5 byte）。負値=失敗段階。
#[no_mangle]
pub extern "C" fn probe_http_parse(out: *mut u8, cap: i32) -> i32 {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Encoding: deflate\r\n\r\n";
    let mut headers = [httparse::EMPTY_HEADER; 8];
    let mut resp = httparse::Response::new(&mut headers);
    match resp.parse(raw) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return -41,
    }
    if resp.code != Some(200) {
        return -42;
    }
    let header_count = resp.headers.len() as i32;
    // "hello" を zlib 圧縮したバイト列（ホストで事前計算）
    let deflated: &[u8] = &[0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x06, 0x2c, 0x02, 0x15];
    let plain = match miniz_oxide::inflate::decompress_to_vec_zlib(deflated) {
        Ok(v) => v,
        Err(_) => return -43,
    };
    if plain != b"hello" {
        return -44;
    }
    copy_out(out, cap, &plain);
    100 * header_count + plain.len() as i32
}

// ---- N2: rustls no_std ハンドシェイク＋HTTPS GET ----

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};

/// libc time() を包む時刻源（no_std では自前供給が必須——roadmap/02 の設計論点）
#[derive(Debug)]
struct LibcTimeProvider;

impl TimeProvider for LibcTimeProvider {
    fn current_time(&self) -> Option<UnixTime> {
        let t = unsafe { libc::time(core::ptr::null_mut()) };
        if t <= 0 {
            return None;
        }
        Some(UnixTime::since_unix_epoch(core::time::Duration::from_secs(
            t as u64,
        )))
    }
}

const TLS_HOST: &str = "letsencrypt.org";
const TLS_LOCAL_PORT: u16 = 8443;

#[no_mangle]
pub extern "C" fn probe_tls(out: *mut u8, cap: i32) -> i32 {
    probe_tls_inner(TLS_HOST, out, cap)
}

/// 反証テスト: 証明書検証が実際に効いていることを、ホスト名不一致の失敗で確認する。
/// （中継先は letsencrypt.org のまま SNI/検証名だけ変える→ NotValidForName で失敗するのが期待値）
#[no_mangle]
pub extern "C" fn probe_tls_badhost(out: *mut u8, cap: i32) -> i32 {
    probe_tls_inner("wrong-host.example.com", out, cap)
}

fn probe_tls_inner(host: &'static str, out: *mut u8, cap: i32) -> i32 {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = match ClientConfig::builder_with_details(provider, Arc::new(LibcTimeProvider))
        .with_safe_default_protocol_versions()
    {
        Ok(b) => b.with_root_certificates(roots).with_no_client_auth(),
        Err(_) => return -21,
    };
    let name = match ServerName::try_from(host) {
        Ok(n) => n,
        Err(_) => return -22,
    };
    let mut conn = match UnbufferedClientConnection::new(Arc::new(config), name) {
        Ok(c) => c,
        Err(_) => return -23,
    };

    let fd = match tcp_connect_local(TLS_LOCAL_PORT) {
        Ok(fd) => fd,
        Err(e) => return e,
    };

    let req = b"GET / HTTP/1.0\r\nHost: letsencrypt.org\r\nConnection: close\r\n\r\n";
    let mut incoming: Vec<u8> = Vec::new(); // ソケットから読んだ暗号化バイト
    let mut outgoing = vec![0u8; 16 * 1024]; // rustls が書く送信バイト
    let mut plaintext: Vec<u8> = Vec::new(); // 復号済み HTTP 応答
    let mut req_sent = false;
    let mut err_note = alloc::string::String::new(); // 失敗時に state/error の Debug を残す
    let rc = loop {
        let UnbufferedStatus { discard, state } = conn.process_tls_records(&mut incoming);
        let state = match state {
            Ok(s) => s,
            Err(e) => {
                err_note = alloc::format!("process error: {e:?}");
                break -24;
            }
        };
        match state {
            ConnectionState::EncodeTlsData(mut e) => {
                let n = match e.encode(&mut outgoing) {
                    Ok(n) => n,
                    Err(_) => break -25,
                };
                if send_all(fd, &outgoing[..n]).is_err() {
                    break -26;
                }
            }
            ConnectionState::TransmitTlsData(t) => {
                // encode 済みバイトは EncodeTlsData 側で送信済み
                t.done();
            }
            ConnectionState::BlockedHandshake => {
                let mut chunk = [0u8; 4096];
                let n = recv_some(fd, &mut chunk);
                if n <= 0 {
                    break -27;
                }
                incoming.extend_from_slice(&chunk[..n as usize]);
            }
            ConnectionState::WriteTraffic(mut w) => {
                if !req_sent {
                    let n = match w.encrypt(req, &mut outgoing) {
                        Ok(n) => n,
                        Err(_) => break -28,
                    };
                    if send_all(fd, &outgoing[..n]).is_err() {
                        break -29;
                    }
                    req_sent = true;
                }
                // 応答待ち: ソケットから追加受信
                let mut chunk = [0u8; 4096];
                let n = recv_some(fd, &mut chunk);
                if n < 0 {
                    break -30;
                }
                if n == 0 {
                    break plaintext.len() as i32; // サーバ close（HTTP/1.0）
                }
                incoming.extend_from_slice(&chunk[..n as usize]);
            }
            ConnectionState::ReadTraffic(mut r) => {
                while let Some(rec) = r.next_record() {
                    match rec {
                        Ok(rec) => plaintext.extend_from_slice(rec.payload),
                        Err(_) => break,
                    }
                }
            }
            // PeerClosed=サーバの close_notify 受信（HTTP/1.0 の正常終端）
            ConnectionState::PeerClosed | ConnectionState::Closed => {
                break plaintext.len() as i32
            }
            other => {
                err_note = alloc::format!("unhandled state: {other:?}");
                break -31;
            }
        }
        // 処理済みバイトを前詰めで捨てる
        if discard > 0 {
            incoming.drain(..discard);
        }
    };
    unsafe { libc::close(fd) };
    if rc < 0 && !err_note.is_empty() {
        copy_out(out, cap, err_note.as_bytes());
    } else {
        copy_out(out, cap, &plaintext);
    }
    rc
}
