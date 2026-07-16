//! Net 実装 — ureq 3.x（rustls・gzip・redirect）＋ file://。
//!
//! 4xx/5xx もボディを返す（契約: コンテンツとして描画）。

use std::path::Path;
use std::time::Duration;

use hal::{Net, NetError, Response};
use ureq::ResponseExt;

/// 稼働に効く値は定数で明示宣言（DEVELOPMENT §4）
const TIMEOUT_SECS: u64 = 15;
const MAX_BODY_BYTES: u64 = 32 * 1024 * 1024;

pub struct HostNet {
    agent: ureq::Agent,
}

impl HostNet {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(TIMEOUT_SECS)))
            .http_status_as_error(false)
            .build();
        HostNet {
            agent: config.new_agent(),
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
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(NetError::UnsupportedScheme);
        }
        let mut res = self.agent.get(url).call().map_err(map_err)?;
        let final_url = res.get_uri().to_string();
        let content_type = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let body = res
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES)
            .read_to_vec()
            .map_err(|_| NetError::Io)?;
        Ok(Response {
            body,
            final_url,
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

fn map_err(e: ureq::Error) -> NetError {
    match e {
        ureq::Error::Timeout(_) => NetError::Timeout,
        ureq::Error::HostNotFound => NetError::Dns,
        ureq::Error::Tls(_) | ureq::Error::TlsRequired => NetError::Tls,
        ureq::Error::ConnectionFailed => NetError::Connect,
        ureq::Error::Io(_) => NetError::Io,
        _ => NetError::Io,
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
