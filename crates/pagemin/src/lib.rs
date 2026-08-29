//! pagemin — shell が自前生成して描く「内部ページ」の HTML と決定リンクの解釈。
//!
//! 設計正典: docs/design/roadmap/24_internal_pages.md。判断の記録: docs/implement/35 §1.2。
//!
//! **なぜ crate として切るか**: 内部ページは **host（shell-host）と Android（hal-android）の
//! 両 shell が描く**。ページ生成を各 shell に置くと、文言・選択肢・**受け付ける決定の綴り**が
//! drift し、片方だけ壊れても気付けない（`silently ineffective`）。∴ 生成とパースを 1 箇所に置く。
//!
//! `#![no_std]`＋alloc。依存＝`engine`（**`escape_html` 1 関数のため**——複製すると内部ページの
//! エスケープ規則が 2 つになるので依存を張る）と `httpmin`（`RequestSpec`/`Source`/`to_curl`）。
//! hal-android は両者へ直接依存済み、shell-host は `engine` に直接依存し httpmin 型には
//! hal-host の再エクスポート経由で届く（同一 crate インスタンス）＝**engine/httpmin への
//! 新規の依存辺は増えない**（新規辺は 2 つの shell → pagemin のみ）。逆流も循環も無い。
//!
//! ## 決定リンクの契約
//! 内部ページのリンクは `about:<page>/<decision>` 形で、**shell が prefix で傍受**する
//! （engine は基底パース不能ページの href を素通しする＝roadmap/24 §2）。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use httpmin::spec::{to_curl, RequestSpec, Source};

/// egress 同意の決定リンクの prefix（shell の傍受と本 crate の生成で共有する唯一の綴り）。
pub const EGRESS_PREFIX: &str = "about:egress/";

/// egress 同意ページの base URL（`parse_html` に渡す＝`Frame` の final_url になる）。
pub const EGRESS_PAGE_URL: &str = "about:egress";

/// egress 同意の決定（[`EgressDecision::parse_suffix`] で URL suffix から作る）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EgressDecision {
    /// 今回だけ全データ運搬で追従。
    Allow,
    /// 今回だけ strip して追従。
    Strip,
    /// この宛先を常に許可（per-site policy を永続）。
    AllowAlways,
    /// この宛先は常に strip（per-site policy を永続）。
    StripAlways,
    /// やめる（ナビゲーションしない・元ページへ戻る）。
    Cancel,
}

impl EgressDecision {
    /// `about:egress/<suffix>` の suffix から決定を作る。
    ///
    /// **未知の綴りは [`EgressDecision::Cancel`]**——安全側（データを運ばない・現状維持）に倒す。
    /// 生成側（[`egress_consent_page`]）と解釈側がこの 1 箇所を共有するので、
    /// 「片方だけ綴りを変えて silently 無効」が起こらない。
    pub fn parse_suffix(suffix: &str) -> EgressDecision {
        match suffix {
            "allow" => EgressDecision::Allow,
            "strip" => EgressDecision::Strip,
            "allow-always" => EgressDecision::AllowAlways,
            "strip-always" => EgressDecision::StripAlways,
            _ => EgressDecision::Cancel,
        }
    }

    /// 決定リンクの suffix（生成側が使う）。
    pub fn suffix(self) -> &'static str {
        match self {
            EgressDecision::Allow => "allow",
            EgressDecision::Strip => "strip",
            EgressDecision::AllowAlways => "allow-always",
            EgressDecision::StripAlways => "strip-always",
            EgressDecision::Cancel => "cancel",
        }
    }

    /// ページに出す文言。
    pub fn label(self) -> &'static str {
        match self {
            EgressDecision::Allow => "このまま行く（今回だけ）",
            EgressDecision::Strip => "トラッキング param と cross-site cookie を外して行く（今回だけ）",
            EgressDecision::AllowAlways => "この宛先を常に許可",
            EgressDecision::StripAlways => "この宛先は常に外して行く",
            EgressDecision::Cancel => "やめる",
        }
    }
}

/// 5 択の並び（ページ生成と網羅テストが共有する）。
pub const EGRESS_DECISIONS: [EgressDecision; 5] = [
    EgressDecision::Allow,
    EgressDecision::Strip,
    EgressDecision::AllowAlways,
    EgressDecision::StripAlways,
    EgressDecision::Cancel,
];

/// 送出記述子の由来ラベル（同意ページと `about:network` が共有）。
pub fn source_label(s: Source) -> &'static str {
    match s {
        Source::Intrinsic => "既定",
        Source::Cookie => "Cookie",
        Source::QueryParam => "param",
        Source::Conditional => "条件付き",
        Source::Referer => "Referer",
        Source::UserEdited => "編集",
    }
}

/// エラーページの操作案内（shell ごとに違うが**文字列は本 crate が持つ**＝呼び手側リテラルにすると drift する）。
/// host（キーボードのある desktop）と Android（タッチ・⟳ ボタン）で導線が違うだけで、意味は同じ。
pub const HINT_DESKTOP: &str = "Cmd+R で再試行・Cmd+[ で戻る";
/// タッチ shell 用（⟳ ボタンは `BrowserActivity` に実在する）。
pub const HINT_TOUCH: &str = "⟳ で再試行";

/// 読み込みエラーページ。`hint` は shell 固有の操作案内（[`HINT_DESKTOP`]／[`HINT_TOUCH`]／`None`）。
pub fn error_page_html(url: &str, msg: &str, hint: Option<&str>) -> String {
    let hint_html = match hint {
        Some(h) => format!("<p>{}</p>", escape_html(h)),
        None => String::new(),
    };
    format!(
        "<html><head><title>読み込みエラー</title></head><body>\
         <h1>読み込みエラー</h1><p>{}</p><p>URL: {}</p>{hint_html}</body></html>",
        escape_html(msg),
        escape_html(url)
    )
}

/// egress 同意ページ（roadmap/21 §5・roadmap/23 §5）。gate で停止した送出リクエストの
/// 宛先・運ばれるデータ（Cookie/param/curl 相当）を見せ、5 択を選ばせる。
/// 決定リンクは `about:egress/*` で shell が傍受する。
pub fn egress_consent_page(spec: Option<&RequestSpec>) -> String {
    let mut body = String::from("<h1>外部サイトへの送信を確認</h1>");
    let Some(spec) = spec else {
        body.push_str("<p>確認対象がありません。</p>");
        return format!("<html><head><title>egress 確認</title></head><body>{body}</body></html>");
    };
    body.push_str(
        "<p>このページは別のサイトへ移動しようとしています。運ばれるデータを確認してください。</p>",
    );
    // 遷移先（scheme://host[:port]/path）
    let mut dest = format!("{}://{}", spec.url.scheme, spec.url.host);
    if let Some(p) = spec.url.port {
        dest.push_str(&format!(":{p}"));
    }
    dest.push_str(&spec.url.path);
    body.push_str(&format!("<p>遷移先: {}</p>", escape_html(&dest)));
    // 送出ヘッダ（Cookie 等・Intrinsic は畳む）と tracking param を強調
    body.push_str("<ul>");
    let mut intrinsic = 0usize;
    for h in &spec.headers {
        match h.source {
            Source::Intrinsic => intrinsic += 1,
            _ => body.push_str(&format!(
                "<li>{}: {}: {}</li>",
                source_label(h.source),
                escape_html(&h.name),
                escape_html(&h.value)
            )),
        }
    }
    if intrinsic > 0 {
        body.push_str(&format!("<li>クライアント既定ヘッダ {intrinsic} 種</li>"));
    }
    for p in spec.query.params() {
        let v = p.value.as_deref().unwrap_or("");
        body.push_str(&format!(
            "<li>param: {}={}</li>",
            escape_html(&p.key),
            escape_html(v)
        ));
    }
    body.push_str(&format!("<li>curl: {}</li>", escape_html(&to_curl(spec))));
    body.push_str("</ul>");
    // 決定リンク（shell が傍受）。綴りは EgressDecision が唯一の正。
    body.push_str("<ul>");
    for d in EGRESS_DECISIONS {
        body.push_str(&format!(
            "<li><a href=\"{}{}\">{}</a></li>",
            EGRESS_PREFIX,
            d.suffix(),
            d.label()
        ));
    }
    body.push_str("</ul>");
    format!("<html><head><title>egress 確認</title></head><body>{body}</body></html>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmin::spec::build_spec;
    use urlmin::Url;

    fn spec() -> RequestSpec {
        let url = Url::parse("http://tracker.test/land?utm_source=ad&keep=1").unwrap();
        build_spec(&url, 80, 80, Some("sid=abc"), &[])
    }

    /// 5 択すべてが `about:egress/<suffix>` の形で出る（綴りは EgressDecision が唯一の正）
    #[test]
    fn consent_page_lists_all_decisions() {
        let page = egress_consent_page(Some(&spec()));
        for d in EGRESS_DECISIONS {
            let href = format!("{}{}", EGRESS_PREFIX, d.suffix());
            assert!(page.contains(&format!("href=\"{href}\"")), "{href} が無い: {page}");
            assert!(page.contains(d.label()), "{} の文言が無い", d.label());
        }
    }

    /// 宛先・運ばれる cookie・tracking param・curl が見える（何を運ぶかの開示）
    #[test]
    fn consent_page_discloses_carried_data() {
        let page = egress_consent_page(Some(&spec()));
        assert!(page.contains("tracker.test"));
        assert!(page.contains("Cookie"));
        assert!(page.contains("utm_source"));
        assert!(page.contains("curl"));
    }

    /// spec 無しでも安全（決定リンクは出さない＝押せる選択肢を偽らない）
    #[test]
    fn consent_page_without_spec_is_safe() {
        let page = egress_consent_page(None);
        assert!(page.contains("確認対象がありません"));
        assert!(!page.contains(EGRESS_PREFIX));
    }

    /// 生成した suffix は必ず同じ決定へ戻る（生成側と解釈側の綴りが 1 箇所）
    #[test]
    fn decision_suffix_roundtrips() {
        for d in EGRESS_DECISIONS {
            assert_eq!(EgressDecision::parse_suffix(d.suffix()), d);
        }
    }

    /// 未知の綴り・空は Cancel（安全側＝データを運ばない・現状維持）
    #[test]
    fn unknown_decision_is_cancel() {
        for s in ["", "allow2", "ALLOW", "../evil", "strip_always"] {
            assert_eq!(EgressDecision::parse_suffix(s), EgressDecision::Cancel, "{s}");
        }
    }

    /// エラーページは hint の有無で shell ごとの案内を保つ（host=Cmd 案内・Android=⟳）
    #[test]
    fn error_page_keeps_platform_hint() {
        let with = error_page_html("http://x.test/", "接続失敗", Some(HINT_DESKTOP));
        assert!(with.contains("Cmd+R で再試行"));
        assert!(with.contains("接続失敗"));
        let without = error_page_html("http://x.test/", "接続失敗", None);
        assert!(!without.contains("Cmd+R"));
        assert!(without.contains("接続失敗"));
    }

    /// URL・メッセージ・hint は HTML エスケープされる（内部ページに生の < > が出ない）
    #[test]
    fn error_page_escapes() {
        let p = error_page_html("http://x/?a=1&b=2", "<script>", Some("<b>"));
        assert!(!p.contains("<script>"));
        assert!(p.contains("&lt;script&gt;"));
        assert!(p.contains("&amp;b=2"));
        assert!(!p.contains("<b>"));
    }
}
