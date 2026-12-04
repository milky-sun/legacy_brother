//! HTTP キャッシュ — RFC 9111 サブセット（私的 UA キャッシュ）。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §5.6。
//! エントリ書式・freshness 計算・index/eviction 判定の純粋計算のみ
//! （StateStore への読み書きは lib.rs の合成 fetch が行う）。

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use urlmin::Url;

use crate::cookie::parse_cookie_date;
use storemin::{escape_field, unescape_field};

// ---- 稼働に効く値（architecture/02 §5.8） ----

/// 1 エントリの body 上限（超過は保存しないだけ）
pub const MAX_CACHE_ENTRY_BYTES: usize = 4 * 1024 * 1024;
/// キャッシュ全体（body 合計）の上限
pub const MAX_CACHE_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// heuristic freshness の割合（(Date - Last-Modified) の 10%——RFC 9111 §4.2.2 例示値）
pub const HEURISTIC_FRACTION: u64 = 10;
/// heuristic freshness の上限（24h・慣行値）
pub const HEURISTIC_MAX_SECS: u64 = 86400;

/// 保存キー（architecture/02 §5.6。`/` を使わないのは hal-host Storage のキー字種制限）
pub const CACHE_INDEX_KEY: &str = "cache_index";

/// Cache-Control の解釈結果（使う指示のみ・未知は無視）
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CacheControl {
    pub max_age: Option<u64>,
    pub no_store: bool,
    pub no_cache: bool,
    pub must_revalidate: bool,
}

pub fn parse_cache_control(v: &str) -> CacheControl {
    let mut cc = CacheControl::default();
    for directive in v.split(',') {
        let d = directive.trim();
        let (name, value) = match d.find('=') {
            Some(i) => (&d[..i], d[i + 1..].trim_matches('"')),
            None => (d, ""),
        };
        if name.eq_ignore_ascii_case("max-age") {
            cc.max_age = value.parse().ok();
        } else if name.eq_ignore_ascii_case("no-store") {
            cc.no_store = true;
        } else if name.eq_ignore_ascii_case("no-cache") {
            cc.no_cache = true;
        } else if name.eq_ignore_ascii_case("must-revalidate") {
            cc.must_revalidate = true;
        }
        // private は私的 UA キャッシュなので保存可（RFC 9111 §3）・s-maxage は共有向けで無視
    }
    cc
}

/// キャッシュエントリ（メタ＋body）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    /// 正規化済みの完全 URL（hash 衝突の照合用）
    pub url: String,
    pub stored_at: u64,
    /// 応答 Age ヘッダ由来（中間キャッシュ経由の過大フレッシュ判定防止）
    pub initial_age: u64,
    /// 計算済み freshness lifetime（秒）
    pub lifetime: u64,
    pub no_cache: bool,
    /// 予約フィールド: 現実装は全エントリで「stale＝必ず検証・ネットエラー時に
    /// stale を返さない」ため must-revalidate は恒等（stale-if-error 導入時に参照）
    pub must_revalidate: bool,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub body: Vec<u8>,
}

impl CacheEntry {
    /// 現在の age（RFC 9111 §4.2.3 の簡略——保存時刻基準＋initial_age）
    pub fn current_age(&self, now: u64) -> u64 {
        now.saturating_sub(self.stored_at)
            .saturating_add(self.initial_age)
    }

    /// fresh か（no_cache は常に検証——fresh 扱いしない）
    pub fn is_fresh(&self, now: u64) -> bool {
        !self.no_cache && self.current_age(now) < self.lifetime
    }

    pub fn has_validators(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }

    /// blob へ（テキストヘッダ部＋空行＋body——architecture/02 §5.6）
    pub fn encode(&self) -> Vec<u8> {
        let opt = |v: &Option<String>| match v {
            Some(s) => escape_field(s),
            None => String::from("-"),
        };
        let head = format!(
            "v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n\n",
            escape_field(&self.url),
            self.stored_at,
            self.initial_age,
            self.lifetime,
            u8::from(self.no_cache),
            u8::from(self.must_revalidate),
            opt(&self.content_type),
            opt(&self.etag),
            opt(&self.last_modified),
        );
        let mut out = head.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }

    /// blob から。壊れていれば None（呼び手がエントリ破棄＝自己修復）
    pub fn decode(data: &[u8]) -> Option<CacheEntry> {
        // ヘッダ部は "\n\n" まで（body はバイナリなので位置で切る）
        let sep = data.windows(2).position(|w| w == b"\n\n")?;
        let head = core::str::from_utf8(&data[..sep]).ok()?;
        let body = data[sep + 2..].to_vec();
        let mut it = head.lines();
        if it.next() != Some("v1") {
            return None;
        }
        let url = unescape_field(it.next()?)?;
        let stored_at = it.next()?.parse().ok()?;
        let initial_age = it.next()?.parse().ok()?;
        let lifetime = it.next()?.parse().ok()?;
        let no_cache = it.next()? == "1";
        let must_revalidate = it.next()? == "1";
        let opt = |s: &str| -> Option<Option<String>> {
            if s == "-" {
                Some(None)
            } else {
                unescape_field(s).map(Some)
            }
        };
        let content_type = opt(it.next()?)?;
        let etag = opt(it.next()?)?;
        let last_modified = opt(it.next()?)?;
        if it.next().is_some() {
            return None;
        }
        Some(CacheEntry {
            url,
            stored_at,
            initial_age,
            lifetime,
            no_cache,
            must_revalidate,
            content_type,
            etag,
            last_modified,
            body,
        })
    }
}

/// freshness lifetime の計算（RFC 9111 §4.2 サブセット。優先順は architecture/02 §5.6）。
/// now＝保存時刻（Date 欠落時の代用）。
pub fn freshness_lifetime(
    cc: &CacheControl,
    date: Option<&str>,
    expires: Option<&str>,
    last_modified: Option<&str>,
    has_query: bool,
    now: u64,
) -> u64 {
    if let Some(ma) = cc.max_age {
        return ma;
    }
    let date_unix = date.and_then(parse_http_date).unwrap_or(now);
    if let Some(exp) = expires {
        // 不正な Expires は「既に失効」扱い（RFC 9111 §5.3）
        let exp_unix = parse_http_date(exp).unwrap_or(0);
        return exp_unix.saturating_sub(date_unix);
    }
    // heuristic（明示なし・Last-Modified あり・query 無しのみ）
    if !has_query {
        if let Some(lm) = last_modified.and_then(parse_http_date) {
            let delta = date_unix.saturating_sub(lm);
            return (delta / HEURISTIC_FRACTION).min(HEURISTIC_MAX_SECS);
        }
    }
    0
}

/// HTTP 日付（IMF-fixdate 他）。cookie-date と同じトークン走査で拾える
pub fn parse_http_date(s: &str) -> Option<u64> {
    parse_cookie_date(s)
}

/// Vary の保存可否（Accept-Encoding のみ許容——送出ヘッダ固定のため他は照合不能）
pub fn vary_allows_store(vary: Option<&str>) -> bool {
    match vary {
        None => true,
        Some(v) => v
            .split(',')
            .all(|t| t.trim().eq_ignore_ascii_case("accept-encoding")),
    }
}

/// キャッシュキー: 既定ポートを剥がした正規化 URL の FNV-1a 64bit。
/// http(s) 以外・parse 不能は None（＝キャッシュ対象外）。
pub fn cache_key(url: &str) -> Option<(String, String)> {
    let normalized = normalize_url(url)?;
    let hash = fnv1a64(normalized.as_bytes());
    Some((format!("cache_{hash:016x}"), normalized))
}

/// 既定ポート（http:80／https:443）を落とした表示形（urlmin は明示ポートを保持するため）
pub fn normalize_url(url: &str) -> Option<String> {
    let mut u = Url::parse(url)?;
    match (u.scheme.as_str(), u.port) {
        ("http", Some(80)) | ("https", Some(443)) => u.port = None,
        ("http" | "https", _) => {}
        _ => return None,
    }
    Some(format!("{u}"))
}

fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// ---- index（eviction 用の台帳） ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub key: String,
    pub size: u64,
    pub last_access: u64,
}

/// index blob → 台帳（破損行 skip・v1 以外は空＝全損でも自己修復）
pub fn decode_index(data: &[u8]) -> Vec<IndexEntry> {
    let Ok(text) = core::str::from_utf8(data) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    if lines.next() != Some("v1") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 3 {
            continue;
        }
        let (Ok(size), Ok(last_access)) = (f[1].parse(), f[2].parse()) else {
            continue;
        };
        if f[0].is_empty() {
            continue;
        }
        out.push(IndexEntry {
            key: f[0].to_string(),
            size,
            last_access,
        });
    }
    out
}

pub fn encode_index(entries: &[IndexEntry]) -> Vec<u8> {
    let mut out = String::from("v1\n");
    for e in entries {
        out.push_str(&format!("{}\t{}\t{}\n", e.key, e.size, e.last_access));
    }
    out.into_bytes()
}

/// 合計が上限を超えていれば LRU で削るキーを選ぶ（台帳からも除去して返す）
pub fn evict_lru(entries: &mut Vec<IndexEntry>, total_max: u64) -> Vec<String> {
    let mut victims = Vec::new();
    let mut total: u64 = entries.iter().map(|e| e.size).sum();
    while total > total_max && !entries.is_empty() {
        let i = entries
            .iter()
            .enumerate()
            .min_by_key(|(_, e)| e.last_access)
            .map(|(i, _)| i)
            .unwrap_or(0);
        let e = entries.remove(i);
        total -= e.size;
        victims.push(e.key);
    }
    victims
}
