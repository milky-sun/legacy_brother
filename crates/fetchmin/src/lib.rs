//! fetchmin — HTTP 状態層（Cookie jar・HTTP キャッシュ・合成 fetch）。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §5。
//! httpmin が「ワイヤ実務（1 回の GET）」、fetchmin は「fetch を跨ぐ状態と合成」。
//! OS を知らない: 永続化は [`StateStore`] 注入・時刻は unix 秒引数。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cache;
pub mod cookie;
pub mod policy;
pub mod state;

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use httpmin::spec::RequestSpec;
use httpmin::{
    Connector, EgressHook, EgressVerdict, FetchError, FetchOptions, FetchResponse, SpecObserver,
};
use urlmin::Url;

pub use cache::{CacheEntry, CACHE_INDEX_KEY, MAX_CACHE_ENTRY_BYTES, MAX_CACHE_TOTAL_BYTES};
pub use cookie::{CookieView, Jar};
pub use policy::{CookiePolicy, EgressPolicy, RefererPolicy};
pub use state::NetState;
/// net-inspector の記録が参照する送出記述子（architecture/02 §6.4）を再エクスポート。
pub use httpmin::spec::{Header, Param, Source};

/// egress ポリシーの永続キー（cookie blob 同型の行指向・host\tpolicy）。
pub const EGRESS_POLICY_KEY: &str = "egress_policy";

/// cookie ポリシーの永続キー（host\ttoken 行・cookie 本体 blob とは別・architecture/02 §6.2）。
pub const COOKIE_POLICY_KEY: &str = "cookie_policy";

/// Cookie jar blob の保存キー
pub const COOKIES_KEY: &str = "cookies";

// ---- net-inspector（roadmap/22 §7.3・architecture/02 §6.4）: fetch ログの記録型 ----

/// 1 回の合成 fetch の帰結（診断の中核＝roadmap/22 §7.3 の「cache 列」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// ネットへ出た（wire request 送出。redirect 込み——final_url で判別）。
    Network,
    /// fresh キャッシュヒット（ネット不発）。
    CacheHit,
    /// 条件付き GET→304 で保存 body を再利用（保存エントリありのマージ経路）。
    NotModified,
    /// egress gate が redirect 追従を停止した（architecture/02 §6.3）。ネットへ出る前に止めた
    /// ＝body 無し・shell が `take_pending_request` で回収し提示する。
    EgressBlocked,
}

/// net-inspector ログの 1 行。各 fetch の送出記述子と応答サマリを持つ。
///
/// `spec` は **first-hop の送出 [`RequestSpec`]**（redirect の元リクエスト・再送リンクの元）。
/// CacheHit は wire request が無いため None。redirect の後続 hop で実際に送った spec は
/// `later_hops` に hop 順で残す（egress の strip を適用した後＝wire と一致・T-24）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    /// 要求 URL（呼び手が渡した元 URL）。
    pub url: String,
    /// 最終 URL（redirect 後・キャッシュは正規化 URL）。
    pub final_url: String,
    pub disposition: Disposition,
    /// 実際に redirect を辿ったか（正規化 URL 比較の権威は fetchmin＝表示側の生比較は
    /// 末尾スラッシュ等で偽陽性になるため記録側で確定・設計/コードレビュー Minor）。
    pub redirected: bool,
    /// 最終応答（キャッシュヒットは 200・接続エラーは 0）。
    pub status: u16,
    /// 応答 body 長。
    pub body_len: usize,
    /// first-hop の送出記述子（CacheHit は None）。
    pub spec: Option<RequestSpec>,
    /// redirect の 2 hop 目以降に送った記述子（hop 順・最大 `httpmin::MAX_REDIRECTS` 件）。
    /// same-site の redirect で jar から付け直った cookie や、egress が strip した後の query を
    /// 実際の送出どおりに見せる（first-hop の spec だけでは後続 hop の送出が分からない）。
    pub later_hops: Vec<RequestSpec>,
}

/// 元 URL と最終 URL が **正規化後に** 異なるか＝真に redirect を辿ったか。
/// 生文字列比較は `https://e.com` vs 再直列化 `https://e.com/` で偽陽性になるため、
/// キャッシュ判定と同じ `normalize_url` で両側を揃えて比較する（http(s) 以外や
/// parse 不能は生比較にフォールバック）。
fn is_redirect(url: &str, final_url: &str) -> bool {
    match (cache::normalize_url(url), cache::normalize_url(final_url)) {
        (Some(a), Some(b)) => a != b,
        _ => url != final_url,
    }
}

/// httpmin の per-hop spec を **全 hop** 控える観測者（hop 順）。httpmin は hop ごとに
/// wire へ書く直前の spec を渡すので、件数は `MAX_REDIRECTS + 1` を超えない。
#[derive(Default)]
struct SpecCapture {
    specs: Vec<RequestSpec>,
}

impl SpecObserver for SpecCapture {
    fn on_request(&mut self, spec: &RequestSpec) {
        self.specs.push(spec.clone());
    }
}

impl SpecCapture {
    /// 控えた spec を取り出す（2 度目は空）。log_push が first-hop と後続 hop に分ける。
    fn take(&mut self) -> Vec<RequestSpec> {
        core::mem::take(&mut self.specs)
    }
}

// ---- egress-consent（architecture/02 §6.3・architecture/02 §6.3）: gate 判定と gate hop 捕捉 ----

/// consent 決定の 1-fetch 限定オーバーライド（元 top_url 再ナビ時に gate hop へ効かせる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnceDecision {
    /// 今回だけ全データ運搬で追従（gate hop の Stop を Auto に振り替え）。
    Allow,
    /// 今回だけ strip して追従（gate hop の Stop を Strip に振り替え）。
    Strip,
}

/// httpmin の egress hook 実装。per-destination policy＋対話フラグ＋gate 捕捉を持つ。
/// HostNet が所有し fetch ごとに `interactive`/`once` を設定する（jar と同じ流儀）。
/// **分類は `policy` 純ロジックへ委譲**——本型は状態保持と once/policy の適用だけを担う。
#[derive(Debug, Default)]
pub struct EgressGuard {
    /// destination host → policy（無ければ Prompt）。
    policies: BTreeMap<String, EgressPolicy>,
    /// このチェーンが top-level（arm 済み）か。fetch ごとに Net 実装が設定。
    pub interactive: bool,
    /// consent 決定の 1-fetch オーバーライド（HostNet が fetch 末尾で None にリセット）。
    pub once: Option<OnceDecision>,
    /// この取得が文書の起こした自動の移動（meta refresh・`Req::redirected_from`）か。`fetch_req` が
    /// 取得の間だけ立てる。立っている連鎖は hop 0 も後の redirect も、中継の文書のリンクを押した
    /// のと同じ緩い扱い（[`EgressGuard`] の `classify`・user の裁定 2026-12-12（T-37 の節））
    document_initiated: bool,
    /// gate（Stop）した hop の送出記述子（take で回収）。
    pending: Option<RequestSpec>,
    /// **実際に cookie/param を剥がした hop の数**（[`EgressGuard::take_stripped`] で回収して
    /// リセット）。strip は「黙って剥がす」ゆえ、これが唯一の観測点になる——enforce が効いたかを
    /// 呼び手（hal-android の logcat・将来の UI）が確認できないと、silently ineffective に
    /// 退行しても誰も気付けない（architecture/02 §6.3・implement/34 §1.4）。
    ///
    /// **Strip と分類した数ではない**: `chain_depth` 超過や `AlwaysStrip`×same-site では
    /// 「Strip 判定だが落とすものが無い」hop があり、それを数えると「追跡データを止めた」の
    /// 証拠として読めなくなる（コードレビュー m-3）。∴ **cookie を実際に落としたか、
    /// query が実際に変わったか**だけを数える。
    stripped: u32,
    /// policy 変更の永続フラグ。
    dirty: bool,
}

impl EgressGuard {
    /// 永続 blob から復元（破損行・未知トークンは skip＝Prompt 扱いへ安全に落ちる）。
    pub fn load(store: &dyn StateStore) -> EgressGuard {
        let mut g = EgressGuard::default();
        if let Some(blob) = store.get(EGRESS_POLICY_KEY) {
            let text = String::from_utf8_lossy(&blob);
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some((host, tok)) = line.split_once('\t') {
                    if let Some(p) = EgressPolicy::from_token(tok) {
                        // Prompt は既定ゆえ blob に持たない（AlwaysAllow/Strip のみ載る）
                        if p != EgressPolicy::Prompt {
                            g.policies.insert(host.to_string(), p);
                        }
                    }
                }
            }
        }
        g
    }

    /// host\tpolicy 行へ直列化（Prompt=既定は書かない）。
    fn serialize(&self) -> Vec<u8> {
        let mut out = String::new();
        for (host, p) in &self.policies {
            if *p == EgressPolicy::Prompt {
                continue;
            }
            out.push_str(host);
            out.push('\t');
            out.push_str(p.token());
            out.push('\n');
        }
        out.into_bytes()
    }

    /// per-destination policy を設定（Prompt はエントリ削除＝既定へ戻す）。dirty を立てる。
    pub fn set_policy(&mut self, host: &str, policy: EgressPolicy) {
        match policy {
            EgressPolicy::Prompt => {
                self.policies.remove(host);
            }
            _ => {
                self.policies.insert(host.to_string(), policy);
            }
        }
        self.dirty = true;
    }

    /// consent 決定の 1-fetch オーバーライドを設定。
    pub fn set_once(&mut self, once: OnceDecision) {
        self.once = Some(once);
    }

    /// gate 対象 hop の spec を回収（1 回・以降 None）。
    pub fn take_pending(&mut self) -> Option<RequestSpec> {
        self.pending.take()
    }

    /// 直近の fetch で **実際に cookie/param を剥がした** hop 数を回収してリセットする。
    /// 呼び手は 1 fetch ごとに読む（読まなければ累積する＝取りこぼしを黙って捨てない）。
    pub fn take_stripped(&mut self) -> u32 {
        core::mem::replace(&mut self.stripped, 0)
    }

    /// arm 時に stale pending の窓を閉じる（Minor-1・once は消さない）。
    pub fn clear_pending(&mut self) {
        self.pending = None;
    }

    /// 変更があれば永続化して dirty を落とす（`persist_jar` と同型）。
    pub fn persist(&mut self, store: &mut dyn StateStore) {
        if self.dirty {
            store.put(EGRESS_POLICY_KEY, &self.serialize());
            self.dirty = false;
        }
    }

    fn policy_for(&self, host: &str) -> EgressPolicy {
        self.policies.get(host).copied().unwrap_or_default()
    }
}

/// この verdict が **実際に何かを落とすか**（cookie を落とした／query が変わった）。
/// 「Strip と分類した」と「実際に剥がした」を区別するための述語（コードレビュー m-3）。
fn strip_drops_anything(v: &EgressVerdict, to: &Url, cookie: Option<&str>) -> bool {
    match v {
        EgressVerdict::Strip {
            rewritten_query,
            drop_cookie,
        } => {
            let had_cookie = cookie.map(|c| !c.is_empty()).unwrap_or(false);
            (*drop_cookie && had_cookie) || rewritten_query.as_deref() != to.query.as_deref()
        }
        _ => false,
    }
}

impl EgressHook for EgressGuard {
    fn classify(
        &mut self,
        from: &Url,
        to: &Url,
        cookie: Option<&str>,
        chain_depth: usize,
    ) -> EgressVerdict {
        let policy = self.policy_for(&to.host);
        let base = if self.document_initiated {
            // 文書が起こした自動の移動（meta refresh）の連鎖（hop 0＝refresh の行き先と、その後の
            // redirect の全部）。Cookie は SameSite の規則に任せ、tracking param の除去だけを掛ける
            // （同意ページは出さず、Cookie も落とさない。AlwaysStrip を選んだ宛先は従来どおり
            // cross-site の Cookie を落とす）。裁定＝user の裁定 2026-12-12（T-37 の節）・
            // architecture/02 §6.3
            match policy::classify(from, to, None, policy, false, chain_depth) {
                EgressVerdict::Strip { rewritten_query, drop_cookie } => EgressVerdict::Strip {
                    rewritten_query,
                    drop_cookie: drop_cookie && policy == EgressPolicy::AlwaysStrip,
                },
                v => v,
            }
        } else {
            policy::classify(from, to, cookie, policy, self.interactive, chain_depth)
        };
        // base が Stop の gate hop でだけ once を消費して振り替える（良性 hop では温存）。
        if base == EgressVerdict::Stop {
            match self.once.take() {
                Some(OnceDecision::Allow) => return EgressVerdict::Auto,
                Some(OnceDecision::Strip) => {
                    let v = EgressVerdict::Strip {
                        rewritten_query: policy::strip_tracking(to.query.as_deref()),
                        drop_cookie: !policy::same_site(from, to),
                    };
                    if strip_drops_anything(&v, to, cookie) {
                        self.stripped = self.stripped.saturating_add(1);
                    }
                    return v;
                }
                None => {}
            }
        }
        if strip_drops_anything(&base, to, cookie) {
            self.stripped = self.stripped.saturating_add(1);
        }
        base
    }

    fn on_gate(&mut self, spec: RequestSpec) {
        self.pending = Some(spec);
    }
}

/// ログが有効なら 1 レコードを push する小ヘルパ（借用を跨がず都度リボロー）。
#[allow(clippy::too_many_arguments)]
fn log_push(
    log: &mut Option<&mut Vec<RequestRecord>>,
    url: &str,
    final_url: &str,
    disposition: Disposition,
    redirected: bool,
    status: u16,
    body_len: usize,
    specs: Vec<RequestSpec>,
) {
    if let Some(l) = log.as_deref_mut() {
        // specs は hop 順（[`SpecCapture`]）。先頭が first-hop、残りが redirect の後続 hop。
        let mut it = specs.into_iter();
        let spec = it.next();
        l.push(RequestRecord {
            url: url.to_string(),
            final_url: final_url.to_string(),
            disposition,
            redirected,
            status,
            body_len,
            spec,
            later_hops: it.collect(),
        });
    }
}

/// 永続化の注入面（hal 実装が hal::Storage を adapter する——architecture/02 §5.3）
pub trait StateStore {
    fn get(&self, key: &str) -> Option<Vec<u8>>;
    /// 永続する（実装は durable＝fsync 相当まで行う契約——storemin §保証）。
    fn put(&mut self, key: &str, value: &[u8]);
    /// **再生成可能なデータ**の put（HTTP キャッシュの本体とインデックス）。
    /// 実装は fsync を省いてよい——1 ナビゲーションでサブリソースぶん呼ばれるため、
    /// ここに fsync を課すと単一 UI/engine スレッドを直列に塞ぐ。失っても再取得できる
    /// （キャッシュは「速くする」だけで結果を変えない＝architecture/02 §5.6）。
    /// 既定は安全側で [`StateStore::put`] へ委譲。
    fn put_volatile(&mut self, key: &str, value: &[u8]) {
        self.put(key, value);
    }
    fn remove(&mut self, key: &str);
}

/// fetch のモード（ForceRevalidate＝リロード。寿命管理は shell 責務——architecture/02 §5.6）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    ForceRevalidate,
}

/// キャッシュ・Cookie 込みの GET（architecture/02 §5.6 lookup と検証）。
///
/// - fresh → ネットに出ずヒット
/// - stale/no-cache/ForceRevalidate → 検証子があれば条件付き GET・304 でマージ
/// - redirect を経た応答（final≠request）はキャッシュせず、既存エントリを削除
/// - ネットエラー時に stale は返さない（キャッシュは結果を変えない——§7）
///
/// 引数は状態層（store/jar）・接続（connector）・要求（url/mode）・診断（log）・
/// ポリシー（egress）と役割ごとに分かれる。呼び手は hal 実装 1 箇所ゆえ struct 化せず
/// 位置引数のまま（log_push と同じ許容）。
#[allow(clippy::too_many_arguments)]
pub fn fetch(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    url: &str,
    mode: Mode,
    log: Option<&mut Vec<RequestRecord>>,
    egress: Option<&mut EgressGuard>,
) -> Result<FetchResponse, FetchError> {
    fetch_from(store, jar, connector, now_unix, url, None, mode, log, egress)
}

/// [`fetch`] に参照元を添える（トップレベルの GET の移動）。[`fetch_req`] の近道
#[allow(clippy::too_many_arguments)]
pub fn fetch_from(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    url: &str,
    referrer: Option<&str>,
    mode: Mode,
    log: Option<&mut Vec<RequestRecord>>,
    egress: Option<&mut EgressGuard>,
) -> Result<FetchResponse, FetchError> {
    let req = Req { url, initiator: referrer, top_level: true, post: None, redirected_from: None };
    fetch_req(store, jar, connector, now_unix, &req, mode, log, egress)
}

/// 1 つの要求（architecture/02 §6.6）
#[derive(Debug, Clone, Copy)]
pub struct Req<'a> {
    pub url: &'a str,
    /// 要求を起こした文書の最終 URL（リンク・フォームの移動、文書の CSS・画像）。Referer・
    /// Origin・SameSite の判定の基準。None＝文書の無い移動（アドレスバー・ブックマーク・戻る）
    pub initiator: Option<&'a str>,
    /// トップレベルの移動（文書の取得）か。CSS・画像は false
    pub top_level: bool,
    /// POST の body と Content-Type。None なら GET
    pub post: Option<(&'a [u8], &'a str)>,
    /// 直前の hop の URL（`<meta http-equiv=refresh>` のように、文書が起こした自動の移動の元）。
    /// Some なら最初の hop も redirect の hop として egress の分類（同意・tracking の除去・
    /// cross-site の Cookie の抑止）に掛ける（architecture/02 §6.3。新しい取得の hop 0 として
    /// 素通りさせない＝2026-12-12 の T-37 のレビュー Major-1）
    pub redirected_from: Option<&'a str>,
}

/// 要求を送る（Referer・Origin・SameSite・POST を含む。architecture/02 §6.6）。
/// Referer は redirect の各 hop で [`RefererPolicy`] が決め直す。参照元はキャッシュの鍵に入れない
/// （fresh ヒットはネットに出ないので Referer も出ない）。POST はキャッシュを引かず・保存せず、
/// 成功したらその URL の保存を無効にする（RFC 9111 §4.4）
#[allow(clippy::too_many_arguments)]
pub fn fetch_req(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    req: &Req<'_>,
    mode: Mode,
    mut log: Option<&mut Vec<RequestRecord>>,
    mut egress: Option<&mut EgressGuard>,
) -> Result<FetchResponse, FetchError> {
    let url = req.url;
    let referer = req.initiator.and_then(RefererPolicy::new);
    let initiator = req.initiator.and_then(Url::parse);
    let redirected_from = req.redirected_from.and_then(Url::parse);
    jar.set_now(now_unix);
    let mut index = load_index(store);
    let mut index_dirty = false;
    // POST はキャッシュを使わない。成功したらこの鍵の保存を消す（下）
    let post_key = req.post.and_then(|_| cache::cache_key(url));
    let keyed = if req.post.is_some() { None } else { cache::cache_key(url) };

    // lookup（hash 衝突は URL 照合で miss 扱い→上書きされる）
    let mut entry: Option<CacheEntry> = None;
    if let Some((key, norm)) = &keyed {
        entry = store
            .get(key)
            .and_then(|b| CacheEntry::decode(&b))
            .filter(|e| &e.url == norm);
    }

    // fresh ヒット（Normal のみ。no_cache エントリは is_fresh が false）
    if mode == Mode::Normal {
        if let (Some((key, _)), Some(e)) = (&keyed, &entry) {
            if e.is_fresh(now_unix) {
                touch_index(&mut index, key, e.body.len() as u64, now_unix);
                store.put_volatile(CACHE_INDEX_KEY, &cache::encode_index(&index));
                let res = entry_to_response(e);
                // ネット不発の fresh ヒット＝wire request 無し（spec=None）・redirect 応答は
                // そもそもキャッシュされないゆえ redirected=false
                log_push(
                    &mut log,
                    url,
                    &res.final_url,
                    Disposition::CacheHit,
                    false,
                    res.status,
                    res.body.len(),
                    Vec::new(),
                );
                return Ok(res);
            }
        }
    }

    // 条件付き GET の検証子（ETag 優先——architecture/02 §5.6）
    let mut cond: Vec<(String, String)> = Vec::new();
    if let Some(e) = &entry {
        if let Some(etag) = &e.etag {
            cond.push((String::from("If-None-Match"), etag.clone()));
        } else if let Some(lm) = &e.last_modified {
            cond.push((String::from("If-Modified-Since"), lm.clone()));
        }
    }
    let cond_refs: Vec<(&str, &str)> = cond
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();

    // 全 hop の送出 spec を observer で控える（net-inspector・architecture/02 §6.4）
    let mut capture = SpecCapture::default();
    let fetched = httpmin::fetch_with(
        connector,
        url,
        FetchOptions {
            jar: Some(jar),
            first_hop_headers: &cond_refs,
            observer: Some(&mut capture),
            egress: egress.as_deref_mut().map(|g| {
                g.document_initiated = redirected_from.is_some();
                g as &mut dyn EgressHook
            }),
            initial_spec: None,
            referer: referer.as_ref().map(|r| r as &dyn httpmin::RefererSource),
            method: if req.post.is_some() { httpmin::spec::Method::Post } else { httpmin::spec::Method::Get },
            body: req.post,
            initiator: initiator.as_ref(),
            top_level: req.top_level,
            redirected_from: redirected_from.as_ref(),
        },
    );
    // 自動の移動の印はこの取得の間だけ（次の取得・再送〔fetch_spec〕へ持ち越さない）
    if let Some(g) = egress {
        g.document_initiated = false;
    }
    let res = match fetched {
        Ok(r) => r,
        // egress gate 停止（redirect を追わず止めた）。gate hop の spec は guard 内に
        // 載っている（shell が take_pending_request で回収）。ここでは log に blocked を
        // honest に残す（capture＝止める前に送った hop の記述子。止めた hop は guard 側）。
        Err(FetchError::EgressBlocked) => {
            log_push(
                &mut log,
                url,
                url,
                Disposition::EgressBlocked,
                false,
                0,
                0,
                capture.take(),
            );
            return Err(FetchError::EgressBlocked);
        }
        // ネットエラーは Err のまま返す（stale-if-error はしない）。ここでは log push
        // だけ足し、persist_jar は通さない（現行挙動を保存＝設計レビュー Nit-1）。
        Err(e) => {
            log_push(
                &mut log,
                url,
                url,
                Disposition::Network,
                false,
                0,
                0,
                capture.take(),
            );
            return Err(e);
        }
    };

    // 304 → 保存 body を使い、メタを 304 の値で更新（architecture/02 §5.6）
    if res.status == 304 {
        if let (Some((key, _)), Some(mut e)) = (&keyed, entry.take()) {
            e.stored_at = now_unix;
            e.initial_age = cache::initial_age(res.header("age"), res.header("date"), now_unix);
            if let Some(cc_v) = res.header("cache-control") {
                let cc = cache::parse_cache_control(cc_v);
                e.no_cache = cc.no_cache;
                e.must_revalidate = cc.must_revalidate;
            }
            if res.header("cache-control").is_some() || res.header("expires").is_some() {
                let cc = cache::parse_cache_control(res.header("cache-control").unwrap_or(""));
                e.lifetime = cache::freshness_lifetime(
                    &cc,
                    res.header("date"),
                    res.header("expires"),
                    e.last_modified.as_deref(),
                    has_query(&e.url),
                    now_unix,
                );
            }
            if let Some(etag) = res.header("etag") {
                e.etag = Some(String::from(etag));
            }
            if let Some(lm) = res.header("last-modified") {
                e.last_modified = Some(String::from(lm));
            }
            store.put_volatile(key, &e.encode());
            touch_index(&mut index, key, e.body.len() as u64, now_unix);
            store.put_volatile(CACHE_INDEX_KEY, &cache::encode_index(&index));
            persist_jar(store, jar);
            let out = entry_to_response(&e);
            // 保存エントリありの 304 マージ＝ユーザーには status:200・保存 body が返る
            let (status, body_len, final_url) = (out.status, out.body.len(), out.final_url.clone());
            log_push(
                &mut log,
                url,
                &final_url,
                Disposition::NotModified,
                false, // 保存エントリの URL＝元 URL（redirect 応答は非キャッシュ）
                status,
                body_len,
                capture.take(),
            );
            return Ok(out);
        }
        // エントリ無しの 304（条件を送っていない＝サーバ不正）→ そのまま返す。
        // 保存 body は返らない（304 の空 body）ゆえ NotModified と偽らず、生の
        // 304 素通しを実態どおり Network/status=304/body=0 で記録（設計レビュー Minor-2）。
        persist_jar(store, jar);
        log_push(
            &mut log,
            url,
            &res.final_url,
            Disposition::Network,
            is_redirect(url, &res.final_url),
            res.status,
            res.body.len(),
            capture.take(),
        );
        return Ok(res);
    }

    // POST の成功（2xx・3xx）はその URL の保存を無効にする（RFC 9111 §4.4）
    if let Some((key, _)) = &post_key {
        if res.status < 400 && drop_index(&mut index, key) {
            store.remove(key);
            index_dirty = true;
        }
    }

    // 通常応答: 保存判定（architecture/02 §5.6 保存条件）
    if let Some((key, norm)) = &keyed {
        let final_norm = cache::normalize_url(&res.final_url);
        if final_norm.as_deref() != Some(norm.as_str()) {
            // redirect を経た→保存しない・既存エントリは無効化
            if drop_index(&mut index, key) {
                store.remove(key);
                index_dirty = true;
            }
        } else {
            let cc = cache::parse_cache_control(res.header("cache-control").unwrap_or(""));
            let storable = res.status == 200
                && !cc.no_store
                && cache::vary_allows_store(res.header("vary"))
                && res.body.len() <= MAX_CACHE_ENTRY_BYTES;
            let mut stored = false;
            if storable {
                let lifetime = cache::freshness_lifetime(
                    &cc,
                    res.header("date"),
                    res.header("expires"),
                    res.header("last-modified"),
                    has_query(norm),
                    now_unix,
                );
                let e = CacheEntry {
                    url: norm.clone(),
                    stored_at: now_unix,
                    initial_age: cache::initial_age(res.header("age"), res.header("date"), now_unix),
                    lifetime,
                    no_cache: cc.no_cache,
                    must_revalidate: cc.must_revalidate,
                    content_type: res.header("content-type").map(String::from),
                    etag: res.header("etag").map(String::from),
                    last_modified: res.header("last-modified").map(String::from),
                    body: res.body.clone(),
                };
                // 再利用手段が無いエントリ（lifetime 0・検証子なし・no-cache でもない）
                // は保存しない——次回も素の GET になるだけでディスクの無駄
                if e.lifetime > 0 || e.no_cache || e.has_validators() {
                    store.put_volatile(key, &e.encode());
                    touch_index(&mut index, key, e.body.len() as u64, now_unix);
                    for victim in cache::evict_lru(&mut index, MAX_CACHE_TOTAL_BYTES) {
                        store.remove(&victim);
                    }
                    index_dirty = true;
                    stored = true;
                }
            }
            if !stored && drop_index(&mut index, key) {
                // 差し替え不可（no-store・4xx 等）なら旧エントリを消す（stale 残置しない）
                store.remove(key);
                index_dirty = true;
            }
        }
    }
    if index_dirty {
        store.put_volatile(CACHE_INDEX_KEY, &cache::encode_index(&index));
    }
    persist_jar(store, jar);
    // 通常応答（redirect は正規化 URL 比較で判別＝末尾スラッシュ偽陽性を排除）。
    log_push(
        &mut log,
        url,
        &res.final_url,
        Disposition::Network,
        is_redirect(url, &res.final_url),
        res.status,
        res.body.len(),
        capture.take(),
    );
    Ok(res)
}

/// ログ済み/編集済み [`RequestSpec`] を **その spec のまま**再送する（architecture/02 §6.4 forward）。
///
/// キャッシュは読まない・書かない（再送は常にネットへ出る・ユーザー主導の side-channel）。
/// jar は通す（Set-Cookie は cookie-policy gate を経て保存し persist・hop0 の送出 cookie は spec に
/// 載っているぶんだけ）。ただし spec が `omit_credentials`（利用者が Cookie を外した）なら、連鎖の
/// 全 hop で jar を読みも書きもしない（T-27・httpmin `fetch_with`）。egress gate は掛けない
/// （ユーザーが明示的に選んだ再送）。
///
/// 再送は cache 検証子（`Source::Conditional`）を落とす: cache を迂回するのに If-None-Match 等を
/// 送るとサーバが 304（空 body）を返し得るが保存 body が無く「中身が空」になるため（設計レビュー
/// Minor-1）。落とした後の spec が実送出＝ログの spec と一致する（honest）。
///
/// hop0 は `initial_spec` で verbatim 送出（egress classify 対象外＝strip 済みは strip のまま）。
/// **`egress` を渡すと redirect 後続 hop（build_spec に戻り jar cookie が再付与され得る hop）が
/// egress 分類に掛かる**: 呼び手が `interactive=false` で渡せば cross-site 追跡 hop の cookie/
/// tracking param は `Strip` verdict で実際に除去される（設計レビュー Major-1 の cross-site leak を
/// enforce）。same-site 遷移は egress モデルで良性＝`Auto` ゆえ、omit でない再送なら jar の
/// cookie が付く（omit の再送は付かない＝T-27）。`None` を渡せば従来どおり無 gate（byte 同一）。
pub fn fetch_spec(
    store: &mut dyn StateStore,
    jar: &mut Jar,
    connector: &mut dyn Connector,
    now_unix: u64,
    spec: &RequestSpec,
    mut log: Option<&mut Vec<RequestRecord>>,
    egress: Option<&mut EgressGuard>,
) -> Result<FetchResponse, FetchError> {
    jar.set_now(now_unix);
    // cache 検証子を除去した clone を送る（cache 迂回ゆえ無意味・空 304 を避ける）
    let mut cleaned = spec.clone();
    cleaned.headers.retain(|h| h.source != Source::Conditional);
    // 送らないと選んだ Cookie・Deny の host への Cookie は再送でも送らない（記録した時点の写しに
    // 残っていても。T-38）。利用者が自分で書いた header（Source::Cookie でない）は触らない
    let host = cleaned.url.host.clone();
    let deny = jar.policy_for(&host) == CookiePolicy::Deny;
    for h in cleaned.headers.iter_mut().filter(|h| h.source == Source::Cookie) {
        h.value = if deny { String::new() } else { jar.drop_withheld(&host, &h.value).unwrap_or_default() };
    }
    cleaned.headers.retain(|h| h.source != Source::Cookie || !h.value.is_empty());
    let url = httpmin::spec::request_url(&cleaned);

    let mut capture = SpecCapture::default();
    let res = match httpmin::fetch_with(
        connector,
        &url,
        FetchOptions {
            jar: Some(jar),
            first_hop_headers: &[],
            observer: Some(&mut capture),
            egress: egress.map(|g| g as &mut dyn EgressHook),
            initial_spec: Some(&cleaned),
            referer: None, // 再送は spec が全て（Referer も spec に入っていれば載る）
            ..FetchOptions::default()
        },
    ) {
        Ok(r) => r,
        // ネットエラーは記録して Err のまま返す（persist しない＝通常 fetch のエラー時と対称）。
        // 呼び手が interactive=false で渡す限り EgressBlocked（Stop）は不発ゆえここには来ない
        // （将来 interactive=true 誤設定時のデバッグ手掛かり＝設計レビュー Nit）。
        Err(e) => {
            log_push(&mut log, &url, &url, Disposition::Network, false, 0, 0, capture.take());
            return Err(e);
        }
    };
    // Set-Cookie を保存（cookie-policy gate は Jar::store 内・Deny host は非保存）
    persist_jar(store, jar);
    log_push(
        &mut log,
        &url,
        &res.final_url,
        Disposition::Network,
        is_redirect(&url, &res.final_url),
        res.status,
        res.body.len(),
        capture.take(),
    );
    Ok(res)
}

/// 起動時の jar 復元（blob 破損は空 jar——architecture/02 §5.4）。
/// cookie 本体に続けて per-host ポリシー（architecture/02 §6.2）も別キーから復元する。
pub fn load_jar(store: &dyn StateStore, now_unix: u64) -> Jar {
    let mut jar = match store.get(COOKIES_KEY) {
        Some(blob) => Jar::deserialize(&blob, now_unix),
        None => Jar::new(),
    };
    if let Some(blob) = store.get(COOKIE_POLICY_KEY) {
        jar.load_policies(&blob);
    }
    jar
}

fn persist_jar(store: &mut dyn StateStore, jar: &mut Jar) {
    if jar.is_dirty() {
        store.put(COOKIES_KEY, &jar.serialize());
        jar.clear_dirty();
    }
}

/// cookie ポリシーテーブルを永続化して policy_dirty を落とす（`persist_jar` と同型・
/// cookie 本体 blob とは別キー）。呼び手は set_cookie_policy（hal 実装）。
pub fn persist_cookie_policy(store: &mut dyn StateStore, jar: &mut Jar) {
    if jar.is_policy_dirty() {
        store.put(COOKIE_POLICY_KEY, &jar.serialize_policies());
        jar.clear_policy_dirty();
    }
}

fn load_index(store: &dyn StateStore) -> Vec<cache::IndexEntry> {
    store
        .get(CACHE_INDEX_KEY)
        .map(|b| cache::decode_index(&b))
        .unwrap_or_default()
}

fn touch_index(index: &mut Vec<cache::IndexEntry>, key: &str, size: u64, now: u64) {
    match index.iter_mut().find(|e| e.key == key) {
        Some(e) => {
            e.size = size;
            e.last_access = now;
        }
        None => index.push(cache::IndexEntry {
            key: key.to_string(),
            size,
            last_access: now,
        }),
    }
}

fn drop_index(index: &mut Vec<cache::IndexEntry>, key: &str) -> bool {
    let before = index.len();
    index.retain(|e| e.key != key);
    index.len() != before
}

fn entry_to_response(e: &CacheEntry) -> FetchResponse {
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(ct) = &e.content_type {
        headers.push((String::from("Content-Type"), ct.clone()));
    }
    FetchResponse {
        status: 200,
        headers,
        body: e.body.clone(),
        final_url: e.url.clone(),
        post_result: false,
    }
}

fn has_query(url: &str) -> bool {
    urlmin::Url::parse(url).is_some_and(|u| u.query.is_some())
}

#[cfg(test)]
mod tests;
