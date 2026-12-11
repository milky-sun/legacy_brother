//! `about:blocklist` — サイトごとの画像の blacklist を作る・外す・昇格するページ（T-11・
//! architecture/02 §6.5・roadmap/22 §7.2）。
//!
//! ページは**開いた時点のページ**（[`BlockSubject`]＝サイトの host と画像の候補 URL）を対象に
//! 描く。内部ページへ遷移すると shell の「今のページ」は内部ページに替わるので、shell は
//! 一覧を開く瞬間に対象を控え、決定リンクから一覧へ戻るときは控えを使い回す。
//!
//! 決定リンクの綴り（[`BLOCK_PREFIX`]）・解釈（[`parse_block_decision`]）・適用
//! （[`apply_block_action`]）を 1 モジュールに揃える（`network.rs` と同じ理由＝綴り・解釈・
//! 適用が離れると片方だけ変わって silently ineffective になる）。添字は描画時の並び
//! （候補＝`BlockSubject::urls`・一覧＝`ResourcePolicy::sites` の blacklist・提案＝
//! `promotion_suggestions`）。描画〜タップの間にポリシーを変えるのはこのページだけなので有効。

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use engine::escape_html;
use shellmin::{Pattern, ResourcePolicy};

/// 一覧ページの URL。決定 prefix の下に置かない（傍受ハンドラが一覧へ戻るときに自分自身を
/// 傍受して無限再帰しないため＝history の確認ページと同じ罠）。
pub const BLOCKLIST_PAGE_URL: &str = "about:blocklist";

/// 決定リンクの prefix（`about:block/<add|remove|promote>/<idx>`）。
pub const BLOCK_PREFIX: &str = "about:block/";

/// 一覧を開いた時点のページ（ブロックする対象のサイトと、そのページの画像の候補）。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BlockSubject {
    /// サイトの host（`shellmin::site_key`）。空なら対象なし（内部ページ・file: から開いた）。
    pub host: String,
    /// そのページの画像の候補 URL（`Engine::image_manifest` の順）。
    pub urls: Vec<String>,
}

/// 一覧を開くときの対象を決める（両 shell 共通）。今のページが一覧そのもの（決定リンクから
/// 戻ってきた）なら前の控え `prev` を使い回す。それ以外は今のページから作り直す（内部ページや
/// file: から開いたなら host が空＝対象なし）。shell は一覧へ遷移する**前**に呼ぶ。
pub fn capture_block_subject(
    engine: &engine::Engine,
    current: Option<&engine::Document>,
    prev: Option<BlockSubject>,
) -> Option<BlockSubject> {
    let doc = current?;
    if doc.final_url == BLOCKLIST_PAGE_URL {
        return prev;
    }
    let host = shellmin::site_key(&doc.final_url).unwrap_or_default();
    let urls = if host.is_empty() {
        Vec::new()
    } else {
        engine.image_manifest(doc).into_iter().map(|c| c.url).collect()
    };
    Some(BlockSubject { host, urls })
}

/// 決定リンクが表す操作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockAction {
    /// 候補 `idx` の URL を blacklist に入れる（`Exact`）。
    Add(usize),
    /// blacklist の `idx` 番目を外す。
    Remove(usize),
    /// 昇格提案の `idx` 番目を適用する（覆われる `Exact` は消える）。
    Promote(usize),
}

/// `about:block/` の残りを純粋にパースする。未知の綴りは `None`＝何もせず一覧へ戻す。
pub fn parse_block_decision(rest: &str) -> Option<BlockAction> {
    let (verb, idx) = rest.split_once('/')?;
    let idx: usize = idx.parse().ok()?;
    match verb {
        "add" => Some(BlockAction::Add(idx)),
        "remove" => Some(BlockAction::Remove(idx)),
        "promote" => Some(BlockAction::Promote(idx)),
        _ => None,
    }
}

/// 操作をポリシーに適用する。変えたら true（呼び手は true のときだけ保存する）。
/// 範囲外の添字・対象なしは何もしない。
pub fn apply_block_action(
    policy: &mut ResourcePolicy,
    subject: &BlockSubject,
    action: BlockAction,
) -> bool {
    let host = subject.host.as_str();
    if host.is_empty() {
        return false;
    }
    match action {
        BlockAction::Add(i) => match subject.urls.get(i) {
            Some(url) if !policy.is_blacklisted(host, url) => {
                policy.add_blacklist_url(host, url);
                true
            }
            _ => false,
        },
        BlockAction::Remove(i) => policy.remove_blacklist_at(host, i),
        BlockAction::Promote(i) => match policy.promotion_suggestions(host).into_iter().nth(i) {
            Some(p) => {
                policy.apply_promotion(host, p);
                true
            }
            None => false,
        },
    }
}

/// 当該 site の blacklist（無ければ空）。
fn site_blacklist<'a>(policy: &'a ResourcePolicy, host: &str) -> &'a [Pattern] {
    policy
        .sites()
        .into_iter()
        .find(|(h, _, _)| *h == host)
        .map(|(_, _, b)| b)
        .unwrap_or(&[])
}

/// パターンの表示（利用者向けの言い方）。
fn pattern_label(p: &Pattern) -> String {
    match p {
        Pattern::Exact(u) => format!("URL {}", escape_html(u)),
        Pattern::HostSuffix(s) => format!("{} とそのサブドメインのすべて", escape_html(s)),
        Pattern::PathPrefix { host, prefix } => {
            format!("{}{} 以下のすべて", escape_html(host), escape_html(prefix))
        }
    }
}

/// 一覧ページ。対象なし（`subject` が None か host が空）なら案内だけを出す。
pub fn blocklist_page(subject: Option<&BlockSubject>, policy: &ResourcePolicy) -> String {
    let mut body = String::from("<h1>画像のブロック</h1>");
    let subject = match subject {
        Some(s) if !s.host.is_empty() => s,
        _ => {
            body.push_str("<p>サイトのページを開いてから、この画面を開いてください。</p>");
            return wrap(&body);
        }
    };
    let host = subject.host.as_str();
    body.push_str(&format!(
        "<p>サイト: {}。ブロックした画像は、このサイトのページを開いたとき・「常に画像取得」・「全取得」で取得しません。\
         1 枚だけ見たいときは、その画像をタップすると取得します。</p>",
        escape_html(host)
    ));

    let suggestions = policy.promotion_suggestions(host);
    if !suggestions.is_empty() {
        body.push_str("<h2>まとめてブロックする提案</h2><ul>");
        for (i, p) in suggestions.iter().enumerate() {
            body.push_str(&format!(
                "<li><a href=\"{BLOCK_PREFIX}promote/{i}\">まとめる: {}</a></li>",
                pattern_label(p)
            ));
        }
        body.push_str("</ul>");
    }

    body.push_str("<h2>このページの画像</h2>");
    if subject.urls.is_empty() {
        body.push_str("<p>画像はありません。</p>");
    } else {
        body.push_str("<ul>");
        for (i, u) in subject.urls.iter().enumerate() {
            if policy.is_blacklisted(host, u) {
                body.push_str(&format!("<li>ブロック中: {}</li>", escape_html(u)));
            } else {
                body.push_str(&format!(
                    "<li><a href=\"{BLOCK_PREFIX}add/{i}\">ブロック</a> {}</li>",
                    escape_html(u)
                ));
            }
        }
        body.push_str("</ul>");
    }

    body.push_str("<h2>このサイトのブロック一覧</h2>");
    let list = site_blacklist(policy, host);
    if list.is_empty() {
        body.push_str("<p>まだありません。</p>");
    } else {
        body.push_str("<ul>");
        for (i, p) in list.iter().enumerate() {
            body.push_str(&format!(
                "<li><a href=\"{BLOCK_PREFIX}remove/{i}\">外す</a> {}</li>",
                pattern_label(p)
            ));
        }
        body.push_str("</ul>");
    }
    wrap(&body)
}

fn wrap(body: &str) -> String {
    format!("<html><head><title>画像のブロック</title></head><body>{body}</body></html>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn subject() -> BlockSubject {
        BlockSubject {
            host: String::from("ex.jp"),
            urls: vec![
                String::from("https://ads.trk.net/a.gif"),
                String::from("https://ex.jp/logo.png?a=1&b=2"),
            ],
        }
    }

    /// 一覧 URL は決定 prefix の下に無い（一覧へ戻る再ナビが自分を傍受して無限再帰しない）。
    #[test]
    fn page_url_is_not_under_decision_prefix() {
        assert!(BLOCKLIST_PAGE_URL.strip_prefix(BLOCK_PREFIX).is_none());
    }

    #[test]
    fn parse_decisions() {
        assert_eq!(parse_block_decision("add/0"), Some(BlockAction::Add(0)));
        assert_eq!(parse_block_decision("remove/12"), Some(BlockAction::Remove(12)));
        assert_eq!(parse_block_decision("promote/1"), Some(BlockAction::Promote(1)));
        assert_eq!(parse_block_decision("add/x"), None);
        assert_eq!(parse_block_decision("add"), None);
        assert_eq!(parse_block_decision("drop/0"), None);
    }

    /// 生成したリンクがそのまま解釈・適用まで繋がる（綴り・解釈・適用の 3 段）。
    #[test]
    fn generated_links_round_trip() {
        let s = subject();
        let mut policy = ResourcePolicy::default();
        let page = blocklist_page(Some(&s), &policy);
        let href = format!("{BLOCK_PREFIX}add/0");
        assert!(page.contains(&href));
        let act = parse_block_decision(href.strip_prefix(BLOCK_PREFIX).unwrap()).unwrap();
        assert!(apply_block_action(&mut policy, &s, act));
        assert!(policy.is_blacklisted("ex.jp", "https://ads.trk.net/a.gif"));
        assert!(!apply_block_action(&mut policy, &s, act), "2 度目は変えない");

        let page = blocklist_page(Some(&s), &policy);
        assert!(page.contains("ブロック中: https://ads.trk.net/a.gif"));
        assert!(!page.contains(&href), "ブロック済みにはリンクを出さない");
        assert!(page.contains(&format!("{BLOCK_PREFIX}remove/0")));
        assert!(page.contains("&amp;b=2"), "URL はエスケープする");
        assert!(apply_block_action(&mut policy, &s, BlockAction::Remove(0)));
        assert!(policy.sites().is_empty());
    }

    #[test]
    fn promotion_link_applies_suggestion() {
        let s = subject();
        let mut policy = ResourcePolicy::default();
        for u in ["https://ads.trk.net/1.gif", "https://ads.trk.net/2.gif", "https://ads.trk.net/3.gif"] {
            policy.add_blacklist_url("ex.jp", u);
        }
        let page = blocklist_page(Some(&s), &policy);
        assert!(page.contains(&format!("{BLOCK_PREFIX}promote/0")));
        assert!(page.contains("ads.trk.net とそのサブドメインのすべて"));
        assert!(apply_block_action(&mut policy, &s, BlockAction::Promote(0)));
        assert_eq!(site_blacklist(&policy, "ex.jp").len(), 1, "Exact 3 件が 1 件にまとまる");
        assert!(!apply_block_action(&mut policy, &s, BlockAction::Promote(0)), "提案はもう無い");
    }

    #[test]
    fn out_of_range_and_no_subject_do_nothing() {
        let s = subject();
        let mut policy = ResourcePolicy::default();
        assert!(!apply_block_action(&mut policy, &s, BlockAction::Add(5)));
        assert!(!apply_block_action(&mut policy, &s, BlockAction::Remove(0)));
        let none = BlockSubject::default();
        assert!(!apply_block_action(&mut policy, &none, BlockAction::Add(0)));
        let page = blocklist_page(None, &policy);
        assert!(page.contains("サイトのページを開いてから"));
        assert!(!page.contains(BLOCK_PREFIX));
    }
}
