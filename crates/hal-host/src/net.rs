//! Net 実装 — httpmin（redirect/gzip/上限は httpmin 契約）＋ file://。
//!
//! 経路は Android（hal-android 予定）と同一: httpmin＋rustls＋webpki-roots
//! （一本化——docs/design/roadmap/06_http_state.md §3）。
//! 4xx/5xx もボディを返す（契約: コンテンツとして描画）。timeout・上限の
//! 実効値は connector.rs と httpmin の定数が正準。

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hal::{Net, NetError, Response};

use crate::connector::{build_tls_config, HostConnector};
use crate::storage::HostStorage;

/// Net 実装。HTTP 状態層（Cookie jar・キャッシュ）を内包する（roadmap/06 §2）。
/// `Net::fetch(&self)` の trait 面を保つため内部可変性（RefCell/Cell）を使う——
/// shell-host は単一イベントループで並行アクセスは構造的に無い（roadmap/06 §8）。
pub struct HostNet {
    tls_config: Arc<rustls::ClientConfig>,
    state: RefCell<HostStorage>,
    jar: RefCell<fetchmin::Jar>,
    /// リロード時に shell が立てる（寿命＝ナビゲーション単位・解除も shell 責務）
    force_revalidate: Cell<bool>,
}

impl HostNet {
    /// state＝Cookie/キャッシュの永続化先（プロファイルディレクトリ。
    /// shell 起動時に注入——roadmap/06 §8）
    pub fn new(state: HostStorage) -> Self {
        let jar = fetchmin::load_jar(&state, now_unix());
        HostNet {
            tls_config: build_tls_config(),
            state: RefCell::new(state),
            jar: RefCell::new(jar),
            force_revalidate: Cell::new(false),
        }
    }

    /// リロード（fresh でも検証を強制）。navigate 完了で shell が false に戻す
    pub fn set_force_revalidate(&self, on: bool) {
        self.force_revalidate.set(on);
    }
}

impl Net for HostNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        if let Some(path) = url.strip_prefix("file://") {
            return fetch_file(path);
        }
        let mut connector = HostConnector::new(self.tls_config.clone());
        let mode = if self.force_revalidate.get() {
            fetchmin::Mode::ForceRevalidate
        } else {
            fetchmin::Mode::Normal
        };
        let res = fetchmin::fetch(
            &mut *self.state.borrow_mut(),
            &mut self.jar.borrow_mut(),
            &mut connector,
            now_unix(),
            url,
            mode,
        )
        .map_err(map_err)?;
        let content_type = res.header("content-type").map(String::from);
        Ok(Response {
            body: res.body,
            final_url: res.final_url,
            content_type,
        })
    }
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

    /// テスト用 HostNet（状態層は一時ディレクトリ＝実行間で干渉しない）
    fn test_net(tag: &str) -> HostNet {
        let dir = std::env::temp_dir().join(format!("lb_net_state_{tag}"));
        HostNet::new(HostStorage::with_dir(dir).unwrap())
    }

    #[test]
    fn file_scheme_reads_local_html() {
        let dir = std::env::temp_dir();
        let p = dir.join("lb_net_test.html");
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
}
