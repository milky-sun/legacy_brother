//! fetchmin の Cookie jar を http-state の parser テスト（`tests/data/parser.json`）で測る（T-19）。
//!
//! 使い方: `cookies <parser.json> [-v]`（-v で不一致を全件出す）。
//!
//! http-state のテストサーバは `http://home.example.org:8888/cookie-parser?<名前>` で
//! `Set-Cookie`（`received`）を返し、`/cookie-parser-result?<名前>`（または `sent-to`）へ
//! redirect して、そこで UA が送った Cookie を `sent` と比べる。ここではサーバを立てず、
//! 同じ 2 つの URL で `Jar::store_from` と `CookieJar::cookie_header` を直接呼ぶ。
//!
//! --- 範囲の切り方（測る前に固定） ---
//! - `DISABLED_` で始まるテストは範囲外（http-state 自身が無効にしているもの）。
//! - `OPTIONAL_` で始まるテストは数えるが、下限には入れない（RFC 6265 が UA に任せている所）。
//! - 現在時刻は 2010-01-01（テストが書かれた頃）。`Expires=... 2019` を「未来」として書いた
//!   テストがあるため（今の時刻で測ると期待と食い違う）。
use fetchmin::Jar;
use httpmin::CookieJar;
use serde_json::Value;
use std::collections::BTreeMap;
use urlmin::Url;

/// 2010-01-01T00:00:00Z
const NOW: u64 = 1_262_304_000;

/// UA が送った Cookie ヘッダを (name, value) の列に分ける。`=` の無い片は name 空。
fn split_cookie_header(h: &str) -> Vec<(String, String)> {
    h.split("; ")
        .filter(|s| !s.is_empty())
        .map(|s| match s.split_once('=') {
            Some((n, v)) => (n.to_string(), v.to_string()),
            None => (String::new(), s.to_string()),
        })
        .collect()
}

fn main() {
    let path = std::env::args().nth(1).expect("parser.json");
    let verbose = std::env::args().any(|a| a == "-v");
    let data: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut cnt: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rows: Vec<String> = Vec::new();
    std::panic::set_hook(Box::new(|_| {}));
    for t in &data {
        let name = t["test"].as_str().unwrap();
        if name.starts_with("DISABLED_") {
            *cnt.entry("範囲外").or_default() += 1;
            continue;
        }
        let optional = name.starts_with("OPTIONAL_");
        let set_url = Url::parse(&format!("http://home.example.org:8888/cookie-parser?{name}")).unwrap();
        let sent_to = t
            .get("sent-to")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("/cookie-parser-result?{name}"));
        let want: Vec<(String, String)> = t["sent"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["name"].as_str().unwrap().to_string(), c["value"].as_str().unwrap().to_string()))
            .collect();
        let received: Vec<String> =
            t["received"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let r = std::panic::catch_unwind(|| {
            let mut jar = Jar::new();
            jar.set_now(NOW);
            for sc in &received {
                jar.store_from(&set_url, sc);
            }
            let to = set_url.resolve(&sent_to)?;
            Some(jar.cookie_header(&to).map(|h| split_cookie_header(&h)).unwrap_or_default())
        });
        let (ok_key, ng_key) = if optional { ("optional 一致", "optional 不一致") } else { ("一致", "不一致") };
        match r {
            Err(_) => {
                *cnt.entry("panic").or_default() += 1;
                rows.push(format!("panic {name}"));
            }
            Ok(None) => {
                *cnt.entry(ng_key).or_default() += 1;
                rows.push(format!("{name}: sent-to {sent_to:?} を解決できない"));
            }
            Ok(Some(got)) if got == want => *cnt.entry(ok_key).or_default() += 1,
            Ok(Some(got)) => {
                *cnt.entry(ng_key).or_default() += 1;
                rows.push(format!("{name}: received {received:?} → 送った {got:?}・期待 {want:?}"));
            }
        }
    }
    for (k, v) in &cnt {
        println!("  {k}: {v}");
    }
    let shown = if verbose { rows.len() } else { rows.len().min(20) };
    for r in &rows[..shown] {
        println!("    {r}");
    }
    if shown < rows.len() {
        println!("    …ほか {} 件（-v で全件）", rows.len() - shown);
    }
    let g = |k: &str| cnt.get(k).copied().unwrap_or(0);
    println!(
        "SCORE cookie_ok={} cookie_total={} cookie_optional_ok={} cookie_panic={}",
        g("一致"),
        g("一致") + g("不一致"),
        g("optional 一致"),
        g("panic")
    );
}
