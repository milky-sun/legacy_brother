//! fetchmin 単体テスト（implement/14 付録 A-1 の列挙を網羅）。

use super::*;
use crate::cache::*;
use crate::cookie::*;
use httpmin::{Stream, StreamError};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use urlmin::Url;

const NOW: u64 = 1_700_000_000;

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn jar_at(now: u64) -> Jar {
    let mut j = Jar::new();
    j.set_now(now);
    j
}

// ==== cookie: parse・受理規則 ====

#[test]
fn cookie_basic_attributes() {
    let mut j = jar_at(NOW);
    j.store_from(
        &url("https://www.example.com/a/b"),
        "sid=abc; Max-Age=100; Path=/a; Secure; HttpOnly; SameSite=Lax",
    );
    assert_eq!(j.len(), 1);
    let h = j.header_for(&url("https://www.example.com/a/x")).unwrap();
    assert_eq!(h, "sid=abc");
    // host_only: サブドメイン違いには送らない
    assert!(j.header_for(&url("https://sub.www.example.com/a/")).is_none());
    // Secure: http には送らない
    assert!(j.header_for(&url("http://www.example.com/a/")).is_none());
    // Path: /a の外には送らない
    assert!(j.header_for(&url("https://www.example.com/b")).is_none());
}

#[test]
fn cookie_domain_attribute_subdomain() {
    let mut j = jar_at(NOW);
    j.store_from(
        &url("https://www.example.com/"),
        "t=1; Domain=example.com; Max-Age=100",
    );
    // Domain 属性つき→サブドメインにも送る（先頭ドットは剥がす仕様）
    assert!(j.header_for(&url("https://sub.example.com/")).is_some());
    assert!(j.header_for(&url("https://example.com/")).is_some());
    // 無関係ホストには送らない（サフィックス偽装 notexample.com も拒否）
    assert!(j.header_for(&url("https://notexample.com/")).is_none());
}

#[test]
fn cookie_rejections() {
    let mut j = jar_at(NOW);
    // 受信ホストと domain-match しない Domain は Cookie ごと拒否
    j.store_from(&url("https://a.example.com/"), "x=1; Domain=other.com");
    // TLD 直指定
    j.store_from(&url("https://a.example.com/"), "x=1; Domain=com");
    // IP ホストは完全一致のみ（部分一致拒否）
    j.store_from(&url("http://192.168.0.1/"), "x=1; Domain=168.0.1");
    // Secure 属性を平文経由で
    j.store_from(&url("http://a.example.com/"), "x=1; Secure");
    // name 空
    j.store_from(&url("https://a.example.com/"), "=1");
    // 制御文字
    j.store_from(&url("https://a.example.com/"), "x=a\u{1}b");
    assert!(j.is_empty());
    // IP ホストの完全一致は受理
    j.store_from(&url("http://192.168.0.1/"), "x=1; Domain=192.168.0.1");
    assert_eq!(j.len(), 1);
}

#[test]
fn secure_cookie_not_overwritable_from_plaintext() {
    // https で入れた Secure Cookie を、平文の Set-Cookie が
    // 上書き（注入）も削除もできない（RFC 6265bis secure 保護）
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/"), "sid=real; Secure; Max-Age=100");
    j.store_from(&url("http://e.com/"), "sid=evil");
    j.store_from(&url("http://e.com/"), "sid=x; Max-Age=0"); // 削除指示も無効
    let h = j.header_for(&url("https://e.com/")).unwrap();
    assert_eq!(h, "sid=real");
    // https からの上書きは正当
    j.store_from(&url("https://e.com/"), "sid=new; Secure; Max-Age=100");
    assert_eq!(j.header_for(&url("https://e.com/")).unwrap(), "sid=new");
}

#[test]
fn cookie_date_huge_year_no_overflow() {
    // 巨大年はオーバーフローさせず None（debug の overflow panic も踏まない）
    assert_eq!(parse_cookie_date("01 Jan 1000000000000 00:00:00"), None);
    assert!(parse_cookie_date("01 Jan 9999 23:59:59").is_some());
    assert_eq!(parse_cookie_date("01 Jan 10000 00:00:00"), None);
}

#[test]
fn cookie_oversized_rejected() {
    let mut j = jar_at(NOW);
    let big = "v".repeat(MAX_COOKIE_BYTES);
    j.store_from(&url("https://e.com/"), &format!("n={big}"));
    assert!(j.is_empty());
}

#[test]
fn cookie_max_age_overrides_expires_and_deletes() {
    let mut j = jar_at(NOW);
    j.store_from(
        &url("https://e.com/"),
        "a=1; Expires=Sun, 06 Nov 1994 08:49:37 GMT; Max-Age=100",
    );
    assert_eq!(j.len(), 1, "Max-Age 優先で未失効");
    // Max-Age=0 は削除指示
    j.store_from(&url("https://e.com/"), "a=1; Max-Age=0");
    assert!(j.is_empty());
}

#[test]
fn cookie_session_vs_persistent_serialization() {
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/"), "sess=1");
    j.store_from(&url("https://e.com/"), "persist=2; Max-Age=1000");
    // escape 対象（%）を含む値。TAB/改行は受理規則（制御文字拒否）で jar に入らない
    j.store_from(&url("https://e.com/"), "quirky=a%b; Max-Age=1000");
    let blob = j.serialize();
    let j2 = Jar::deserialize(&blob, NOW);
    // session cookie は永続化されない
    assert_eq!(j2.len(), 2);
    let mut j2 = j2;
    j2.set_now(NOW);
    let h = j2.header_for(&url("https://e.com/")).unwrap();
    assert!(h.contains("persist=2"));
    assert!(h.contains("quirky=a%b"));
    assert!(!h.contains("sess"));
}

// ==== cookie: per-host ポリシー gate（architecture/02 §6.2・cookie-policy） ====

#[test]
fn cookie_policy_deny_blocks_send_and_receive() {
    use crate::policy::CookiePolicy;
    let mut j = jar_at(NOW);
    // 先に cookie を仕込んでから Deny を掛ける（既存分の送出も止まる）
    j.store_from(&url("https://e.com/"), "sid=1; Max-Age=1000");
    assert_eq!(j.len(), 1);
    j.set_policy("e.com", CookiePolicy::Deny);
    // 送出しない
    assert!(j.header_for(&url("https://e.com/")).is_none(), "Deny は送出しない");
    // 受理しない（no-op・保管数不変）
    j.store_from(&url("https://e.com/"), "new=2; Max-Age=1000");
    assert_eq!(j.len(), 1, "Deny は Set-Cookie を受理しない");
    // 別 host は影響を受けない（host 完全一致キー）
    j.store_from(&url("https://other.com/"), "ok=1; Max-Age=1000");
    assert!(j.header_for(&url("https://other.com/")).is_some());
}

#[test]
fn cookie_policy_session_only_downgrades_persistence() {
    use crate::policy::CookiePolicy;
    let mut j = jar_at(NOW);
    j.set_policy("e.com", CookiePolicy::SessionOnly);
    // 永続指定でも受理・送出はされる（in-session で使える）
    j.store_from(&url("https://e.com/"), "p=1; Max-Age=1000");
    assert_eq!(j.header_for(&url("https://e.com/")).as_deref(), Some("p=1"));
    // だが serialize には載らない（session へ降格＝永続しない）
    let blob = j.serialize();
    let j2 = Jar::deserialize(&blob, NOW);
    assert!(j2.is_empty(), "SessionOnly は永続化されない");
}

#[test]
fn cookie_policy_session_only_still_deletes() {
    use crate::policy::CookiePolicy;
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/"), "x=1; Max-Age=1000");
    assert_eq!(j.len(), 1);
    j.set_policy("e.com", CookiePolicy::SessionOnly);
    // 削除指示（Max-Age=0）は SessionOnly でも生存させず削除する（将来失効のみ降格）
    j.store_from(&url("https://e.com/"), "x=1; Max-Age=0");
    assert!(j.is_empty(), "削除指示は SessionOnly でも削除される");
}

#[test]
fn cookie_policy_allow_is_default_and_non_regressive() {
    use crate::policy::CookiePolicy;
    let mut j = jar_at(NOW);
    // 未設定＝既定 Allow＝現挙動
    assert_eq!(j.policy_for("e.com"), CookiePolicy::Allow);
    j.store_from(&url("https://e.com/"), "a=1; Max-Age=1000");
    assert_eq!(j.header_for(&url("https://e.com/")).as_deref(), Some("a=1"));
    // 明示 Allow はエントリを持たない（policy_list に載らない）
    j.set_policy("e.com", CookiePolicy::Allow);
    assert!(j.policy_list().is_empty());
}

#[test]
fn cookie_policy_serialize_roundtrip_and_corruption() {
    use crate::policy::CookiePolicy;
    let mut j = jar_at(NOW);
    j.set_policy("deny.com", CookiePolicy::Deny);
    j.set_policy("sess.com", CookiePolicy::SessionOnly);
    j.set_policy("allow.com", CookiePolicy::Allow); // 既定＝書かれない
    let blob = j.serialize_policies();
    let mut j2 = Jar::new();
    j2.load_policies(&blob);
    assert_eq!(j2.policy_for("deny.com"), CookiePolicy::Deny);
    assert_eq!(j2.policy_for("sess.com"), CookiePolicy::SessionOnly);
    assert_eq!(j2.policy_for("allow.com"), CookiePolicy::Allow); // 既定へ
    // 非既定 2 件のみ・安定順
    assert_eq!(
        j2.policy_list(),
        vec![
            (String::from("deny.com"), CookiePolicy::Deny),
            (String::from("sess.com"), CookiePolicy::SessionOnly),
        ]
    );
    assert!(!j2.is_policy_dirty(), "復元は変更でない");
    // 破損行・未知トークンは skip
    let mut j3 = Jar::new();
    j3.load_policies(b"deny.com\tdeny\nbroken\nx.com\tbogus\n");
    assert_eq!(j3.policy_for("deny.com"), CookiePolicy::Deny);
    assert_eq!(j3.policy_for("x.com"), CookiePolicy::Allow, "未知トークンは skip");
}

#[test]
fn cookie_views_hide_values() {
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/a"), "sid=secret; Path=/a; Max-Age=1000; Secure; HttpOnly");
    j.store_from(&url("https://e.com/"), "sess=x");
    let views = j.views();
    assert_eq!(views.len(), 2);
    let persistent = views.iter().find(|v| v.name == "sid").unwrap();
    assert_eq!(persistent.domain, "e.com");
    assert_eq!(persistent.path, "/a");
    assert!(persistent.secure && persistent.http_only && !persistent.session);
    let session = views.iter().find(|v| v.name == "sess").unwrap();
    assert!(session.session, "expiry 無しは session");
    // 値は CookieView に含まれない（型に value フィールドが無い＝コンパイル時保証）
}

#[test]
fn cookie_deserialize_tolerates_corruption() {
    let good = {
        let mut j = jar_at(NOW);
        j.store_from(&url("https://e.com/"), "a=1; Max-Age=1000");
        String::from_utf8(j.serialize()).unwrap()
    };
    let blob = format!("{good}broken line\nx\ty\tz\n");
    let j = Jar::deserialize(blob.as_bytes(), NOW);
    assert_eq!(j.len(), 1, "破損行は捨てて正常行は生かす");
    // バージョン不一致は空
    assert!(Jar::deserialize(b"v9\nanything", NOW).is_empty());
    // 非 UTF-8 は空
    assert!(Jar::deserialize(&[0xff, 0xfe], NOW).is_empty());
}

#[test]
fn cookie_empty_path_overrides_earlier_path() {
    // RFC 6265 §5.2.4・§5.3: 最後の Path が効き、空の Path は default-path を意味する
    // （http-state PATH0030・T-19）。前の `/dog` を残すと /dog 以外へ送らなくなる。
    let mut j = jar_at(NOW);
    j.store_from(&url("http://e.com/cookie-parser"), "foo=bar; path=/dog; path=");
    assert_eq!(j.header_for(&url("http://e.com/cookie-parser-result")).as_deref(), Some("foo=bar"));
    // `/` で始まらない値も default-path
    let mut j = jar_at(NOW);
    j.store_from(&url("http://e.com/a/b"), "x=1; path=/a/b/c; path=rel");
    assert_eq!(j.header_for(&url("http://e.com/a/z")).as_deref(), Some("x=1"));
}

#[test]
fn cookie_send_order_path_then_created() {
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/a/b/"), "later=1; Path=/; Max-Age=100");
    let mut j2 = jar_at(NOW + 1);
    // created の昇順を試すため同 jar に時刻を進めて追加
    j.set_now(NOW + 1);
    j.store_from(&url("https://e.com/a/b/"), "deep=2; Path=/a/b; Max-Age=100");
    j.store_from(&url("https://e.com/a/b/"), "mid=3; Path=/a; Max-Age=100");
    let h = j.header_for(&url("https://e.com/a/b/c")).unwrap();
    // path 長降順 → deep, mid, later（later が最古だが path 最短）
    assert_eq!(h, "deep=2; mid=3; later=1");
    let _ = &mut j2;
}

#[test]
fn cookie_limits_per_domain_and_total_lru() {
    let mut j = jar_at(NOW);
    // per-domain: 51 個入れると LRU（最古 last_access）が消える
    for i in 0..=MAX_COOKIES_PER_DOMAIN {
        j.set_now(NOW + i as u64);
        j.store_from(&url("https://d.com/"), &format!("c{i}=v; Max-Age=9999"));
    }
    assert_eq!(j.len(), MAX_COOKIES_PER_DOMAIN);
    j.set_now(NOW + 1000);
    let h = j.header_for(&url("https://d.com/")).unwrap();
    assert!(!h.contains("c0="), "最古の c0 が evict される");
    assert!(h.contains("c1="));

    // total: ドメインを散らして 600 超え
    let mut j = jar_at(NOW);
    for i in 0..MAX_COOKIES_TOTAL + 10 {
        j.set_now(NOW + i as u64);
        j.store_from(
            &url(&format!("https://site{i}.com/")),
            "t=v; Max-Age=9999",
        );
    }
    assert_eq!(j.len(), MAX_COOKIES_TOTAL);
}

#[test]
fn cookie_expired_purged_on_store() {
    let mut j = jar_at(NOW);
    j.store_from(&url("https://e.com/"), "a=1; Max-Age=10");
    j.set_now(NOW + 100); // a は失効済み
    j.store_from(&url("https://e.com/"), "b=2; Max-Age=100");
    assert_eq!(j.len(), 1);
    assert!(j.header_for(&url("https://e.com/")).unwrap().starts_with("b="));
}

// ==== cookie: 日付 parse ====

#[test]
fn cookie_date_three_formats() {
    // IMF-fixdate / rfc850 / asctime が同一時刻に解ける
    let expect = parse_cookie_date("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
    assert_eq!(expect, 784_111_777);
    assert_eq!(
        parse_cookie_date("Sunday, 06-Nov-94 08:49:37 GMT"),
        Some(expect)
    );
    assert_eq!(parse_cookie_date("Sun Nov  6 08:49:37 1994"), Some(expect));
}

#[test]
fn cookie_date_two_digit_years_and_invalid() {
    // 2 桁年: 70-99→1900 台・00-69→2000 台
    assert_eq!(
        parse_cookie_date("01-Jan-70 00:00:00 GMT"),
        Some(0),
        "1970"
    );
    assert!(parse_cookie_date("01-Jan-69 00:00:00 GMT").unwrap() > 0); // 2069
    assert_eq!(parse_cookie_date("garbage"), None);
    assert_eq!(parse_cookie_date("32 Jan 2020 00:00:00"), None); // day 範囲外
    assert_eq!(parse_cookie_date("01 Jan 1500 00:00:00"), None); // 1601 未満
}

// ==== cache: freshness・Vary・書式 ====

#[test]
fn cache_control_parse() {
    let cc = parse_cache_control("max-age=60, no-cache, must-revalidate, private");
    assert_eq!(cc.max_age, Some(60));
    assert!(cc.no_cache && cc.must_revalidate && !cc.no_store);
    let cc = parse_cache_control("No-Store, max-age=\"30\"");
    assert!(cc.no_store);
    assert_eq!(cc.max_age, Some(30));
}

#[test]
fn http_date_accepts_only_the_three_formats() {
    // RFC 9110 §5.6.7 の 3 形式は同じ時刻になる
    let imf = parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT", NOW).unwrap();
    assert_eq!(imf, 784_111_777);
    assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT", NOW), Some(imf));
    assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994", NOW), Some(imf));
    assert_eq!(parse_http_date("sun, 06 nov 1994 08:49:37 gmt", NOW), Some(imf), "名前の大小文字は問わない");
    // 不正（cache-tests expires-parse の各形）は None＝Expires なら過去扱い
    for bad in [
        "Thu, 18 Aug 2050 02:01:18 UTC",
        "Thu, 18 Aug 50 02:01:18 GMT",
        "Thu 18 Aug 2050 02:01:18 GMT",
        "Thu,  18 Aug 2050 02:01:18 GMT",
        "Thu, 18-Aug-2050 02:01:18 GMT",
        "Thu, 18 Aug 2050 2:01:18 GMT",
        "Thu, 18 Aug 2050 02:01:18 AEST",
        "0",
        "",
    ] {
        assert_eq!(parse_http_date(bad, NOW), None, "{bad:?}");
    }
    // rfc850 の 2 桁年: 50 年より先に見えなければ今世紀（NOW は 2023 年）
    let y2070 = parse_http_date("Friday, 01-Jan-70 00:00:00 GMT", NOW).unwrap();
    assert_eq!(y2070, 3_155_760_000, "2070 年＝未来として読む");
    assert_eq!(parse_http_date("Tuesday, 01-Jan-80 00:00:00 GMT", NOW), Some(315_532_800), "2080 は 50 年超＝1980");
}

#[test]
fn delta_seconds_and_age_parsing() {
    assert_eq!(parse_cache_control("max-age=18446744073709551616").max_age, Some(2_147_483_648));
    assert_eq!(parse_cache_control("max-age=100a").max_age, None);
    assert_eq!(parse_cache_control("max-age=1.5").max_age, None);
    assert_eq!(parse_age(Some("18446744073709551616")), 2_147_483_648);
    assert_eq!(parse_age(Some("7200, 0")), 7200, "リストは先頭（RFC 9111 §5.1）");
    assert_eq!(parse_age(Some("3600a")), 0, "不正は無視");
    assert_eq!(parse_age(None), 0);
    // corrected_initial_age = max(受け取り時刻 − Date, Age)
    let d = "Sun, 06 Nov 1994 08:49:37 GMT";
    let at = parse_http_date(d, NOW).unwrap();
    assert_eq!(initial_age(None, Some(d), at + 7200), 7200);
    assert_eq!(initial_age(Some("9000"), Some(d), at + 7200), 9000);
    assert_eq!(initial_age(None, Some(d), at - 60), 0, "Date が未来（時計のずれ）なら 0");
    assert_eq!(initial_age(Some("5"), Some("bogus"), at), 5);
}

#[test]
fn cache_freshness_priority() {
    let date = "Sun, 06 Nov 1994 08:49:37 GMT";
    let date_unix = parse_http_date(date, NOW).unwrap();
    // max-age 最優先
    let cc = parse_cache_control("max-age=60");
    assert_eq!(
        freshness_lifetime(&cc, Some(date), Some("Sun, 06 Nov 1994 09:49:37 GMT"), None, false, NOW),
        60
    );
    // Expires - Date
    let none = CacheControl::default();
    assert_eq!(
        freshness_lifetime(&none, Some(date), Some("Sun, 06 Nov 1994 09:49:37 GMT"), None, false, NOW),
        3600
    );
    // 不正 Expires は失効扱い（0）
    assert_eq!(
        freshness_lifetime(&none, Some(date), Some("bogus"), None, false, NOW),
        0
    );
    // heuristic: (Date - LM) の 10%
    let lm_unix = date_unix - 10_000;
    let lm = "Sun, 06 Nov 1994 06:02:57 GMT"; // date - 10000s
    assert_eq!(parse_http_date(lm, NOW), Some(lm_unix));
    assert_eq!(freshness_lifetime(&none, Some(date), None, Some(lm), false, NOW), 1000);
    // query 付きは heuristic 無効
    assert_eq!(freshness_lifetime(&none, Some(date), None, Some(lm), true, NOW), 0);
    // heuristic 上限 24h（LM が 14 年前 → 10% は 24h を大きく超える）
    assert_eq!(
        freshness_lifetime(&none, Some(date), None, Some("Thu, 06 Nov 1980 08:49:37 GMT"), false, NOW),
        HEURISTIC_MAX_SECS
    );
    // epoch 前の日付は parse 不能 → heuristic 不成立で 0
    assert_eq!(
        freshness_lifetime(&none, Some(date), None, Some("Fri, 06 Nov 1964 08:49:37 GMT"), false, NOW),
        0
    );
}

#[test]
fn cache_vary_rules() {
    assert!(vary_allows_store(None));
    assert!(vary_allows_store(Some("Accept-Encoding")));
    assert!(vary_allows_store(Some(" accept-encoding ")));
    assert!(!vary_allows_store(Some("Accept-Encoding, Cookie")));
    assert!(!vary_allows_store(Some("*")));
}

#[test]
fn cache_entry_roundtrip_with_binary_body() {
    let e = CacheEntry {
        url: String::from("https://e.com/"),
        stored_at: NOW,
        initial_age: 3,
        lifetime: 60,
        no_cache: false,
        must_revalidate: true,
        content_type: Some(String::from("text/html; charset=utf-8")),
        etag: Some(String::from("W/\"abc\"")),
        last_modified: None,
        body: b"\n\nbinary\x00body\n\n".to_vec(), // body 内の空行が sep と衝突しない
    };
    let decoded = CacheEntry::decode(&e.encode()).unwrap();
    assert_eq!(decoded, e);
    // 破損 blob は None
    assert_eq!(CacheEntry::decode(b"v1\nbroken"), None);
    assert_eq!(CacheEntry::decode(b""), None);
}

#[test]
fn cache_key_normalizes_default_port() {
    let (k1, n1) = cache_key("http://e.com/a").unwrap();
    let (k2, n2) = cache_key("http://e.com:80/a").unwrap();
    assert_eq!(k1, k2);
    assert_eq!(n1, n2);
    let (k3, _) = cache_key("http://e.com:8080/a").unwrap();
    assert_ne!(k1, k3, "非既定ポートは別キー");
    assert!(cache_key("file:///x").is_none());
    assert!(k1.starts_with("cache_"));
}

#[test]
fn cache_index_roundtrip_and_evict() {
    let mut idx = vec![
        IndexEntry { key: String::from("cache_a"), size: 10, last_access: 5 },
        IndexEntry { key: String::from("cache_b"), size: 10, last_access: 1 },
        IndexEntry { key: String::from("cache_c"), size: 10, last_access: 3 },
    ];
    let decoded = decode_index(&encode_index(&idx));
    assert_eq!(decoded, idx);
    // 上限 15 → 合計 30 から LRU 順（b, c）で 2 件退避
    let victims = evict_lru(&mut idx, 15);
    assert_eq!(victims, vec![String::from("cache_b"), String::from("cache_c")]);
    assert_eq!(idx.len(), 1);
    // 破損は空から
    assert!(decode_index(b"junk").is_empty());
}

// ==== 合成 fetch（モック Connector＋StateStore） ====

struct MockStream {
    input: Vec<u8>,
    pos: usize,
    written: Rc<RefCell<Vec<u8>>>,
}

impl Stream for MockStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, StreamError> {
        if self.pos >= self.input.len() {
            return Ok(0);
        }
        let n = (self.input.len() - self.pos).min(buf.len());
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
    responses: VecDeque<Vec<u8>>,
    requests: Vec<Rc<RefCell<Vec<u8>>>>,
}

impl MockConnector {
    fn new(responses: Vec<&str>) -> Self {
        MockConnector {
            responses: responses.iter().map(|s| s.as_bytes().to_vec()).collect(),
            requests: Vec::new(),
        }
    }
    fn request_text(&self, i: usize) -> String {
        String::from_utf8(self.requests[i].borrow().clone()).unwrap()
    }
    fn hits(&self) -> usize {
        self.requests.len()
    }
}

impl httpmin::Connector for MockConnector {
    fn connect(
        &mut self,
        _host: &str,
        _port: u16,
        _tls: bool,
    ) -> Result<Box<dyn Stream>, StreamError> {
        let input = self.responses.pop_front().ok_or(StreamError::Connect)?;
        let written = Rc::new(RefCell::new(Vec::new()));
        self.requests.push(written.clone());
        Ok(Box::new(MockStream { input, pos: 0, written }))
    }
}

#[derive(Default)]
struct MockStore {
    map: Vec<(String, Vec<u8>)>,
}

impl StateStore for MockStore {
    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.map.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }
    fn put(&mut self, key: &str, value: &[u8]) {
        match self.map.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value.to_vec(),
            None => self.map.push((String::from(key), value.to_vec())),
        }
    }
    fn remove(&mut self, key: &str) {
        self.map.retain(|(k, _)| k != key);
    }
}

impl MockStore {
    fn cache_entry_count(&self) -> usize {
        self.map
            .iter()
            .filter(|(k, _)| k.starts_with("cache_") && k != CACHE_INDEX_KEY)
            .count()
    }
}

const URL_A: &str = "http://e.com/page";

#[test]
fn fresh_hit_skips_network() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    let r1 = fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r1.body, b"hi");
    assert_eq!(c.hits(), 1);
    // 2 回目（30 秒後・fresh）: 応答を仕込まない＝ネットに出たら Connect エラーになる
    let r2 = fetch(&mut store, &mut jar, &mut c, NOW + 30, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r2.body, b"hi");
    assert_eq!(r2.header("content-type"), Some("text/html"));
    assert_eq!(r2.final_url, URL_A);
    assert_eq!(c.hits(), 1, "fresh ヒットはネット不発");
}

#[test]
fn stale_with_etag_revalidates_304() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nETag: \"v1\"\r\nContent-Length: 2\r\n\r\nhi",
        "HTTP/1.1 304 Not Modified\r\nCache-Control: max-age=120\r\n\r\n",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    // 100 秒後は stale → 条件付き GET → 304 で body は保存分
    let r = fetch(&mut store, &mut jar, &mut c, NOW + 100, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"hi");
    assert_eq!(c.hits(), 2);
    assert!(c.request_text(1).contains("If-None-Match: \"v1\"\r\n"));
    // 304 の max-age=120 でメタ更新→ さらに 60 秒後は fresh ヒット
    let r3 = fetch(&mut store, &mut jar, &mut c, NOW + 160, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r3.body, b"hi");
    assert_eq!(c.hits(), 2, "304 マージ後の fresh はネット不発");
}

#[test]
fn stale_replaced_by_200() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=10\r\nLast-Modified: Sun, 06 Nov 1994 08:49:37 GMT\r\nContent-Length: 3\r\n\r\nold",
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nContent-Length: 3\r\n\r\nnew",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    let r = fetch(&mut store, &mut jar, &mut c, NOW + 100, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"new");
    assert!(c.request_text(1).contains("If-Modified-Since:"));
    // 差し替え後は new が fresh ヒット
    let r3 = fetch(&mut store, &mut jar, &mut c, NOW + 130, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r3.body, b"new");
    assert_eq!(c.hits(), 2);
}

#[test]
fn force_revalidate_hits_network_even_when_fresh() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nETag: \"v1\"\r\nContent-Length: 2\r\n\r\nhi",
        "HTTP/1.1 304 Not Modified\r\n\r\n",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    let r = fetch(&mut store, &mut jar, &mut c, NOW + 10, URL_A, Mode::ForceRevalidate, None, None).unwrap();
    assert_eq!(r.body, b"hi");
    assert_eq!(c.hits(), 2, "fresh でも ForceRevalidate は検証に出る");
    assert!(c.request_text(1).contains("If-None-Match"));
}

#[test]
fn redirect_response_not_cached_and_invalidates() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    // 1 回目: 直接 200（キャッシュされる）
    // 2 回目: 302 → 別 URL の 200（redirect を経た＝保存しない・既存エントリ削除）
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=10\r\nETag: \"a\"\r\nContent-Length: 3\r\n\r\nold",
        "HTTP/1.1 302 Found\r\nLocation: http://other.com/\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: 5\r\n\r\nmoved",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(store.cache_entry_count(), 1);
    let r = fetch(&mut store, &mut jar, &mut c, NOW + 100, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"moved");
    assert_eq!(r.final_url, "http://other.com/");
    assert_eq!(store.cache_entry_count(), 0, "redirect 応答は保存せず旧エントリ削除");
}

#[test]
fn no_store_not_cached() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(store.cache_entry_count(), 0);
}

#[test]
fn worthless_response_not_cached() {
    // lifetime 0・検証子なし・no-cache でもない → 保存しない（再利用手段が無い）
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(store.cache_entry_count(), 0);
}

#[test]
fn vary_cookie_not_cached() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nVary: Cookie\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(store.cache_entry_count(), 0);
}

#[test]
fn cookies_persist_via_store_and_resend() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=42; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    // Set-Cookie 受理 → cookies blob が書かれている
    assert!(store.get(COOKIES_KEY).is_some());
    // 2 回目のリクエストに Cookie が載る
    fetch(&mut store, &mut jar, &mut c, NOW + 1, URL_A, Mode::Normal, None, None).unwrap();
    assert!(c.request_text(1).contains("Cookie: sid=42\r\n"));
    // 別プロセス相当: store から復元しても送れる
    let mut jar2 = load_jar(&store, NOW + 2);
    let h = jar2.header_for(&url(URL_A)).unwrap();
    assert_eq!(h, "sid=42");
}

#[test]
fn cookie_policy_persists_via_store_and_load_jar() {
    use crate::policy::CookiePolicy;
    let mut store = MockStore::default();
    let mut jar = load_jar(&store, NOW);
    jar.set_policy("deny.com", CookiePolicy::Deny);
    persist_cookie_policy(&mut store, &mut jar);
    assert!(store.get(COOKIE_POLICY_KEY).is_some(), "policy blob が書かれる");
    assert!(!jar.is_policy_dirty(), "永続後は dirty が落ちる");
    // 別プロセス相当: load_jar が cookie blob と policy blob の両方を復元する
    let jar2 = load_jar(&store, NOW + 1);
    assert_eq!(jar2.policy_for("deny.com"), CookiePolicy::Deny);
    assert_eq!(jar2.policy_for("other.com"), CookiePolicy::Allow);
}

#[test]
fn eviction_removes_lru_entries_from_store() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    // 3MiB×6 本 ＝ 18MiB > 16MiB → 最古 1 本が消える
    let body = "x".repeat(3 * 1024 * 1024);
    let responses: Vec<String> = (0..6)
        .map(|_| {
            format!(
                "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
        })
        .collect();
    let mut c = MockConnector::new(responses.iter().map(|s| s.as_str()).collect());
    for i in 0..6u64 {
        let u = format!("http://e.com/f{i}");
        fetch(&mut store, &mut jar, &mut c, NOW + i, &u, Mode::Normal, None, None).unwrap();
    }
    assert_eq!(store.cache_entry_count(), 5, "16MiB 上限で LRU 1 本退避");
    // index と entry の整合（index の全キーが実在する）
    let idx = cache::decode_index(&store.get(CACHE_INDEX_KEY).unwrap());
    assert_eq!(idx.len(), 5);
    for e in &idx {
        assert!(store.get(&e.key).is_some());
    }
}

#[test]
fn corrupted_cache_blob_self_heals() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap();
    // entry blob を破壊 → fresh 扱いにならずネットへ（自己修復）
    let (key, _) = cache::cache_key(URL_A).unwrap();
    store.put(&key, b"garbage");
    let mut c2 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: 3\r\n\r\nnew",
    ]);
    let r = fetch(&mut store, &mut jar, &mut c2, NOW + 1, URL_A, Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"new");
    assert_eq!(c2.hits(), 1);
}

// ==== net-inspector: RequestRecord ログ（roadmap/22 §7.3・architecture/02 §6.4） ====

#[test]
fn log_records_network_fetch_with_spec() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    let r = fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    assert_eq!(r.body, b"hi");
    assert_eq!(log.len(), 1);
    let rec = &log[0];
    assert_eq!(rec.disposition, Disposition::Network);
    assert_eq!(rec.status, 200);
    assert_eq!(rec.body_len, 2);
    assert_eq!(rec.url, URL_A);
    // first-hop spec が載る（Host は Intrinsic）
    let spec = rec.spec.as_ref().expect("network fetch は spec を持つ");
    assert!(spec
        .headers
        .iter()
        .any(|h| h.name == "Host" && h.source == Source::Intrinsic));
    // Cookie 未設定＝Cookie ヘッダ無し
    assert!(!spec.headers.iter().any(|h| h.source == Source::Cookie));
}

#[test]
fn log_records_cache_hit_without_spec() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    // 2 回目は fresh ヒット（ネット不発）
    fetch(&mut store, &mut jar, &mut c, NOW + 5, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].disposition, Disposition::Network);
    assert_eq!(log[1].disposition, Disposition::CacheHit);
    assert!(log[1].spec.is_none(), "cache hit は wire request が無い");
    assert_eq!(log[1].status, 200);
}

#[test]
fn log_records_304_as_not_modified_with_conditional() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nETag: \"e1\"\r\nContent-Length: 2\r\n\r\nv1",
        "HTTP/1.1 304 Not Modified\r\n\r\n",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    // ForceRevalidate で条件付き GET → 304
    let r = fetch(
        &mut store,
        &mut jar,
        &mut c,
        NOW + 1,
        URL_A,
        Mode::ForceRevalidate,
        Some(&mut log),
        None,
    )
    .unwrap();
    assert_eq!(r.body, b"v1", "304 で保存 body を再利用");
    assert_eq!(log.len(), 2);
    assert_eq!(log[1].disposition, Disposition::NotModified);
    assert_eq!(log[1].status, 200, "ユーザーには 200＋保存 body が返る");
    // 条件付き GET の検証子が first-hop spec に Conditional で載る
    let spec = log[1].spec.as_ref().expect("304 も wire request を送る");
    assert!(spec
        .headers
        .iter()
        .any(|h| h.name.eq_ignore_ascii_case("If-None-Match")
            && h.source == Source::Conditional));
}

#[test]
fn log_records_connect_error() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    // 応答を仕込まない MockConnector → connect が Connect エラー
    let mut c = MockConnector::new(vec![]);
    let mut log: Vec<RequestRecord> = Vec::new();
    let r = fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None);
    assert!(r.is_err());
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].disposition, Disposition::Network);
    assert_eq!(log[0].status, 0, "接続エラーは status 0");
}

#[test]
fn log_records_cookie_source_when_sent() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    jar.set_now(NOW);
    jar.store_from(&url(URL_A), "sid=abc; Max-Age=1000; Path=/");
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    let spec = log[0].spec.as_ref().unwrap();
    assert!(
        spec.headers.iter().any(|h| h.source == Source::Cookie && h.value.contains("sid=abc")),
        "送出 Cookie が Source::Cookie で spec に載る"
    );
}

#[test]
fn log_no_false_redirect_on_trailing_slash() {
    // url は path 無し "http://e.com"、httpmin の final_url は正規化 "http://e.com/"。
    // 生比較なら redirect と誤判定するが、is_redirect が正規化で吸収する（Minor 回収）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nhi",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW, "http://e.com", Mode::Normal, Some(&mut log), None).unwrap();
    assert_eq!(log.len(), 1);
    assert_ne!(log[0].url, log[0].final_url, "生文字列は末尾スラッシュで異なる");
    assert!(!log[0].redirected, "正規化で redirect でないと判定");
}

#[test]
fn log_marks_real_redirect() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: /moved\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut log: Vec<RequestRecord> = Vec::new();
    let r = fetch(&mut store, &mut jar, &mut c, NOW, "http://e.com/start", Mode::Normal, Some(&mut log), None).unwrap();
    assert_eq!(r.body, b"ok");
    assert_eq!(log.len(), 1);
    assert!(log[0].redirected, "実 redirect は redirected=true");
    assert!(log[0].final_url.ends_with("/moved"));
    // first-hop spec は元リクエスト（/start）・後続 hop は /moved の 1 件（T-24）
    assert_eq!(log[0].spec.as_ref().unwrap().url.path, "/start");
    assert_eq!(log[0].later_hops.len(), 1);
    assert_eq!(log[0].later_hops[0].url.path, "/moved");
}

#[test]
fn log_later_hops_match_wire() {
    // 後続 hop の記録は wire に出したものと一致する（T-24）: same-site で jar から付けた
    // cookie も、cross-site で egress が剥がした後の query も、実送出どおりに残る。
    // hop0 は Cookie を外していない（omit でない）spec の再送＝後続 hop は jar を使う（T-27 以降、
    // Cookie を外した再送は後続 hop にも付けない＝fetch_spec_nocookie_resend_omits_credentials_on_whole_chain）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c0 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c0, NOW, "http://e.com/a", Mode::Normal, None, None).unwrap();
    let stripped = httpmin::spec::build_spec(&url("http://e.com/a"), 80, 80, None, &[]);
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://e.com/b\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land?utm_source=ad&keep=1\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut guard = EgressGuard::default();
    let mut log: Vec<RequestRecord> = Vec::new();
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 1, &stripped, Some(&mut log), Some(&mut guard)).unwrap();
    assert_eq!(log.len(), 1);
    let rec = &log[0];
    assert!(rec.spec.as_ref().unwrap().headers.iter().all(|h| h.source != Source::Cookie));
    assert_eq!(rec.later_hops.len(), 2, "hop 2・3 の 2 件");
    for (i, hop) in rec.later_hops.iter().enumerate() {
        let wire = String::from_utf8(httpmin::spec::to_wire(hop).unwrap()).unwrap();
        assert_eq!(wire, c.request_text(i + 1), "hop {} の記録は wire と一致", i + 2);
    }
    assert!(c.request_text(1).contains("Cookie: sid=1"), "same-site で jar から付く（記録にも出る）");
    assert!(!c.request_text(2).contains("utm_source"), "cross-site は strip 後を記録");
}

// ---- fetch_spec（forward の再送・architecture/02 §6.4）----

#[test]
fn fetch_spec_bypasses_cache_and_records_network() {
    // fresh キャッシュがあっても fetch_spec はネットへ出る（再送は常に送出）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nContent-Length: 2\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nyo",
    ]);
    let mut log = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    let spec = log[0].spec.clone().unwrap();
    // fresh（max-age=60）でも fetch_spec は cache を無視して 2 接続目を張る。
    let mut log2 = Vec::new();
    let r = fetch_spec(&mut store, &mut jar, &mut c, NOW + 5, &spec, Some(&mut log2), None).unwrap();
    assert_eq!(r.body, b"yo");
    assert_eq!(c.hits(), 2, "fetch_spec は cache 迂回でネットへ出る");
    assert_eq!(log2.len(), 1);
    assert_eq!(log2[0].disposition, Disposition::Network);
    assert!(log2[0].spec.is_some(), "再送も first-hop spec を残す");
}

#[test]
fn fetch_spec_stripped_cookie_not_sent() {
    // jar から cookie を載せた spec を strip して fetch_spec → wire に Cookie が載らない。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Path=/\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, URL_A, Mode::Normal, None, None).unwrap(); // cookie 保存
    let mut log = Vec::new();
    fetch(&mut store, &mut jar, &mut c, NOW + 1, URL_A, Mode::Normal, Some(&mut log), None).unwrap();
    let spec = log[0].spec.clone().unwrap();
    assert!(
        spec.headers.iter().any(|h| h.name.eq_ignore_ascii_case("cookie")),
        "2 回目 fetch の spec に jar cookie が載る"
    );
    let stripped = httpmin::spec::strip(spec, true, false);
    let idx = c.hits();
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 2, &stripped, None, None).unwrap();
    assert!(!c.request_text(idx).contains("Cookie:"), "strip 済み cookie は送出されない");
}

#[test]
fn fetch_spec_drops_conditional_headers() {
    // cache 検証子（Conditional）を持つ spec を fetch_spec → wire に載らない（空 304 回避）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let s = httpmin::spec::build_spec(&url(URL_A), 80, 80, None, &[("If-None-Match", "\"v1\"")]);
    assert!(s.headers.iter().any(|h| h.name == "If-None-Match"), "前提: Conditional が spec にある");
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"]);
    fetch_spec(&mut store, &mut jar, &mut c, NOW, &s, None, None).unwrap();
    assert!(!c.request_text(0).contains("If-None-Match"), "再送は cache 検証子を落とす");
}

#[test]
fn fetch_spec_error_records_and_propagates() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let s = httpmin::spec::build_spec(&url(URL_A), 80, 80, None, &[]);
    let mut c = MockConnector::new(vec![]); // 応答なし＝Connect エラー
    let mut log = Vec::new();
    let e = fetch_spec(&mut store, &mut jar, &mut c, NOW, &s, Some(&mut log), None).unwrap_err();
    assert_eq!(e, FetchError::Connect);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].disposition, Disposition::Network);
    assert_eq!(log[0].status, 0);
}

// ---- fetch_spec の egress enforce（follow-up (1)・設計レビュー Major-1 の恒久解）----

#[test]
fn fetch_spec_cross_site_redirect_strips_cookie() {
    // jar に tracker.com の cookie を仕込み、site.com の spec を再送 → 302 で cross-site の
    // tracker.com へ。後続 hop の cookie が egress guard（interactive=false）に剥がされる
    // ＝Major-1 の cross-site cookie 再付与を実 enforce する。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c0 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: tid=9; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c0, NOW, "http://tracker.com/", Mode::Normal, None, None).unwrap();
    let spec = httpmin::spec::build_spec(&url("http://site.com/go"), 80, 80, None, &[]);
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut guard = EgressGuard::default(); // interactive=false（既定）＝サブリソース扱い
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 1, &spec, None, Some(&mut guard)).unwrap();
    assert!(
        !c.request_text(1).contains("Cookie:"),
        "cross-site redirect 先へ cookie を送らない: {}",
        c.request_text(1)
    );
}

#[test]
fn stripped_counts_only_actual_drops() {
    // 「Strip と分類した」≠「実際に剥がした」（コードレビュー m-3）。chain_depth 超過は
    // cookie も tracking param も無くても Strip 判定になるが、落とすものは無い＝数えない。
    use httpmin::{EgressHook, EgressVerdict};
    let mut g = EgressGuard::default();
    let from = url("http://site.com/a");
    let to = url("http://other.com/b");
    let v = g.classify(&from, &to, None, 99);
    assert!(matches!(v, EgressVerdict::Strip { .. }), "chain 超過は Strip 判定");
    assert_eq!(g.take_stripped(), 0, "落とすものが無い hop は数えない");
    // cookie を運ぶ hop＝実際に落とす（redirect の hop は 1 から。0 は refresh の hop）
    let _ = g.classify(&from, &to, Some("sid=1"), 1);
    assert_eq!(g.take_stripped(), 1);
    // tracking param だけでも実際に query が変わる
    let to_t = url("http://other.com/b?utm_source=ad");
    let _ = g.classify(&from, &to_t, None, 1);
    assert_eq!(g.take_stripped(), 1);
    // same-site は Auto＝そもそも Strip でない
    let same = url("http://site.com/c");
    let _ = g.classify(&from, &same, Some("sid=1"), 1);
    assert_eq!(g.take_stripped(), 0);
}

#[test]
fn take_stripped_counts_silent_strips_and_resets() {
    // silent strip は「黙って剥がす」ゆえ観測点が無いと enforce の有無を確認できない
    // （implement/34 §1.5・M-4）。EgressGuard の strip カウンタが唯一の観測点。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut guard = EgressGuard::default(); // interactive=false（サブリソース扱い）
    // same-site redirect は良性＝strip しない（カウント 0）
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://site.com/next\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c, NOW, "http://site.com/go", Mode::Normal, None, Some(&mut guard)).unwrap();
    assert_eq!(guard.take_stripped(), 0, "same-site は strip しない");
    // cross-site かつ tracking param あり＝strip 1 回
    let mut c2 = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land?utm_source=ad\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c2, NOW, "http://site.com/go", Mode::Normal, None, Some(&mut guard)).unwrap();
    assert_eq!(guard.take_stripped(), 1, "cross-site 追跡 hop で strip 1");
    assert_eq!(guard.take_stripped(), 0, "take でリセットされる");
}

#[test]
fn fetch_spec_cross_site_redirect_strips_tracking_param() {
    // cross-site redirect 先の tracking param（utm_source）を除去し非追跡 param は温存
    // （Major-1 の「param」半分・設計レビュー Minor-2）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let spec = httpmin::spec::build_spec(&url("http://site.com/go"), 80, 80, None, &[]);
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land?utm_source=ad&keep=1\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut guard = EgressGuard::default();
    fetch_spec(&mut store, &mut jar, &mut c, NOW, &spec, None, Some(&mut guard)).unwrap();
    let hop1 = c.request_text(1);
    assert!(!hop1.contains("utm_source"), "cross-site 追跡 param を落とす: {hop1}");
    assert!(hop1.contains("keep=1"), "非追跡 param は温存: {hop1}");
}

#[test]
fn fetch_spec_nocookie_resend_omits_credentials_on_whole_chain() {
    // 「cookie 無しで再送」＝Fetch の credentials mode "omit"（T-27・2026-12-12）。
    // same-site redirect の後続 hop にも jar の cookie を付けず、応答の Set-Cookie も jar に入れない
    // （以前は後続 hop で付け直っていた＝このテストの旧名 fetch_spec_same_site_redirect_readds_cookie）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c0 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c0, NOW, "http://e.com/a", Mode::Normal, None, None).unwrap();
    let base = httpmin::spec::build_spec(&url("http://e.com/a"), 80, 80, Some("sid=1"), &[]);
    let stripped = httpmin::spec::strip(base, true, false); // hop0 は cookie strip
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://e.com/b\r\nSet-Cookie: sid=LOGGEDOUT; Max-Age=1000\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nSet-Cookie: other=2; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut guard = EgressGuard::default();
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 1, &stripped, None, Some(&mut guard)).unwrap();
    assert!(!c.request_text(0).contains("Cookie:"), "hop0 は strip 済み: {}", c.request_text(0));
    assert!(
        !c.request_text(1).contains("Cookie:"),
        "same-site redirect の後続 hop にも付けない: {}",
        c.request_text(1)
    );
    // jar は変わらない（ログイン中の sid=1 を再送の応答が上書きしない・other=2 も入らない）
    let mut c2 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c2, NOW + 2, "http://e.com/a", Mode::Normal, None, None).unwrap();
    let req = c2.request_text(0);
    assert!(req.contains("Cookie: sid=1"), "jar の sid=1 が残る: {req}");
    assert!(!req.contains("LOGGEDOUT") && !req.contains("other=2"), "再送の Set-Cookie は保存しない: {req}");
}

#[test]
fn fetch_spec_asis_resend_without_cookie_still_uses_jar() {
    // もともと Cookie の無い spec の「そのまま再送」は omit ではない＝後続 hop は jar を使い、
    // Set-Cookie も保存する（strip・DropHeader だけが omit を立てる）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let spec = httpmin::spec::build_spec(&url("http://e.com/a"), 80, 80, None, &[]);
    assert!(!spec.omit_credentials);
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://e.com/b\r\nSet-Cookie: sid=1; Max-Age=1000\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_spec(&mut store, &mut jar, &mut c, NOW, &spec, None, None).unwrap();
    assert!(c.request_text(1).contains("Cookie: sid=1"), "後続 hop は jar を使う: {}", c.request_text(1));
}

#[test]
fn fetch_spec_cross_site_always_allow_keeps_cookie() {
    use crate::policy::EgressPolicy;
    // 宛先を AlwaysAllow にすると cross-site でも cookie 温存（policy 尊重＝§6.2 Major の裏＝
    // 開示 note を「原則…〔AlwaysAllow 除く〕」に hedge する根拠）。
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c0 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: tid=9; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c0, NOW, "http://tracker.com/", Mode::Normal, None, None).unwrap();
    let spec = httpmin::spec::build_spec(&url("http://site.com/go"), 80, 80, None, &[]);
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://tracker.com/land\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut guard = EgressGuard::default();
    guard.set_policy("tracker.com", EgressPolicy::AlwaysAllow);
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 1, &spec, None, Some(&mut guard)).unwrap();
    assert!(
        c.request_text(1).contains("Cookie: tid=9"),
        "AlwaysAllow は cross-site でも cookie 温存: {}",
        c.request_text(1)
    );
}

#[test]
fn referer_is_decided_per_hop_and_logged_with_its_source() {
    // architecture/02 §6.6: 同じ origin は URL 全体 → redirect で同じサイトの別 origin は origin だけ →
    // 別サイトは送らない。各 hop の送出 spec（about:network）にも由来 Referer で載る
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://img.e.com/b\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 302 Found\r\nLocation: http://other.org/c\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut log = Vec::new();
    let page = "http://e.com/dir/page?q=1";
    fetch_from(&mut store, &mut jar, &mut c, NOW, "http://e.com/a", Some(page), Mode::Normal, Some(&mut log), None)
        .unwrap();
    assert!(c.request_text(0).contains("Referer: http://e.com/dir/page?q=1\r\n"), "{}", c.request_text(0));
    assert!(c.request_text(1).contains("Referer: http://e.com/\r\n"), "{}", c.request_text(1));
    assert!(!c.request_text(2).contains("Referer:"), "{}", c.request_text(2));
    let hop0 = log[0].spec.as_ref().unwrap();
    assert!(hop0.headers.iter().any(|h| h.name == "Referer" && h.source == Source::Referer));
    // 参照元が無い fetch は送らない（既定挙動不変）
    let mut c2 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c2, NOW, "http://e.com/a", Mode::Normal, None, None).unwrap();
    assert!(!c2.request_text(0).contains("Referer:"));
}

#[test]
fn referer_dropped_on_https_to_http_hop_in_redirect_chain() {
    // https のページから同じ origin へ（URL 全体）→ redirect で http へ落ちる hop は送らない
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 302 Found\r\nLocation: http://e.com/b\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_from(&mut store, &mut jar, &mut c, NOW, "https://e.com/a", Some("https://e.com/page"), Mode::Normal, None, None)
        .unwrap();
    assert!(c.request_text(0).contains("Referer: https://e.com/page\r\n"), "{}", c.request_text(0));
    assert!(!c.request_text(1).contains("Referer:"), "{}", c.request_text(1));
}

// ---- forms-post・SameSite・Origin（architecture/02 §6.6） ----

fn post_req<'a>(url: &'a str, initiator: Option<&'a str>, body: &'a [u8]) -> Req<'a> {
    Req { url, initiator, top_level: true, post: Some((body, "application/x-www-form-urlencoded")), redirected_from: None }
}

#[test]
fn post_sends_body_origin_and_303_turns_into_get() {
    // HTML §4.10.22.3（urlencoded の POST）・Fetch §3.2（Origin）・§4.5 step 12（303 → GET・
    // request-body の見出しを外す）
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 303 See Other\r\nLocation: /done\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let mut log = Vec::new();
    let r = fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("https://e.com/login", Some("https://e.com/form"), b"u=a&pw=s"), Mode::Normal, Some(&mut log), None)
        .unwrap();
    let h0 = c.request_text(0);
    assert!(h0.starts_with("POST /login HTTP/1.1\r\n"), "{h0}");
    assert!(h0.contains("Origin: https://e.com\r\n"), "{h0}");
    assert!(h0.contains("Content-Type: application/x-www-form-urlencoded\r\n"), "{h0}");
    assert!(h0.contains("Content-Length: 8\r\n"), "{h0}");
    assert!(h0.ends_with("\r\n\r\nu=a&pw=s"), "{h0}");
    let h1 = c.request_text(1);
    assert!(h1.starts_with("GET /done HTTP/1.1\r\n"), "{h1}");
    assert!(!h1.contains("Content-Type") && !h1.contains("Content-Length") && !h1.contains("Origin"), "{h1}");
    assert!(!h1.contains("pw=s"), "{h1}");
    assert!(!r.post_result, "303 の後は GET の結果");
    // 通信ログの spec に body は無い（長さの見出しだけ）
    let spec0 = log[0].spec.as_ref().unwrap();
    assert_eq!(spec0.method, httpmin::spec::Method::Post);
    assert!(!format!("{spec0:?}").contains("pw=s"));
}

#[test]
fn post_307_keeps_method_and_body_and_result_is_marked() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let r = fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://e.com/a", Some("http://e.com/f"), b"x=1"), Mode::Normal, None, None)
        .unwrap();
    assert!(c.request_text(1).starts_with("POST /b HTTP/1.1\r\n"));
    assert!(c.request_text(1).ends_with("\r\n\r\nx=1"));
    assert!(r.post_result, "最後の hop が POST＝戻る・再読み込みで再送しない目印");
}

#[test]
fn origin_is_null_on_downgrade_and_without_document() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    let mut c = MockConnector::new(vec![ok]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://e.com/a", Some("https://e.com/f"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Origin: null\r\n"));
    let mut c = MockConnector::new(vec![ok]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://e.com/a", None, b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Origin: null\r\n"));
    // 別サイトへの POST でも Origin は付く（値は origin だけ）。Referer は付かない
    let mut c = MockConnector::new(vec![ok]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://other.org/a", Some("http://e.com:8080/f?q=1"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Origin: http://e.com:8080\r\n"));
    assert!(!c.request_text(0).contains("Referer:"));
}

/// RFC 6265bis §5.8.3（送出）と §5.7（受け取り）。Ladybird の cookie_matches_url と同じ表
#[test]
fn samesite_rules_for_cross_site_requests() {
    let mut jar = Jar::new();
    let site = url("https://e.com/");
    jar.store_from(&site, "s=1; SameSite=Strict");
    jar.store_from(&site, "l=1; SameSite=Lax");
    jar.store_from(&site, "d=1");
    jar.store_from(&site, "n=1; SameSite=None; Secure");
    jar.store_from(&site, "bad=1; SameSite=None"); // Secure なしの None は捨てる
    let ctx = |same_site, safe_method, top_level| httpmin::CookieContext { same_site, safe_method, top_level };
    let names = |h: Option<String>| h.unwrap_or_default();
    // 同じサイト: 全部
    assert_eq!(names(jar.header_for_ctx(&site, ctx(true, false, false))), "s=1; l=1; d=1; n=1");
    // 別サイトのトップレベルの GET: Lax・Default・None
    assert_eq!(names(jar.header_for_ctx(&site, ctx(false, true, true))), "l=1; d=1; n=1");
    // 別サイトのトップレベルの POST: None だけ（Lax+POST の緩和は入れない）
    assert_eq!(names(jar.header_for_ctx(&site, ctx(false, false, true))), "n=1");
    // 別サイトの画像・CSS（GET でもトップレベルでない）: None だけ
    assert_eq!(names(jar.header_for_ctx(&site, ctx(false, true, false))), "n=1");
    // 別サイトの画像の応答の Set-Cookie: None 以外は受け取らない
    jar.store_from_ctx(&site, "t=1; SameSite=Lax", ctx(false, true, false));
    jar.store_from_ctx(&site, "u=1; SameSite=None; Secure", ctx(false, true, false));
    // 別サイトのトップレベルの移動の応答は受け取る（POST でも）
    jar.store_from_ctx(&site, "v=1", ctx(false, false, true));
    let all = names(jar.header_for_ctx(&site, ctx(true, true, true)));
    assert!(!all.contains("t=1") && all.contains("u=1") && all.contains("v=1"), "{all}");
}

#[test]
fn cross_site_post_and_redirect_taint_withhold_lax_cookies() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    jar.store_from(&url("http://bank.com/"), "sid=1");
    // 別サイトの文書から bank.com へ POST: Default（Lax 相当）の sid は付かない
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://bank.com/pay", Some("http://evil.org/"), b"to=x"), Mode::Normal, None, None).unwrap();
    assert!(!c.request_text(0).contains("Cookie:"), "{}", c.request_text(0));
    // 同じサイトの文書からなら付く
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://bank.com/pay", Some("http://www.bank.com/f"), b"to=x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Cookie: sid=1\r\n"));
    // redirect-taint: bank.com の文書から別サイトを経て bank.com へ戻る POST（307）は別サイト扱い
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://bank.com/pay\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://evil.org/x", Some("http://bank.com/f"), b"to=x"), Mode::Normal, None, None).unwrap();
    assert!(!c.request_text(1).contains("Cookie:"), "{}", c.request_text(1));
}

#[test]
fn post_bypasses_and_invalidates_cache_and_resend_refuses_post() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    // GET で保存
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: 3\r\n\r\nold"]);
    fetch(&mut store, &mut jar, &mut c, NOW, "http://e.com/p", Mode::Normal, None, None).unwrap();
    // POST は保存を引かずにネットへ出て、保存を消す
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nCache-Control: max-age=600\r\nContent-Length: 3\r\n\r\nnew"]);
    let r = fetch_req(&mut store, &mut jar, &mut c, NOW + 1, &post_req("http://e.com/p", Some("http://e.com/"), b"a=1"), Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"new");
    // 次の GET はネットへ出る（保存が消えた・POST の応答も保存されていない）
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nget"]);
    let r = fetch(&mut store, &mut jar, &mut c, NOW + 2, "http://e.com/p", Mode::Normal, None, None).unwrap();
    assert_eq!(r.body, b"get");
    // POST の spec の再送は送らない（body を持たない）
    let mut spec = httpmin::spec::build_spec(&url("http://e.com/p"), 80, 80, None, &[]);
    spec.method = httpmin::spec::Method::Post;
    let mut c = MockConnector::new(vec![]);
    assert!(fetch_spec(&mut store, &mut jar, &mut c, NOW, &spec, None, None).is_err());
    assert!(c.requests.is_empty());
}

// ---- 独立レビュー（forms-post）M-1・M-3・m-1・m-2 の対 ----

#[test]
fn post_301_302_turn_into_get_without_body_headers() {
    // Fetch §4.5 step 12（301/302 の POST は GET・body と request-body の見出しを外す）
    for (code, first) in [
        ("301", "HTTP/1.1 301 Moved Permanently\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n"),
        ("302", "HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n"),
    ] {
        let mut store = MockStore::default();
        let mut jar = Jar::new();
        let mut c = MockConnector::new(vec![
            first,
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        ]);
        let r = fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://e.com/a", Some("http://e.com/f"), b"pw=s"), Mode::Normal, None, None).unwrap();
        let h1 = c.request_text(1);
        assert!(h1.starts_with("GET /next HTTP/1.1\r\n"), "{code}: {h1}");
        assert!(!h1.contains("Content-Type") && !h1.contains("Content-Length") && !h1.contains("Origin") && !h1.contains("pw=s"), "{code}: {h1}");
        assert!(!r.post_result);
    }
}

#[test]
fn origin_on_every_post_hop_and_null_when_redirect_tainted() {
    // 307 の 2 本目の hop にも Origin（Fetch §3.2）
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://a.com/x", Some("http://a.com/f"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(1).contains("Origin: http://a.com\r\n"), "{}", c.request_text(1));
    // a.com の文書 → b.com へ POST → 307 で a.com へ投げ返す: 2 本目は redirect-tainted ＝ null
    // （別サイトに操られた要求を a.com 自身からの要求に見せない）
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://a.com/api\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://b.com/x", Some("http://a.com/f"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Origin: http://a.com\r\n"));
    assert!(c.request_text(1).contains("Origin: null\r\n"), "{}", c.request_text(1));
    // 同じ origin → 別 origin（ここで要求の origin と直前が同じなので taint しない）→ 別 origin
    // の直前が別 origin で要求とも違う＝taint
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://b.com/1\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://a.com/2\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("http://a.com/0", Some("http://a.com/f"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(1).contains("Origin: http://a.com\r\n"), "{}", c.request_text(1));
    assert!(c.request_text(2).contains("Origin: null\r\n"), "{}", c.request_text(2));
}

#[test]
fn cross_site_subresource_gets_no_lax_cookie_and_cannot_set_one() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    jar.store_from(&url("http://img.org/"), "d=1");
    jar.store_from(&url("http://img.org/"), "n=1; SameSite=None; Secure"); // http なので受け取られない
    let sub = |u| Req { url: u, initiator: Some("http://page.com/"), top_level: false, post: None, redirected_from: None };
    // 別サイトの画像: 属性無し（Lax 相当）は付かない。Set-Cookie の Lax も受け取らない
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: t=1; SameSite=Lax\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &sub("http://img.org/a.png"), Mode::Normal, None, None).unwrap();
    assert!(!c.request_text(0).contains("Cookie:"), "{}", c.request_text(0));
    assert!(!jar.header_for(&url("http://img.org/")).unwrap_or_default().contains("t=1"));
    // 同じ URL をトップレベルの移動で開けば付く（文脈だけの差）
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok"]);
    fetch_from(&mut store, &mut jar, &mut c, NOW, "http://img.org/a.png", Some("http://page.com/"), Mode::Normal, None, None).unwrap();
    assert!(c.request_text(0).contains("Cookie: d=1\r\n"), "{}", c.request_text(0));
}

#[test]
fn http_document_to_https_is_cross_site_and_post_never_downgrades() {
    // schemeful same-site: http の文書から https への POST に Strict・Lax は付かない
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    jar.store_from(&url("https://bank.com/"), "s=1; SameSite=Strict");
    let mut c = MockConnector::new(vec!["HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"]);
    fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("https://bank.com/pay", Some("http://bank.com/f"), b"x"), Mode::Normal, None, None).unwrap();
    assert!(!c.request_text(0).contains("Cookie:"), "{}", c.request_text(0));
    // POST のまま https から http へ redirect しない（body を平文で送らない）
    let mut c = MockConnector::new(vec![
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://bank.com/plain\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let r = fetch_req(&mut store, &mut jar, &mut c, NOW, &post_req("https://bank.com/pay", Some("https://bank.com/f"), b"pw=s"), Mode::Normal, None, None);
    assert!(r.is_err());
    assert_eq!(c.requests.len(), 1, "2 本目は送らない");
}

/// 文書が起こした自動の移動（meta refresh）は、最初の hop も redirect の hop として egress の
/// 分類に掛かる（T-37 のレビュー Major-1: 新しい取得の hop 0 として素通りさせない）
#[test]
fn refresh_hop_is_classified_like_a_redirect() {
    let land = "http://tracker.com/land?utm_source=ad&keep=1";
    let run = |from: Option<&str>| {
        let mut store = MockStore::default();
        let mut jar = Jar::new();
        let mut c = MockConnector::new(vec![
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        let mut guard = EgressGuard::default();
        let req = Req { url: land, initiator: from, top_level: true, post: None, redirected_from: from };
        fetch_req(&mut store, &mut jar, &mut c, NOW, &req, Mode::Normal, None, Some(&mut guard)).unwrap();
        c.request_text(0)
    };
    // e.com の文書からの cross-site の refresh: tracking param を落とす（非対話の Strip）
    let sent = run(Some("http://e.com/r"));
    assert!(!sent.contains("utm_source") && sent.contains("keep=1"), "{sent}");
    // 同じサイトからの refresh は書き換えない
    let sent = run(Some("http://tracker.com/r"));
    assert!(sent.contains("utm_source=ad"), "{sent}");
    // 打った URL（文書の無い移動）は top-level の hop 0 で分類しない（従来どおり）
    let sent = run(None);
    assert!(sent.contains("utm_source=ad"), "{sent}");
}

/// refresh の hop の Cookie は、中継の文書のリンクを押したのと同じ（SameSite の規則だけ）。
/// 対話の分類（arm した URL）でなくても黙って落とさない（T-37 の 3 回目のレビュー Major-1・
/// 裁定＝user の裁定 2026-12-12（T-37 の節））。AlwaysStrip を選んだ宛先では落とす
#[test]
fn refresh_hop_keeps_lax_cookies_unless_always_strip() {
    let run = |policy: Option<EgressPolicy>, target: &str| {
        let mut store = MockStore::default();
        let mut jar = Jar::new();
        let mut c0 = MockConnector::new(vec![
            "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Max-Age=1000\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        fetch(&mut store, &mut jar, &mut c0, NOW, "http://site.com/", Mode::Normal, None, None).unwrap();
        let mut c = MockConnector::new(vec![
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        let mut guard = EgressGuard::default();
        if let Some(p) = policy {
            guard.set_policy("site.com", p);
        }
        let from = Some("http://ddg.com/l/?u=1");
        let req = Req { url: target, initiator: from, top_level: true, post: None, redirected_from: from };
        fetch_req(&mut store, &mut jar, &mut c, NOW + 1, &req, Mode::Normal, None, Some(&mut guard)).unwrap();
        c.request_text(0)
    };
    let sent = run(None, "http://site.com/home");
    assert!(sent.contains("Cookie: sid=1"), "既定（Prompt）は Lax の Cookie を送る: {sent}");
    let sent = run(None, "http://site.com/home?utm_source=ddg&a=1");
    assert!(sent.contains("Cookie: sid=1") && !sent.contains("utm_source"), "{sent}");
    let sent = run(Some(EgressPolicy::AlwaysStrip), "http://site.com/home");
    assert!(!sent.contains("Cookie:"), "AlwaysStrip は落とす: {sent}");
}

/// refresh から始まる連鎖の後の redirect（行き先が SSO の IdP へ 302）も、リンクを押したのと同じ
/// 扱い（Cookie を黙って落とさない・tracking は外す）。印は取得の後に残らない（4 回目のレビュー Major-1）
#[test]
fn refresh_chain_redirect_keeps_cookies_and_flag_does_not_linger() {
    let mut store = MockStore::default();
    let mut jar = Jar::new();
    let mut c0 = MockConnector::new(vec![
        "HTTP/1.1 200 OK\r\nSet-Cookie: sso=1; Max-Age=1000\r\nSet-Cookie: st=1; Max-Age=1000; SameSite=Strict\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
    ]);
    fetch(&mut store, &mut jar, &mut c0, NOW, "http://auth.com/", Mode::Normal, None, None).unwrap();
    let chain = || {
        MockConnector::new(vec![
            "HTTP/1.1 302 Found\r\nLocation: http://auth.com/login?utm_source=x\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ])
    };
    let mut guard = EgressGuard::default();
    let from = Some("http://ddg.com/l/?u=1");
    let mut c = chain();
    let req = Req { url: "http://site.com/app", initiator: from, top_level: true, post: None, redirected_from: from };
    fetch_req(&mut store, &mut jar, &mut c, NOW + 1, &req, Mode::Normal, None, Some(&mut guard)).unwrap();
    let hop1 = c.request_text(1);
    assert!(hop1.contains("Cookie: sso=1") && !hop1.contains("utm_source"), "{hop1}");
    // Strict の Cookie は連鎖の途中でも付かない（要求を起こしたのは別サイトの中継の文書）
    assert!(!hop1.contains("st=1"), "{hop1}");
    // 同じ guard で続けて再送（fetch_spec は印を立てない）: 従来の非対話の Strip（Cookie を落とす）
    let mut c = chain();
    let spec = httpmin::spec::build_spec(&url("http://site.com/app"), 80, 80, None, &[]);
    fetch_spec(&mut store, &mut jar, &mut c, NOW + 2, &spec, None, Some(&mut guard)).unwrap();
    assert!(!c.request_text(1).contains("Cookie:"), "{}", c.request_text(1));
}

/// refresh の hop で URL を書き換えたら、キャッシュの検証子（ETag）は送らない（書き換える前の
/// URL のもので、識別子にもなる＝T-37 の 3 回目のレビュー Minor-2）
#[test]
fn refresh_hop_rewritten_by_strip_sends_no_validators() {
    let target = "http://site.com/p?utm_source=ddg";
    // ETag つきの古くなった項目を持つキャッシュで 1 回取り、送った要求を返す
    let run_at = |target: &str, from: Option<&str>, policy: Option<EgressPolicy>| {
        let mut store = MockStore::default();
        let mut jar = Jar::new();
        let mut c0 = MockConnector::new(vec![
            "HTTP/1.1 200 OK\r\nETag: \"track-123\"\r\nCache-Control: max-age=60\r\nContent-Length: 2\r\n\r\nok",
        ]);
        fetch(&mut store, &mut jar, &mut c0, NOW, target, Mode::Normal, None, None).unwrap();
        let mut c = MockConnector::new(vec![
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Length: 2\r\n\r\nok",
        ]);
        let mut guard = EgressGuard::default();
        if let Some(p) = policy {
            guard.set_policy("site.com", p);
        }
        let req = Req { url: target, initiator: from, top_level: true, post: None, redirected_from: from };
        fetch_req(&mut store, &mut jar, &mut c, NOW + 100, &req, Mode::Normal, None, Some(&mut guard)).unwrap();
        c.request_text(0)
    };
    let run = |from: Option<&str>| run_at(target, from, None);
    let sent = run(Some("http://ddg.com/l/?u=1"));
    assert!(!sent.contains("utm_source") && !sent.contains("If-None-Match"), "{sent}");
    // 書き換えの無い普通の取得は検証子を送る（テストの前提の確かめ）
    let sent = run(None);
    assert!(sent.contains("If-None-Match: \"track-123\""), "{sent}");
    // AlwaysStrip で Cookie だけ落とし URL を書き換えない refresh の hop は、検証子を送る
    let sent = run_at("http://site.com/p?a=1", Some("http://ddg.com/l/?u=1"), Some(EgressPolicy::AlwaysStrip));
    assert!(sent.contains("If-None-Match: \"track-123\""), "{sent}");
}

/// 利用者が「送らない」を選んだ Cookie はどの要求にも付かない。保管・更新は続き、戻せば付く。
/// 選択は policy の blob で永続し、古い版の読み方（`host\ttoken`）を壊さない（T-38）
#[test]
fn withheld_cookie_is_not_sent_and_persists() {
    let mut jar = Jar::new();
    let u = url("http://e.com/");
    jar.store_from(&u, "sid=1");
    jar.store_from(&u, "pref=dark");
    jar.set_withheld("e.com", "sid", true);
    assert_eq!(jar.header_for(&u).as_deref(), Some("pref=dark"));
    assert!(jar.views().iter().any(|v| v.name == "sid" && v.withheld));
    // 更新は続く（値が変わっても送らない）
    jar.store_from(&u, "sid=2");
    assert_eq!(jar.header_for(&u).as_deref(), Some("pref=dark"));
    // 永続して読み戻す
    assert!(jar.is_policy_dirty());
    let blob = jar.serialize_policies();
    let mut j2 = Jar::new();
    j2.load_policies(&blob);
    assert!(j2.is_withheld("e.com", "sid") && !j2.is_withheld("e.com", "pref"));
    // policy の行と並んでも混ざらない
    jar.set_policy("x.com", CookiePolicy::Deny);
    let mut j3 = Jar::new();
    j3.load_policies(&jar.serialize_policies());
    assert_eq!(j3.policy_list(), vec![(String::from("x.com"), CookiePolicy::Deny)]);
    assert!(j3.is_withheld("e.com", "sid"));
    // 戻すと付く
    jar.set_withheld("e.com", "sid", false);
    assert_eq!(jar.header_for(&u).as_deref(), Some("pref=dark; sid=2"));
    // 永続の行を壊す名前は受け付けない
    jar.set_withheld("e.com", "a\tb", true);
    assert!(!jar.is_withheld("e.com", "a\tb"));
    // host `!withhold` の policy も送らないの行と混ざらない（行の頭は tab。レビュー n-1）
    let mut j4 = Jar::new();
    j4.set_policy("!withhold", CookiePolicy::Deny);
    let mut j5 = Jar::new();
    j5.load_policies(&j4.serialize_policies());
    assert_eq!(j5.policy_list(), vec![(String::from("!withhold"), CookiePolicy::Deny)]);
    // 再送の写し（`Cookie:` の値）から送らない Cookie を外す
    jar.set_withheld("e.com", "sid", true);
    assert_eq!(jar.drop_withheld("e.com", "sid=2; pref=dark").as_deref(), Some("pref=dark"));
    assert_eq!(jar.drop_withheld("x.com", "sid=2").as_deref(), Some("sid=2"));
    assert_eq!(jar.drop_withheld("e.com", "sid=2"), None);
}

/// 再送で外すのは、通常の取得でも送らない Cookie だけ（T-38 の再レビュー Minor-1）
#[test]
fn resend_drops_only_what_a_normal_fetch_would_not_send() {
    // `e.com` の host-only の sid を送らないにしても、`a.e.com` の host-only の sid は送る
    let mut jar = Jar::new();
    jar.store_from(&url("http://e.com/"), "sid=E");
    jar.store_from(&url("http://a.e.com/"), "sid=A");
    jar.set_withheld("e.com", "sid", true);
    assert_eq!(jar.header_for(&url("http://a.e.com/")).as_deref(), Some("sid=A"));
    assert_eq!(jar.drop_withheld("a.e.com", "sid=A").as_deref(), Some("sid=A"));
    // Domain=e.com の Cookie を送らないにすれば、`a.e.com` への再送からも外す
    let mut jar = Jar::new();
    jar.store_from(&url("http://a.e.com/"), "sid=A");
    jar.store_from(&url("http://a.e.com/"), "tok=D; Domain=e.com");
    jar.set_withheld("e.com", "tok", true);
    assert_eq!(jar.header_for(&url("http://a.e.com/")).as_deref(), Some("sid=A"));
    assert_eq!(jar.drop_withheld("a.e.com", "sid=A; tok=D").as_deref(), Some("sid=A"));
    // 値が変わっていて分からないときは外す（安全側）
    assert_eq!(jar.drop_withheld("a.e.com", "tok=old").as_deref(), None);
}
