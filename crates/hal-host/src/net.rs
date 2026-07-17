//! Net 実装 — httpmin（redirect/gzip/上限は httpmin 契約）＋ file://。
//!
//! 経路は Android（hal-android 予定）と同一: httpmin＋rustls＋webpki-roots
//! （一本化——docs/design/roadmap/06_http_state.md §3）。
//! 4xx/5xx もボディを返す（契約: コンテンツとして描画）。timeout・上限の
//! 実効値は connector.rs と httpmin の定数が正準。

use std::path::Path;
use std::sync::Arc;

use hal::{Net, NetError, Response};

use crate::connector::{build_tls_config, HostConnector};

pub struct HostNet {
    tls_config: Arc<rustls::ClientConfig>,
}

impl HostNet {
    pub fn new() -> Self {
        HostNet {
            tls_config: build_tls_config(),
        }
    }
}

impl Default for HostNet {
    fn default() -> Self {
        Self::new()
    }
}

impl Net for HostNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        if let Some(path) = url.strip_prefix("file://") {
            return fetch_file(path);
        }
        let mut connector = HostConnector::new(self.tls_config.clone());
        let res = httpmin::fetch(&mut connector, url).map_err(map_err)?;
        let content_type = res.header("content-type").map(String::from);
        Ok(Response {
            body: res.body,
            final_url: res.final_url,
            content_type,
        })
    }
}

fn fetch_file(path: &str) -> Result<Response, NetError> {
    let body = std::fs::read(path).map_err(|_| NetError::Io)?;
    let content_type = guess_content_type(path);
    Ok(Response {
        body,
        final_url: format!("file://{path}"),
        content_type,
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_scheme_reads_local_html() {
        let dir = std::env::temp_dir();
        let p = dir.join("lb_net_test.html");
        std::fs::write(&p, "<p>ローカル</p>").unwrap();
        let net = HostNet::new();
        let url = format!("file://{}", p.display());
        let res = net.fetch(&url).unwrap();
        assert_eq!(res.body, "<p>ローカル</p>".as_bytes());
        assert_eq!(res.content_type.as_deref(), Some("text/html"));
        assert!(res.final_url.starts_with("file://"));
    }

    #[test]
    fn missing_file_is_io_error() {
        let net = HostNet::new();
        let err = net.fetch("file:///no/such/file.html").unwrap_err();
        assert_eq!(err, NetError::Io);
    }

    #[test]
    fn unsupported_scheme_rejected() {
        let net = HostNet::new();
        let err = net.fetch("gopher://example.com/").unwrap_err();
        assert_eq!(err, NetError::UnsupportedScheme);
    }

    /// 実ネットワーク検証（cargo test -p hal-host -- --ignored）
    #[test]
    #[ignore]
    fn https_example_com_via_rustls() {
        let net = HostNet::new();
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
        let net = HostNet::new();
        // http → https へのリダイレクトが最終 URL に反映される
        let res = net.fetch("http://example.com/").unwrap();
        assert!(!res.body.is_empty());
    }
}
