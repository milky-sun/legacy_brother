//! `about:egress` — cross-site egress の同意ページ（architecture/02 §6.3・architecture/00 §3.1）。
//!
//! gate で停止した hop の「何を運ぶか」を開示して 5 択を選ばせる。決定リンクの綴りは
//! [`EgressDecision`] が唯一の正（生成側と解釈側が同じ 1 箇所を共有する）。

use alloc::format;
use alloc::string::String;

use engine::escape_html;
use httpmin::spec::{to_curl, RequestSpec, Source};

use crate::source_label;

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

/// egress 同意ページ（architecture/02 §6.3・architecture/02 §6.4）。gate で停止した送出リクエストの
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
}
