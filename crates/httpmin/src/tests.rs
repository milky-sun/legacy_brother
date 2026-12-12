//! httpmin 単体テスト（モック Stream・roadmap/02 §検証計画 1 の全項目）。

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

// ---- モック ----

struct MockStream {
    input: Vec<u8>,
    pos: usize,
    /// 1 回の read で返す最大バイト数（分割受信の再現）
    read_size: usize,
    written: Rc<RefCell<Vec<u8>>>,
}

impl Stream for MockStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        if self.pos >= self.input.len() {
            return Ok(0); // EOF
        }
        let n = (self.input.len() - self.pos)
            .min(self.read_size)
            .min(buf.len());
        buf[..n].copy_from_slice(&self.input[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.written.borrow_mut().extend_from_slice(data);
        Ok(())
    }
}

struct MockConnector {
    /// connect のたびに先頭から払い出す応答バイト列
    responses: VecDeque<Vec<u8>>,
    read_size: usize,
    /// 記録: (host, port, tls)
    connects: Vec<(String, u16, bool)>,
    /// 記録: 各接続で書かれたリクエスト
    requests: Vec<Rc<RefCell<Vec<u8>>>>,
}

impl MockConnector {
    fn new(responses: Vec<Vec<u8>>) -> Self {
        MockConnector {
            responses: responses.into(),
            read_size: 4096,
            connects: Vec::new(),
            requests: Vec::new(),
        }
    }
    fn request_text(&self, i: usize) -> String {
        String::from_utf8(self.requests[i].borrow().clone()).unwrap()
    }
}

impl Connector for MockConnector {
    fn connect(
        &mut self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        self.connects.push((String::from(host), port, tls));
        let input = self.responses.pop_front().ok_or(StreamError::Connect)?;
        let written = Rc::new(RefCell::new(Vec::new()));
        self.requests.push(written.clone());
        Ok(Box::new(MockStream {
            input,
            pos: 0,
            read_size: self.read_size,
            written,
        }))
    }
}

fn resp(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

/// gzip コンテナを組む（flg で optional フィールドを付ける）
fn gzip_wrap(raw: &[u8], flg: u8) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, flg, 0, 0, 0, 0, 0, 0xff];
    if flg & 0x04 != 0 {
        out.extend_from_slice(&3u16.to_le_bytes()); // FEXTRA len=3
        out.extend_from_slice(b"ext");
    }
    if flg & 0x08 != 0 {
        out.extend_from_slice(b"name.txt\0"); // FNAME
    }
    if flg & 0x10 != 0 {
        out.extend_from_slice(b"comment\0"); // FCOMMENT
    }
    if flg & 0x02 != 0 {
        out.extend_from_slice(&[0xab, 0xcd]); // FHCRC（検証しない契約なので値は任意）
    }
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(raw, 6));
    out.extend_from_slice(&[0u8; 8]); // CRC32+ISIZE（読み捨て契約なのでゼロ）
    out
}

fn gzip_response(raw: &[u8], flg: u8) -> Vec<u8> {
    let gz = gzip_wrap(raw, flg);
    let mut r = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        gz.len()
    )
    .into_bytes();
    r.extend_from_slice(&gz);
    r
}

// ---- framing ----

#[test]
fn content_length_basic() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\nhello",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"hello");
    assert_eq!(r.final_url, "http://example.com/");
    // 大小無視のヘッダ取り出し
    assert_eq!(r.header("content-TYPE"), Some("text/html"));
    assert_eq!(c.connects[0], ("example.com".into(), 80, false));
}

#[test]
fn request_line_and_host_header() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    )]);
    fetch(&mut c, "https://Example.com:8443/a/b?x=1#frag").unwrap();
    let req = c.request_text(0);
    assert!(req.starts_with("GET /a/b?x=1 HTTP/1.1\r\n"), "{req}");
    assert!(req.contains("Host: example.com:8443\r\n"), "{req}");
    assert!(req.contains("Connection: close\r\n"));
    assert!(req.contains("Accept-Encoding: gzip\r\n"));
    assert_eq!(c.connects[0], ("example.com".into(), 8443, true));
}

#[test]
fn default_port_host_has_no_port() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
    )]);
    fetch(&mut c, "https://example.com/").unwrap();
    assert!(c.request_text(0).contains("Host: example.com\r\n"));
    assert_eq!(c.connects[0].1, 443);
}

#[test]
fn chunked_with_trailer() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
         5\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: 1\r\n\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.body, b"hello world");
}

#[test]
fn chunked_partial_reads() {
    // 3 byte ずつの分割受信でもサイズ行の Partial 再試行で通る
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
         5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
    )]);
    c.read_size = 3;
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.body, b"hello world");
}

#[test]
fn chunked_wins_over_content_length() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 999\r\nTransfer-Encoding: chunked\r\n\r\n\
         2\r\nok\r\n0\r\n\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.body, b"ok");
}

#[test]
fn eof_terminated_body() {
    // HTTP/1.0 と、CL/chunked 無しの 1.1 の両方が EOF 終端
    for head in ["HTTP/1.0 200 OK", "HTTP/1.1 200 OK"] {
        let mut c = MockConnector::new(vec![resp(&format!("{head}\r\n\r\nstreamed"))]);
        let r = fetch(&mut c, "http://example.com/").unwrap();
        assert_eq!(r.body, b"streamed", "{head}");
    }
}

#[test]
fn content_length_truncation_is_io() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello",
    )]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn mid_header_eof_is_io() {
    let mut c = MockConnector::new(vec![resp("HTTP/1.1 200 OK\r\nContent-")]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

// ---- 中間応答・no-body ----

#[test]
fn interim_103_is_skipped() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 103 Early Hints\r\nLink: </s.css>; rel=preload\r\n\r\n\
         HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"ok");
}

#[test]
fn endless_1xx_is_io() {
    let mut s = String::new();
    for _ in 0..12 {
        s.push_str("HTTP/1.1 100 Continue\r\n\r\n");
    }
    let mut c = MockConnector::new(vec![resp(&s)]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn no_body_304_ignores_content_length() {
    // 実サーバの 304 は元 entity の CL を付けたまま返す——body を待たない
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 304 Not Modified\r\nContent-Length: 12345\r\n\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 304);
    assert!(r.body.is_empty());
}

// ---- 圧縮 ----

#[test]
fn gzip_plain_and_optional_fields() {
    // FLG=0 と、FEXTRA+FNAME+FCOMMENT+FHCRC 全部載せの両方
    for flg in [0u8, 0x02 | 0x04 | 0x08 | 0x10] {
        let mut c = MockConnector::new(vec![gzip_response(b"hello gzip", flg)]);
        let r = fetch(&mut c, "http://example.com/").unwrap();
        assert_eq!(r.body, b"hello gzip", "flg={flg:#x}");
    }
}

#[test]
fn gzip_bomb_is_limited() {
    // 伸長後 32MiB 超 → Io（wire は小さくても切る）
    let raw = vec![0u8; MAX_BODY_BYTES + 1];
    let mut c = MockConnector::new(vec![gzip_response(&raw, 0)]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn broken_gzip_is_io() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 3\r\n\r\nabc",
    )]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn unknown_content_encoding_is_io() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: 2\r\n\r\nxx",
    )]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn identity_encoding_passes_through() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Length: 2\r\n\r\nok",
    )]);
    assert_eq!(fetch(&mut c, "http://example.com/").unwrap().body, b"ok");
}

// ---- リダイレクト ----

#[test]
fn redirect_relative_location_and_final_url() {
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: /next?p=1\r\nContent-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone"),
    ]);
    let r = fetch(&mut c, "https://example.com/start").unwrap();
    assert_eq!(r.body, b"done");
    assert_eq!(r.final_url, "https://example.com/next?p=1");
    assert_eq!(c.connects.len(), 2);
    assert!(c.request_text(1).starts_with("GET /next?p=1 "));
}

#[test]
fn redirect_cross_host_and_scheme() {
    // https → http 跨ぎ・絶対 URL の Location
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 301 Moved\r\nLocation: http://other.jp/x\r\nContent-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let r = fetch(&mut c, "https://example.com/").unwrap();
    assert_eq!(c.connects[1], ("other.jp".into(), 80, false));
    assert_eq!(r.final_url, "http://other.jp/x");
}

#[test]
fn redirect_limit_is_io() {
    let loops = (0..12)
        .map(|_| resp("HTTP/1.1 301 Moved\r\nLocation: /again\r\nContent-Length: 0\r\n\r\n"))
        .collect();
    let mut c = MockConnector::new(loops);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn redirect_without_location_returns_response() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 301 Moved\r\nContent-Length: 4\r\n\r\nbody",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 301);
    assert_eq!(r.body, b"body");
}

#[test]
fn redirect_to_non_http_is_unsupported() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 302 Found\r\nLocation: ftp://example.com/f\r\nContent-Length: 0\r\n\r\n",
    )]);
    assert_eq!(
        fetch(&mut c, "http://example.com/"),
        Err(FetchError::UnsupportedScheme)
    );
}

// ---- ステータス・上限・スキーム ----

#[test]
fn status_4xx_returns_body() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 404);
    assert_eq!(r.body, b"not found");
}

#[test]
fn header_overflow_is_io() {
    let big = "x".repeat(MAX_HEADER_BYTES + 1024);
    let mut c = MockConnector::new(vec![resp(&format!(
        "HTTP/1.1 200 OK\r\nX-Big: {big}\r\nContent-Length: 0\r\n\r\n"
    ))]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn unsupported_scheme_rejected() {
    let mut c = MockConnector::new(vec![]);
    assert_eq!(
        fetch(&mut c, "gopher://example.com/"),
        Err(FetchError::UnsupportedScheme)
    );
    assert!(c.connects.is_empty());
}

#[test]
fn crlf_and_controls_in_url_neutralized_by_url_layer() {
    // request 行への注入（CWE-93）は URL 層（urlmin）で無害化される責務へ移動（architecture/01）:
    // 生 CR/LF は入力除去・制御/空白/DEL は percent-encode されて wire に乗るため、注入は
    // 成立しない（connect まで進むが request 行は安全）。wire_safe は defense-in-depth で残置。
    // CRLF 注入: 除去されて注入ヘッダが request に現れない
    for (url, injected) in [
        ("http://example.com/a\r\nX-Inject: 1", "\r\nX-Inject"),
        ("http://example.com/a?q=1\r\nHost: evil", "\r\nHost: evil"),
    ] {
        let mut c = MockConnector::new(vec![resp("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")]);
        let r = fetch(&mut c, url);
        assert!(r.is_ok(), "{url:?} => {r:?}");
        assert_eq!(c.connects.len(), 1, "{url:?}");
        assert!(!c.request_text(0).contains(injected), "注入漏れ: {url:?}");
    }
    // 制御/空白/DEL は percent-encode され、request 行の path に生バイトが乗らない
    for (url, raw) in [
        ("http://example.com/a b", ' '),
        ("http://example.com/a\u{7f}b", '\u{7f}'),
    ] {
        let mut c = MockConnector::new(vec![resp("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")]);
        let r = fetch(&mut c, url);
        assert!(r.is_ok(), "{url:?} => {r:?}");
        let req = c.request_text(0);
        let path = req.lines().next().unwrap().split(' ').nth(1).unwrap();
        assert!(!path.contains(raw), "生バイトが path に: {url:?}");
    }
}

#[test]
fn percent_encoded_location_passes_wire_safe() {
    // percent-encoding はデコードしないので wire 安全＝誤拒否しないこと（非誤拒否の確認）。
    // redirect は wire_safe を通過して 2 本目の connect まで進む（応答が無いので Connect）
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 302 Found\r\nLocation: /x%0d%0a-inject\r\nContent-Length: 0\r\n\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/");
    assert_eq!(r, Err(FetchError::Connect));
}

#[test]
fn no_body_204_ignores_content_length() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 204 No Content\r\nContent-Length: 99\r\n\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.status, 204);
    assert!(r.body.is_empty());
}

#[test]
fn too_many_headers_is_io() {
    let mut heads = String::new();
    for i in 0..(MAX_HEADERS + 1) {
        heads.push_str(&format!("X-H{i}: v\r\n"));
    }
    let mut c = MockConnector::new(vec![resp(&format!(
        "HTTP/1.1 200 OK\r\n{heads}Content-Length: 0\r\n\r\n"
    ))]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn eof_body_over_limit_is_io() {
    // wire バイトの上限（EOF 終端経路）
    let mut input = resp("HTTP/1.1 200 OK\r\n\r\n");
    input.extend(std::iter::repeat_n(b'a', MAX_BODY_BYTES + 1));
    let mut c = MockConnector::new(vec![input]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn content_length_over_limit_fails_before_reading() {
    let mut c = MockConnector::new(vec![resp(&format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_BODY_BYTES + 1
    ))]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn chunk_size_line_overflow_is_io() {
    // CRLF が来ないままサイズ行が肥大 → Io
    let mut input = resp("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
    input.extend(std::iter::repeat_n(b'f', MAX_CHUNK_SIZE_LINE + 1024));
    let mut c = MockConnector::new(vec![input]);
    assert_eq!(fetch(&mut c, "http://example.com/"), Err(FetchError::Io));
}

#[test]
fn x_gzip_alias_is_accepted() {
    let gz = gzip_wrap(b"alias", 0);
    let mut r = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: x-gzip\r\nContent-Length: {}\r\n\r\n",
        gz.len()
    )
    .into_bytes();
    r.extend_from_slice(&gz);
    let mut c = MockConnector::new(vec![r]);
    assert_eq!(fetch(&mut c, "http://example.com/").unwrap().body, b"alias");
}

#[test]
fn chunked_trailer_eof_is_tolerated() {
    // 0 チャンク後、trailer の終端 CRLF 無しで切断 → 寛容に body を返す
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.body, b"ok");
}

#[test]
fn redirect_303_307_308_followed() {
    for code in [303, 307, 308] {
        let mut c = MockConnector::new(vec![
            resp(&format!(
                "HTTP/1.1 {code} X\r\nLocation: /n\r\nContent-Length: 0\r\n\r\n"
            )),
            resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
        ]);
        let r = fetch(&mut c, "http://example.com/").unwrap();
        assert_eq!(r.body, b"ok", "code={code}");
        assert_eq!(r.final_url, "http://example.com/n");
    }
}

#[test]
fn te_chunked_must_be_last_token() {
    // "chunked, gzip"（chunked が最終でない）は chunked framing にしない → CL で読む
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked, gzip\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let r = fetch(&mut c, "http://example.com/").unwrap();
    assert_eq!(r.body, b"ok");
}

#[test]
fn stream_error_maps_mechanically() {
    // Connector が Dns を返せば FetchError::Dns（機械写像）
    struct DnsFail;
    impl Connector for DnsFail {
        fn connect(&mut self, _: &str, _: u16, _: bool) -> Result<Box<dyn Stream>, StreamError> {
            Err(StreamError::Dns)
        }
    }
    assert_eq!(
        fetch(&mut DnsFail, "http://example.com/"),
        Err(FetchError::Dns)
    );
}

// ---- fetch_with（CookieJar hook・first_hop_headers）——architecture/02 §5.3 ----

/// host ごとの送出値を返し、store 呼び出しを記録する jar
struct MockJar {
    send: Vec<(&'static str, &'static str)>,
    stored: Vec<(String, String)>,
}

impl MockJar {
    fn new(send: Vec<(&'static str, &'static str)>) -> Self {
        MockJar {
            send,
            stored: Vec::new(),
        }
    }
}

impl CookieJar for MockJar {
    fn cookie_header(&mut self, url: &Url, _: CookieContext) -> Option<String> {
        self.send
            .iter()
            .find(|(h, _)| *h == url.host)
            .map(|(_, v)| String::from(*v))
    }
    fn store(&mut self, url: &Url, set_cookie_value: &str, _: CookieContext) {
        self.stored
            .push((format!("{url}"), String::from(set_cookie_value)));
    }
}

#[test]
fn jar_sends_and_collects_per_hop() {
    // ログイン 302 型: a.example が Set-Cookie 付き 302 → b.example が 200。
    // 送出は hop ごとに送出先ホストで引き直し、回収は redirect 応答からも行う
    let mut c = MockConnector::new(vec![
        resp(
            "HTTP/1.1 302 Found\r\nSet-Cookie: sid=1; Path=/\r\n\
             Location: http://b.example/next\r\nContent-Length: 0\r\n\r\n",
        ),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let mut jar = MockJar::new(vec![("a.example", "sid=1"), ("b.example", "tok=9")]);
    let r = fetch_with(
        &mut c,
        "http://a.example/login",
        FetchOptions {
            jar: Some(&mut jar),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.body, b"ok");
    // hop0 には a.example の値、hop1 には b.example の値が載る
    assert!(c.request_text(0).contains("Cookie: sid=1\r\n"));
    assert!(c.request_text(1).contains("Cookie: tok=9\r\n"));
    // 302 応答の Set-Cookie も回収済み（取りこぼさない）
    assert_eq!(
        jar.stored,
        vec![(
            String::from("http://a.example/login"),
            String::from("sid=1; Path=/")
        )]
    );
}

#[test]
fn jar_absent_host_sends_no_cookie_header() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let mut jar = MockJar::new(vec![]);
    fetch_with(
        &mut c,
        "http://example.com/",
        FetchOptions {
            jar: Some(&mut jar),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert!(!c.request_text(0).contains("Cookie:"));
}

#[test]
fn set_cookie_lines_are_not_folded() {
    // Set-Cookie 2 本は 1 本ずつ store に渡る（comma-fold 禁止の特例ヘッダ）
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2; Secure\r\n\
         Content-Length: 2\r\n\r\nok",
    )]);
    let mut jar = MockJar::new(vec![]);
    fetch_with(
        &mut c,
        "http://example.com/",
        FetchOptions {
            jar: Some(&mut jar),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    let vals: Vec<&str> = jar.stored.iter().map(|(_, v)| v.as_str()).collect();
    assert_eq!(vals, vec!["a=1", "b=2; Secure"]);
}

#[test]
fn first_hop_headers_not_carried_to_redirect() {
    let mut c = MockConnector::new(vec![
        resp(
            "HTTP/1.1 302 Found\r\nLocation: http://example.com/next\r\n\
             Content-Length: 0\r\n\r\n",
        ),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let r = fetch_with(
        &mut c,
        "http://example.com/",
        FetchOptions {
            jar: None,
            first_hop_headers: &[("If-None-Match", "\"etag1\"")],
            observer: None,
            egress: None,
            initial_spec: None,
            referer: None,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert!(c.request_text(0).contains("If-None-Match: \"etag1\"\r\n"));
    assert!(!c.request_text(1).contains("If-None-Match"));
}

#[test]
fn injected_header_with_crlf_is_rejected() {
    // 値の CR/LF はヘッダ行を壊す＝注入ガードで Io（wire_safe と同じ流儀）
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let r = fetch_with(
        &mut c,
        "http://example.com/",
        FetchOptions {
            jar: None,
            first_hop_headers: &[("If-None-Match", "x\r\nEvil: 1")],
            observer: None,
            egress: None,
            initial_spec: None,
            referer: None,
            ..FetchOptions::default()
        },
    );
    assert_eq!(r, Err(FetchError::Io));

    // jar の返す Cookie 値も同じガードを通る
    struct EvilJar;
    impl CookieJar for EvilJar {
        fn cookie_header(&mut self, _: &Url, _: CookieContext) -> Option<String> {
            Some(String::from("a=1\r\nEvil: 1"))
        }
        fn store(&mut self, _: &Url, _: &str, _: CookieContext) {}
    }
    let mut c2 = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let r2 = fetch_with(
        &mut c2,
        "http://example.com/",
        FetchOptions {
            jar: Some(&mut EvilJar),
            ..FetchOptions::default()
        },
    );
    assert_eq!(r2, Err(FetchError::Io));
}

// ---- SpecObserver（net-inspector 土台・architecture/02 §6.4）----

/// hop ごとに RequestSpec を控える観測者（テスト用）。
struct RecordingObserver {
    seen: Vec<spec::RequestSpec>,
}
impl SpecObserver for RecordingObserver {
    fn on_request(&mut self, s: &spec::RequestSpec) {
        self.seen.push(s.clone());
    }
}

#[test]
fn observer_sees_single_hop_spec() {
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi",
    )]);
    let mut obs = RecordingObserver { seen: Vec::new() };
    let r = fetch_with(
        &mut c,
        "http://example.com/p?x=1",
        FetchOptions {
            observer: Some(&mut obs),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(obs.seen.len(), 1, "1 hop で 1 回観測");
    let s = &obs.seen[0];
    // URL・Host ヘッダ・query が spec に載る
    assert_eq!(s.url.path, "/p");
    assert!(
        s.headers.iter().any(|h| h.name == "Host" && h.value == "example.com"),
        "Host ヘッダが Intrinsic で載る"
    );
    assert!(
        s.query.params().iter().any(|p| p.key == "x"),
        "query param が編集 view に分解される"
    );
    // Cookie 未注入なので Cookie ヘッダは無い
    assert!(!s.headers.iter().any(|h| h.name.eq_ignore_ascii_case("cookie")));
}

#[test]
fn observer_sees_each_redirect_hop() {
    // 1 hop 目 302 → 2 hop 目 200。observer は 2 回・URL が変わる。
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let mut obs = RecordingObserver { seen: Vec::new() };
    let r = fetch_with(
        &mut c,
        "http://example.com/start",
        FetchOptions {
            observer: Some(&mut obs),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(obs.seen.len(), 2, "redirect で 2 hop 観測");
    assert_eq!(obs.seen[0].url.path, "/start");
    assert_eq!(obs.seen[1].url.path, "/next");
}

// ---- initial_spec（forward の再送・architecture/02 §6.4）----

#[test]
fn initial_spec_sent_verbatim_on_hop0() {
    // hop0 は呼び手指定の spec を to_wire そのままで送る（byte 一致）。
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let url = Url::parse("http://example.com/p?x=1").unwrap();
    let s = spec::build_spec(&url, 80, 80, Some("sid=abc"), &[]);
    let wire = spec::to_wire(&s).unwrap();
    let r = fetch_with(
        &mut c,
        "http://example.com/p?x=1",
        FetchOptions {
            initial_spec: Some(&s),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(
        c.requests[0].borrow().as_slice(),
        wire.as_slice(),
        "hop0 は initial_spec を verbatim 送出"
    );
}

#[test]
fn initial_spec_ignores_jar_cookie() {
    // strip 済み相当（Cookie ヘッダ無し）spec を送ると、jar に cookie があっても復活しない。
    let mut c = MockConnector::new(vec![resp(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    )]);
    let url = Url::parse("http://example.com/").unwrap();
    let s = spec::build_spec(&url, 80, 80, None, &[]);
    let mut jar = MockJar::new(vec![("example.com", "sid=1")]);
    fetch_with(
        &mut c,
        "http://example.com/",
        FetchOptions {
            jar: Some(&mut jar),
            initial_spec: Some(&s),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert!(
        !c.request_text(0).contains("Cookie:"),
        "initial_spec に Cookie が無ければ jar cookie は復活しない（再送 privacy の芯）"
    );
}

#[test]
fn initial_spec_only_applies_to_hop0() {
    // redirect 後続 hop は build_spec に戻る（jar cookie が再付与される＝Major-1 の開示対象）。
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    ]);
    let url = Url::parse("http://example.com/start").unwrap();
    let s = spec::build_spec(&url, 80, 80, None, &[]);
    let mut jar = MockJar::new(vec![("example.com", "sid=1")]);
    let r = fetch_with(
        &mut c,
        "http://example.com/start",
        FetchOptions {
            jar: Some(&mut jar),
            initial_spec: Some(&s),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert!(!c.request_text(0).contains("Cookie:"), "hop0 は initial_spec（Cookie 無し）");
    assert!(
        c.request_text(1).contains("Cookie: sid=1"),
        "hop1 は build_spec に戻り jar cookie が載る（redirect 後続の honest degradation）"
    );
}

// ---- egress hook（architecture/02 §6.3 egress-consent の httpmin 統合） ----

/// 固定 verdict を返し on_gate の spec を控えるモック hook。
struct MockEgress {
    verdict: EgressVerdict,
    gated: Option<spec::RequestSpec>,
    classify_calls: usize,
}

impl EgressHook for MockEgress {
    fn classify(
        &mut self,
        _from: &Url,
        _to: &Url,
        _cookie: Option<&str>,
        _chain_depth: usize,
    ) -> EgressVerdict {
        self.classify_calls += 1;
        self.verdict.clone()
    }
    fn on_gate(&mut self, spec: spec::RequestSpec) {
        self.gated = Some(spec);
    }
}

fn egress_opts(eg: &mut MockEgress) -> FetchOptions<'_> {
    FetchOptions {
        jar: None,
        first_hop_headers: &[],
        observer: None,
        egress: Some(eg),
        initial_spec: None,
        referer: None,
        ..FetchOptions::default()
    }
}

#[test]
fn egress_stop_halts_redirect_and_captures_spec() {
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: http://other.jp/x?utm_source=a\r\n\
              Content-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"), // 到達しない
    ]);
    let mut eg = MockEgress { verdict: EgressVerdict::Stop, gated: None, classify_calls: 0 };
    let r = fetch_with(&mut c, "http://a.com/", egress_opts(&mut eg));
    assert_eq!(r, Err(FetchError::EgressBlocked));
    assert_eq!(c.connects.len(), 1, "gate 対象 hop へは接続しない");
    assert_eq!(eg.classify_calls, 1, "hop 0 は分類せず hop 1 遷移で 1 回");
    let spec = eg.gated.expect("gate hop の spec を捕捉");
    assert_eq!(spec.url.host, "other.jp", "gate spec は宛先 URL");
    assert_eq!(spec.url.path, "/x");
}

#[test]
fn egress_strip_rewrites_query_and_follows() {
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: http://other.jp/x?utm_source=a&keep=1\r\n\
              Content-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"),
    ]);
    let mut eg = MockEgress {
        verdict: EgressVerdict::Strip {
            rewritten_query: Some(alloc::string::String::from("keep=1")),
            drop_cookie: false,
        },
        gated: None,
        classify_calls: 0,
    };
    let r = fetch_with(&mut c, "http://a.com/", egress_opts(&mut eg)).unwrap();
    assert_eq!(r.body, b"hi");
    assert_eq!(c.connects.len(), 2, "strip して追従");
    assert!(
        c.request_text(1).starts_with("GET /x?keep=1 HTTP/1.1"),
        "utm 除去後 query で送出: {}",
        c.request_text(1)
    );
}

#[test]
fn egress_auto_follows_normally() {
    let mut c = MockConnector::new(vec![
        resp("HTTP/1.1 302 Found\r\nLocation: http://other.jp/x\r\nContent-Length: 0\r\n\r\n"),
        resp("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"),
    ]);
    let mut eg = MockEgress { verdict: EgressVerdict::Auto, gated: None, classify_calls: 0 };
    let r = fetch_with(&mut c, "http://a.com/", egress_opts(&mut eg)).unwrap();
    assert_eq!(r.body, b"hi");
    assert_eq!(c.connects.len(), 2, "Auto は現行どおり追従");
    assert!(eg.gated.is_none());
}

// ---- 全体の期限（DeadlineConnector・slow-drip 対策） ----

std::thread_local! {
    static FAKE_NOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn fake_now() -> u64 {
    FAKE_NOW.with(|c| c.get())
}

/// 1 回の read で 1 バイトだけ返し、そのたびに時計を `step_ms` 進めるサーバ（slow-drip）
struct DripConnector {
    response: Vec<u8>,
    step_ms: u64,
    connects: usize,
}

struct DripStream {
    data: Vec<u8>,
    pos: usize,
    step_ms: u64,
}

impl Stream for DripStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        FAKE_NOW.with(|c| c.set(c.get() + self.step_ms));
        if self.pos >= self.data.len() || buf.is_empty() {
            return Ok(0);
        }
        buf[0] = self.data[self.pos];
        self.pos += 1;
        Ok(1)
    }
    fn write_all(&mut self, _: &[u8]) -> Result<(), StreamError> {
        Ok(())
    }
}

impl Connector for DripConnector {
    fn connect(&mut self, _: &str, _: u16, _: bool) -> Result<Box<dyn Stream>, StreamError> {
        self.connects += 1;
        Ok(Box::new(DripStream { data: self.response.clone(), pos: 0, step_ms: self.step_ms }))
    }
}

#[test]
fn deadline_cuts_a_slow_drip_server_and_spares_a_normal_one() {
    let body = "x".repeat(500);
    let response =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    // 1 バイトごとに 1 秒: socket の timeout（15 秒）には一度も掛からないが、全体の 60 秒で切る
    FAKE_NOW.with(|c| c.set(1_000));
    let mut drip = DripConnector { response: response.clone(), step_ms: 1_000, connects: 0 };
    let mut dl = DeadlineConnector::new(&mut drip, fake_now, FETCH_DEADLINE_MS);
    assert_eq!(fetch(&mut dl, "http://ex.jp/").err(), Some(FetchError::Timeout));
    assert!(fake_now() <= 1_000 + FETCH_DEADLINE_MS + 1_000, "期限の直後で止まる: {}", fake_now());
    // 同じ応答でも期限の内に届けば通る（1 バイト 1ms）
    FAKE_NOW.with(|c| c.set(1_000));
    let mut fast = DripConnector { response, step_ms: 1, connects: 0 };
    let mut dl = DeadlineConnector::new(&mut fast, fake_now, FETCH_DEADLINE_MS);
    assert_eq!(fetch(&mut dl, "http://ex.jp/").unwrap().body.len(), 500);
}

#[test]
fn deadline_spans_the_whole_redirect_chain() {
    // 各 hop は期限の内（約 40 秒）だが、2 つ目の hop の途中で連鎖ぜんぶの 60 秒を超える
    let hop = b"HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n".to_vec();
    let step = 40_000 / hop.len() as u64 + 1;
    FAKE_NOW.with(|c| c.set(0));
    let mut drip = DripConnector { response: hop, step_ms: step, connects: 0 };
    let mut dl = DeadlineConnector::new(&mut drip, fake_now, FETCH_DEADLINE_MS);
    assert_eq!(fetch(&mut dl, "http://ex.jp/").err(), Some(FetchError::Timeout));
    assert_eq!(drip.connects, 2);
}
