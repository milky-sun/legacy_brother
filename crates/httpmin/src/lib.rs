//! httpmin — no_std HTTP/1.1 クライアント（GET・Connection: close）。
//!
//! 契約の正準（実装中の設計 doc）: docs/design/roadmap/02_android_port.md
//! §no_std HTTP クライアント層。配線は docs/implement/13_httpmin_plan.md。
//!
//! - OS・socket・TLS・DNS を知らない: バイト列は [`Stream`]/[`Connector`] 越し
//! - 危険部分は委譲: 応答 parse＝httparse・DEFLATE 伸長＝miniz_oxide
//! - framing はヘッダで決める（chunked＞Content-Length＞EOF・204/304 は no-body 優先）

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use urlmin::Url;

// ---- 稼働に効く値（明示宣言・DEVELOPMENT §4） ----

/// body 上限。wire バイトと伸長後の両方に適用（値は hal-host と同値・適用点は強化）
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// 応答ヘッダ部（ステータス行含む）の総量上限（ureq 既定とパリティ）
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// ヘッダ本数上限（httparse の固定配列）
pub const MAX_HEADERS: usize = 64;
/// リダイレクト追従上限（ureq 既定とパリティ・超過は Io）
pub const MAX_REDIRECTS: usize = 10;
/// 1xx 中間応答の読み捨て上限（無限 1xx ガード）
pub const MAX_INTERIM_RESPONSES: usize = 10;
/// chunked のサイズ行が完結しないまま膨らんだ場合の上限
pub const MAX_CHUNK_SIZE_LINE: usize = 8 * 1024;
/// UA 無しを拒否するサーバ対策（implement/13 §2）
pub const USER_AGENT: &str = "legacy_brother/0.1";

// ---- 境界（注入側が実装する） ----

/// Stream/Connector 実装側で起きる失敗。httpmin は hal::NetError へ機械写像できる形で保持する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamError {
    Dns,
    Connect,
    Tls,
    Timeout,
    Io,
}

/// 確立済みのバイトストリーム。`read` の `Ok(0)` は対向クローズ（EOF）。
/// タイムアウトの実計時は実装側の責務（期限超過は `StreamError::Timeout`）。
pub trait Stream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError>;
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError>;
}

/// 接続の確立（リダイレクトがホスト・スキームを跨ぐため httpmin が都度依頼する）。
pub trait Connector {
    fn connect(&mut self, host: &str, port: u16, tls: bool)
        -> Result<Box<dyn Stream>, StreamError>;
}

/// Cookie jar の注入面（実装は fetchmin 側——docs/design/roadmap/06_http_state.md §4）。
/// redirect の hop ごとに送出（cookie_header）・回収（store）の両方が呼ばれる。
/// 現在時刻は持ち回らない: 呼び手が fetch_with の前に jar へ now を注入しておく契約。
pub trait CookieJar {
    /// この URL へ送る `Cookie:` ヘッダ値（"a=1; b=2" 形式）。無ければ None。
    /// &mut は送出記録（last_access＝LRU 根拠）の更新のため。
    fn cookie_header(&mut self, url: &Url) -> Option<String>;
    /// 応答の `Set-Cookie` 1 本ぶんの受理判定・格納（fold せず 1 本ずつ渡る）。
    fn store(&mut self, url: &Url, set_cookie_value: &str);
}

/// fetch_with の注入オプション。
#[derive(Default)]
pub struct FetchOptions<'a> {
    /// Cookie jar（None なら Cookie 送受なし＝既存 fetch と同挙動）
    pub jar: Option<&'a mut dyn CookieJar>,
    /// 最初の hop のみに付与する追加ヘッダ（条件付き GET の If-None-Match 等。
    /// redirect 先は別リソースであり、検証子を持ち回ると誤 304 を招くため）
    pub first_hop_headers: &'a [(&'a str, &'a str)],
}

// ---- 結果型 ----

/// fetch の失敗。hal::NetError と同型（httpmin は hal に依存しない——写像は hal 実装層）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    Dns,
    Connect,
    Tls,
    Timeout,
    Io,
    UnsupportedScheme,
}

impl From<StreamError> for FetchError {
    fn from(e: StreamError) -> Self {
        match e {
            StreamError::Dns => FetchError::Dns,
            StreamError::Connect => FetchError::Connect,
            StreamError::Tls => FetchError::Tls,
            StreamError::Timeout => FetchError::Timeout,
            StreamError::Io => FetchError::Io,
        }
    }
}

/// 成功応答。final_url ＝ リダイレクト確定後に最後に fetch した絶対 URL。
#[derive(Debug, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    /// 生値のヘッダ（名前, 値）。非 UTF-8 値は lossy 変換
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub final_url: String,
}

impl FetchResponse {
    /// ヘッダ名の大文字小文字を無視した取り出し（先頭一致分）
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

// ---- 本体 ----

/// GET を 1 回実行する（リダイレクト追従込み・Cookie/追加ヘッダなし）。
pub fn fetch(connector: &mut dyn Connector, url: &str) -> Result<FetchResponse, FetchError> {
    fetch_with(connector, url, FetchOptions::default())
}

/// GET を 1 回実行する（リダイレクト追従込み・jar/追加ヘッダ注入つき）。
pub fn fetch_with(
    connector: &mut dyn Connector,
    url: &str,
    mut opts: FetchOptions<'_>,
) -> Result<FetchResponse, FetchError> {
    let mut current = Url::parse(url).ok_or(FetchError::Io)?;
    for hop in 0..=MAX_REDIRECTS {
        // request 行・Host 行への注入ガード（CR/LF・制御文字。ureq は http::Uri の
        // parse で暗黙に弾いている——wire 直書きの本実装は明示ガード。redirect の
        // Location 経由もここを通る）
        if !wire_safe(&current) {
            return Err(FetchError::Io);
        }
        let tls = match current.scheme.as_str() {
            "http" => false,
            "https" => true,
            _ => return Err(FetchError::UnsupportedScheme),
        };
        let default_port: u16 = if tls { 443 } else { 80 };
        let port = current.port.unwrap_or(default_port);
        let mut stream = connector.connect(&current.host, port, tls)?;

        let cookie = match opts.jar.as_mut() {
            Some(jar) => jar.cookie_header(&current),
            None => None,
        };
        let extra: &[(&str, &str)] = if hop == 0 { opts.first_hop_headers } else { &[] };
        send_request(
            stream.as_mut(),
            &current,
            port,
            default_port,
            cookie.as_deref(),
            extra,
        )?;
        let (head, mut leftover) = read_head(stream.as_mut())?;
        let head = skip_interim(stream.as_mut(), head, &mut leftover)?;

        let body_wire = read_body(stream.as_mut(), &head, leftover)?;

        // Set-Cookie の回収は redirect 判定の前（ログイン後 302 の取りこぼし防止）。
        // fold しない特例ヘッダのため 1 本ずつ渡す（roadmap/06 §4）
        if let Some(jar) = opts.jar.as_mut() {
            for (n, v) in &head.headers {
                if n.eq_ignore_ascii_case("set-cookie") {
                    jar.store(&current, v);
                }
            }
        }

        // リダイレクトは body のデコード前に判定（3xx の body は使わない）
        if let Some(next) = redirect_target(&head, &current)? {
            current = next;
            continue;
        }

        let body = decode_content(&head, body_wire)?;
        return Ok(FetchResponse {
            status: head.status,
            headers: head.headers,
            body,
            final_url: format!("{current}"),
        });
    }
    Err(FetchError::Io) // リダイレクト上限超過（hal-host の実効挙動とパリティ）
}

/// URL の各部が wire（request 行・Host 行）に直書きして安全か。
/// 制御バイト（0x20 以下・0x7f）を含むなら拒否——素の空白も request 行を壊すため
/// 弾く（正当な URL は %20。非 ASCII UTF-8 と percent-encoding は通す）。
fn wire_safe(url: &Url) -> bool {
    let ok = |s: &str| s.bytes().all(|b| b > 0x20 && b != 0x7f);
    ok(&url.path)
        && url.query.as_deref().map(ok).unwrap_or(true)
        && ok(&url.host)
        && !url.host.is_empty()
}

/// parse 済み応答ヘッダ（httparse の借用を切ってオーナー化したもの）
struct Head {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn send_request(
    stream: &mut dyn Stream,
    url: &Url,
    port: u16,
    default_port: u16,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<(), FetchError> {
    let mut target = String::from(url.path.as_str());
    if let Some(q) = &url.query {
        target.push('?');
        target.push_str(q);
    }
    let host_header = if port == default_port {
        String::from(url.host.as_str())
    } else {
        format!("{}:{}", url.host, port)
    };
    let mut req = format!(
        "GET {target} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\
         Accept-Encoding: gzip\r\nUser-Agent: {USER_AGENT}\r\n"
    );
    // 注入ヘッダの wire ガード（値は jar/検証子由来＝原則安全だが、ヘッダ行を
    // 壊す CR/LF・制御文字は機械的に拒否する——wire_safe と同じ流儀）
    if let Some(c) = cookie {
        if !header_value_safe(c) {
            return Err(FetchError::Io);
        }
        req.push_str("Cookie: ");
        req.push_str(c);
        req.push_str("\r\n");
    }
    for (name, value) in extra {
        if !header_name_safe(name) || !header_value_safe(value) {
            return Err(FetchError::Io);
        }
        req.push_str(name);
        req.push_str(": ");
        req.push_str(value);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes())?;
    Ok(())
}

/// ヘッダ値として行を壊さないか（空白は可・CR/LF/制御バイトは拒否）
fn header_value_safe(s: &str) -> bool {
    s.bytes().all(|b| b >= 0x20 && b != 0x7f)
}

/// ヘッダ名として安全か（token 相当の最小判定: 制御・空白・コロンを拒否）
fn header_name_safe(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b > 0x20 && b != 0x7f && b != b':')
}

/// ヘッダ部を `\r\n\r\n` まで読み、parse してオーナー化する。戻りは (Head, body の先読み分)。
fn read_head(stream: &mut dyn Stream) -> Result<(Head, Vec<u8>), FetchError> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        if let Some(result) = try_parse_head(&buf)? {
            let (head, head_len) = result;
            let leftover = buf[head_len..].to_vec();
            return Ok((head, leftover));
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(FetchError::Io);
        }
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(FetchError::Io); // ヘッダ途中の切断
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// バッファ内でヘッダが完結していれば parse（未完結なら None）
fn try_parse_head(buf: &[u8]) -> Result<Option<(Head, usize)>, FetchError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut resp = httparse::Response::new(&mut headers);
    match resp.parse(buf) {
        Ok(httparse::Status::Complete(head_len)) => {
            if head_len > MAX_HEADER_BYTES {
                return Err(FetchError::Io); // 完結していてもヘッダ部の総量上限は守る
            }
            let status = resp.code.ok_or(FetchError::Io)?;
            let owned = resp
                .headers
                .iter()
                .map(|h| {
                    (
                        String::from(h.name),
                        String::from_utf8_lossy(h.value).into_owned(),
                    )
                })
                .collect();
            Ok(Some((
                Head {
                    status,
                    headers: owned,
                },
                head_len,
            )))
        }
        Ok(httparse::Status::Partial) => Ok(None),
        Err(_) => Err(FetchError::Io),
    }
}

/// 1xx 中間応答（100/103 等）を読み捨て、最終応答の Head を返す。
fn skip_interim(
    stream: &mut dyn Stream,
    mut head: Head,
    leftover: &mut Vec<u8>,
) -> Result<Head, FetchError> {
    let mut interim = 0;
    while (100..200).contains(&head.status) {
        interim += 1;
        if interim > MAX_INTERIM_RESPONSES {
            return Err(FetchError::Io);
        }
        // 1xx に body は無い——leftover の先頭から次のヘッダを parse し直す
        loop {
            if let Some((next, head_len)) = try_parse_head(leftover)? {
                leftover.drain(..head_len);
                head = next;
                break;
            }
            if leftover.len() > MAX_HEADER_BYTES {
                return Err(FetchError::Io);
            }
            let mut chunk = [0u8; 4096];
            let n = stream.read(&mut chunk)?;
            if n == 0 {
                return Err(FetchError::Io);
            }
            leftover.extend_from_slice(&chunk[..n]);
        }
    }
    Ok(head)
}

/// framing 判定と body（wire バイト）の受信。
/// 優先順位: no-body（204/304）＞ chunked ＞ Content-Length ＞ EOF 終端。
fn read_body(
    stream: &mut dyn Stream,
    head: &Head,
    leftover: Vec<u8>,
) -> Result<Vec<u8>, FetchError> {
    if head.status == 204 || head.status == 304 {
        return Ok(Vec::new()); // CL/chunked があっても body を読まない（設計表）
    }
    // chunked は最終エンコーディングでなければならない（RFC 9112）——末尾トークンで判定
    let chunked = head
        .header("Transfer-Encoding")
        .and_then(|v| v.split(',').next_back())
        .map(|t| t.trim().eq_ignore_ascii_case("chunked"))
        .unwrap_or(false);
    if chunked {
        return read_body_chunked(stream, leftover);
    }
    if let Some(cl) = head.header("Content-Length") {
        let len: usize = cl.trim().parse().map_err(|_| FetchError::Io)?;
        if len > MAX_BODY_BYTES {
            return Err(FetchError::Io);
        }
        let mut body = leftover;
        while body.len() < len {
            let mut chunk = [0u8; 4096];
            let n = stream.read(&mut chunk)?;
            if n == 0 {
                return Err(FetchError::Io); // CL 途中の切断
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len); // Connection: close だが余剰は捨てる
        return Ok(body);
    }
    // EOF 終端（CL も chunked も無い応答。HTTP/1.0 を含む）
    let mut body = leftover;
    loop {
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() > MAX_BODY_BYTES {
            return Err(FetchError::Io);
        }
    }
}

/// chunked デコード。サイズ行は httparse へ委譲、CRLF・trailer の読み捨ては自作範囲。
fn read_body_chunked(
    stream: &mut dyn Stream,
    mut buf: Vec<u8>,
) -> Result<Vec<u8>, FetchError> {
    let mut body: Vec<u8> = Vec::new();
    loop {
        // サイズ行の parse（Partial は追加受信で再試行）
        let (consumed, size) = loop {
            match httparse::parse_chunk_size(&buf) {
                Ok(httparse::Status::Complete(v)) => break v,
                Ok(httparse::Status::Partial) => {
                    if buf.len() > MAX_CHUNK_SIZE_LINE {
                        return Err(FetchError::Io);
                    }
                    fill(stream, &mut buf)?;
                }
                Err(_) => return Err(FetchError::Io),
            }
        };
        buf.drain(..consumed);
        if size == 0 {
            // trailer は読み捨て: 空行が来たら終端（trailer 無しなら直後が CRLF）
            loop {
                if buf.starts_with(b"\r\n") {
                    return Ok(body);
                }
                if let Some(i) = find_crlf(&buf) {
                    buf.drain(..i + 2); // trailer 行 1 本を捨てる
                    continue;
                }
                if buf.len() > MAX_HEADER_BYTES {
                    return Err(FetchError::Io);
                }
                if fill(stream, &mut buf).is_err() {
                    return Ok(body); // trailer 途中の EOF は寛容に終端扱い
                }
            }
        }
        let size = usize::try_from(size).map_err(|_| FetchError::Io)?;
        if body.len().saturating_add(size) > MAX_BODY_BYTES {
            return Err(FetchError::Io);
        }
        // チャンクデータ＋直後の CRLF（size ≤ 32MiB は上のガードで保証済みだが飽和で書く）
        let end = size.saturating_add(2);
        while buf.len() < end {
            fill(stream, &mut buf)?;
        }
        body.extend_from_slice(&buf[..size]);
        if &buf[size..end] != b"\r\n" {
            return Err(FetchError::Io);
        }
        buf.drain(..end);
    }
}

/// stream から 1 回読み足す（EOF は Io——chunked 途中の切断は framing 破綻）
fn fill(stream: &mut dyn Stream, buf: &mut Vec<u8>) -> Result<(), FetchError> {
    let mut chunk = [0u8; 4096];
    let n = stream.read(&mut chunk)?;
    if n == 0 {
        return Err(FetchError::Io);
    }
    buf.extend_from_slice(&chunk[..n]);
    Ok(())
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

/// 3xx の Location 解決。リダイレクトしないなら None（その応答をそのまま返す）。
fn redirect_target(head: &Head, current: &Url) -> Result<Option<Url>, FetchError> {
    if !matches!(head.status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let location = match head.header("Location") {
        Some(l) => l,
        None => return Ok(None), // Location 欠落＝3xx をそのまま返す（設計表）
    };
    let next = match current.resolve(location) {
        Some(u) => u,
        None => return Ok(None), // resolve 不能＝そのまま返す
    };
    match next.scheme.as_str() {
        "http" | "https" => Ok(Some(next)),
        _ => Err(FetchError::UnsupportedScheme), // 非 http(s) への redirect
    }
}

/// Content-Encoding の処理。gzip（x-gzip 別名含む）のみ受理・identity/無指定は素通し。
fn decode_content(head: &Head, body: Vec<u8>) -> Result<Vec<u8>, FetchError> {
    let encoding = match head.header("Content-Encoding") {
        None => return Ok(body),
        Some(e) => e.trim().to_ascii_lowercase(),
    };
    match encoding.as_str() {
        "" | "identity" => Ok(body),
        "gzip" | "x-gzip" => gunzip(&body),
        _ => Err(FetchError::Io), // 未知 CE は明示エラー（意図的逸脱・設計表）
    }
}

/// gzip コンテナ（RFC 1952）: ヘッダ自作 parse → raw DEFLATE は miniz_oxide 委譲。
/// フッタ CRC32/ISIZE は検証せず読み捨て（設計表——伸長成功＋上限ガードで足りる）。
fn gunzip(data: &[u8]) -> Result<Vec<u8>, FetchError> {
    let deflate = gzip_deflate_slice(data).ok_or(FetchError::Io)?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(deflate, MAX_BODY_BYTES)
        .map_err(|_| FetchError::Io)
}

/// gzip ヘッダ（optional フィールド込み）を skip し、DEFLATE ストリーム部を切り出す
fn gzip_deflate_slice(data: &[u8]) -> Option<&[u8]> {
    if data.len() < 10 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return None; // magic / CM=deflate 以外
    }
    let flg = data[3];
    let mut pos = 10usize; // magic(2)+CM(1)+FLG(1)+MTIME(4)+XFL(1)+OS(1)
    if flg & 0x04 != 0 {
        // FEXTRA: u16(LE) 長＋データ
        let len = u16::from_le_bytes([*data.get(pos)?, *data.get(pos + 1)?]) as usize;
        pos = pos.checked_add(2 + len)?;
    }
    for flag in [0x08u8, 0x10] {
        // FNAME / FCOMMENT: NUL 終端文字列
        if flg & flag != 0 {
            let nul = data.get(pos..)?.iter().position(|&b| b == 0)?;
            pos = pos.checked_add(nul + 1)?;
        }
    }
    if flg & 0x02 != 0 {
        pos = pos.checked_add(2)?; // FHCRC
    }
    data.get(pos..) // 末尾 8 byte（CRC32+ISIZE）は inflate が読まないので含めてよい
}

#[cfg(test)]
mod tests;
