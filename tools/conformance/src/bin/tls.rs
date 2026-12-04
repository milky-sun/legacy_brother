//! hal-host の Net で badssl.com の正例・負例へ繋ぐ（T-21）。
//!
//! 使い方: `tls [サブドメイン…]`。badssl.com は遅延・自身の証明書の不備があるので下限は設けない
//! （タイムアウトだけ 2 回まで再試行。正例の sha384/sha512 は 2026-12 時点で curl でも失敗する）。
use hal::Net;
use hal_host::{HostNet, HostStorage};
fn main() {
    let dir = std::env::temp_dir().join(format!("tlsconf.{}", std::process::id()));
    let net = HostNet::new(HostStorage::with_dir(dir.clone()).unwrap());
    let only: Vec<String> = std::env::args().skip(1).collect();
    let bad = [
        "expired", "wrong.host", "self-signed", "untrusted-root", "revoked", "no-common-name",
        "no-subject", "incomplete-chain", "sha1-intermediate", "rc4", "rc4-md5", "dh480", "dh512",
        "dh1024", "null", "3des", "superfish", "edellroot", "dsdtestprovider", "preact-cli",
        "webpack-dev-server", "captive-portal", "mitm-software", "tls-v1-0:1010", "tls-v1-1:1011",
    ];
    let good = ["", "sha256", "sha384", "sha512", "rsa2048", "rsa4096", "ecc256", "ecc384", "tls-v1-2:1012", "mozilla-modern", "mozilla-intermediate"];
    for (kind, list) in [("負例", &bad[..]), ("正例", &good[..])] {
        for h in list.iter().filter(|h| only.is_empty() || only.iter().any(|o| o == *h)) {
            let (sub, port) = h.split_once(':').unwrap_or((h, ""));
            let host = if sub.is_empty() { "badssl.com".to_string() } else { format!("{sub}.badssl.com") };
            let url = if port.is_empty() { format!("https://{host}/") } else { format!("https://{host}:{port}/") };
            let t0 = std::time::Instant::now();
            let mut r = net.fetch(&url);
            for _ in 0..2 {
                if !matches!(r, Err(hal::NetError::Timeout)) { break; }
                r = net.fetch(&url);
            }
            let ms = t0.elapsed().as_millis();
            let got = match &r { Ok(res) => format!("接続 body={}B", res.body.len()), Err(e) => format!("拒否 {e:?}") };
            println!("{kind}\t{url}\t{got}\t{ms}ms");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}
