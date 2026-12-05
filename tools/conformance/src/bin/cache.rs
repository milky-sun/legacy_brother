//! fetchmin の HTTP キャッシュを httpwg の cache-tests で測る（T-19）。
//!
//! 使い方: `cache <cache-tests.json> [-v]`。JSON は cache-tests の `tests/index.mjs` を
//! `export_cache_tests.mjs` で書き出したもの（テスト定義は JS なので node で JSON にする）。
//!
//! cache-tests は「テストサーバ（`test-engine/server/handle-test.mjs`）が要求ごとの設定どおりに
//! 応答し、クライアント（`test-engine/client/test.mjs`）が応答とサーバの受信記録を突き合わせる」
//! 形式。ここではサーバを [`SimServer`]（`httpmin::Connector` の実装）として同じ規則で再現し、
//! 時刻は模擬（`pause_after` で 3 秒進める）にして、fetchmin の `fetch` をクライアントとして回す。
//! 結果の種類（pass・fail・setup_fail・dependency_fail・check の yes/no）と依存の扱いは
//! `test-engine/lib/results.mjs` に合わせる。
//!
//! --- 範囲の切り方（測る前に固定） ---
//! fetchmin はブラウザのキャッシュで、呼び手が出せるのは「URL の GET」だけ。∴ 次は範囲外:
//! - `browser_skip`・`cdn_only` のテスト（ブラウザの対象外）
//! - 要求が GET 以外・要求ヘッダ・要求 body・`cache`/`mode`/`credentials`/`redirect` の指定・
//!   `magic_ims`・切断（`disconnect`）・1xx 応答を含むテスト（fetchmin の API で出せない）
//! - `expected_response_headers`・`expected_response_headers_missing` を含むテスト（fetchmin は
//!   保存エントリに Content-Type と検証子しか持たない設計＝architecture/02 §5.6。ヘッダの保持と
//!   更新は測らない）
//! - 同じ理由で、304 でマージした応答に対する「サーバが付けたヘッダが届いたか」の照合は飛ばす
//!   （ネットから来た 200 などの応答では照合する）
use fetchmin::{Jar, Mode, StateStore};
use httpmin::{Connector, Stream, StreamError};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// 模擬時刻の起点（2026-01-01T00:00:00Z・ms）。
const START_MS: u64 = 1_767_225_600_000;
/// `pause_after` の待ち（client/utils.mjs の `pauseSeconds`）。
const PAUSE_MS: u64 = 3_000;

// ---- 範囲 ----

const OUT_KEYS: [&str; 11] = [
    "request_method",
    "request_headers",
    "request_body",
    "cache",
    "mode",
    "credentials",
    "redirect",
    "magic_ims",
    "disconnect",
    "interim_responses",
    "expected_interim_responses",
];

fn out_of_scope(t: &Value) -> Option<String> {
    if t["browser_skip"] == Value::Bool(true) {
        return Some("browser_skip".into());
    }
    if t["cdn_only"] == Value::Bool(true) {
        return Some("cdn_only".into());
    }
    for r in t["requests"].as_array().unwrap() {
        for k in OUT_KEYS {
            if r.get(k).is_some() {
                return Some(format!("要求に {k}"));
            }
        }
        for k in ["expected_response_headers", "expected_response_headers_missing"] {
            if r.get(k).is_some() {
                return Some("応答ヘッダの照合".into());
            }
        }
    }
    None
}

// ---- 日付（header-fixup.mjs の httpDate） ----

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn http_date(now_ms: u64, delta_s: i64, rfc850: bool) -> String {
    const DAY: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const DAYL: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let secs = (now_ms / 1000) as i64 + delta_s;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    let wd = days.rem_euclid(7) as usize;
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    if rfc850 {
        format!("{}, {d:02}-{}-{:02} {hh:02}:{mm:02}:{ss:02} GMT", DAYL[wd], MON[m as usize - 1], y.rem_euclid(100))
    } else {
        format!("{}, {d:02} {} {y} {hh:02}:{mm:02}:{ss:02} GMT", DAY[wd], MON[m as usize - 1])
    }
}

const DATE_HEADERS: [&str; 5] = ["date", "expires", "last-modified", "if-modified-since", "if-unmodified-since"];

// ---- 模擬サーバ（handle-test.mjs） ----

/// サーバが受けた要求 1 件の記録（client の checkServerRequests が読む）。
struct Seen {
    request_num: usize,
    headers: HashMap<String, String>,
    /// 照合対象の応答ヘッダ（設定の 3 要素目が false でないもの）。
    saved: Vec<(String, String)>,
    status: u16,
}

struct SimServer {
    uuid: String,
    configs: Vec<Value>,
    /// 応答したときに確定させた（日付を文字列にした）応答ヘッダ。次の要求の 304 判定が使う。
    fixed: Vec<Option<Vec<(String, String)>>>,
    seen: Vec<Seen>,
    now_ms: u64,
    /// クライアントが今送っている要求の番号（実サーバは `Req-Num` ヘッダで受け取る）。
    cur_req: usize,
}

/// 設定の応答ヘッダを生のまま（日付の数値も文字列化して）並べる。
fn raw_headers(cfg: &Value) -> Vec<(String, String)> {
    cfg.get("response_headers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    let h = h.as_array()?;
                    let v = match &h[1] {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    Some((h[0].as_str()?.to_string(), v))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn header_of<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

impl SimServer {
    fn respond(&mut self, req: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(req);
        let mut lines = text.split("\r\n");
        let path = lines.next().unwrap_or("").split(' ').nth(1).unwrap_or("/").to_string();
        let mut reqh = HashMap::new();
        for l in lines.take_while(|l| !l.is_empty()) {
            if let Some((n, v)) = l.split_once(':') {
                reqh.insert(n.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let idx = self.cur_req - 1;
        let cfg = self.configs[idx].clone();
        if let Some(p) = cfg.get("response_pause").and_then(Value::as_f64) {
            self.now_ms += (p * 1000.0) as u64;
        }
        let now = self.now_ms;
        let srv_num = self.seen.len() + 1;

        let (mut status, mut reason) = match cfg.get("response_status").and_then(Value::as_array) {
            Some(a) => (a[0].as_u64().unwrap() as u16, a[1].as_str().unwrap_or("").to_string()),
            None => (200, "OK".to_string()),
        };
        if cfg["expected_type"].as_str().is_some_and(|t| t.ends_with("validated")) {
            // 前の要求の応答ヘッダ。前の要求がキャッシュから返ってサーバへ来ていなければ設定の
            // 生の値（実サーバも設定オブジェクトを見る＝日付は応答したときにだけ文字列になる）。
            let prev = if idx == 0 {
                Vec::new()
            } else {
                self.fixed[idx - 1].clone().unwrap_or_else(|| raw_headers(&self.configs[idx - 1]))
            };
            let mut hit = false;
            if let Some(lm) = header_of(&prev, "last-modified") {
                hit |= reqh.get("if-modified-since").map(String::as_str) == Some(lm);
            }
            if let Some(et) = header_of(&prev, "etag") {
                hit |= reqh.get("if-none-match").map(String::as_str) == Some(et);
            }
            (status, reason) = if hit { (304, "Not Modified".into()) } else { (999, "304 Not Generated".into()) };
        }

        let mut out: Vec<(String, String)> = vec![
            ("Server-Base-Url".into(), path.clone()),
            ("Server-Request-Count".into(), srv_num.to_string()),
            ("Client-Request-Count".into(), self.cur_req.to_string()),
            ("Server-Now".into(), now.to_string()),
        ];
        let rfc850: Vec<String> = cfg
            .get("rfc850date")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_ascii_lowercase)).collect())
            .unwrap_or_default();
        let magic = cfg["magic_locations"] == Value::Bool(true);
        let mut saved = Vec::new();
        let mut fixed = Vec::new();
        for h in cfg.get("response_headers").and_then(Value::as_array).cloned().unwrap_or_default() {
            let a = h.as_array().unwrap();
            let name = a[0].as_str().unwrap().to_string();
            let lname = name.to_ascii_lowercase();
            let mut value = match &a[1] {
                Value::Number(n) if DATE_HEADERS.contains(&lname.as_str()) && n.is_i64() => {
                    http_date(now, n.as_i64().unwrap(), rfc850.contains(&lname))
                }
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if magic && (lname == "location" || lname == "content-location") {
                value = if value.is_empty() { path.clone() } else { format!("{path}/{value}") };
            }
            if a.len() < 3 || a[2] == Value::Bool(true) {
                saved.push((name.clone(), value.clone()));
            }
            fixed.push((name.clone(), value.clone()));
            out.push((name, value));
        }
        self.fixed[idx] = Some(fixed);
        if header_of(&out, "content-type").is_none() {
            out.push(("Content-Type".into(), "text/plain".into()));
        }
        self.seen.push(Seen { request_num: self.cur_req, headers: reqh, saved, status });
        let nums: Vec<String> = self.seen.iter().map(|s| s.request_num.to_string()).collect();
        out.push(("Request-Numbers".into(), nums.join(" ")));
        if header_of(&out, "date").is_none() {
            out.push(("Date".into(), http_date(now, 0, false)));
        }
        let body: Vec<u8> = if status == 204 || status == 304 {
            Vec::new()
        } else {
            cfg.get("response_body").and_then(Value::as_str).unwrap_or(&self.uuid).as_bytes().to_vec()
        };
        let mut resp = format!("HTTP/1.1 {status} {reason}\r\n");
        for (n, v) in &out {
            resp.push_str(&format!("{n}: {v}\r\n"));
        }
        if status != 204 && status != 304 {
            resp.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        resp.push_str("Connection: close\r\n\r\n");
        let mut bytes = resp.into_bytes();
        bytes.extend_from_slice(&body);
        bytes
    }
}

struct SimStream {
    server: Rc<RefCell<SimServer>>,
    written: Vec<u8>,
    out: Option<Vec<u8>>,
    pos: usize,
}

impl Stream for SimStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        if self.out.is_none() {
            self.out = Some(self.server.borrow_mut().respond(&self.written));
        }
        let out = self.out.as_ref().unwrap();
        let n = (out.len() - self.pos).min(buf.len());
        buf[..n].copy_from_slice(&out[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.written.extend_from_slice(data);
        Ok(())
    }
}

struct SimConnector(Rc<RefCell<SimServer>>);

impl Connector for SimConnector {
    fn connect(&mut self, _h: &str, _p: u16, _tls: bool) -> Result<Box<dyn Stream>, StreamError> {
        Ok(Box::new(SimStream { server: self.0.clone(), written: Vec::new(), out: None, pos: 0 }))
    }
}

#[derive(Default)]
struct MemStore(HashMap<String, Vec<u8>>);

impl StateStore for MemStore {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.0.get(key).cloned()
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        self.0.insert(key.to_string(), value.to_vec());
    }
    fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
}

// ---- クライアント（client/test.mjs） ----

/// 失敗。`setup` は setup の段の失敗（results.mjs の setup_fail）。
struct Fail {
    setup: bool,
    msg: String,
}

fn setup_check(r: &Value, member: &str) -> bool {
    r["setup"] == Value::Bool(true)
        || r.get("setup_tests").and_then(Value::as_array).is_some_and(|a| a.iter().any(|v| v == member))
}

fn check(setup: bool, ok: bool, msg: impl FnOnce() -> String) -> Result<(), Fail> {
    if ok {
        Ok(())
    } else {
        Err(Fail { setup, msg: msg() })
    }
}

fn run_test(tidx: usize, t: &Value) -> Result<(), Fail> {
    let uuid = format!("t{tidx}");
    let reqs = t["requests"].as_array().unwrap().clone();
    let server = Rc::new(RefCell::new(SimServer {
        uuid: uuid.clone(),
        configs: reqs.clone(),
        fixed: vec![None; reqs.len()],
        seen: Vec::new(),
        now_ms: START_MS,
        cur_req: 0,
    }));
    let mut conn = SimConnector(server.clone());
    let mut store = MemStore::default();
    let mut jar = Jar::new();
    for (i, r) in reqs.iter().enumerate() {
        let n = i + 1;
        let mut url = format!("http://localhost:8000/test/{uuid}");
        if let Some(f) = r.get("filename").and_then(Value::as_str) {
            url.push_str(&format!("/{f}"));
        }
        if let Some(q) = r.get("query_arg").and_then(Value::as_str) {
            url.push_str(&format!("?{q}"));
        }
        let before = {
            let mut s = server.borrow_mut();
            s.cur_req = n;
            s.seen.len()
        };
        let now_s = server.borrow().now_ms / 1000;
        let res = fetchmin::fetch(&mut store, &mut jar, &mut conn, now_s, &url, Mode::Normal, None, None)
            .map_err(|e| Fail { setup: false, msg: format!("要求 {n} が失敗: {e:?}") })?;
        let s = server.borrow();
        let served = s.seen.len() > before;
        let seen = if served { s.seen.last() } else { None };
        let type_setup = setup_check(r, "expected_type");
        // 応答の種類（cached / not_cached / *_validated）
        match r["expected_type"].as_str() {
            Some("cached") => check(type_setup, !served, || format!("応答 {n} がキャッシュから来ない"))?,
            Some("not_cached") => check(type_setup, served, || format!("応答 {n} がキャッシュから来た"))?,
            Some(v @ ("etag_validated" | "lm_validated")) => {
                let h = if v == "etag_validated" { "if-none-match" } else { "if-modified-since" };
                check(type_setup, served, || format!("要求 {n} がサーバへ出ていない"))?;
                check(type_setup, seen.unwrap().headers.contains_key(h), || format!("要求 {n} に {h} が無い"))?;
            }
            _ => {}
        }
        // status
        if let Some(es) = r.get("expected_status") {
            if let Some(es) = es.as_u64() {
                check(setup_check(r, "expected_status"), res.status as u64 == es, || {
                    format!("応答 {n} の status が {}・期待 {es}", res.status)
                })?;
            }
        } else if let Some(rs) = r.get("response_status").and_then(Value::as_array) {
            let want = rs[0].as_u64().unwrap();
            check(true, res.status as u64 == want, || format!("応答 {n} の status が {}・期待 {want}", res.status))?;
        } else if res.status == 999 {
            check(type_setup, false, || format!("要求 {n} は条件付きであるべきだった"))?;
        } else {
            check(true, res.status == 200, || format!("応答 {n} の status が {}・期待 200", res.status))?;
        }
        // body
        let body = String::from_utf8_lossy(&res.body).to_string();
        if r["check_body"] == Value::Bool(false) {
        } else if let Some(et) = r.get("expected_response_text") {
            if let Some(et) = et.as_str() {
                check(setup_check(r, "expected_response_text"), body == et, || {
                    format!("応答 {n} の body が {body:?}・期待 {et:?}")
                })?;
            }
        } else if let Some(rb) = r.get("response_body").and_then(Value::as_str) {
            check(true, body == rb, || format!("応答 {n} の body が {body:?}・期待 {rb:?}"))?;
        } else if res.status != 204 && res.status != 304 {
            check(true, body == uuid, || format!("応答 {n} の body が {body:?}・期待 {uuid:?}"))?;
        }
        // サーバが受けた要求の照合（checkServerRequests）
        if let Some(sv) = seen {
            for (key, present) in [("expected_request_headers", true), ("expected_request_headers_missing", false)] {
                let Some(list) = r.get(key).and_then(Value::as_array) else { continue };
                let st = setup_check(r, key);
                for h in list {
                    match h {
                        Value::String(name) => {
                            let has = sv.headers.contains_key(&name.to_ascii_lowercase());
                            check(st, has == present, || format!("要求 {n} の {name} の有無が期待と違う"))?;
                        }
                        Value::Array(a) => {
                            let name = a[0].as_str().unwrap().to_ascii_lowercase();
                            let want = a[1].as_str().unwrap_or("");
                            let got = sv.headers.get(&name).map(String::as_str);
                            check(st, (got == Some(want)) == present, || {
                                format!("要求 {n} の {name} が {got:?}・期待 {want:?}（{key}）")
                            })?;
                        }
                        _ => {}
                    }
                }
            }
            if sv.status != 304 {
                for (name, want) in &sv.saved {
                    let ln = name.to_ascii_lowercase();
                    if ln == "date" || ln == "set-cookie" {
                        continue;
                    }
                    let got: Vec<&str> =
                        res.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
                    let got = got.join(", ");
                    let want_joined: String = sv
                        .saved
                        .iter()
                        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                        .map(|(_, v)| v.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = want;
                    check(true, got == want_joined, || format!("応答 {n} の {name} が {got:?}・期待 {want_joined:?}"))?;
                }
            }
        }
        drop(s);
        if r["pause_after"] == Value::Bool(true) {
            server.borrow_mut().now_ms += PAUSE_MS;
        }
    }
    Ok(())
}

// ---- 集計（lib/results.mjs） ----

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Required,
    Optimal,
    Check,
}

#[derive(Clone)]
enum Raw {
    Out(String),
    Pass,
    Setup(String),
    Fail(String),
    Panic,
}

fn main() {
    let path = std::env::args().nth(1).expect("cache-tests.json");
    let verbose = std::env::args().any(|a| a == "-v");
    let suites: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    std::panic::set_hook(Box::new(|_| {}));
    let mut tests: Vec<(String, Value)> = Vec::new();
    for s in &suites {
        for t in s["tests"].as_array().unwrap() {
            tests.push((s["id"].as_str().unwrap().to_string(), t.clone()));
        }
    }
    let mut raw: HashMap<String, Raw> = HashMap::new();
    for (i, (_, t)) in tests.iter().enumerate() {
        let id = t["id"].as_str().unwrap().to_string();
        let r = match out_of_scope(t) {
            Some(why) => Raw::Out(why),
            None => match std::panic::catch_unwind(|| run_test(i, t)) {
                Err(_) => Raw::Panic,
                Ok(Ok(())) => Raw::Pass,
                Ok(Err(f)) if f.setup => Raw::Setup(f.msg),
                Ok(Err(f)) => Raw::Fail(f.msg),
            },
        };
        raw.insert(id, r);
    }
    let by_id: HashMap<String, &Value> = tests.iter().map(|(_, t)| (t["id"].as_str().unwrap().to_string(), t)).collect();
    // 依存: 依存先が pass（check なら yes）でなければ dependency_fail（範囲外の依存先も pass でない）
    fn passed(id: &str, raw: &HashMap<String, Raw>, by_id: &HashMap<String, &Value>, depth: usize) -> bool {
        if depth > 20 || !matches!(raw.get(id), Some(Raw::Pass)) {
            return false;
        }
        deps_ok(id, raw, by_id, depth)
    }
    fn deps_ok(id: &str, raw: &HashMap<String, Raw>, by_id: &HashMap<String, &Value>, depth: usize) -> bool {
        by_id[id]
            .get("depends_on")
            .and_then(Value::as_array)
            .map_or(true, |d| d.iter().all(|x| passed(x.as_str().unwrap(), raw, by_id, depth + 1)))
    }
    let mut cnt: BTreeMap<(Kind, &str), usize> = BTreeMap::new();
    let mut out_why: BTreeMap<String, usize> = BTreeMap::new();
    let mut rows: Vec<String> = Vec::new();
    for (suite, t) in &tests {
        let id = t["id"].as_str().unwrap();
        let kind = match t["kind"].as_str() {
            Some("optimal") => Kind::Optimal,
            Some("check") => Kind::Check,
            _ => Kind::Required,
        };
        let r = &raw[id];
        let label = match r {
            Raw::Out(why) => {
                *out_why.entry(why.clone()).or_default() += 1;
                "範囲外"
            }
            Raw::Panic => "panic",
            _ if !deps_ok(id, &raw, &by_id, 0) => {
                let deps: Vec<&str> = t["depends_on"]
                    .as_array()
                    .map(|d| d.iter().filter_map(Value::as_str).filter(|x| !passed(x, &raw, &by_id, 0)).collect())
                    .unwrap_or_default();
                rows.push(format!("[依存] {suite}/{id}: 依存先 {deps:?} が合格でない"));
                "依存先が不合格"
            }
            Raw::Pass => "合格",
            Raw::Setup(m) => {
                rows.push(format!("[setup] {suite}/{id}: {m}"));
                "setup 失敗"
            }
            Raw::Fail(m) => {
                rows.push(format!("[{kind:?}] {suite}/{id}: {m}"));
                "不合格"
            }
        };
        *cnt.entry((kind, label)).or_default() += 1;
    }
    for ((k, l), v) in &cnt {
        println!("  {k:?} {l}: {v}");
    }
    println!("  範囲外の内訳:");
    for (k, v) in &out_why {
        println!("    {k}: {v}");
    }
    let shown = if verbose { rows.len() } else { rows.len().min(30) };
    for r in &rows[..shown] {
        println!("    {r}");
    }
    if shown < rows.len() {
        println!("    …ほか {} 件（-v で全件）", rows.len() - shown);
    }
    let g = |k: Kind, l: &str| cnt.get(&(k, l)).copied().unwrap_or(0);
    let total = |k: Kind| ["合格", "不合格", "setup 失敗", "依存先が不合格", "panic"].iter().map(|l| g(k, l)).sum::<usize>();
    let panic = g(Kind::Required, "panic") + g(Kind::Optimal, "panic") + g(Kind::Check, "panic");
    println!(
        "SCORE cache_req_ok={} cache_req_total={} cache_opt_ok={} cache_opt_total={} cache_check_yes={} cache_check_total={} cache_panic={panic}",
        g(Kind::Required, "合格"),
        total(Kind::Required),
        g(Kind::Optimal, "合格"),
        total(Kind::Optimal),
        g(Kind::Check, "合格"),
        total(Kind::Check),
    );
}
