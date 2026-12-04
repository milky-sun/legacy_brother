//! urlmin を WPT `url/resources/urltestdata.json` で測る（T-17・T-22）。
//!
//! 使い方: `url <urltestdata.json> [-v]`（-v で不一致を全件出す）。
use serde_json::Value;
use std::collections::BTreeMap;
use urlmin::Url;

const IN_SCOPE: [&str; 3] = ["http", "https", "file"];

fn scheme_of(s: &str) -> Option<String> {
    let t = s.trim_matches(|c: char| c <= ' ');
    let i = t.find(':')?;
    let sc = &t[..i];
    let mut b = sc.bytes();
    let ok = b.next().is_some_and(|c| c.is_ascii_alphabetic())
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'-' || c == b'.');
    ok.then(|| sc.to_ascii_lowercase())
}

fn main() {
    let path = std::env::args().nth(1).expect("urltestdata.json");
    let data: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut cnt: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rows: Vec<(String, String)> = Vec::new();
    std::panic::set_hook(Box::new(|_| {}));
    for v in data.iter().filter(|v| v.is_object()) {
        let input = v["input"].as_str().unwrap();
        let base = v["base"].as_str();
        let fail = v.get("failure").and_then(Value::as_bool).unwrap_or(false);
        // --- 範囲の切り方（測る前に固定） ---
        let base_ok = base.map_or(true, |b| scheme_of(b).is_some_and(|s| IN_SCOPE.contains(&s.as_str())));
        let in_ok = scheme_of(input).map_or(true, |s| IN_SCOPE.contains(&s.as_str()));
        let href_ok = fail
            || v["href"].as_str().and_then(scheme_of).is_some_and(|s| IN_SCOPE.contains(&s.as_str()));
        let frag_only = input.trim().starts_with('#');
        if !(base_ok && in_ok && href_ok) || frag_only {
            *cnt.entry("範囲外").or_default() += 1;
            continue;
        }
        let r = std::panic::catch_unwind(|| match base {
            None => Url::parse(input),
            Some(b) => Url::parse(b).and_then(|bu| bu.resolve(input)),
        });
        let key = format!("{input:?} base={base:?}");
        let cat = match (r, fail) {
            (Err(_), _) => "panic",
            (Ok(None), true) => "一致(拒否)",
            (Ok(Some(u)), true) => {
                rows.push(("受理しすぎ".into(), format!("{key} → {u}")));
                "受理しすぎ"
            }
            (Ok(None), false) => {
                rows.push(("拒否しすぎ".into(), format!("{key} 期待 {}", v["href"])));
                "拒否しすぎ"
            }
            (Ok(Some(u)), false) => {
                let href = v["href"].as_str().unwrap();
                let want = href.split('#').next().unwrap();
                let got = u.to_string();
                if got == want {
                    "一致"
                } else {
                    let host_ne = u.host != v["hostname"].as_str().unwrap_or("");
                    let port_want = v["port"].as_str().unwrap_or("");
                    let port_got = u.port.map(|p| p.to_string()).unwrap_or_default();
                    let c = if host_ne { "不一致:host" } else if port_got != port_want { "不一致:port" } else { "不一致:path/query" };
                    rows.push((c.into(), format!("{key}\n      期待 {want}\n      実際 {got} (host={:?})", u.host)));
                    c
                }
            }
        };
        *cnt.entry(cat).or_default() += 1;
    }
    let verbose = std::env::args().any(|a| a == "-v");
    let total: usize = cnt.values().sum();
    println!("全件 {total}");
    for (k, n) in &cnt { println!("  {k}: {n}"); }
    let g = |k: &str| cnt.get(k).copied().unwrap_or(0);
    println!("SCORE url_ok={} url_panic={}", g("一致") + g("一致(拒否)"), g("panic"));
    if verbose {
        rows.sort();
        for (c, r) in rows { println!("[{c}] {r}"); }
    }
}
