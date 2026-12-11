//! UA 既定スタイルシート（内蔵）。
//!
//! 内容の契約は architecture/01 §CSS とスタイル解決。
//! HTML が素でもそれらしく見える最低限＋head 系の非表示。

use css::Stylesheet;

const UA_CSS: &str = r#"
html, body, div, p, blockquote, pre, form, header, footer, section,
article, nav, aside, main, table, address, fieldset, dl, dt, dd,
ul, ol, li, h1, h2, h3, h4, h5, h6, hr, center { display: block; }
head, style, script, title, meta, link { display: none; }
body { margin: 8px; color: #000000; font-size: 16px; }
h1 { font-size: 32px; font-weight: bold; margin: 21px 0; }
h2 { font-size: 24px; font-weight: bold; margin: 20px 0; }
h3 { font-size: 19px; font-weight: bold; margin: 18px 0; }
h4 { font-size: 16px; font-weight: bold; margin: 21px 0; }
h5 { font-size: 13px; font-weight: bold; margin: 22px 0; }
h6 { font-size: 11px; font-weight: bold; margin: 24px 0; }
p, blockquote, pre, dl { margin: 16px 0; }
ul, ol { margin: 16px 0; padding-left: 40px; }
a { color: #0000EE; }
b, strong { font-weight: bold; }
tr, td, th, thead, tbody, tfoot { display: block; }
td, th { padding: 1px; }
th { font-weight: bold; }
hr { margin: 8px 0; border: 1px solid #888888; }
"#;

pub fn ua_stylesheet() -> Stylesheet {
    css::parse_stylesheet(UA_CSS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_sheet_parses_nonempty() {
        let s = ua_stylesheet();
        assert!(s.rules.len() >= 10);
    }
}
