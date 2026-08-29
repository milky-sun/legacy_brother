//! `about:cookies` — per-host の cookie 可否設定と保管 cookie 一覧（roadmap/21 §4）。
//!
//! **操作対象は request host**（policy の enforce キーと同一）。cookie 一覧の `domain`
//! （Set-Cookie の Domain 属性）は**情報表示のみ**で actionable にしない——別キー空間ゆえ
//! 「domain を拒否」しても実 request host へは効かず under-enforcement になる。
//! 値は決して出さない（診断ページに秘密を晒さない）。

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use engine::escape_html;
use fetchmin::{CookiePolicy, CookieView};
use urlmin::Url;

/// cookie 設定ページの URL（shell が内部ページとして組む）。
/// 決定リンクの [`COOKIE_PREFIX`]（単数形）とは**別綴り**（同綴りだと一覧自身が傍受に食われる）。
pub const COOKIES_PAGE_URL: &str = "about:cookies";

/// per-host ポリシー決定リンクの prefix（`about:cookie/<policy>/<host>`）。
/// shell の傍受と本モジュールの生成が共有する唯一の綴り。
pub const COOKIE_PREFIX: &str = "about:cookie/";

/// ページに出す選択肢の並び（生成と網羅テストが共有する）。
pub const COOKIE_POLICY_CHOICES: [CookiePolicy; 3] = [
    CookiePolicy::Allow,
    CookiePolicy::Deny,
    CookiePolicy::SessionOnly,
];

/// URL から cookie マネージャの操作キー（**request host**）を得る。
///
/// `about:`・host 空（`file://`）・parse 不能は `None`（操作対象外）。**この抽出が
/// enforce 側（`Jar` の policy 評価キー）とずれると、UI で「拒否」しても効かない**
/// （roadmap/21 §4 の設計 Major-1）。∴ 両 shell がこの 1 実装を共有する。
pub fn policy_host(url: &str) -> Option<String> {
    let u = Url::parse(url)?;
    if u.host.is_empty() {
        return None;
    }
    Some(u.host)
}

/// `about:cookie/` の残り（`<policy>/<host>`）を純粋にパースする。
///
/// 不正形（host 欠落・未知トークン・host 空）は `None`＝**設定せず一覧へ戻す**（安全側）。
/// policy token に `/` は無く host にも `/` は無い（urlmin 検証済）ゆえ `split_once('/')` で
/// 健全に分解できる。生成側（[`cookies_page`]）と同じモジュールに置き綴りを 1 箇所に保つ。
pub fn parse_cookie_decision(rest: &str) -> Option<(CookiePolicy, &str)> {
    let (tok, host) = rest.split_once('/')?;
    let policy = CookiePolicy::from_token(tok)?;
    if host.is_empty() {
        return None;
    }
    Some((policy, host))
}

/// 訪問履歴 host ∪ 設定済み policy host を重複排除・安定順（sort）で束ねる純ロジック
/// （cookie マネージャの操作対象＝request host・roadmap/21 §4・設計 Major-1）。worker から
/// 切り出して env（TestProfile）非依存で純テストできるようにする（設計レビュー Minor）。
pub fn merge_policy_hosts(history_hosts: &[String], policy_hosts: &[String]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for h in history_hosts.iter().chain(policy_hosts.iter()) {
        if !hosts.contains(h) {
            hosts.push(h.clone());
        }
    }
    hosts.sort();
    hosts
}

/// cookie ポリシーの表示名（roadmap/21 §4）。
pub fn cookie_policy_label(p: CookiePolicy) -> &'static str {
    match p {
        CookiePolicy::Allow => "許可",
        CookiePolicy::Deny => "拒否",
        CookiePolicy::SessionOnly => "セッションのみ",
    }
}

/// cookie 管理ページ（roadmap/21 §4）。per-host の可否設定（Allow/Deny/SessionOnly）と
/// 保管中の cookie 一覧（**値は出さない**——診断ページに秘密を晒さない）を dogfood 描画する。
/// 決定リンクは `about:cookie/<policy>/<host>` で shell が傍受する（handle_cookie_decision）。
///
/// **操作対象の `hosts` は request host**（訪問履歴＋設定済み policy host）で、policy 評価の
/// キーと一致する（設計 Major-1）。cookie 一覧の `domain`（Set-Cookie の Domain 属性）は
/// **情報表示のみ**で actionable にしない——別キー空間ゆえ「domain を拒否」しても実 request
/// host（サブドメイン等）へは効かず under-enforcement になるため。cross-subdomain や
/// third-party（サブリソース host）は本 closure の範囲外（roadmap/21 §4）。
pub fn cookies_page(
    hosts: &[String],
    views: &[CookieView],
    policies: &[(String, CookiePolicy)],
) -> String {
    let mut body = String::from("<h1>Cookie 設定</h1>");
    body.push_str(
        "<p>ポリシーは<strong>訪問先サイト（host）ごと</strong>に効きます。</p>",
    );
    // 設定済みポリシー（非既定のみ・既定 Allow は載らない）を先に見せる。
    body.push_str("<h2>サイト別ポリシー</h2>");
    if policies.is_empty() {
        body.push_str("<p>すべて既定（Allow）です。</p>");
    } else {
        body.push_str("<ul>");
        for (host, p) in policies {
            body.push_str(&format!(
                "<li>{}: {}</li>",
                escape_html(host),
                cookie_policy_label(*p)
            ));
        }
        body.push_str("</ul>");
    }
    // ポリシー変更（訪問した request host に allow/deny/session リンク＝enforce キーと一致）。
    if hosts.is_empty() {
        body.push_str("<p>設定対象のサイトがありません（サイトを訪問すると現れます）。</p>");
    } else {
        body.push_str("<h2>ポリシー変更</h2><ul>");
        for host in hosts {
            let esc = escape_html(host);
            body.push_str(&format!("<li>{esc}: "));
            for (i, p) in COOKIE_POLICY_CHOICES.iter().enumerate() {
                if i > 0 {
                    body.push_str(" / ");
                }
                // 綴り（token）と文言（label）は fetchmin/本モジュールの 1 箇所が正
                body.push_str(&format!(
                    "<a href=\"{COOKIE_PREFIX}{}/{esc}\">{}</a>",
                    p.token(),
                    cookie_policy_label(*p)
                ));
            }
            body.push_str("</li>");
        }
        body.push_str("</ul>");
    }
    // 保管中の cookie 一覧（値は伏せる・domain/name/path/フラグのみ・**情報表示**）。
    body.push_str("<h2>保管中の Cookie（情報表示）</h2>");
    if views.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str("<ul>");
        for v in views {
            let mut flags = String::new();
            if v.secure {
                flags.push_str(" Secure");
            }
            if v.http_only {
                flags.push_str(" HttpOnly");
            }
            flags.push_str(if v.session { " session" } else { " 永続" });
            body.push_str(&format!(
                "<li>{} = {}（path {}）{}</li>",
                escape_html(&v.domain),
                escape_html(&v.name),
                escape_html(&v.path),
                escape_html(flags.trim())
            ));
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>Cookie 設定</title></head><body>{body}</body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;
    use alloc::vec;

    fn view(domain: &str, name: &str) -> CookieView {
        CookieView {
            domain: domain.to_string(),
            name: name.to_string(),
            path: "/".to_string(),
            secure: false,
            http_only: true,
            session: true,
        }
    }

    /// 訪問 host には 3 択の決定リンクが出る（綴りは CookiePolicy::token が唯一の正）
    #[test]
    fn hosts_get_all_policy_links() {
        let page = cookies_page(&["e.jp".to_string()], &[], &[]);
        for p in COOKIE_POLICY_CHOICES {
            assert!(
                page.contains(&format!("{COOKIE_PREFIX}{}/e.jp", p.token())),
                "{} のリンクが無い",
                p.token()
            );
            assert!(page.contains(cookie_policy_label(p)));
        }
    }

    /// 対象 host ゼロなら決定リンクを出さない（押せない選択肢を偽らない）。
    /// **3 つの空 hint をすべて固定**する（コードレビュー MI-4 で移設時に落ちていた assert の復元）。
    #[test]
    fn no_hosts_no_links() {
        let page = cookies_page(&[], &[], &[]);
        assert!(!page.contains(COOKIE_PREFIX));
        assert!(page.contains("すべて既定"), "ポリシー無しの hint");
        assert!(page.contains("設定対象のサイトがありません"), "操作 host 無しの hint");
        assert!(page.contains("まだありません"), "cookie 無しの hint");
    }

    /// 保管 cookie は **値を出さない**（domain/name/path/フラグのみ）
    #[test]
    fn views_never_expose_values() {
        let page = cookies_page(&[], &[view("e.jp", "sid")], &[]);
        assert!(page.contains("sid"));
        assert!(page.contains("e.jp"));
        assert!(page.contains("session"));
        assert!(page.contains("HttpOnly"));
    }

    /// 生成した token は必ず同じ policy へ戻る（生成側と解釈側の綴りが 1 箇所）
    #[test]
    fn decision_roundtrips() {
        for p in COOKIE_POLICY_CHOICES {
            let rest = format!("{}/{}", p.token(), "e.jp");
            assert_eq!(parse_cookie_decision(&rest), Some((p, "e.jp")));
        }
    }

    /// 不正形は None（設定しない＝安全側）
    #[test]
    fn malformed_decision_is_none() {
        for bad in ["", "allow", "allow/", "bogus/e.jp", "/e.jp", "ALLOW/e.jp"] {
            assert_eq!(parse_cookie_decision(bad), None, "{bad}");
        }
    }

    /// host は重複排除・sort され、履歴 host と policy host が合流する
    #[test]
    fn merge_dedups_and_sorts() {
        let hist = vec!["b.jp".to_string(), "a.jp".to_string(), "b.jp".to_string()];
        let pol = vec!["c.jp".to_string(), "a.jp".to_string()];
        assert_eq!(merge_policy_hosts(&hist, &pol), vec!["a.jp", "b.jp", "c.jp"]);
    }

    /// host・cookie domain・**cookie 名**は HTML エスケープされる
    /// （name の検査はコードレビュー MI-4 で移設時に落ちていた assert の復元）。
    #[test]
    fn cookies_page_escapes() {
        let page = cookies_page(&["<b>".to_string()], &[view("<i>", "<s>")], &[]);
        assert!(!page.contains("<b>"));
        assert!(!page.contains("<i>"));
        assert!(!page.contains("<s>"), "cookie 名を escape");
        assert!(page.contains("&lt;b&gt;"));
        assert!(page.contains("&lt;s&gt;"));
    }

    #[test]
    fn cookies_page_renders_policies_cookies_and_links() {
        // 操作 host（request host）は cookie domain と別に渡す（Major-1）
        let hosts = vec![String::from("www.shop.example"), String::from("ads.example")];
        let views = vec![CookieView {
            domain: String::from("shop.example"), // Domain 属性＝情報表示のみ
            name: String::from("cart"),
            path: String::from("/"),
            secure: true,
            http_only: false,
            session: false,
        }];
        let policies = vec![(String::from("ads.example"), CookiePolicy::Deny)];
        let page = cookies_page(&hosts, &views, &policies);
        // 設定済みポリシー
        assert!(page.contains("ads.example"), "ポリシー済み host を表示");
        assert!(page.contains("拒否"));
        // 保管 cookie（値は出さない・domain は情報表示）
        assert!(page.contains("shop.example"));
        assert!(page.contains("cart"));
        assert!(page.contains("Secure"));
        // 変更リンクは request host に付く（cookie domain には付かない）
        assert!(page.contains(&format!("{COOKIE_PREFIX}deny/www.shop.example")));
        assert!(page.contains(&format!("{COOKIE_PREFIX}allow/ads.example")));
        assert!(page.contains(&format!("{COOKIE_PREFIX}session/www.shop.example")));
        // cookie の Domain 属性（shop.example）を actionable キーにしない（Major-1）
        assert!(!page.contains(&format!("{COOKIE_PREFIX}deny/shop.example")));
    }

    /// 決定リンク行は **移設前のリテラル出力と byte 同一**（`token()` ループ化の挙動保存を固定
    /// ＝DEVELOPMENT §5.5「意図的変更を逆正規化した残差ゼロ」の残り 1 点の立証）。
    #[test]
    fn policy_link_row_is_byte_identical_to_literal_form() {
        let page = cookies_page(&["e.jp".to_string()], &[], &[]);
        let expected = "<li>e.jp: \
                        <a href=\"about:cookie/allow/e.jp\">許可</a> / \
                        <a href=\"about:cookie/deny/e.jp\">拒否</a> / \
                        <a href=\"about:cookie/session/e.jp\">セッションのみ</a></li>";
        assert!(page.contains(expected), "実出力:\n{page}");
    }

    /// 操作キーは request host。about:／host 空／parse 不能は対象外。
    #[test]
    fn policy_host_extracts_request_host() {
        assert_eq!(policy_host("http://www.e.jp/p?a=1"), Some("www.e.jp".to_string()));
        assert_eq!(policy_host("https://e.jp:8443/"), Some("e.jp".to_string()));
        assert_eq!(policy_host("about:network"), None);
        assert_eq!(policy_host("file:///tmp/x.html"), None);
        assert_eq!(policy_host(""), None);
    }
}
