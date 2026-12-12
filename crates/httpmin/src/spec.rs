//! 編集可能リクエスト記述子（RequestSpec）— 送出リクエストをデータ先行で表す。
//!
//! 契約の正準（設計 doc）: docs/design/architecture/02_hal_contract.md §6.4。
//!
//! `send_request` の wire inline 構築を **`build_spec`（データ生成）→ `to_wire`（直列化）**
//! の 2 段へ分離する。これにより「親サイトが注入した前提条件」（query param・cookie 等）を
//! 由来タグ付きで保持し、検査・編集・再送・エクスポートの取り付く島を作る。
//!
//! - **回帰の芯（M1）**: 未編集 spec の `to_wire` は旧 `send_request` 出力と byte 一致。
//!   `query` は生文字列を直列化の権威として温存し、未編集なら verbatim に載せる
//!   （分解→再合成を権威にすると空 param・`=`無しキー・順序・percent-encoding で byte が変わり得る）。
//! - **注入ガード（M2）**: `to_wire` は全ヘッダへ wire-safety を適用し、編集された query は
//!   再構成文字列へ wire-safety を再適用する（`Source::UserEdited` はユーザー制御の任意値＝
//!   新しい信頼できない入力源）。

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use urlmin::Url;

use crate::{header_name_safe, header_value_safe, FetchError, USER_AGENT};

/// 送出リクエストのメソッド（GET と、フォームの送信の POST）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    #[default]
    Get,
    /// フォームの送信（architecture/02 §6.6）。body は spec に入れない（`FetchOptions::body`）
    Post,
}

impl Method {
    pub fn as_str(&self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

/// ヘッダ/param の由来タグ（「親注入の前提条件」を明示する核心・architecture/02 §6.4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Host・Connection・Accept-Encoding・User-Agent（クライアント固有・通常編集不可）
    Intrinsic,
    /// Cookie（jar 由来＝third-party 文脈）
    Cookie,
    /// 親が URL に焼き込んだ query param（編集/除去の主対象）
    QueryParam,
    /// If-None-Match・If-Modified-Since（キャッシュ検証子・first hop のみ）
    Conditional,
    /// Referer（`FetchOptions::referer` が hop ごとに決める・architecture/02 §6.6）
    Referer,
    /// ユーザーが編集/追加した値
    UserEdited,
}

/// wire に載るヘッダ 1 本（由来タグ付き）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub value: String,
    pub source: Source,
}

/// query param 1 個（編集 view の単位）。`value` は `=` 無しキーなら None・`b=` なら Some("")。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub key: String,
    pub value: Option<String>,
    pub source: Source,
}

/// query。`raw` が直列化の権威（未編集なら verbatim）・`params` は編集 view。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    raw: Option<String>,
    params: Vec<Param>,
    edited: bool,
}

impl Query {
    /// 生 query を分解して編集 view を作る（`raw` は温存）。
    fn from_raw(raw: Option<String>) -> Query {
        let params = match &raw {
            Some(q) => parse_params(q),
            None => Vec::new(),
        };
        Query {
            raw,
            params,
            edited: false,
        }
    }

    /// wire/URL に載る query 文字列。未編集なら生 verbatim・編集時は params から canonical 再直列化。
    /// 編集で全 param が消えたら None（query 無し）。
    fn wire_string(&self) -> Option<String> {
        if self.edited {
            if self.params.is_empty() {
                None
            } else {
                Some(serialize_params(&self.params))
            }
        } else {
            self.raw.clone()
        }
    }

    /// 編集 view（読み取り・UI 用）。
    pub fn params(&self) -> &[Param] {
        &self.params
    }
}

/// 1 回の送出リクエストを表すデータ記述子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSpec {
    pub method: Method,
    /// 絶対 URL（path/host/scheme/port の供給源）。**query の権威は `query` 側**＝
    /// `to_wire`/`to_curl` は `url.query` を参照しない。
    pub url: Url,
    pub query: Query,
    pub headers: Vec<Header>,
    /// 利用者が Cookie を外した（Fetch の credentials mode "omit" に当たる）。立っていると
    /// [`crate::fetch_with`] は**連鎖の全 hop で** jar の Cookie を付けず、応答の Set-Cookie も
    /// jar に入れない（Fetch: redirect は同じ request で main fetch をやり直し、includeCredentials
    /// は各 hop で mode から決まる・Set-Cookie の保存は includeCredentials が真のときだけ）。
    /// 「もともと Cookie が無かった」spec とは区別する（その再送は通常どおり jar を使う）。
    /// 立てるのは [`strip`] の `drop_cookies` と `Edit::DropHeader("Cookie")`（T-27・2026-12-12）。
    /// 外した後に `SetHeader` で Cookie を足し直しても立ったまま（hop 0 は足した Cookie を送り、
    /// 後続 hop は jar を使わない＝利用者が書いた分だけを送る）。
    pub omit_credentials: bool,
}

/// shell からの per-item 編集操作（UI は差分を渡すだけ・純関数で適用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// ヘッダを名前で除去（大小無視・全一致本数）
    DropHeader(String),
    /// ヘッダ値を差し替え（無ければ UserEdited で追加）
    SetHeader { name: String, value: String },
    /// query param をキーで除去（全一致＝同名 param を全削除）
    DropParam(String),
    /// query param を **位置指定**で除去（重複キーの片方だけ外せる・範囲外は no-op）
    DropParamAt(usize),
    /// query param 値を差し替え（無ければ UserEdited で追加）
    SetParam { key: String, value: Option<String> },
}

/// 現 `send_request` の inline 構築をデータ生成へ分離。
///
/// headers は **Host→Connection→Accept-Encoding→User-Agent（Intrinsic）→Cookie→extra（Conditional）**
/// の順で積む（＝旧 wire のヘッダ順＝byte 一致）。
pub fn build_spec(
    url: &Url,
    port: u16,
    default_port: u16,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> RequestSpec {
    let host_header = if port == default_port {
        String::from(url.host.as_str())
    } else {
        format!("{}:{}", url.host, port)
    };
    let mut headers = vec![
        Header {
            name: "Host".to_string(),
            value: host_header,
            source: Source::Intrinsic,
        },
        Header {
            name: "Connection".to_string(),
            value: "close".to_string(),
            source: Source::Intrinsic,
        },
        Header {
            name: "Accept-Encoding".to_string(),
            value: "gzip".to_string(),
            source: Source::Intrinsic,
        },
        Header {
            name: "User-Agent".to_string(),
            value: USER_AGENT.to_string(),
            source: Source::Intrinsic,
        },
    ];
    if let Some(c) = cookie {
        headers.push(Header {
            name: "Cookie".to_string(),
            value: c.to_string(),
            source: Source::Cookie,
        });
    }
    for (name, value) in extra {
        headers.push(Header {
            name: (*name).to_string(),
            value: (*value).to_string(),
            source: Source::Conditional,
        });
    }
    RequestSpec {
        method: Method::Get,
        query: Query::from_raw(url.query.clone()),
        url: url.clone(),
        headers,
        omit_credentials: false,
    }
}

/// spec を HTTP/1.1 リクエストへ直列化。
///
/// - 未編集 query は生 verbatim（旧 `send_request` と byte 一致）。
/// - 全ヘッダへ wire-safety を適用（旧 send_request は cookie/extra のみ検査だが Intrinsic は常に安全＝挙動不変）。
/// - 編集された query は再構成文字列へ wire-safety を再適用（M2）。
pub fn to_wire(spec: &RequestSpec) -> Result<Vec<u8>, FetchError> {
    let mut target = String::from(spec.url.path.as_str());
    if let Some(q) = spec.query.wire_string() {
        // 未編集の生 query は fetch_with の wire_safe を既に通過済。編集時のみ再検査（M2）。
        if spec.query.edited && !query_wire_safe(&q) {
            return Err(FetchError::Io);
        }
        target.push('?');
        target.push_str(&q);
    }
    // request-target は ASCII のみ（RFC 9112 §3.2）。`Url` は表示のため非 ASCII（日本語の path/query）を
    // UTF-8 のまま持つので、wire に出す直前でだけ percent-encode する（T-22）。バイト列は同じ UTF-8。
    let target = percent_encode_non_ascii(&target);
    let mut req = format!("{} {target} HTTP/1.1\r\n", spec.method.as_str());
    for h in &spec.headers {
        // ヘッダ行を壊す CR/LF・制御文字は機械的に拒否（wire_safe と同じ流儀）。
        // Source::UserEdited はユーザー制御の任意値＝特に信頼せず検査する（M2）。
        if !header_name_safe(&h.name) || !header_value_safe(&h.value) {
            return Err(FetchError::Io);
        }
        req.push_str(&h.name);
        req.push_str(": ");
        req.push_str(&h.value);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    Ok(req.into_bytes())
}

/// 0x80 以上のバイトを `%XX`（大文字 hex）にする。ASCII と既存の `%XX` は触らない（冪等）。
fn percent_encode_non_ascii(s: &str) -> String {
    if s.is_ascii() {
        return String::from(s);
    }
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len() * 3);
    for &b in s.as_bytes() {
        if b < 0x80 {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// エクスポート＝curl コマンド文字列（`curl -H '…' '<url>'`）。
///
/// Host は curl が URL から導くゆえ除外・他ヘッダは verbatim。third-party ダウンローダへ委譲する用途
/// （fetch-minimal・大容量 DL をブラウザ本体で抱えない）。
pub fn to_curl(spec: &RequestSpec) -> String {
    let mut out = String::from("curl");
    // POST の body は spec に無い（残さない）。`-X POST` だけ付け、Content-Length は出さない
    // （body なしで長さだけ送るとサーバが body を待って止まる）
    let post = spec.method == Method::Post;
    if post {
        out.push_str(" -X POST");
    }
    for h in &spec.headers {
        if h.name.eq_ignore_ascii_case("host")
            || (post && h.name.eq_ignore_ascii_case("content-length"))
        {
            continue;
        }
        out.push_str(" -H '");
        out.push_str(&shell_single_quote(&format!("{}: {}", h.name, h.value)));
        out.push('\'');
    }
    out.push_str(" '");
    out.push_str(&shell_single_quote(&request_url(spec)));
    out.push('\'');
    out
}

/// spec から送出 URL 文字列を再構成（fragment は載せない・query は編集反映）。
/// forward の再送で fetch 経路へ渡す url／ログ URL に使う（architecture/02 §6.4）。
pub fn request_url(spec: &RequestSpec) -> String {
    let mut s = String::new();
    s.push_str(&spec.url.scheme);
    s.push_str("://");
    s.push_str(&spec.url.host);
    if let Some(p) = spec.url.port {
        s.push(':');
        s.push_str(&p.to_string());
    }
    s.push_str(&spec.url.path);
    if let Some(q) = spec.query.wire_string() {
        s.push('?');
        s.push_str(&q);
    }
    s
}

/// egress の「データを外して行く」＝Cookie ヘッダ／親注入 query param を除去して spec を再構成。
pub fn strip(mut spec: RequestSpec, drop_cookies: bool, drop_query_params: bool) -> RequestSpec {
    if drop_cookies {
        spec.headers.retain(|h| h.source != Source::Cookie);
        spec.omit_credentials = true;
    }
    if drop_query_params {
        let before = spec.query.params.len();
        spec.query.params.retain(|p| p.source != Source::QueryParam);
        if spec.query.params.len() != before {
            spec.query.edited = true;
        }
    }
    spec
}

/// shell からの keep/drop/edit を適用（純関数・UI は差分を渡すだけ）。
pub fn apply_edit(mut spec: RequestSpec, edit: &Edit) -> RequestSpec {
    match edit {
        Edit::DropHeader(name) => {
            spec.headers.retain(|h| !h.name.eq_ignore_ascii_case(name));
            if name.eq_ignore_ascii_case("cookie") {
                spec.omit_credentials = true;
            }
        }
        Edit::SetHeader { name, value } => {
            if let Some(h) = spec
                .headers
                .iter_mut()
                .find(|h| h.name.eq_ignore_ascii_case(name))
            {
                h.value = value.clone();
                h.source = Source::UserEdited;
            } else {
                spec.headers.push(Header {
                    name: name.clone(),
                    value: value.clone(),
                    source: Source::UserEdited,
                });
            }
        }
        Edit::DropParam(key) => {
            let before = spec.query.params.len();
            spec.query.params.retain(|p| p.key != *key);
            if spec.query.params.len() != before {
                spec.query.edited = true;
            }
        }
        Edit::DropParamAt(index) => {
            // 位置指定削除（重複キーの片方だけ外す）。範囲外は spec 不変の安全 no-op。
            if *index < spec.query.params.len() {
                spec.query.params.remove(*index);
                spec.query.edited = true; // to_wire を canonical 再直列化へ切替
            }
        }
        Edit::SetParam { key, value } => {
            if let Some(p) = spec.query.params.iter_mut().find(|p| p.key == *key) {
                p.value = value.clone();
                p.source = Source::UserEdited;
            } else {
                spec.query.params.push(Param {
                    key: key.clone(),
                    value: value.clone(),
                    source: Source::UserEdited,
                });
            }
            spec.query.edited = true;
        }
    }
    spec
}

// ---- 内部ヘルパ ----

/// 生 query を param へ分解（編集 view）。`&` 区切り・最初の `=` で key/value 分割。
fn parse_params(q: &str) -> Vec<Param> {
    if q.is_empty() {
        return Vec::new();
    }
    q.split('&')
        .map(|seg| match seg.split_once('=') {
            Some((k, v)) => Param {
                key: k.to_string(),
                value: Some(v.to_string()),
                source: Source::QueryParam,
            },
            None => Param {
                key: seg.to_string(),
                value: None,
                source: Source::QueryParam,
            },
        })
        .collect()
}

/// 編集後の param を canonical に再直列化（`key[=value]` を `&` 連結）。
fn serialize_params(params: &[Param]) -> String {
    let mut out = String::new();
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&p.key);
        if let Some(v) = &p.value {
            out.push('=');
            out.push_str(v);
        }
    }
    out
}

/// query 文字列が wire（request 行）へ直書きして安全か（`wire_safe` の query 判定と同基準）。
fn query_wire_safe(q: &str) -> bool {
    q.bytes().all(|b| b > 0x20 && b != 0x7f)
}

/// POSIX シェルの single-quote エスケープ（`'` → `'\''`）。
fn shell_single_quote(s: &str) -> String {
    s.replace('\'', "'\\''")
}

#[cfg(test)]
mod tests;
