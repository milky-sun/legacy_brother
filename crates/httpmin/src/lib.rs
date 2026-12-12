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
/// 1 回の取得（redirect の連鎖を含む）の全体の期限（ms）。socket ごとの timeout（15 秒）は 1 回の
/// read が止まったときにしか切れないので、少しずつ送り続けるサーバ（slow-drip）に対しては
/// 全体の期限で切る（[`DeadlineConnector`]・04_backlog「fetch の全体デッドライン」）
pub const FETCH_DEADLINE_MS: u64 = 60_000;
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

/// 全体の期限を課す Connector の包み（[`FETCH_DEADLINE_MS`]）。作った時から `budget_ms` を過ぎたら、
/// 接続・読み・書きのどれも `StreamError::Timeout` にする。時計は OS 側が渡す（`now_ms` は単調で
/// あることが望ましい・ms）。期限の判定は呼ぶたびの前後なので、1 回の read が止まる長さ（OS の
/// socket timeout）だけ遅れて切れる
pub struct DeadlineConnector<'a> {
    inner: &'a mut dyn Connector,
    now_ms: fn() -> u64,
    end: u64,
}

impl<'a> DeadlineConnector<'a> {
    pub fn new(inner: &'a mut dyn Connector, now_ms: fn() -> u64, budget_ms: u64) -> Self {
        let end = now_ms().saturating_add(budget_ms);
        DeadlineConnector { inner, now_ms, end }
    }
}

impl Connector for DeadlineConnector<'_> {
    fn connect(
        &mut self,
        host: &str,
        port: u16,
        tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        let (now, end) = (self.now_ms, self.end);
        if now() >= end {
            return Err(StreamError::Timeout);
        }
        let inner = self.inner.connect(host, port, tls)?;
        if now() >= end {
            return Err(StreamError::Timeout);
        }
        Ok(Box::new(DeadlineStream { inner, now_ms: now, end }))
    }
}

struct DeadlineStream {
    inner: Box<dyn Stream>,
    now_ms: fn() -> u64,
    end: u64,
}

impl DeadlineStream {
    fn check(&self) -> Result<(), StreamError> {
        if (self.now_ms)() >= self.end {
            Err(StreamError::Timeout)
        } else {
            Ok(())
        }
    }
}

impl Stream for DeadlineStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        self.check()?;
        let n = self.inner.read(buf)?;
        self.check()?;
        Ok(n)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), StreamError> {
        self.check()?;
        self.inner.write_all(data)?;
        self.check()
    }
}

/// Cookie jar の注入面（実装は fetchmin 側——docs/design/architecture/02_hal_contract.md §5.3）。
/// redirect の hop ごとに送出（cookie_header）・回収（store）の両方が呼ばれる。
/// 現在時刻は持ち回らない: 呼び手が fetch_with の前に jar へ now を注入しておく契約。
pub trait CookieJar {
    /// この URL へ送る `Cookie:` ヘッダ値（"a=1; b=2" 形式）。無ければ None。
    /// &mut は送出記録（last_access＝LRU 根拠）の更新のため。`ctx` は SameSite の判定に使う
    /// 要求の文脈（RFC 6265bis §5.8.3）
    fn cookie_header(&mut self, url: &Url, ctx: CookieContext) -> Option<String>;
    /// 応答の `Set-Cookie` 1 本ぶんの受理判定・格納（fold せず 1 本ずつ渡る）。
    fn store(&mut self, url: &Url, set_cookie_value: &str, ctx: CookieContext);
}

/// Cookie の SameSite の判定に要る、要求の文脈（RFC 6265bis §5.2・§5.8.3。hop ごとに決まる）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CookieContext {
    /// 同じサイトの要求か（要求を起こした文書と、この hop の URL。redirect の途中で一度でも
    /// 別サイトを通ったら以後は false＝Fetch の redirect-taint）
    pub same_site: bool,
    /// 安全な method（GET）か
    pub safe_method: bool,
    /// トップレベルの移動（文書の取得）か。CSS・画像は false
    pub top_level: bool,
}

impl CookieContext {
    /// 文書の無い移動（アドレスバー・ブックマーク）の GET と同じ＝どの Cookie も送れる文脈
    pub const SAME_SITE_NAVIGATION: CookieContext =
        CookieContext { same_site: true, safe_method: true, top_level: true };
}

/// 送出直前の [`spec::RequestSpec`] を観測する注入面（architecture/02 §6.4 の hook 位置）。
/// hop ごとに `build_spec` 直後・`to_wire` 前に呼ばれる。既定（`FetchOptions.observer` が
/// None）なら一切呼ばれず挙動不変——net-inspector（Net 実装内 fetch ログ）の土台。
pub trait SpecObserver {
    fn on_request(&mut self, spec: &spec::RequestSpec);
}

/// redirect 遷移の egress 判定（architecture/02 §6.3）。httpmin は分類ロジックを持たず、
/// 機械的結果だけを受ける（分類は hook 実装＝fetchmin::policy の純ロジック）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressVerdict {
    /// そのまま追従（良性遷移）。
    Auto,
    /// tracking を外して追従（非対話）。`rewritten_query`＝tracking 除去後の query
    /// （全除去なら None）・`drop_cookie`＝cross-site へ運ぶ Cookie を抑止するか。
    Strip {
        rewritten_query: Option<alloc::string::String>,
        drop_cookie: bool,
    },
    /// 停止して差し戻し（対話 gate）。httpmin は gate 対象 hop の spec を
    /// [`EgressHook::on_gate`] へ渡し `Err(FetchError::EgressBlocked)` を返す。
    Stop,
}

/// egress ポリシーの注入面（`CookieJar`／`SpecObserver` と同位置の hook）。
/// **observe でなく control**——chain 停止・query/cookie 改変の権限を持つ点で
/// [`SpecObserver`] と質的に異なる（注入機構だけが同形・architecture/02 §6.3 逸脱 note）。
/// 既定（`FetchOptions.egress` が None）なら一切呼ばれず挙動不変。
pub trait EgressHook {
    /// redirect 遷移 `from -> to` を判定。`cookie`＝jar が `to` へ算出した Cookie
    /// ヘッダ値（hop context として渡す・hook は jar を読まない）。`chain_depth`＝hop 番号。
    fn classify(
        &mut self,
        from: &Url,
        to: &Url,
        cookie: Option<&str>,
        chain_depth: usize,
    ) -> EgressVerdict;
    /// gate（Stop）した hop の送出記述子を渡す（hook 実装が内部状態へ捕捉）。
    fn on_gate(&mut self, spec: spec::RequestSpec);
}

/// fetch_with の注入オプション。
#[derive(Default)]
pub struct FetchOptions<'a> {
    /// Cookie jar（None なら Cookie 送受なし＝既存 fetch と同挙動）
    pub jar: Option<&'a mut dyn CookieJar>,
    /// 最初の hop のみに付与する追加ヘッダ（条件付き GET の If-None-Match 等。
    /// redirect 先は別リソースであり、検証子を持ち回ると誤 304 を招くため）
    pub first_hop_headers: &'a [(&'a str, &'a str)],
    /// 送出 spec の観測者（None＝観測しない＝既定挙動不変）。architecture/02 §6.4 net-inspector。
    pub observer: Option<&'a mut dyn SpecObserver>,
    /// egress ポリシー hook（None＝gate しない＝既定挙動不変）。architecture/02 §6.3 egress-consent。
    pub egress: Option<&'a mut dyn EgressHook>,
    /// hop 0 の送出 spec を呼び手が指定する（編集済み spec の再送＝architecture/02 §6.4 forward）。
    /// None なら hop 0 も build_spec＝既定挙動不変（byte 一致維持）。redirect 後続 hop は常に build_spec。
    pub initial_spec: Option<&'a spec::RequestSpec>,
    /// Referer の決め手（None＝送らない＝既定挙動不変）。redirect の**各 hop で**その hop の URL に
    /// 対して問い直す（architecture/02 §6.6）。hop 0 で `initial_spec` を送るときは問わない（spec が全て）
    pub referer: Option<&'a dyn RefererSource>,
    /// 最初の hop の method（既定 GET）。redirect で Fetch §4.5 どおりに変わる
    pub method: spec::Method,
    /// POST の body と Content-Type（architecture/02 §6.6）。**spec には入れない**（通信ログ・再送に
    /// 残さない）。method が GET に変わった hop からは送らない
    pub body: Option<(&'a [u8], &'a str)>,
    /// 要求を起こした文書の URL（SameSite と Origin の判定の基準）。None＝文書の無い移動
    /// （アドレスバー・ブックマーク）で、同じサイト扱い
    pub initiator: Option<&'a Url>,
    /// トップレベルの移動（文書の取得）か。CSS・画像は false（Lax の Cookie を別サイトへ送らない）
    pub top_level: bool,
}

/// Referer の値を hop ごとに決める（規則は呼び手＝fetchmin の `RefererPolicy`。httpmin は
/// サイトの判定を持たない）。None なら送らない。値が wire に載せられない文字を含むときも
/// fetch_with は送らずに続ける（Referer のせいで取得を失敗させない）
pub trait RefererSource {
    fn referer_for(&self, target: &Url) -> Option<String>;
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
    /// egress gate が redirect 追従を停止した（architecture/02 §6.3・architecture/02 §6.3）。
    /// Copy・payload 無しの純シグナル——gate 対象 hop の [`spec::RequestSpec`] は
    /// [`EgressHook::on_gate`] 経由で hook 実装（fetchmin 側）が捕捉する（2 値化でなく
    /// SpecObserver と同型の side-channel＝戻り型は無改変で hal-android の直呼びに透過）。
    EgressBlocked,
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
    /// 最後の hop が POST だった（フォームの送信の結果。戻る・再読み込みで再送しない目印）
    pub post_result: bool,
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
    // 利用者が Cookie を外した再送（credentials mode "omit"）は、連鎖の全 hop で jar を
    // 読みも書きもしない（`RequestSpec::omit_credentials`・T-27）
    if opts.initial_spec.is_some_and(|s| s.omit_credentials) {
        opts.jar = None;
    }
    // 直前 hop の URL（egress 分類の from・hop 0 は None＝top-level ゆえ gate 対象外）
    let mut prev: Option<Url> = None;
    // method と body は redirect で変わる（Fetch §4.5 step 12）
    let mut method = opts.method;
    let mut body = opts.body;
    // POST の再送（initial_spec）は body を持たないので送らない（request-spec の forward は
    // POST を再送しない・architecture/02 §6.6）
    if opts.initial_spec.is_some_and(|s| s.method != spec::Method::Get) {
        return Err(FetchError::Io);
    }
    // 一度でも別サイトの hop を通ったか（Fetch の redirect-taint・SameSite 用）
    let mut tainted = false;
    // redirect-tainted origin（Fetch「request has a redirect-tainted origin」・Origin 用）:
    // URL の並びのある URL の origin が直前の URL と違い、要求の origin も直前の URL と違う
    let mut origin_tainted = false;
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

        // hop 0 で initial_spec 指定時は jar cookie を算出しない（wire に載らず・cookie_header の
        // LRU last_access bump も起こさない＝再送 privacy／無駄計算回避・architecture/02 §6.4）。
        let use_init = hop == 0 && opts.initial_spec.is_some();
        // SameSite の文脈（RFC 6265bis §5.2・§5.8.3）。文書の無い移動は同じサイト
        // 同じサイトは scheme も見る（schemeful same-site・HTML「same site」。http の文書から
        // https への要求は別サイト＝平文を書き換えられる者に https 側の Cookie を使わせない）
        let same_site = match opts.initiator {
            None => true,
            Some(init) => {
                !tainted && init.scheme == current.scheme && urlmin::same_site(init, &current)
            }
        };
        if let (Some(last), Some(init)) = (prev.as_ref(), opts.initiator) {
            if !urlmin::same_origin(&current, last) && !urlmin::same_origin(init, last) {
                origin_tainted = true;
            }
        }
        if !same_site {
            tainted = true;
        }
        let ctx = CookieContext {
            same_site,
            safe_method: method == spec::Method::Get,
            top_level: opts.top_level,
        };
        let mut cookie = if use_init {
            None
        } else {
            match opts.jar.as_mut() {
                Some(jar) => jar.cookie_header(&current, ctx),
                None => None,
            }
        };
        // egress 分類（architecture/02 §6.3）: redirect 遷移 prev -> current を判定する。
        // hop 0（prev=None）は top-level ゆえ gate しない。jar が算出済みの cookie を
        // hop context として渡す（hook は jar を読まない）。判定は build_spec/connect の前。
        if let (Some(from), Some(hook)) = (prev.as_ref(), opts.egress.as_mut()) {
            match hook.classify(from, &current, cookie.as_deref(), hop) {
                EgressVerdict::Auto => {}
                EgressVerdict::Strip {
                    rewritten_query,
                    drop_cookie,
                } => {
                    // tracking 除去後 query を載せ替え・cross-site cookie を抑止（非対話）
                    current.query = rewritten_query;
                    if drop_cookie {
                        cookie = None;
                    }
                    // strip は param 除去（安全な部分集合）だが再構成後を再検査
                    if !wire_safe(&current) {
                        return Err(FetchError::Io);
                    }
                }
                EgressVerdict::Stop => {
                    // gate 対象 hop の送出記述子を hook へ渡して停止（追従しない）
                    let spec =
                        spec::build_spec(&current, port, default_port, cookie.as_deref(), &[]);
                    hook.on_gate(spec);
                    return Err(FetchError::EgressBlocked);
                }
            }
        }
        // Referer は egress の分類（query の書き換え）の後・この hop の URL に対して決める
        let referer = match (use_init, opts.referer) {
            (false, Some(src)) => src
                .referer_for(&current)
                .filter(|v| header_value_safe(v)),
            _ => None,
        };
        let mut stream = connector.connect(&current.host, port, tls)?;

        let extra: &[(&str, &str)] = if hop == 0 { opts.first_hop_headers } else { &[] };
        // データ先行の RequestSpec を組み、observer に見せてから wire へ直列化する 2 段
        // （architecture/02 §6.4）。observer は build_spec と to_wire の「間」に挟むだけで to_wire は
        // 無改変ゆえ、未編集 spec の byte 一致（request-spec-core）は保たれる。
        // hop 0 で initial_spec 指定時は呼び手の spec を verbatim に送る（forward の再送）。
        let spec = match (hop, opts.initial_spec) {
            (0, Some(init)) => init.clone(),
            _ => {
                let mut s = spec::build_spec(&current, port, default_port, cookie.as_deref(), extra);
                s.method = method;
                if method != spec::Method::Get {
                    // Origin（Fetch §3.2: GET/HEAD 以外の各 hop）
                    s.headers.push(spec::Header {
                        name: String::from("Origin"),
                        value: origin_header(opts.initiator, &current, origin_tainted),
                        source: spec::Source::Intrinsic,
                    });
                }
                if let Some((b, ct)) = body {
                    s.headers.push(spec::Header {
                        name: String::from("Content-Type"),
                        value: String::from(ct),
                        source: spec::Source::Intrinsic,
                    });
                    s.headers.push(spec::Header {
                        name: String::from("Content-Length"),
                        value: format!("{}", b.len()),
                        source: spec::Source::Intrinsic,
                    });
                }
                if let Some(v) = referer {
                    s.headers.push(spec::Header {
                        name: String::from("Referer"),
                        value: v,
                        source: spec::Source::Referer,
                    });
                }
                s
            }
        };
        if let Some(obs) = opts.observer.as_mut() {
            obs.on_request(&spec);
        }
        let wire = spec::to_wire(&spec)?;
        stream.write_all(&wire)?;
        if let Some((b, _)) = body {
            stream.write_all(b)?;
        }
        let (head, mut leftover) = read_head(stream.as_mut())?;
        let head = skip_interim(stream.as_mut(), head, &mut leftover)?;

        let body_wire = read_body(stream.as_mut(), &head, leftover)?;

        // Set-Cookie の回収は redirect 判定の前（ログイン後 302 の取りこぼし防止）。
        // fold しない特例ヘッダのため 1 本ずつ渡す（architecture/02 §5.3）
        if let Some(jar) = opts.jar.as_mut() {
            for (n, v) in &head.headers {
                if n.eq_ignore_ascii_case("set-cookie") {
                    jar.store(&current, v, ctx);
                }
            }
        }

        // リダイレクトは body のデコード前に判定（3xx の body は使わない）
        if let Some(next) = redirect_target(&head, &current)? {
            // Fetch §4.5 step 12: 301/302 の POST と 303 の GET/HEAD 以外は GET にし、body と
            // request-body の見出しを落とす（見出しは次の hop の spec を組み直すので付かない）。
            // 307/308 は method と body を保つ
            let to_get = (matches!(head.status, 301 | 302) && method == spec::Method::Post)
                || (head.status == 303 && method != spec::Method::Get);
            if to_get {
                method = spec::Method::Get;
                body = None;
            }
            // POST のまま https から非 https へは移らない（body＝入力値・パスワードが平文で流れる。
            // engine が https の文書から http へ POST しないのと同じ趣旨・architecture/02 §6.6）
            if method == spec::Method::Post && current.scheme == "https" && next.scheme != "https" {
                return Err(FetchError::Io);
            }
            prev = Some(current); // 次 hop の egress 分類の from
            current = next;
            continue;
        }

        let body = decode_content(&head, body_wire)?;
        return Ok(FetchResponse {
            status: head.status,
            headers: head.headers,
            body,
            final_url: format!("{current}"),
            post_result: method != spec::Method::Get,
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

/// `Origin` の値（Fetch §3.2・referrer policy は strict-origin-when-cross-origin 相当）。
/// 要求を起こした文書の origin。文書が無い・http(s) でない・https から非 https へ送る・
/// redirect-tainted origin（`tainted`）なら `null`
fn origin_header(initiator: Option<&Url>, target: &Url, tainted: bool) -> String {
    let Some(i) = initiator.filter(|i| matches!(i.scheme.as_str(), "http" | "https")) else {
        return String::from("null");
    };
    if tainted {
        return String::from("null");
    }
    if i.scheme == "https" && target.scheme != "https" {
        return String::from("null");
    }
    match i.port {
        Some(p) => format!("{}://{}:{p}", i.scheme, i.host),
        None => format!("{}://{}", i.scheme, i.host),
    }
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

/// 編集可能リクエスト記述子（RequestSpec）とその純関数操作（architecture/02 §6.4）。
pub mod spec;

#[cfg(test)]
mod tests;
