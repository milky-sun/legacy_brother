//! HostConnector — httpmin::Connector のホスト実装。
//!
//! DNS＝std::net::ToSocketAddrs・TCP＝TcpStream（connect/read/write 各 15s と、取得の全体の期限
//! `httpmin::Deadline` の残りの短い方。期限は TLS の下の TCP の層で見る）・
//! TLS＝rustls（ring provider＋webpki-roots。Android 経路と同一部品——architecture/02 §5.2）。
//! TLS ハンドシェイクは connect 時に完了させ、失敗を StreamError::Tls として区別する。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use httpmin::{Connector, Deadline, Stream, StreamError};

/// 稼働に効く値は定数で明示宣言（DEVELOPMENT §4）。
/// syscall 単位のアイドルタイムアウト（全体の期限は `Deadline`——architecture/02 §6.1）。
const TIMEOUT_SECS: u64 = 15;

pub struct HostConnector {
    tls_config: Arc<rustls::ClientConfig>,
    deadline: Deadline,
}

impl HostConnector {
    /// `deadline`＝この取得（redirect の連鎖ぜんぶ）の全体の期限
    pub fn new(tls_config: Arc<rustls::ClientConfig>, deadline: Deadline) -> Self {
        HostConnector { tls_config, deadline }
    }
}

/// 全体の期限を見る TCP（1 回の read・write ごとに、socket の timeout を「15 秒と残りの短い方」に
/// 縮める）。TLS はこの上に載るので、handshake と record の組み立ても期限で切れる
struct DeadlineTcp {
    tcp: TcpStream,
    deadline: Deadline,
}

impl DeadlineTcp {
    fn timeout(&self) -> std::io::Result<Duration> {
        self.deadline
            .io_timeout_ms(TIMEOUT_SECS * 1000)
            .map(Duration::from_millis)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))
    }
}

impl Read for DeadlineTcp {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let t = self.timeout()?;
        self.tcp.set_read_timeout(Some(t))?;
        self.tcp.read(buf)
    }
}

impl Write for DeadlineTcp {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let t = self.timeout()?;
        self.tcp.set_write_timeout(Some(t))?;
        self.tcp.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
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
        let tcp = DeadlineTcp { tcp: tcp_connect(host, port, &self.deadline)?, deadline: self.deadline };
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

fn tcp_connect(host: &str, port: u16, deadline: &Deadline) -> Result<TcpStream, StreamError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| StreamError::Dns)?
        .collect();
    if addrs.is_empty() {
        return Err(StreamError::Dns);
    }
    let mut last = StreamError::Connect;
    for addr in addrs {
        // DNS の時間は期限に入らない（OS 任せ）。connect は 15 秒と残りの短い方
        let timeout = Duration::from_millis(deadline.io_timeout_ms(TIMEOUT_SECS * 1000)?);
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(tcp) => return Ok(tcp),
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

struct PlainStream(DeadlineTcp);

impl Stream for PlainStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        self.0.read(buf).map_err(map_io)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.0.write_all(data).map_err(map_io)
    }
}

struct TlsStream(rustls::StreamOwned<rustls::ClientConnection, DeadlineTcp>);

impl Stream for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        // close_notify での正常クローズは rustls が Ok(0) を返す
        self.0.read(buf).map_err(map_io)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.0.write_all(data).map_err(map_io)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    /// 少しずつ送り続けるサーバ（slow-drip）: 接続ごとに `head` を送り、その後 `step` ごとに
    /// 1 バイトを送り続ける（相手が切るか 20 秒まで）。port を返す
    pub(crate) fn drip_server(head: &'static [u8], step: Duration) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                std::thread::spawn(move || {
                    let start = Instant::now();
                    if s.write_all(head).is_err() {
                        return;
                    }
                    while start.elapsed() < Duration::from_secs(20) {
                        std::thread::sleep(step);
                        if s.write_all(b"x").is_err() {
                            return;
                        }
                    }
                });
            }
        });
        port
    }

    fn mono() -> u64 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    /// TLS の handshake を少しずつ送られても、全体の期限で切れる（TLS の下で期限を見る＝
    /// 2026-12-12 のレビュー Major-1。上で見ると record 1 個〔16KB〕が揃うまで戻らない）
    #[test]
    fn tls_handshake_drip_is_cut_by_the_deadline() {
        // handshake の record の頭（長さ 16384）だけ送り、中身を 1 バイトずつ
        let port = drip_server(b"\x16\x03\x03\x40\x00", Duration::from_millis(20));
        let mut c = HostConnector::new(build_tls_config(), Deadline::new(mono, 300));
        let t = Instant::now();
        let r = c.connect("127.0.0.1", port, true);
        assert_eq!(r.err(), Some(StreamError::Timeout));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    /// 受け取らないサーバへの大きな送信も期限で切れる（send 側の timeout も縮める）
    #[test]
    fn write_to_a_stalled_reader_is_cut_by_the_deadline() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            // accept して読まずに抱えたまま 20 秒
            let s = l.accept();
            std::thread::sleep(Duration::from_secs(20));
            drop(s);
        });
        let mut c = HostConnector::new(build_tls_config(), Deadline::new(mono, 300));
        let mut st = c.connect("127.0.0.1", port, false).unwrap();
        let t = Instant::now();
        assert_eq!(st.write_all(&vec![b'x'; 64 << 20]).err(), Some(StreamError::Timeout));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    /// 期限を過ぎてからの connect は試みない
    #[test]
    fn connect_after_the_deadline_is_refused() {
        let port = drip_server(b"", Duration::from_millis(20));
        let mut c = HostConnector::new(build_tls_config(), Deadline::new(mono, 0));
        assert_eq!(c.connect("127.0.0.1", port, false).err(), Some(StreamError::Timeout));
    }
}
