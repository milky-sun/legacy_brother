//! egress ポリシーの純ロジック（architecture/02 §6.3）。
//!
//! redirect 遷移 `from -> to` が cross-site へ追跡データ（cookie／tracking param）を
//! 運ぶかを判定し、[`httpmin::EgressVerdict`] を返す。**分類は純関数**（jar/OS 非依存・
//! 状態は呼び手が渡す）ゆえ host std で決定的にテストできる。
//!
//! - **PSL 不採用デグレード**: 登録ドメインを厳密計算できないため host ベース近似。
//!   誤分類は必ず安全側（Gate）へ倒す——cross-site を same-site と誤って黙って通さない。
//! - **tracking denylist**: 既知の代表集合を落とすヒューリスティック（網羅は不可能）。

use alloc::string::String;
use alloc::vec::Vec;

use httpmin::EgressVerdict;
use urlmin::Url;

/// egress 連鎖の上限（`httpmin::MAX_REDIRECTS=10` 未満）。超過は Gate 側へ。
pub const EGRESS_CHAIN_MAX: usize = 5;

/// 追跡パラメータの denylist（architecture/02 §6.3 の代表集合・大小無視で照合）。
pub const TRACKING_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "gclid",
    "fbclid",
    "msclkid",
    "mc_eid",
    "igshid",
    "_hsenc",
    "_hsmi",
];

/// per-destination の egress ポリシー（既定 `Prompt`）。永続は host\tpolicy 行（cookie 同型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EgressPolicy {
    /// cross-site 追跡遷移は top-level で停止提示・サブリソースは silent strip（既定）。
    #[default]
    Prompt,
    /// この destination への遷移は常に自動追従（全データ運搬）。
    AlwaysAllow,
    /// この destination への遷移は常に strip（tracking 除去＋cross-site cookie 抑止）。
    AlwaysStrip,
}

impl EgressPolicy {
    /// 永続トークン。未知トークンは deserialize 側で skip（forward-compat）。
    pub fn token(&self) -> &'static str {
        match self {
            EgressPolicy::Prompt => "prompt",
            EgressPolicy::AlwaysAllow => "allow",
            EgressPolicy::AlwaysStrip => "strip",
        }
    }

    pub fn from_token(s: &str) -> Option<EgressPolicy> {
        match s {
            "prompt" => Some(EgressPolicy::Prompt),
            "allow" => Some(EgressPolicy::AlwaysAllow),
            "strip" => Some(EgressPolicy::AlwaysStrip),
            _ => None, // 未知（将来の Block 等）は無視＝Prompt 扱いへ安全に落ちる
        }
    }
}

/// per-origin の cookie ポリシー（既定 `Allow`＝現挙動・architecture/02 §6.2）。
/// enforce は `Jar::header_for`/`store_from` の前段（httpmin の CookieJar hook）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CookiePolicy {
    /// 送出・受理とも制限なし（既定・現挙動維持）。
    #[default]
    Allow,
    /// この host へは送出も受理もしない（`cookie_header`=None・`store`=no-op）。
    Deny,
    /// 送出/受理はするが永続 cookie を作らせない（プロセス終了で消える session へ降格）。
    SessionOnly,
}

impl CookiePolicy {
    /// 永続トークン。未知トークンは deserialize 側で skip（forward-compat）。
    pub fn token(&self) -> &'static str {
        match self {
            CookiePolicy::Allow => "allow",
            CookiePolicy::Deny => "deny",
            CookiePolicy::SessionOnly => "session",
        }
    }

    pub fn from_token(s: &str) -> Option<CookiePolicy> {
        match s {
            "allow" => Some(CookiePolicy::Allow),
            "deny" => Some(CookiePolicy::Deny),
            "session" => Some(CookiePolicy::SessionOnly),
            _ => None, // 未知は無視＝Allow 扱い（既定）へ安全に落ちる
        }
    }
}

/// redirect 遷移 `from -> to` の egress 判定。
///
/// `cookie`＝jar が `to` へ算出した Cookie ヘッダ値（呼び手が渡す）・`interactive`＝この
/// チェーンが top-level（arm 済み）か・`chain_depth`＝hop 番号。
pub fn classify(
    from: &Url,
    to: &Url,
    cookie: Option<&str>,
    policy: EgressPolicy,
    interactive: bool,
    chain_depth: usize,
) -> EgressVerdict {
    match policy {
        EgressPolicy::AlwaysAllow => EgressVerdict::Auto,
        EgressPolicy::AlwaysStrip => EgressVerdict::Strip {
            rewritten_query: strip_tracking(to.query.as_deref()),
            drop_cookie: !same_site(from, to),
        },
        EgressPolicy::Prompt => {
            // 同一登録ドメイン内（HTTP→HTTPS 昇格・www 正規化・末尾スラッシュ・同一
            // サイト 302 を含む）は良性ゆえ素通し。
            if same_site(from, to) {
                return EgressVerdict::Auto;
            }
            let has_cookie = cookie.map(|c| !c.is_empty()).unwrap_or(false);
            let has_tracking = has_tracking_params(to.query.as_deref());
            let over_chain = chain_depth > EGRESS_CHAIN_MAX;
            if has_cookie || has_tracking || over_chain {
                if interactive {
                    EgressVerdict::Stop // top-level: 停止して差し戻し
                } else {
                    // サブリソース: 黙って除去追従（尋ねると使い物にならない・§5）
                    EgressVerdict::Strip {
                        rewritten_query: strip_tracking(to.query.as_deref()),
                        drop_cookie: true,
                    }
                }
            } else {
                EgressVerdict::Auto // 無害な cross-site（cookie 空・tracking 無し・連鎖内）
            }
        }
    }
}

/// Referer の規則（roadmap/27 §3・`referer`）。一般のブラウザの既定
/// （`strict-origin-when-cross-origin`・W3C Referrer Policy §3）より**常に少なく**送る:
///
/// | 宛先（その hop の URL） | 送るもの |
/// |---|---|
/// | 同じ origin | 参照元の URL（fragment・userinfo は urlmin が持たない） |
/// | 同じサイト（[`same_site`]）の別 origin | 参照元の origin だけ（`https://www.example.jp/`） |
/// | 別サイト | 送らない |
/// | 参照元が https で宛先が http | 送らない |
///
/// 参照元が http(s) でない（`about:`・`file:` など）なら送らない。同じサイトの判定は PSL を持たない
/// 近似で、外れは両方向にあり得る（`a.example.jp`⇔`b.example.jp` は別サイト＝送らない側、
/// `github.io`⇔`x.github.io` は同じサイト）。同じサイトと誤っても送るのは origin だけで、
/// 一般のブラウザの既定（別サイトにも origin）を超えない。
pub struct RefererPolicy {
    from: Url,
}

impl RefererPolicy {
    /// 参照元の URL（文書の最終 URL）。http(s) でなければ None（送るものが無い）
    pub fn new(referrer: &str) -> Option<RefererPolicy> {
        let from = Url::parse(referrer)?;
        matches!(from.scheme.as_str(), "http" | "https").then_some(RefererPolicy { from })
    }
}

impl httpmin::RefererSource for RefererPolicy {
    fn referer_for(&self, target: &Url) -> Option<String> {
        let from = &self.from;
        if from.scheme == "https" && target.scheme != "https" {
            return None;
        }
        let port = |u: &Url| u.port.unwrap_or(if u.scheme == "https" { 443 } else { 80 });
        let same_origin = from.scheme == target.scheme
            && from.host.eq_ignore_ascii_case(&target.host)
            && port(from) == port(target);
        if same_origin {
            return Some(alloc::string::ToString::to_string(from));
        }
        if same_site(from, target) {
            let mut o = alloc::format!("{}://{}", from.scheme, from.host);
            if let Some(p) = from.port {
                o.push_str(&alloc::format!(":{p}"));
            }
            o.push('/');
            return Some(o);
        }
        None
    }
}

/// 同一登録ドメイン近似（PSL 不採用・誤分類は安全側 false=cross-site へ）。
///
/// host 完全一致 ∨ ドット境界付き dotted-suffix（`www.example.com` ⊃ `example.com`）。
/// **素の `ends_with` は使わない**（`notevil.com`⊅`evil.com`）——`cookie.rs` の
/// `domain_match` と同じドット境界ガードを双方向に適用。IP は等価のみ。
pub fn same_site(a: &Url, b: &Url) -> bool {
    let ha = a.host.as_str();
    let hb = b.host.as_str();
    if ha.eq_ignore_ascii_case(hb) {
        return true;
    }
    if is_ip(ha) || is_ip(hb) {
        return false; // IP は完全一致のみ same-site
    }
    dotted_suffix(ha, hb) || dotted_suffix(hb, ha)
}

/// host が base の dotted-suffix か（`host="www.example.com", base="example.com"` → true）。
/// base は 2 ラベル以上（ドットを含む）＝bare TLD 一致（`foo.com` vs `com`）を弾く。
fn dotted_suffix(host: &str, base: &str) -> bool {
    host.len() > base.len()
        && base.contains('.')
        && host.ends_with(base)
        && host.as_bytes()[host.len() - base.len() - 1] == b'.'
}

/// IPv4 dotted-quad か（IPv6 ブラケットは urlmin 非対応——roadmap/02 注記）。
/// **cookie の domain 判定（`cookie.rs`）と same-site 判定の唯一の定義**——2 つが別基準に
/// ずれると「cookie は IP 扱い・egress は名前扱い」の食い違いが生じるため 1 つに保つ。
pub(crate) fn is_ip(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// query に denylist の追跡パラメータが 1 つでも含まれるか（key 大小無視）。
pub fn has_tracking_params(query: Option<&str>) -> bool {
    match query {
        None => false,
        Some(q) => q.split('&').any(|seg| is_tracking(param_key(seg))),
    }
}

/// 追跡パラメータを除去して query を再構成（全除去なら None・順序温存）。
pub fn strip_tracking(query: Option<&str>) -> Option<String> {
    let q = query?;
    let mut out = String::new();
    for seg in q.split('&') {
        if seg.is_empty() || is_tracking(param_key(seg)) {
            continue;
        }
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(seg);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// `k=v` or `k` から key を取り出す。
fn param_key(seg: &str) -> &str {
    match seg.split_once('=') {
        Some((k, _)) => k,
        None => seg,
    }
}

/// key が denylist にあるか（大小無視）。
fn is_tracking(key: &str) -> bool {
    TRACKING_PARAMS.iter().any(|t| key.eq_ignore_ascii_case(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn referer(from: &str, to: &str) -> Option<String> {
        use httpmin::RefererSource;
        RefererPolicy::new(from)?.referer_for(&Url::parse(to).unwrap())
    }

    /// roadmap/27 §3 の表の 4 行と、参照元が http(s) でないとき
    #[test]
    fn referer_policy_sends_less_than_browser_default() {
        let page = "https://www.example.jp/a/b?q=1#frag";
        // 同じ origin: URL 全体（fragment は落ちる）
        assert_eq!(
            referer(page, "https://www.example.jp/img.png").as_deref(),
            Some("https://www.example.jp/a/b?q=1")
        );
        // 同じサイトの別 origin: origin だけ
        assert_eq!(
            referer(page, "https://static.www.example.jp/x.css").as_deref(),
            Some("https://www.example.jp/")
        );
        assert_eq!(
            referer(page, "https://www.example.jp:8443/x").as_deref(),
            Some("https://www.example.jp/")
        );
        // 別サイト: 送らない（既定のブラウザは origin を送る）
        assert_eq!(referer(page, "https://cdn.other.com/x.png"), None);
        // https → http: 送らない（同じ host でも）
        assert_eq!(referer(page, "http://www.example.jp/x"), None);
        // http → https の同じ host は別 origin・同じサイト: origin だけ
        assert_eq!(
            referer("http://example.jp:8080/p", "https://example.jp/").as_deref(),
            Some("http://example.jp:8080/")
        );
        // 参照元が内部ページ・file:
        assert_eq!(referer("about:home", "https://example.jp/"), None);
        assert_eq!(referer("file:///tmp/a.html", "https://example.jp/"), None);
    }

    /// `is_ip` は cookie の domain 判定と same-site 判定が共有する唯一の基準（T-02）。
    #[test]
    fn is_ip_accepts_only_dotted_quad_of_short_digit_labels() {
        assert!(is_ip("127.0.0.1"));
        assert!(is_ip("10.88.115.107"));
        assert!(!is_ip("example.com"));
        assert!(!is_ip("1.2.3")); // 3 ラベル
        assert!(!is_ip("1.2.3.4.5")); // 5 ラベル
        assert!(!is_ip("1..3.4")); // 空ラベル
        assert!(!is_ip("1234.1.1.1")); // 4 桁
        assert!(!is_ip("1.2.3.a"));
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    // ---- same_site（PSL 不採用デグレード・誤分類は必ず Gate 側） ----

    #[test]
    fn same_site_exact_and_scheme_upgrade() {
        // 完全一致・HTTP→HTTPS 昇格（host 同一）は same-site
        assert!(same_site(&url("http://e.com/"), &url("https://e.com/")));
        assert!(same_site(&url("https://e.com/a"), &url("https://e.com/b?x=1")));
    }

    #[test]
    fn same_site_dotted_suffix_www_normalization() {
        // www 正規化・サブドメイン→登録ドメインは dotted-suffix で same-site
        assert!(same_site(&url("https://www.example.com/"), &url("https://example.com/")));
        assert!(same_site(&url("https://example.com/"), &url("https://www.example.com/")));
    }

    #[test]
    fn same_site_adversarial_suffix_is_cross_site() {
        // 素の ends_with の罠: notevil.com は evil.com の suffix でも別サイト
        assert!(!same_site(&url("https://notevil.com/"), &url("https://evil.com/")));
        assert!(!same_site(&url("https://evil.com/"), &url("https://notevil.com/")));
    }

    #[test]
    fn same_site_bare_tld_guard() {
        // bare TLD（com）一致で same-site にしない
        assert!(!same_site(&url("https://foo.com/"), &url("https://bar.com/")));
    }

    #[test]
    fn same_site_shared_public_suffix_falls_to_cross_site() {
        // 公開サフィックスを共有する別登録ドメインは「互いに suffix でない」→ cross-site
        // （over-ask に安全に倒れる・cross-site を黙って通さない＝Minor-3）
        assert!(!same_site(&url("https://a.example.com/"), &url("https://b.example.com/")));
        assert!(!same_site(&url("https://a.co.jp/"), &url("https://b.co.jp/")));
    }

    #[test]
    fn same_site_ip_exact_only() {
        assert!(same_site(&url("http://127.0.0.1/"), &url("http://127.0.0.1/x")));
        // IP は suffix マッチさせない
        assert!(!same_site(&url("http://1.2.3.4/"), &url("http://2.3.4.5/")));
    }

    #[test]
    fn loopback_names_are_cross_site() {
        // E2E で cross-site を作る前提（127.0.0.1 と localhost は別 host 文字列）
        assert!(!same_site(&url("http://127.0.0.1/"), &url("http://localhost/")));
    }

    // ---- tracking param 検出・除去 ----

    #[test]
    fn tracking_detection_and_strip() {
        assert!(has_tracking_params(Some("a=1&utm_source=x&b=2")));
        assert!(!has_tracking_params(Some("a=1&b=2")));
        assert!(!has_tracking_params(None));
        // 除去は順序温存・非追跡のみ残す
        assert_eq!(strip_tracking(Some("a=1&utm_source=x&b=2")).as_deref(), Some("a=1&b=2"));
        // 全部追跡なら None
        assert_eq!(strip_tracking(Some("utm_source=x&gclid=y")), None);
        // 大小無視
        assert!(has_tracking_params(Some("UTM_SOURCE=x")));
        // `=` 無しキー・重複 & も壊さない
        assert_eq!(strip_tracking(Some("x&&utm_medium=e&y")).as_deref(), Some("x&y"));
    }

    // ---- classify truth-table ----

    #[test]
    fn classify_always_allow_and_strip() {
        let f = url("https://a.com/");
        let t = url("https://b.com/?utm_source=x");
        assert_eq!(
            classify(&f, &t, Some("s=1"), EgressPolicy::AlwaysAllow, true, 1),
            EgressVerdict::Auto
        );
        assert_eq!(
            classify(&f, &t, Some("s=1"), EgressPolicy::AlwaysStrip, true, 1),
            EgressVerdict::Strip { rewritten_query: None, drop_cookie: true }
        );
    }

    #[test]
    fn classify_prompt_same_site_is_auto() {
        // same-site は cookie/tracking があっても Auto（尋ねない）
        let f = url("https://e.com/");
        let t = url("https://e.com/next?utm_source=x");
        assert_eq!(
            classify(&f, &t, Some("s=1"), EgressPolicy::Prompt, true, 1),
            EgressVerdict::Auto
        );
    }

    #[test]
    fn classify_prompt_cross_site_benign_is_auto() {
        // cross-site でも cookie 空・tracking 無し・連鎖内は Auto（無害）
        let f = url("https://a.com/");
        let t = url("https://b.com/plain");
        assert_eq!(
            classify(&f, &t, None, EgressPolicy::Prompt, true, 1),
            EgressVerdict::Auto
        );
    }

    #[test]
    fn classify_prompt_cross_site_tracking_interactive_stops() {
        let f = url("https://a.com/");
        let t = url("https://b.com/?utm_source=x");
        assert_eq!(
            classify(&f, &t, None, EgressPolicy::Prompt, true, 1),
            EgressVerdict::Stop
        );
    }

    #[test]
    fn classify_prompt_cross_site_cookie_interactive_stops() {
        let f = url("https://a.com/");
        let t = url("https://b.com/");
        assert_eq!(
            classify(&f, &t, Some("id=1"), EgressPolicy::Prompt, true, 1),
            EgressVerdict::Stop
        );
    }

    #[test]
    fn classify_prompt_subresource_strips_silently() {
        // 非対話（サブリソース）は Stop でなく Strip（cookie 抑止＋tracking 除去）
        let f = url("https://a.com/");
        let t = url("https://b.com/?utm_source=x&keep=1");
        assert_eq!(
            classify(&f, &t, Some("id=1"), EgressPolicy::Prompt, false, 1),
            EgressVerdict::Strip {
                rewritten_query: Some(String::from("keep=1")),
                drop_cookie: true
            }
        );
    }

    #[test]
    fn classify_chain_overflow_gates() {
        // cookie 空・tracking 無しでも連鎖上限超は Gate（interactive で Stop）
        let f = url("https://a.com/");
        let t = url("https://b.com/plain");
        assert_eq!(
            classify(&f, &t, None, EgressPolicy::Prompt, true, EGRESS_CHAIN_MAX + 1),
            EgressVerdict::Stop
        );
    }

    #[test]
    fn policy_token_roundtrip() {
        for p in [EgressPolicy::Prompt, EgressPolicy::AlwaysAllow, EgressPolicy::AlwaysStrip] {
            assert_eq!(EgressPolicy::from_token(p.token()), Some(p));
        }
        assert_eq!(EgressPolicy::from_token("block"), None); // 未知は None（forward-compat）
    }

    #[test]
    fn cookie_policy_token_roundtrip() {
        for p in [CookiePolicy::Allow, CookiePolicy::Deny, CookiePolicy::SessionOnly] {
            assert_eq!(CookiePolicy::from_token(p.token()), Some(p));
        }
        assert_eq!(CookiePolicy::from_token("bogus"), None); // 未知は None（forward-compat）
        assert_eq!(CookiePolicy::default(), CookiePolicy::Allow); // 既定＝現挙動
    }
}
