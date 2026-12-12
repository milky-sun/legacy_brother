//! フォーム（GET で送るもの・architecture/01 §4 forms-get・architecture/01 §10）。
//!
//! 値は DOM の属性に持つ（文字入力＝`value`・チェック／ラジオ＝`checked`・選択＝`option` の
//! `selected`）。engine は script を持たないので、属性を「今の値」として扱って差し支えない。
//! 送信は HTML Standard の form submission のうち、`method=get` の「action の URL の query を
//! 書き換えて navigate する」だけを持つ。POST（`forms-post`）は次の段（T-28）。
//!
//! 文字コード: 送る文字は UTF-8 で符号化する。HTML Standard は文書の文字コード（Shift_JIS の
//! ページなら Shift_JIS）で送るが、engine は符号化器を持たない（charsetmin は復号だけ）。
//! Shift_JIS・EUC-JP のページの検索は文字化けし得る（04_backlog に残す）。

use alloc::string::String;
use alloc::vec::Vec;

use dom::{Dom, NodeId, NodeKind};
use urlmin::Url;

use crate::{ControlRef, Document, Engine};

/// [`Engine::activate_control`] の結果＝shell がすること。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlAction {
    /// 何もしない（押しても動かないボタン・範囲外の node・無効な部品）
    None,
    /// 文字入力: shell が値を受け取る（host はキー入力・Android は入力ダイアログ）。
    /// 受け取ったら [`Engine::set_control_value`]、確定（Enter）なら続けて
    /// [`Engine::submit_form`]
    EditText { value: String, password: bool },
    /// 選択: shell が選択肢から 1 つ選ばせ、[`Engine::select_option`] を呼ぶ
    Choose { options: Vec<String>, selected: usize },
    /// 状態が変わった（チェック・ラジオ）。shell は再 render する
    Changed,
    /// この URL へ navigate する（GET の送信）
    Navigate(String),
    /// この URL へ POST して navigate する（HTML §4.10.22.3 の「entity body として送る」・
    /// architecture/02 §6.6）。body は `application/x-www-form-urlencoded`（UTF-8）。body には
    /// 入力値（パスワードを含む）が入るので、ログ・永続・再送に置かないこと
    Post { url: String, body: Vec<u8> },
    /// 送信できない（`method=dialog`・urlencoded 以外の enctype・action が http(s) でない）。
    /// shell は伝えるだけ
    Unsupported,
}

/// フォームの POST の Content-Type（HTML §4.10.22.3: charset を付けない）
pub const FORM_URLENCODED: &str = "application/x-www-form-urlencoded";

fn element_name(dom: &Dom, id: NodeId) -> Option<&str> {
    match &dom.node(id).kind {
        NodeKind::Element(e) => Some(e.name.as_str()),
        _ => None,
    }
}

fn attr<'a>(dom: &'a Dom, id: NodeId, name: &str) -> Option<&'a str> {
    match &dom.node(id).kind {
        NodeKind::Element(e) => e.attr(name),
        _ => None,
    }
}

fn input_type(dom: &Dom, id: NodeId) -> String {
    attr(dom, id, "type")
        .map(|t| t.trim().to_ascii_lowercase())
        .unwrap_or_else(|| String::from("text"))
}

/// 文字入力の type か（未知の type も text 扱い＝HTML Standard の既定）
fn is_text_like(ty: &str) -> bool {
    !matches!(
        ty,
        "hidden" | "submit" | "reset" | "button" | "image" | "file" | "checkbox" | "radio"
    )
}

/// 指し先の部品（文書が替わっていれば None＝何もしない）
fn node_of(doc: &Document, at: ControlRef) -> Option<NodeId> {
    if at.doc != doc.serial {
        return None;
    }
    doc.dom.id(at.node)
}

/// implicit submission を妨げる欄の type（HTML Standard §4.10.21.2。既定ボタンが無い form で
/// これが 2 つ以上あれば Enter で送らない）
fn blocks_implicit(ty: &str) -> bool {
    // 規格の列挙（text・search・url・tel・email・password・date・month・week・time・
    // datetime-local・number）。未知の type は Text の状態なので含める＝文字入力のうち
    // color・range だけを除く
    is_text_like(ty) && !matches!(ty, "color" | "range")
}

/// 送信ボタンか（`input type=submit`・`button` の type 既定／submit）
fn is_submit_button(dom: &Dom, id: NodeId) -> bool {
    match element_name(dom, id) {
        Some("input") => input_type(dom, id) == "submit",
        Some("button") => !matches!(
            attr(dom, id, "type").map(|t| t.trim().to_ascii_lowercase()).as_deref(),
            Some("button") | Some("reset")
        ),
        _ => false,
    }
}

/// 自分か祖先の `fieldset` に `disabled` があるか（HTML Standard の「disabled な部品」の近似）
fn is_disabled(dom: &Dom, id: NodeId) -> bool {
    if attr(dom, id, "disabled").is_some() {
        return true;
    }
    let mut cur = dom.node(id).parent;
    while let Some(p) = cur {
        if element_name(dom, p) == Some("fieldset") && attr(dom, p, "disabled").is_some() {
            return true;
        }
        cur = dom.node(p).parent;
    }
    false
}

/// いちばん近い祖先の `form`
fn form_of(dom: &Dom, id: NodeId) -> Option<NodeId> {
    let mut cur = dom.node(id).parent;
    while let Some(p) = cur {
        if element_name(dom, p) == Some("form") {
            return Some(p);
        }
        cur = dom.node(p).parent;
    }
    None
}

/// `form` の下の要素（文書順）
fn descendants(dom: &Dom, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = dom.children(root).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if matches!(dom.node(id).kind, NodeKind::Element(_)) {
            out.push(id);
        }
        stack.extend(dom.children(id).iter().rev().copied());
    }
    out
}

/// 改行を CRLF に揃える（HTML Standard の「entry list の改行の正規化」）
fn normalize_newlines(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            _ => out.push(c),
        }
    }
    out
}

/// `application/x-www-form-urlencoded` の直列化（URL Standard。UTF-8・空白は `+`・
/// `*-._` と英数字のほかは `%XX`〔大文字〕）。
pub fn form_urlencode(entries: &[(String, String)]) -> String {
    form_urlencode_in(entries, charsetmin::Encoding::Utf8)
}

/// [`form_urlencode`] を `encoding` で（URL Standard の urlencoded serializer・「percent-encode
/// after encoding」。符号化できない文字は `&#N;` にしてから percent-encode する）
pub fn form_urlencode_in(entries: &[(String, String)], encoding: charsetmin::Encoding) -> String {
    let enc = |out: &mut String, s: &str| {
        for b in charsetmin::encode_html(&normalize_newlines(s), encoding) {
            match b {
                b' ' => out.push('+'),
                b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                    out.push(b as char)
                }
                _ => {
                    const HEX: &[u8; 16] = b"0123456789ABCDEF";
                    out.push('%');
                    out.push(HEX[(b >> 4) as usize] as char);
                    out.push(HEX[(b & 0xF) as usize] as char);
                }
            }
        }
    };
    let mut out = String::new();
    for (i, (n, v)) in entries.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        enc(&mut out, n);
        out.push('=');
        enc(&mut out, v);
    }
    out
}

/// form の entry list（HTML Standard「constructing the entry list」のうち GET で要る部分）。
/// `submitter` は押された送信ボタン（Enter での送信なら None）。
/// `charset` は送る符号化の名前（hidden の `_charset_` の値・HTML §4.10.21.4）。
fn entry_list(
    dom: &Dom,
    form: NodeId,
    submitter: Option<NodeId>,
    charset: &str,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for id in descendants(dom, form) {
        let Some(name_el) = element_name(dom, id) else {
            continue;
        };
        if !matches!(name_el, "input" | "button" | "select" | "textarea") || is_disabled(dom, id) {
            continue;
        }
        // 入れ子の form の中の部品はその form のもの
        if form_of(dom, id) != Some(form) {
            continue;
        }
        let Some(name) = attr(dom, id, "name").filter(|n| !n.is_empty()) else {
            continue;
        };
        let name = String::from(name);
        match name_el {
            "input" => {
                let ty = input_type(dom, id);
                match ty.as_str() {
                    "checkbox" | "radio" => {
                        if attr(dom, id, "checked").is_some() {
                            out.push((name, String::from(attr(dom, id, "value").unwrap_or("on"))));
                        }
                    }
                    "submit" => {
                        if submitter == Some(id) {
                            out.push((name, String::from(attr(dom, id, "value").unwrap_or(""))));
                        }
                    }
                    "image" | "file" | "reset" | "button" => {}
                    "hidden" if name.eq_ignore_ascii_case("_charset_") => {
                        out.push((name, String::from(charset)))
                    }
                    _ => out.push((name, String::from(attr(dom, id, "value").unwrap_or("")))),
                }
            }
            "button" => {
                if submitter == Some(id) {
                    out.push((name, String::from(attr(dom, id, "value").unwrap_or(""))));
                }
            }
            "select" => {
                if let Some(opt) = layout::selected_option(dom, id) {
                    let v = match attr(dom, opt, "value") {
                        Some(v) => String::from(v),
                        None => collapse_ws(&dom.text_content(opt)),
                    };
                    out.push((name, v));
                }
            }
            "textarea" => out.push((name, dom.text_content(id))),
            _ => {}
        }
    }
    out
}

pub(crate) fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// `s` が http・https 以外の scheme で始まるか（`scheme:` の形・RFC 3986 の文字）
fn foreign_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    let scheme = &s[..colon];
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid && !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https")
}

/// form を送る符号化（HTML §4.10.21.6「pick an encoding for the form」）: `accept-charset` が
/// あればその最初の対応するラベル（無ければ UTF-8）、無ければ文書の文字コード。UTF-16 は
/// UTF-8（get an output encoding）。符号化器を持たない正しいラベル（`iso-8859-1` など）は飛ばす
/// （標準は採るので、そのラベルだけを書いた form は UTF-8 になる差がある・
/// [`charsetmin::form_encoding_for_label`]）
fn form_encoding(doc: &Document, form: NodeId) -> charsetmin::Encoding {
    let enc = match attr(&doc.dom, form, "accept-charset") {
        Some(list) => list
            .split_ascii_whitespace()
            .find_map(charsetmin::form_encoding_for_label)
            .unwrap_or(charsetmin::Encoding::Utf8),
        None => doc.encoding,
    };
    enc.output()
}

/// form の送信（GET の URL か POST の URL と body）。`submitter` は押された送信ボタン
/// （Enter なら None）。`method=dialog`・urlencoded 以外の enctype は `Unsupported`。
fn submission(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> ControlAction {
    let dom = &doc.dom;
    // 送信ボタンの formmethod・formaction は form の属性に勝つ
    let pick = |name: &str, over: &str| -> Option<String> {
        submitter
            .and_then(|s| attr(dom, s, over))
            .or_else(|| attr(dom, form, name))
            .map(String::from)
    };
    // 不正な値の既定は GET（HTML Standard の method 属性）。dialog は送らない（script 無し）
    let method = pick("method", "formmethod")
        .map(|m| m.trim().to_ascii_lowercase())
        .unwrap_or_else(|| String::from("get"));
    if method == "dialog" {
        return ControlAction::Unsupported;
    }
    let post = method == "post";
    // enctype は POST だけに効く。不正な値の既定は urlencoded。multipart（ファイル）と
    // text/plain はまだ送らない（roadmap/04 backlog）
    if post {
        let enctype = pick("enctype", "formenctype")
            .map(|m| m.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if enctype == "multipart/form-data" || enctype == "text/plain" {
            return ControlAction::Unsupported;
        }
    }
    let Some(base) = Url::parse(&doc.final_url) else {
        return ControlAction::Unsupported;
    };
    let action = pick("action", "formaction").unwrap_or_default();
    let action = action.trim();
    // 別の scheme（`javascript:`・`mailto:` など）は送らない。urlmin も同じ scheme 以外は
    // 解決しないが、「送らない」を form の側でも明示しておく（resolve の挙動に頼らない）
    if foreign_scheme(action) {
        return ControlAction::Unsupported;
    }
    let from_https = base.scheme == "https";
    let target = if action.is_empty() {
        Some(base)
    } else {
        // POST は action の query が残るので、文書の文字コードで（URL Standard の URL parser）
        base.resolve(&crate::encode_query_in(action, doc.encoding))
    };
    let Some(mut target) = target else {
        return ControlAction::Unsupported;
    };
    if target.scheme != "http" && target.scheme != "https" {
        return ControlAction::Unsupported;
    }
    // https の文書から平文の http へ POST しない（入力値・パスワードが平文で流れる。Chromium・
    // Firefox は確認を出す「mixed form」。確認の UI を持たないので送らない側に倒す）
    if post && from_https && target.scheme != "https" {
        return ControlAction::Unsupported;
    }
    let encoding = form_encoding(doc, form);
    let body = form_urlencode_in(&entry_list(dom, form, submitter, encoding.name()), encoding);
    if post {
        // action の query はそのまま残す（HTML §4.10.22.3「entity body として送る」）
        return ControlAction::Post {
            url: alloc::string::ToString::to_string(&target),
            body: body.into_bytes(),
        };
    }
    target.query = Some(body);
    ControlAction::Navigate(alloc::string::ToString::to_string(&target))
}

impl Engine {
    /// フォーム部品を押した／タップした（`Page::control_at` の node）。shell は結果の
    /// [`ControlAction`] に従う。チェック・ラジオはここで状態を変える（`Changed`）。
    pub fn activate_control(&self, doc: &mut Document, at: ControlRef) -> ControlAction {
        let Some(id) = node_of(doc, at) else {
            return ControlAction::None;
        };
        if is_disabled(&doc.dom, id) {
            return ControlAction::None;
        }
        match element_name(&doc.dom, id) {
            Some("input") => {
                let ty = input_type(&doc.dom, id);
                match ty.as_str() {
                    "submit" => match form_of(&doc.dom, id) {
                        Some(f) => submission(doc, f, Some(id)),
                        None => ControlAction::None,
                    },
                    "checkbox" => {
                        if attr(&doc.dom, id, "checked").is_some() {
                            doc.dom.remove_attr(id, "checked");
                        } else {
                            doc.dom.set_attr(id, "checked", "");
                        }
                        ControlAction::Changed
                    }
                    "radio" => {
                        // 同じ form・同じ name のほかのラジオを外す
                        let name = attr(&doc.dom, id, "name").map(String::from);
                        if let Some(name) = name.filter(|n| !n.is_empty()) {
                            let scope = form_of(&doc.dom, id).unwrap_or(doc.dom.root());
                            for other in descendants(&doc.dom, scope) {
                                if other != id
                                    && element_name(&doc.dom, other) == Some("input")
                                    && input_type(&doc.dom, other) == "radio"
                                    && attr(&doc.dom, other, "name") == Some(name.as_str())
                                    && form_of(&doc.dom, other) == form_of(&doc.dom, id)
                                {
                                    doc.dom.remove_attr(other, "checked");
                                }
                            }
                        }
                        doc.dom.set_attr(id, "checked", "");
                        ControlAction::Changed
                    }
                    "hidden" | "image" | "file" | "reset" | "button" => ControlAction::None,
                    // readonly は編集できない（送信には入る）
                    _ if attr(&doc.dom, id, "readonly").is_some() => ControlAction::None,
                    _ => ControlAction::EditText {
                        value: String::from(attr(&doc.dom, id, "value").unwrap_or("")),
                        password: ty == "password",
                    },
                }
            }
            Some("button") if is_submit_button(&doc.dom, id) => match form_of(&doc.dom, id) {
                Some(f) => submission(doc, f, Some(id)),
                None => ControlAction::None,
            },
            Some("select") => {
                let opts = layout::options_of(&doc.dom, id);
                if opts.is_empty() {
                    return ControlAction::None;
                }
                let sel = layout::selected_option(&doc.dom, id);
                ControlAction::Choose {
                    options: opts.iter().map(|&o| layout::option_label(&doc.dom, o)).collect(),
                    selected: opts.iter().position(|&o| Some(o) == sel).unwrap_or(0),
                }
            }
            _ => ControlAction::None,
        }
    }

    /// 文字入力の値を変える（[`ControlAction::EditText`] の後）。文字入力でなければ false。
    /// 改行は落とす（1 行の入力）
    pub fn set_control_value(&self, doc: &mut Document, at: ControlRef, value: &str) -> bool {
        let Some(id) = node_of(doc, at) else {
            return false;
        };
        if element_name(&doc.dom, id) != Some("input")
            || !is_text_like(&input_type(&doc.dom, id))
            || attr(&doc.dom, id, "readonly").is_some()
        {
            return false;
        }
        // maxlength（文字数）を超えた分は落とす
        let max = attr(&doc.dom, id, "maxlength")
            .and_then(|m| m.trim().parse::<usize>().ok())
            .unwrap_or(usize::MAX);
        let v: String = value.chars().filter(|&c| c != '\r' && c != '\n').take(max).collect();
        doc.dom.set_attr(id, "value", &v);
        true
    }

    /// `select` の選択肢を選ぶ（[`ControlAction::Choose`] の index）。範囲外なら false
    pub fn select_option(&self, doc: &mut Document, at: ControlRef, index: usize) -> bool {
        let Some(id) = node_of(doc, at) else {
            return false;
        };
        if element_name(&doc.dom, id) != Some("select") {
            return false;
        }
        let opts = layout::options_of(&doc.dom, id);
        let Some(&chosen) = opts.get(index) else {
            return false;
        };
        for o in opts {
            doc.dom.remove_attr(o, "selected");
        }
        doc.dom.set_attr(chosen, "selected", "");
        true
    }

    /// 文字入力で確定した（Enter）ときの送信（HTML Standard §4.10.21.2 implicit submission）。
    /// form に**既定ボタン**（文書順で最初の送信ボタン）があれば、それを押したのと同じ
    /// （name=value が entry に入り、`formmethod`・`formaction` が効く。disabled なら送らない）。
    /// 既定ボタンが無いときは、implicit submission を妨げる欄が 1 つのときだけ送る。
    /// form の外の部品・送らないときは `None`、未対応の method・既定ボタンが画像なら `Unsupported`
    pub fn submit_form(&self, doc: &Document, at: ControlRef) -> ControlAction {
        let dom = &doc.dom;
        let Some(id) = node_of(doc, at) else {
            return ControlAction::None;
        };
        let Some(f) = form_of(dom, id) else {
            return ControlAction::None;
        };
        let mine: Vec<NodeId> =
            descendants(dom, f).into_iter().filter(|&c| form_of(dom, c) == Some(f)).collect();
        let default_button = mine.iter().copied().find(|&c| {
            is_submit_button(dom, c)
                || (element_name(dom, c) == Some("input") && input_type(dom, c) == "image")
        });
        match default_button {
            Some(b) if is_disabled(dom, b) => ControlAction::None,
            // 画像の送信ボタン（座標を送る）は未対応
            Some(b) if element_name(dom, b) == Some("input") && input_type(dom, b) == "image" => {
                ControlAction::Unsupported
            }
            Some(b) => submission(doc, f, Some(b)),
            None => {
                let blocking = mine
                    .iter()
                    .filter(|&&c| {
                        element_name(dom, c) == Some("input") && blocks_implicit(&input_type(dom, c))
                    })
                    .count();
                if blocking > 1 {
                    ControlAction::None
                } else {
                    submission(doc, f, None)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    /// 文字コードつきのネットワーク文書（`Content-Type` の charset で検出させる）
    fn doc_in(bytes: &[u8], charset: &str) -> (Engine, Document) {
        let mut e = Engine::new();
        let ct = alloc::format!("text/html; charset={charset}");
        let d = e.build_document(bytes, "https://ex.jp/p", None, crate::Charset::Detect(Some(&ct)));
        (e, d)
    }

    /// フォームは文書の文字コードで送る（HTML §4.10.21.6・URL Standard の urlencoded
    /// serializer・Encoding Standard の encoder。符号化できない文字は `&#N;`）
    #[test]
    fn form_is_sent_in_document_encoding() {
        // Shift_JIS の文書（「検索」の form の値は DOM では UTF-8 の文字）
        let src = charsetmin::encode_html(
            r#"<form action=/s><input name=q value="日本 語😀"><input type=hidden name=_charset_ value=x></form>"#,
            charsetmin::Encoding::ShiftJis,
        );
        let (e, d) = doc_in(&src, "shift_jis");
        assert_eq!(d.encoding, charsetmin::Encoding::ShiftJis);
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Navigate(String::from(
                "https://ex.jp/s?q=%93%FA%96%7B+%8C%EA%26%23128512%3B&_charset_=Shift_JIS"
            ))
        );
        // EUC-JP の文書の POST の body
        let src = charsetmin::encode_html(
            r#"<form method=post action=/p><input name=q value="あ"><button>Go</button></form>"#,
            charsetmin::Encoding::EucJp,
        );
        let (e, d) = doc_in(&src, "euc-jp");
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Post { url: String::from("https://ex.jp/p"), body: b"q=%A4%A2".to_vec() }
        );
        // accept-charset が文書に勝つ（最初の対応するラベル）。対応するラベルが無ければ UTF-8
        let src = charsetmin::encode_html(
            r#"<form action=/s accept-charset="iso-2022-jp euc-jp utf-8"><input name=q value="あ"></form>
               <form action=/t accept-charset="bogus"><input name=r value="あ"></form>"#,
            charsetmin::Encoding::ShiftJis,
        );
        let (e, d) = doc_in(&src, "shift_jis");
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(e.submit_form(&d, q), ControlAction::Navigate(String::from("https://ex.jp/s?q=%A4%A2")));
        let r = find(&d, |el| el.attr("name") == Some("r"));
        assert_eq!(e.submit_form(&d, r), ControlAction::Navigate(String::from("https://ex.jp/t?r=%E3%81%82")));
        // POST の action に残る query も文書の文字コードで（URL Standard の URL parser）
        let src = charsetmin::encode_html(
            r#"<form method=post action="/p?k=日本"><input name=q value="あ"><button>Go</button></form>"#,
            charsetmin::Encoding::ShiftJis,
        );
        let (e, d) = doc_in(&src, "shift_jis");
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Post { url: String::from("https://ex.jp/p?k=%93%FA%96{"), body: b"q=%82%A0".to_vec() }
        );
        // UTF-16 の文書（BOM 付き）は UTF-8 で送り、_charset_ も UTF-8（get an output encoding）
        let mut src = vec![0xFF, 0xFE];
        for u in r#"<form action=/s><input name=q value="あ"><input type=hidden name=_charset_></form>"#
            .encode_utf16()
        {
            src.extend_from_slice(&u.to_le_bytes());
        }
        let (e, d) = doc_in(&src, "utf-16le");
        assert_eq!(d.encoding, charsetmin::Encoding::Utf16Le);
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Navigate(String::from("https://ex.jp/s?q=%E3%81%82&_charset_=UTF-8"))
        );
        // accept-charset の UTF-16 は UTF-8（標準どおり・次の shift_jis へ進まない）
        let src = charsetmin::encode_html(
            r#"<form action=/s accept-charset="utf-16 shift_jis"><input name=q value="あ"></form>"#,
            charsetmin::Encoding::ShiftJis,
        );
        let (e, d) = doc_in(&src, "shift_jis");
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(e.submit_form(&d, q), ControlAction::Navigate(String::from("https://ex.jp/s?q=%E3%81%82")));
        // UTF-8 の文書（内部の parse_html も）は今までどおり
        let (e, d) = doc(r#"<form action=/s><input name=q value="あ"><input type=hidden name=_CHARSET_></form>"#);
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Navigate(String::from("https://ex.jp/s?q=%E3%81%82&_CHARSET_=UTF-8"))
        );
    }

    fn doc(html: &str) -> (Engine, Document) {
        let mut e = Engine::new();
        let d = e.parse_html(html.as_bytes(), "https://ex.jp/dir/page?x=1#top");
        (e, d)
    }

    fn find(d: &Document, pred: impl Fn(&dom::Element) -> bool) -> ControlRef {
        let node = (0..d.dom.node_count())
            .find(|&i| {
                let id = d.dom.id(i).unwrap();
                matches!(&d.dom.node(id).kind, NodeKind::Element(e) if pred(e))
            })
            .expect("要素が無い");
        ControlRef { doc: d.serial, node }
    }

    /// 別の文書（読込中に替わった・戻った）の指し先では何もしない（レビュー M-2）
    #[test]
    fn control_ref_of_another_document_does_nothing() {
        let (e, mut a) = doc(r#"<form action=/a><input name=q value=x><input type=submit></form>"#);
        let (_, mut b) = doc(r#"<form action=/b><input name=q value=y><input type=submit></form>"#);
        assert_ne!(a.serial, b.serial);
        let qa = find(&a, |el| el.attr("name") == Some("q"));
        let go_a = find(&a, |el| el.attr("type") == Some("submit"));
        // 同じ形の文書なので node は同じ index だが、b には効かない
        assert_eq!(e.activate_control(&mut b, go_a), ControlAction::None);
        assert!(!e.set_control_value(&mut b, qa, "leak"));
        assert_eq!(e.submit_form(&b, qa), ControlAction::None);
        assert_eq!(e.activate_control(&mut a, go_a), ControlAction::Navigate(String::from("https://ex.jp/a?q=x")));
    }

    #[test]
    fn urlencode_follows_url_standard() {
        let e = [
            (String::from("q"), String::from("a b&c=d/é日")),
            (String::from("k*-._"), String::from("x\ny")),
        ];
        assert_eq!(
            form_urlencode(&e),
            "q=a+b%26c%3Dd%2F%C3%A9%E6%97%A5&k*-._=x%0D%0Ay"
        );
        assert_eq!(form_urlencode(&[]), "");
    }

    #[test]
    fn search_box_submits_get_with_entries_in_tree_order() {
        let (e, mut d) = doc(
            r#"<form action="/search"><input type=hidden name=lang value=ja>
               <input name=q value="">
               <input type=checkbox name=c1 checked><input type=checkbox name=c2 value=v2>
               <select name=s><option>あ</option><option value=b selected>い</option></select>
               <input name=off value=z disabled>
               <input type=submit name=go value="検索"><input type=submit name=other value=x></form>"#,
        );
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(
            e.activate_control(&mut d, q),
            ControlAction::EditText { value: String::new(), password: false }
        );
        assert!(e.set_control_value(&mut d, q, "rust 言語\n"));
        let go = find(&d, |el| el.attr("name") == Some("go"));
        let want = "https://ex.jp/search?lang=ja&q=rust+%E8%A8%80%E8%AA%9E&c1=on&s=b&go=%E6%A4%9C%E7%B4%A2";
        assert_eq!(e.activate_control(&mut d, go), ControlAction::Navigate(want.to_string()));
        // Enter での送信は既定ボタン（最初の送信ボタン＝go）を押したのと同じ
        assert_eq!(e.submit_form(&d, q), ControlAction::Navigate(want.to_string()));
    }

    /// implicit submission（HTML Standard §4.10.21.2）: 既定ボタンの formmethod が効く
    /// （POST のログインフォームで Enter を押してもパスワードを URL に乗せない）・disabled の
    /// 既定ボタンなら送らない・既定ボタンが無く妨げる欄が 2 つなら送らない・1 つなら送る
    #[test]
    fn enter_acts_as_default_button_or_not_at_all() {
        let (e, d) = doc(
            r#"<form action=/login><input name=u value=a><input type=password name=pw value=s>
               <button formmethod=post>Login</button></form>"#,
        );
        let pw = find(&d, |el| el.attr("name") == Some("pw"));
        // 既定ボタンの formmethod=post で body に乗る（URL には乗らない）
        assert_eq!(
            e.submit_form(&d, pw),
            ControlAction::Post { url: String::from("https://ex.jp/login"), body: b"u=a&pw=s".to_vec() }
        );
        let (e, d) = doc(
            r#"<form action=/s><input name=q value=a><input type=submit disabled name=g value=1>
               <input type=submit name=h value=2></form>"#,
        );
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(e.submit_form(&d, q), ControlAction::None);
        let (e, d) = doc(r#"<form action=/s><input name=a><input type=password name=b></form>"#);
        let a = find(&d, |el| el.attr("name") == Some("a"));
        assert_eq!(e.submit_form(&d, a), ControlAction::None);
        // 未知の type は Text の状態＝妨げる欄に数える。range は数えない
        let (e, d) = doc(r#"<form action=/s><input name=a><input type=foo name=b></form>"#);
        let a = find(&d, |el| el.attr("name") == Some("a"));
        assert_eq!(e.submit_form(&d, a), ControlAction::None);
        let (e, d) = doc(r#"<form action=/s><input name=a value=1><input type=range name=r value=5></form>"#);
        let a = find(&d, |el| el.attr("name") == Some("a"));
        assert_eq!(e.submit_form(&d, a), ControlAction::Navigate(String::from("https://ex.jp/s?a=1&r=5")));
        let (e, d) = doc(r#"<form action=/s><input name=a value=1><input type=checkbox name=c></form>"#);
        let a = find(&d, |el| el.attr("name") == Some("a"));
        assert_eq!(e.submit_form(&d, a), ControlAction::Navigate(String::from("https://ex.jp/s?a=1")));
        // 不正な method は GET（HTML Standard の既定）
        let (e, d) = doc(r#"<form action=/s method=put><input name=a value=1></form>"#);
        let a = find(&d, |el| el.name == "input");
        assert_eq!(e.submit_form(&d, a), ControlAction::Navigate(String::from("https://ex.jp/s?a=1")));
    }

    /// readonly は編集できない（送信には入る）・maxlength を超えた分は落とす
    #[test]
    fn readonly_and_maxlength() {
        let (e, mut d) = doc(
            r#"<form action=/s><input name=r value=x readonly><input name=m maxlength=3></form>"#,
        );
        let r = find(&d, |el| el.attr("name") == Some("r"));
        let m = find(&d, |el| el.attr("name") == Some("m"));
        assert_eq!(e.activate_control(&mut d, r), ControlAction::None);
        assert!(!e.set_control_value(&mut d, r, "y"));
        assert!(e.set_control_value(&mut d, m, "あいうえ"));
        assert_eq!(
            e.submit_form(&d, m),
            ControlAction::None // 妨げる欄が 2 つ（r と m）で既定ボタン無し
        );
        let (e, mut d) = doc(
            r#"<form action=/s><input name=r value=x readonly><input name=m maxlength=3><button>Go</button></form>"#,
        );
        let m = find(&d, |el| el.attr("name") == Some("m"));
        assert!(e.set_control_value(&mut d, m, "あいうえ"));
        assert_eq!(
            e.submit_form(&d, m),
            ControlAction::Navigate(String::from("https://ex.jp/s?r=x&m=%E3%81%82%E3%81%84%E3%81%86"))
        );
    }

    #[test]
    fn empty_action_uses_document_url_and_post_goes_in_body() {
        let (e, d) = doc(r#"<form><input name=q value=a></form>"#);
        let q = find(&d, |el| el.name == "input");
        // query は置き換わる（元の ?x=1 は消える）。fragment は urlmin が持たない
        assert_eq!(
            e.submit_form(&d, q),
            ControlAction::Navigate(String::from("https://ex.jp/dir/page?q=a"))
        );
        // POST は body で送る（action の query は残す・UTF-8 の urlencoded）
        let (e, d) = doc(r#"<form method=POST action="/login?next=1"><input name=u value="a b"><input type=password name=pw value="ひ"><button>Go</button></form>"#);
        let u = find(&d, |el| el.name == "input");
        assert_eq!(
            e.submit_form(&d, u),
            ControlAction::Post {
                url: String::from("https://ex.jp/login?next=1"),
                body: b"u=a+b&pw=%E3%81%B2".to_vec(),
            }
        );
        // multipart・text/plain はまだ送らない。不正な enctype は urlencoded。GET の enctype は効かない
        for (enc, sent) in [("multipart/form-data", false), ("TEXT/PLAIN", false), ("bogus", true)] {
            let src = format!(r#"<form method=post enctype="{enc}" action=/p><input name=u value=a></form>"#);
            let (e, d) = doc(&src);
            let u = find(&d, |el| el.name == "input");
            assert_eq!(matches!(e.submit_form(&d, u), ControlAction::Post { .. }), sent, "{enc}");
        }
        let (e, d) = doc(r#"<form enctype=multipart/form-data action=/g><input name=u value=a></form>"#);
        let u = find(&d, |el| el.name == "input");
        assert_eq!(e.submit_form(&d, u), ControlAction::Navigate(String::from("https://ex.jp/g?u=a")));
        // 送信ボタンの formenctype は form に勝つ
        let (e, mut d) = doc(r#"<form method=post action=/p><input name=u value=a><button formenctype=multipart/form-data>Go</button></form>"#);
        let b = find(&d, |el| el.name == "button");
        assert_eq!(e.activate_control(&mut d, b), ControlAction::Unsupported);
        // https の文書から http へは POST しない（GET は送る）
        let (e, d) = doc(r#"<form method=post action="http://ex.jp/p"><input name=u value=a></form>"#);
        let u = find(&d, |el| el.name == "input");
        assert_eq!(e.submit_form(&d, u), ControlAction::Unsupported);
        // method=dialog は送らない
        let (e, d) = doc(r#"<form method=dialog><input name=u></form>"#);
        let u = find(&d, |el| el.name == "input");
        assert_eq!(e.submit_form(&d, u), ControlAction::Unsupported);
        // 送信ボタンの formmethod は form に勝つ
        let (e, mut d) = doc(
            r#"<form method=post action=/a><button formmethod=get formaction=/b name=n value=v>Go</button></form>"#,
        );
        let b = find(&d, |el| el.name == "button");
        assert_eq!(
            e.activate_control(&mut d, b),
            ControlAction::Navigate(String::from("https://ex.jp/b?n=v"))
        );
        // javascript: の action は送らない
        let (e, d) = doc(r#"<form action="javascript:alert(1)"><input name=q></form>"#);
        let q = find(&d, |el| el.name == "input");
        assert_eq!(e.submit_form(&d, q), ControlAction::Unsupported);
    }

    #[test]
    fn checkbox_radio_and_select_change_state() {
        let (e, mut d) = doc(
            r#"<form action=/f><input type=checkbox name=c>
               <input type=radio name=r value=1 checked><input type=radio name=r value=2>
               <select name=s><option>a</option><optgroup><option value=bb>b</option></optgroup></select></form>"#,
        );
        let c = find(&d, |el| el.attr("type") == Some("checkbox"));
        assert_eq!(e.activate_control(&mut d, c), ControlAction::Changed);
        let r2 = find(&d, |el| el.attr("value") == Some("2"));
        assert_eq!(e.activate_control(&mut d, r2), ControlAction::Changed);
        let s = find(&d, |el| el.name == "select");
        assert_eq!(
            e.activate_control(&mut d, s),
            ControlAction::Choose { options: alloc::vec![String::from("a"), String::from("b")], selected: 0 }
        );
        assert!(e.select_option(&mut d, s, 1));
        assert!(!e.select_option(&mut d, s, 9));
        assert_eq!(
            e.submit_form(&d, c),
            ControlAction::Navigate(String::from("https://ex.jp/f?c=on&r=2&s=bb"))
        );
        // もう一度押すと外れる
        assert_eq!(e.activate_control(&mut d, c), ControlAction::Changed);
        assert_eq!(
            e.submit_form(&d, c),
            ControlAction::Navigate(String::from("https://ex.jp/f?r=2&s=bb"))
        );
    }

    #[test]
    fn outside_form_and_disabled_do_nothing() {
        let (e, mut d) = doc(
            r#"<input type=submit><fieldset disabled><form><input name=q></form></fieldset>"#,
        );
        let s = find(&d, |el| el.attr("type") == Some("submit"));
        assert_eq!(e.activate_control(&mut d, s), ControlAction::None);
        let q = find(&d, |el| el.attr("name") == Some("q"));
        assert_eq!(e.activate_control(&mut d, q), ControlAction::None);
        assert!(!e.set_control_value(&mut d, s, "x"), "送信ボタンは文字入力でない");
        let far = ControlRef { doc: d.serial, node: 999_999 };
        assert_eq!(e.activate_control(&mut d, far), ControlAction::None);
    }
}
