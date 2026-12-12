//! `about:network` — 通信ログ（net-inspector）と再送リンク（roadmap/22 §7.3・architecture/02 §6.4）。
//!
//! Net 実装が持つ fetch ログ（[`RequestRecord`]）を描き、各レコードの送出記述子を
//! drop/strip 編集して再送する導線を出す。再送リンクの綴り（[`REQUEST_PREFIX`]）と
//! その意味（[`ResendKind`]）と編集の適用（[`apply_resend`]）を 1 モジュールに揃える
//! ——**綴り・解釈・適用が離れると片方だけ変わって silently ineffective になる**。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use fetchmin::{Disposition, RequestRecord};
use httpmin::spec::{apply_edit, request_url, strip, to_curl, Edit, RequestSpec, Source};

use crate::source_label;

/// 通信ログ一覧ページの URL（shell が内部ページとして組む）。
/// 決定リンクの [`REQUEST_PREFIX`] とは**別綴り**（同綴りだと一覧自身が傍受に食われる）。
pub const NETWORK_PAGE_URL: &str = "about:network";

/// 再送リンクの prefix（shell の傍受と本モジュールの生成で共有する唯一の綴り）。
pub const REQUEST_PREFIX: &str = "about:request/";

/// 再送アクション（`about:request/<action>/...` の意味・architecture/02 §6.4 forward）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResendKind {
    /// そのまま再送。
    AsIs,
    /// Cookie ヘッダを外して再送。
    NoCookie,
    /// 親注入 query param を全て外して再送。
    NoParams,
    /// 指定位置（params() 内 index）の param を外して再送。
    DropParamAt(usize),
}

/// `about:request/` の残り（`<action>/<idx>[/<paramidx>]`）を純粋にパースする。
/// 不正形・未知 action・非数値・余剰要素は None（呼び手が安全 no-op で一覧へ落とす）。
/// 純関数ゆえ net/env 非依存でテストできる（範囲判定は呼び手が実ログに対して行う）。
pub fn parse_resend(rest: &str) -> Option<(usize, ResendKind)> {
    let mut it = rest.split('/');
    let action = it.next()?;
    let idx: usize = it.next()?.parse().ok()?;
    let kind = match action {
        "resend" => ResendKind::AsIs,
        "nocookie" => ResendKind::NoCookie,
        "noparams" => ResendKind::NoParams,
        "dropparam" => {
            let pidx: usize = it.next()?.parse().ok()?;
            ResendKind::DropParamAt(pidx)
        }
        _ => return None,
    };
    // 余剰要素があれば不正形（末尾ゴミを弾く）。
    if it.next().is_some() {
        return None;
    }
    Some((idx, kind))
}

/// 再送する送出記述子を組む（[`parse_resend`] の結果を実ログの spec に適用する）。
///
/// **`None` は「再送しない」**（「無編集で再送」ではない）——範囲外 param を no-op に
/// 委ねると未編集 spec が丸ごと再送されてしまう（architecture/02 §6.4 の設計レビュー Minor-3）。
/// 値は spec 由来のみ＝任意値の注入面が無い。両 shell がこの 1 実装を共有する。
pub fn apply_resend(spec: &RequestSpec, kind: ResendKind) -> Option<RequestSpec> {
    match kind {
        ResendKind::AsIs => Some(spec.clone()),
        ResendKind::NoCookie => Some(strip(spec.clone(), true, false)),
        ResendKind::NoParams => Some(strip(spec.clone(), false, true)),
        // 位置指定削除（重複キーの片方だけ外せる）。範囲ガードは温存必須。
        ResendKind::DropParamAt(p) => {
            (p < spec.query.params().len()).then(|| apply_edit(spec.clone(), &Edit::DropParamAt(p)))
        }
    }
}

/// 再送の決定リンク（`about:request/` の残り）を、ログに対して**送る spec**へ解く（T-05）。
/// 綴りの解釈（`parse_resend`）・ログ行の参照（範囲外と spec 無し＝`file://` は None）・編集の
/// 適用（`apply_resend`）を 1 つにした——以前は両 shell が同じ 3 段を手で繋いでいた。
/// **`None` は「再送しない」**（呼び手は安全 no-op で一覧へ戻す）。送る（`fetch_spec`）のは呼び手。
pub fn resend_spec(rest: &str, log: &[RequestRecord]) -> Option<RequestSpec> {
    let (idx, kind) = parse_resend(rest)?;
    let spec = log.get(idx)?.spec.as_ref()?;
    apply_resend(spec, kind)
}

/// net-inspector（roadmap/22 §7.3・architecture/02 §6.4）: fetch ログを自作エンジンで描画。
/// 各レコードの帰結（Network/キャッシュ/再検証）・status・サイズ・URL と、送出リクエストの
/// 「親注入の前提条件」（送った Cookie・query param）を由来タグ付きで見せる。読み取り専用
/// （編集・再送・エクスポート実行は後続 closure＝egress-consent／forward）。
pub fn network_page(log: &[RequestRecord]) -> String {
    let mut body = String::from("<h1>通信ログ</h1>");
    if log.is_empty() {
        body.push_str("<p>まだ取得がありません。</p>");
        return format!(
            "<html><head><title>通信ログ</title></head><body>{body}</body></html>"
        );
    }
    // 新しい順（記録は古い順ゆえ逆順表示）。idx は記録順の位置＝再送リンクのキー
    // （about: は net 非経由でログ不変ゆえ、描画〜クリック間で idx は有効・§handle_resend）。
    for (idx, rec) in log.iter().enumerate().rev() {
        body.push_str("<ul>");
        let label = match rec.disposition {
            Disposition::Network => "Network",
            Disposition::CacheHit => "キャッシュ",
            Disposition::NotModified => "再検証(304)",
            Disposition::EgressBlocked => "egress 停止",
        };
        let post = rec.spec.as_ref().is_some_and(|s| s.method == httpmin::spec::Method::Post);
        body.push_str(&format!(
            "<li>[{}] {} {} {}</li>",
            label,
            rec.spec.as_ref().map_or("GET", |s| s.method.as_str()),
            rec.status,
            escape_html(&rec.url)
        ));
        // spec が Cookie/QueryParam を運ぶか（redirect 開示警告と再送リンク導線で共用＝
        // 判定重複を 1 箇所に集約・コードレビュー Minor-1）。
        let (has_cookie, has_param) = match &rec.spec {
            Some(s) => (
                s.headers.iter().any(|h| h.source == Source::Cookie),
                s.query.params().iter().any(|p| p.source == Source::QueryParam),
            ),
            None => (false, false),
        };
        // 真に redirect を辿った時のみ最終 URL を出す（判定は fetchmin が正規化して確定
        // ＝rec.redirected。生比較は末尾スラッシュ差で偽陽性になる——コードレビュー Minor）。
        if rec.redirected && !rec.final_url.is_empty() {
            // 後続 hop の送出は表示 spec（first-hop）と異なり得る。spec が Cookie/QueryParam
            // を運ぶ redirect の strip 再送は、cross-site 追跡 hop なら egress guard が実際に
            // 抑止する（enforce・fetch_spec を非対話で通す）。ただし宛先を AlwaysAllow にして
            // いれば classify は Auto ゆえ抑止されない。cookie を外した再送は、same-site 遷移を
            // 含む全 hop で jar を使わない（T-27・`RequestSpec::omit_credentials`）。
            // network_page は宛先 policy を持たないため、宛先非依存で真になる
            // hedge 文言で開示する（設計レビュー Major＝AlwaysAllow 先で断定を虚偽にしない）。
            let sensitive = has_cookie || has_param;
            let note = if !rec.later_hops.is_empty() {
                // 後続 hop の実送出を下に列挙する（T-24）ので、推測の hedge 文言は要らない。
                "（リダイレクト・後続 hop の送出は下）"
            } else if sensitive {
                "（リダイレクト有り・strip 再送時 cross-site 追跡は原則 egress guard が抑止〔AlwaysAllow 指定先は除く〕／cookie 無しの再送は全 hop で cookie を付けない）"
            } else {
                "（リダイレクト・表示 spec は元リクエスト）"
            };
            body.push_str(&format!(
                "<li>→ {}{}</li>",
                escape_html(&rec.final_url),
                note
            ));
            // redirect の 2 hop 目以降に実際に送ったもの（egress の strip 後・jar の再付与込み）。
            // 再送リンクは first-hop だけに付ける（後続 hop はサーバの Location が決める）。
            for (n, hop) in rec.later_hops.iter().enumerate() {
                body.push_str(&format!(
                    "<li>hop {}: {}</li>",
                    n + 2,
                    escape_html(&request_url(hop))
                ));
                let shown = push_sent(&mut body, hop);
                if shown == 0 {
                    body.push_str("<li>（cookie・param 無し）</li>");
                }
            }
        }
        body.push_str(&format!("<li>サイズ: {} バイト</li>", rec.body_len));
        if let Some(spec) = &rec.spec {
            push_sent(&mut body, spec);
            let intrinsic = spec
                .headers
                .iter()
                .filter(|h| h.source == Source::Intrinsic)
                .count();
            if intrinsic > 0 {
                body.push_str(&format!(
                    "<li>クライアント既定ヘッダ {intrinsic} 種</li>"
                ));
            }
            body.push_str(&format!(
                "<li>curl: {}</li>",
                escape_html(&to_curl(spec))
            ));
            // POST は body を残していないので再送しない（fetch_spec も断る・architecture/02 §6.6）
            if post {
                body.push_str("<li>（フォームの送信＝POST。body は残していないので、curl は body なし・再送はしない）</li>");
                body.push_str("</ul>");
                continue;
            }
            // 再送リンク（architecture/02 §6.4 forward）。host は drop/strip 編集＋再送のみ
            // （任意値 Set 編集は text 入力を要し Android パネルへ・§implement/32 §0）。
            body.push_str(&format!(
                "<li><a href=\"{REQUEST_PREFIX}resend/{idx}\">そのまま再送</a></li>"
            ));
            if has_cookie {
                body.push_str(&format!(
                    "<li><a href=\"{REQUEST_PREFIX}nocookie/{idx}\">cookie 無しで再送</a></li>"
                ));
            }
            let params = spec.query.params();
            if has_param {
                body.push_str(&format!(
                    "<li><a href=\"{REQUEST_PREFIX}noparams/{idx}\">param 無しで再送</a></li>"
                ));
                for (pidx, p) in params.iter().enumerate() {
                    if p.source == Source::QueryParam {
                        body.push_str(&format!(
                            "<li><a href=\"{REQUEST_PREFIX}dropparam/{idx}/{pidx}\">この param を外して再送: {}</a></li>",
                            escape_html(&p.key)
                        ));
                    }
                }
            }
        } else {
            body.push_str("<li>（wire リクエスト無し）</li>");
        }
        body.push_str("</ul>");
    }
    format!(
        "<html><head><title>通信ログ</title></head><body>{body}</body></html>"
    )
}

/// spec の送出のうち利用者が見るべきもの（クライアント既定＝Intrinsic 以外のヘッダと query
/// param）を `<li>` で足し、足した行数を返す。first-hop と後続 hop で同じ書式にする。
fn push_sent(body: &mut String, spec: &RequestSpec) -> usize {
    let mut n = 0;
    for h in spec.headers.iter().filter(|h| h.source != Source::Intrinsic) {
        body.push_str(&format!(
            "<li>{}: {}: {}</li>",
            source_label(h.source),
            escape_html(&h.name),
            escape_html(&h.value)
        ));
        n += 1;
    }
    for p in spec.query.params() {
        let v = p.value.as_deref().unwrap_or("");
        body.push_str(&format!(
            "<li>param: {}={}</li>",
            escape_html(&p.key),
            escape_html(v)
        ));
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    fn log_row(url: &str, spec: Option<RequestSpec>) -> RequestRecord {
        RequestRecord {
            url: String::from(url),
            final_url: String::from(url),
            disposition: Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 0,
            spec,
            later_hops: Vec::new(),
        }
    }

    /// 解釈・ログ参照・編集の 3 段が繋がっていること（T-05）。範囲外・spec 無し・不正形は None。
    #[test]
    fn resend_spec_resolves_against_the_log() {
        let u = Url::parse("https://e.jp/p?a=1&b=2").unwrap();
        let spec = build_spec(&u, 443, 443, None, &[]);
        let log = [log_row("file:///x.html", None), log_row("https://e.jp/p?a=1&b=2", Some(spec.clone()))];
        assert_eq!(resend_spec("resend/1", &log), Some(spec.clone()));
        let dropped = resend_spec("dropparam/1/0", &log).expect("param 0 を外して送る");
        assert_eq!(dropped.query.params().len(), 1);
        assert_eq!(resend_spec("resend/0", &log), None, "spec 無し（file://）は送らない");
        assert_eq!(resend_spec("resend/2", &log), None, "範囲外は送らない");
        assert_eq!(resend_spec("dropparam/1/5", &log), None, "範囲外 param は送らない");
        assert_eq!(resend_spec("bogus/1", &log), None, "不正形は送らない");
    }
    use alloc::vec;
    use alloc::vec::Vec;
    use httpmin::spec::build_spec;
    use urlmin::Url;

    fn rec() -> RequestRecord {
        let url = Url::parse("http://e.jp/p?utm_source=ad&keep=1").unwrap();
        RequestRecord {
            url: "http://e.jp/p?utm_source=ad&keep=1".into(),
            final_url: "http://e.jp/p?utm_source=ad&keep=1".into(),
            disposition: Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 12,
            spec: Some(build_spec(&url, 80, 80, Some("sid=abc"), &[])),
            later_hops: Vec::new(),
        }
    }

    /// 空ログでも安全（再送リンクを出さない＝押せない選択肢を偽らない）
    #[test]
    fn empty_log_has_no_resend_links() {
        let page = network_page(&[]);
        assert!(page.contains("まだ取得がありません"));
        assert!(!page.contains(REQUEST_PREFIX));
    }

    /// 送出記述子がある行には 4 種の再送リンクが出る（綴りは REQUEST_PREFIX が唯一の正）。
    /// **param 個別除去は 2 個目以降にも出す**（ループを `.take(1)` にしても気付けるように固定
    /// ＝コードレビュー MI-4 で移設時に落ちていた assert の復元）。
    #[test]
    fn record_lists_resend_links() {
        let page = network_page(&[rec()]);
        assert!(page.contains(&format!("{REQUEST_PREFIX}resend/0")));
        assert!(page.contains(&format!("{REQUEST_PREFIX}nocookie/0")));
        assert!(page.contains(&format!("{REQUEST_PREFIX}noparams/0")));
        assert!(page.contains(&format!("{REQUEST_PREFIX}dropparam/0/0")));
        assert!(
            page.contains(&format!("{REQUEST_PREFIX}dropparam/0/1")),
            "2 個目の param にも個別除去リンクが要る: {page}"
        );
    }

    /// POST の行は method を出し、再送のリンクを出さない（body を残していない）。curl は
    /// `-X POST` で Content-Length を出さない（forms-post レビュー m-3）
    #[test]
    fn post_row_shows_method_and_has_no_resend() {
        let mut r = rec();
        let spec = r.spec.as_mut().unwrap();
        spec.method = httpmin::spec::Method::Post;
        spec.headers.push(httpmin::spec::Header {
            name: String::from("Content-Length"),
            value: String::from("8"),
            source: Source::Intrinsic,
        });
        let page = network_page(&[r, rec()]);
        assert!(page.contains("[Network] POST 200"), "{page}");
        assert!(page.contains("[Network] GET 200"), "{page}");
        assert!(!page.contains(&format!("{REQUEST_PREFIX}resend/0")), "POST の行は再送しない");
        assert!(page.contains(&format!("{REQUEST_PREFIX}resend/1")), "GET の行は再送できる");
        assert!(page.contains("curl -X POST"), "{page}");
        assert!(!page.contains("Content-Length: 8"), "{page}");
    }

    /// `parse_resend` の全分岐と不正形（未知 action・非数値・余剰要素・欠落）
    #[test]
    fn parse_resend_covers_all_and_rejects_malformed() {
        assert_eq!(parse_resend("resend/3"), Some((3, ResendKind::AsIs)));
        assert_eq!(parse_resend("nocookie/0"), Some((0, ResendKind::NoCookie)));
        assert_eq!(parse_resend("noparams/1"), Some((1, ResendKind::NoParams)));
        assert_eq!(
            parse_resend("dropparam/2/5"),
            Some((2, ResendKind::DropParamAt(5)))
        );
        for bad in [
            "", "resend", "resend/x", "bogus/0", "resend/0/1", "dropparam/0",
            "dropparam/0/x", "dropparam/0/1/2",
        ] {
            assert_eq!(parse_resend(bad), None, "{bad}");
        }
    }

    /// 編集の適用: cookie/param が実際に落ち、範囲外 param は **再送しない**（None）
    #[test]
    fn apply_resend_edits_and_guards_range() {
        let spec = rec().spec.unwrap();
        let n = spec.query.params().len();

        let as_is = apply_resend(&spec, ResendKind::AsIs).unwrap();
        assert!(as_is.headers.iter().any(|h| h.source == Source::Cookie));

        let no_cookie = apply_resend(&spec, ResendKind::NoCookie).unwrap();
        assert!(!no_cookie.headers.iter().any(|h| h.source == Source::Cookie));

        let no_params = apply_resend(&spec, ResendKind::NoParams).unwrap();
        assert!(!no_params
            .query
            .params()
            .iter()
            .any(|p| p.source == Source::QueryParam));

        let dropped = apply_resend(&spec, ResendKind::DropParamAt(0)).unwrap();
        assert_eq!(dropped.query.params().len(), n - 1);

        assert!(apply_resend(&spec, ResendKind::DropParamAt(n)).is_none());
    }

    /// URL・ヘッダ値は HTML エスケープされる（診断ページに生の < > を出さない）
    #[test]
    fn network_page_escapes() {
        let mut r = rec();
        r.url = "http://x/?a=1&b=<script>".into();
        r.spec = None;
        let page = network_page(&[r]);
        assert!(!page.contains("<script>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(page.contains("&amp;b="));
    }

    /// 新しい順（記録は古い順）で並び、idx は**記録順**の位置を指す（再送キーの不変条件）
    #[test]
    fn newest_first_but_index_is_record_order() {
        let mut a = rec();
        a.url = "http://a.test/".into();
        let mut b = rec();
        b.url = "http://b.test/".into();
        let page = network_page(&[a, b]);
        let pos_a = page.find("b.test").unwrap();
        let pos_b = page.find("a.test").unwrap();
        assert!(pos_a < pos_b, "新しい順で並ぶ");
        // idx=1（記録順の 2 番目＝b.test）のリンクが b.test の行に属する
        let link_b = format!("{REQUEST_PREFIX}resend/1");
        assert!(page.find(&link_b).unwrap() < pos_b, "idx は記録順");
        let _: Vec<u8> = vec![];
    }

    #[test]
    fn network_page_renders_record_with_spec() {
        // Cookie と query param を持つ RequestSpec を build_spec 経由で組み、
        // Network レコードを 1 件描く。
        let u = Url::parse("http://e.jp/p?utm=x&b=1").unwrap();
        // build_spec(url, port, default_port, cookie, extra)——http 既定ポート
        let spec = build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = RequestRecord {
            url: String::from("http://e.jp/p?utm=x&b=1"),
            final_url: String::from("http://e.jp/p?utm=x&b=1"),
            disposition: Disposition::Network,
            redirected: false,
            status: 200,
            body_len: 42,
            spec: Some(spec),
            later_hops: Vec::new(),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("[Network] GET 200"));
        assert!(page.contains("e.jp/p"));
        assert!(page.contains("42 バイト"));
        // 送った Cookie が強調表示される
        assert!(page.contains("Cookie: Cookie: sid=abc"));
        // query param が列挙される
        assert!(page.contains("param: utm=x"));
        assert!(page.contains("param: b=1"));
        // curl エクスポート文字列（読み取り）
        assert!(page.contains("curl:"));
        assert!(page.contains("curl -H"));
    }

    #[test]
    fn network_page_cache_hit_and_escaping() {
        // キャッシュヒット（spec=None）＋ URL に & を含む→エスケープ確認
        let rec = RequestRecord {
            url: String::from("http://e.jp/?a=1&b=2"),
            final_url: String::from("http://e.jp/?a=1&b=2"),
            disposition: Disposition::CacheHit,
            redirected: false,
            status: 200,
            body_len: 0,
            spec: None,
            later_hops: Vec::new(),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("[キャッシュ]"));
        assert!(page.contains("wire リクエスト無し"));
        assert!(page.contains("?a=1&amp;b=2"), "URL の & がエスケープされる");
        assert!(!page.contains("?a=1&b=2"));
        // spec 無しレコードには再送リンクが出ない
        assert!(!page.contains(REQUEST_PREFIX));
    }

    #[test]
    fn network_page_redirect_warns_when_sensitive() {
        // redirect＋Cookie を運ぶ spec には enforce/残余の明示開示（Major-1 恒久解の開示＝
        // cross-site 抑止・AlwaysAllow 除外・cookie 無し再送の全 hop を宛先非依存で真になる文言で出す）。
        let u = Url::parse("http://e.jp/start").unwrap();
        let spec = build_spec(&u, 80, 80, Some("sid=abc"), &[]);
        let rec = RequestRecord {
            url: String::from("http://e.jp/start"),
            final_url: String::from("http://other.jp/dest"),
            disposition: Disposition::Network,
            redirected: true,
            status: 200,
            body_len: 3,
            spec: Some(spec),
            later_hops: Vec::new(),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("egress guard が抑止"), "sensitive redirect は enforce/残余を開示");
        assert!(page.contains("AlwaysAllow 指定先は除く"), "AlwaysAllow 例外を hedge 開示（Major）");
    }

    #[test]
    fn network_page_lists_later_hop_sends() {
        // same-site redirect で jar の cookie が付け直った hop 2 と、cookie・param 無しの hop 3。
        // first-hop にしか無い情報では分からない実送出がそのまま見えること（T-24）。
        let u0 = Url::parse("http://e.jp/start?keep=1").unwrap();
        let u1 = Url::parse("http://e.jp/mid?utm_source=ad").unwrap();
        let u2 = Url::parse("http://other.jp/dest").unwrap();
        let rec = RequestRecord {
            url: String::from("http://e.jp/start?keep=1"),
            final_url: String::from("http://other.jp/dest"),
            disposition: Disposition::Network,
            redirected: true,
            status: 200,
            body_len: 3,
            spec: Some(build_spec(&u0, 80, 80, None, &[])),
            later_hops: vec![
                build_spec(&u1, 80, 80, Some("sid=again"), &[]),
                build_spec(&u2, 80, 80, None, &[]),
            ],
        };
        let page = network_page(&[rec]);
        let h2 = page.find("<li>hop 2: http://e.jp/mid?utm_source=ad</li>").expect("hop 2");
        let h3 = page.find("<li>hop 3: http://other.jp/dest</li>").expect("hop 3");
        assert!(h2 < h3, "hop 順に並ぶ");
        let hop2 = &page[h2..h3];
        assert!(hop2.contains("Cookie: Cookie: sid=again"), "付け直った cookie が見える");
        assert!(hop2.contains("param: utm_source=ad"));
        assert!(page[h3..].contains("（cookie・param 無し）"));
        assert!(page.contains("後続 hop の送出は下"));
        assert!(!page.contains("egress guard が抑止"), "実送出を出すので推測の文言は出さない");
        // 再送リンクは first-hop の 1 組だけ
        assert_eq!(page.matches("そのまま再送").count(), 1);
    }

    #[test]
    fn network_page_redirect_plain_note_when_not_sensitive() {
        // Cookie/QueryParam を運ばない redirect は弱注記のみ（強警告は出さない）。
        let u = Url::parse("http://e.jp/start").unwrap();
        let spec = build_spec(&u, 80, 80, None, &[]); // cookie/param 無し
        let rec = RequestRecord {
            url: String::from("http://e.jp/start"),
            final_url: String::from("http://e.jp/dest"),
            disposition: Disposition::Network,
            redirected: true,
            status: 200,
            body_len: 3,
            spec: Some(spec),
            later_hops: Vec::new(),
        };
        let page = network_page(&[rec]);
        assert!(page.contains("表示 spec は元リクエスト"), "弱注記は出る");
        assert!(!page.contains("egress guard が抑止"), "非 sensitive では enforce 開示を出さない");
    }
}
