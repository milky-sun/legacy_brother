//! HostConnector — httpmin::Connector のホスト実装。
//!
//! DNS＝std::net::ToSocketAddrs・TCP＝TcpStream（connect/read/write 各 15s）・
//! TLS＝rustls（ring provider＋webpki-roots。Android 経路と同一部品——architecture/02 §5.2）。
//! TLS ハンドシェイクは connect 時に完了させ、失敗を StreamError::Tls として区別する。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use httpmin::{Connector, Stream, StreamError};

/// 稼働に効く値は定数で明示宣言（DEVELOPMENT §4）。
/// syscall 単位のアイドルタイムアウト（全体デッドラインは backlog——architecture/02 §5.2）。
const TIMEOUT_SECS: u64 = 15;

pub struct HostConnector {
    tls_config: Arc<rustls::ClientConfig>,
}

impl HostConnector {
    pub fn new(tls_config: Arc<rustls::ClientConfig>) -> Self {
        HostConnector { tls_config }
    }
}

/// rustls ClientConfig（ring provider＋webpki-roots）。プロセスで一度だけ構築し共有する。
pub fn build_tls_config() -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring provider supports default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

impl Connector for HostConnector {
    fn connect(
        &mut self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        let tcp = tcp_connect(host, port)?;
        if !tls {
            return Ok(Box::new(PlainStream(tcp)));
        }
        let name = rustls::pki_types::ServerName::try_from(String::from(host))
            .map_err(|_| StreamError::Tls)?;
        let mut conn = rustls::ClientConnection::new(self.tls_config.clone(), name)
            .map_err(|_| StreamError::Tls)?;
        let mut tcp = tcp;
        // ハンドシェイクをここで完了させる（証明書検証失敗等を Tls として返す）
        while conn.is_handshaking() {
            conn.complete_io(&mut tcp).map_err(|e| match e.kind() {
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                    StreamError::Timeout
                }
                _ => StreamError::Tls,
            })?;
        }
        Ok(Box::new(TlsStream(rustls::StreamOwned::new(conn, tcp))))
    }
}

fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, StreamError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| StreamError::Dns)?
        .collect();
    if addrs.is_empty() {
        return Err(StreamError::Dns);
    }
    let timeout = Duration::from_secs(TIMEOUT_SECS);
    let mut last = StreamError::Connect;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(tcp) => {
                tcp.set_read_timeout(Some(timeout)).map_err(|_| StreamError::Io)?;
                tcp.set_write_timeout(Some(timeout)).map_err(|_| StreamError::Io)?;
                return Ok(tcp);
            }
            Err(e) => {
                last = if e.kind() == std::io::ErrorKind::TimedOut {
                    StreamError::Timeout
                } else {
                    StreamError::Connect
                };
            }
        }
    }
    Err(last)
}

/// io::Error → StreamError（確立後の read/write）。
/// close_notify 無しの切断（UnexpectedEof）は Io——EOF 終端 framing の
/// truncation 改ざん検出（roadmap/02 の TLS Stream 契約とパリティ）。
fn map_io(e: std::io::Error) -> StreamError {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => StreamError::Timeout,
        std::io::ErrorKind::InvalidData => {
            // rustls は TLS レイヤの失敗（alert 等）を InvalidData に包む
            if e.get_ref().is_some_and(|i| i.is::<rustls::Error>()) {
                StreamError::Tls
            } else {
                StreamError::Io
            }
        }
        _ => StreamError::Io,
    }
}

struct PlainStream(TcpStream);

impl Stream for PlainStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        self.0.read(buf).map_err(map_io)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.0.write_all(data).map_err(map_io)
    }
}

struct TlsStream(rustls::StreamOwned<rustls::ClientConnection, TcpStream>);

impl Stream for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        // close_notify での正常クローズは rustls が Ok(0) を返す
        self.0.read(buf).map_err(map_io)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.0.write_all(data).map_err(map_io)
    }
}
