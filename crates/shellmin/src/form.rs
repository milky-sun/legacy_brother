//! フォーム部品の操作の解釈（architecture/01 §4 forms-get）。両 shell が同じ関数を通す
//! （host の worker と Android の Session で、押したときの扱いが食い違わないように）。
//! engine の [`engine::ControlAction`] を、shell がすること（[`FormStep`]）に写す。
//! 選択（select）は押すたびに次の選択肢へ進める（一覧を出さない簡略）。

use alloc::string::String;

use engine::{ControlAction, ControlRef, Document, Engine};

/// 部品を押した・文字を入れた後に shell がすること
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormStep {
    /// 何もしない（form の外・文書が替わっていた・送らない form など）
    Nothing,
    /// 状態が変わったので描き直す
    Rerender,
    /// 文字入力: 入力の UI を出す（初期値と伏せ字か）
    Edit { value: String, password: bool },
    /// この URL へ移動する（GET の送信。参照元つきの移動として扱う）
    Navigate(String),
    /// この URL へ POST して移動する（参照元つき。Content-Type は [`engine::FORM_URLENCODED`]）。
    /// body は入力値（パスワードを含む）なので、ログ・履歴・永続に置かない
    Post { url: String, body: alloc::vec::Vec<u8> },
    /// 送れない（multipart・https から http への POST など）。描き直しは要らない
    Unsupported,
}

/// 部品を押した
pub fn press_control(engine: &Engine, doc: &mut Document, at: ControlRef) -> FormStep {
    match engine.activate_control(doc, at) {
        ControlAction::EditText { value, password } => FormStep::Edit { value, password },
        ControlAction::Choose { options, selected } => {
            if engine.select_option(doc, at, (selected + 1) % options.len().max(1)) {
                FormStep::Rerender
            } else {
                FormStep::Nothing
            }
        }
        ControlAction::Changed => FormStep::Rerender,
        ControlAction::Navigate(url) => FormStep::Navigate(url),
        ControlAction::Post { url, body } => FormStep::Post { url, body },
        ControlAction::Unsupported => FormStep::Unsupported,
        ControlAction::None => FormStep::Nothing,
    }
}

/// 文字入力に値を入れる。`submit` なら続けて form を送る（Enter＝implicit submission）。
/// 値を入れられなければ（文書が替わった・readonly）送らない
pub fn commit_text(
    engine: &Engine,
    doc: &mut Document,
    at: ControlRef,
    value: &str,
    submit: bool,
) -> FormStep {
    if !engine.set_control_value(doc, at, value) {
        return FormStep::Nothing;
    }
    if !submit {
        return FormStep::Rerender;
    }
    match engine.submit_form(doc, at) {
        ControlAction::Navigate(url) => FormStep::Navigate(url),
        ControlAction::Post { url, body } => FormStep::Post { url, body },
        ControlAction::Unsupported => FormStep::Unsupported,
        _ => FormStep::Rerender,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(d: &Document, name: &str) -> ControlRef {
        let node = (0..d.dom.node_count())
            .find(|&i| {
                let id = d.dom.id(i).unwrap();
                matches!(&d.dom.node(id).kind, dom::NodeKind::Element(e) if e.attr("name") == Some(name))
            })
            .unwrap();
        ControlRef { doc: d.serial, node }
    }

    #[test]
    fn press_cycles_select_and_commit_submits() {
        let mut e = Engine::new();
        let mut d = e.parse_html(
            br#"<form action=/s><input name=q><select name=l><option>a</option><option value=b>b</option></select></form>"#,
            "http://e/p",
        );
        let (q, l) = (target(&d, "q"), target(&d, "l"));
        assert_eq!(press_control(&e, &mut d, q), FormStep::Edit { value: String::new(), password: false });
        assert_eq!(press_control(&e, &mut d, l), FormStep::Rerender);
        assert_eq!(commit_text(&e, &mut d, q, "x", false), FormStep::Rerender);
        assert_eq!(commit_text(&e, &mut d, q, "y", true), FormStep::Navigate(String::from("http://e/s?q=y&l=b")));
        // 2 回目で最初の選択肢へ戻る
        assert_eq!(press_control(&e, &mut d, l), FormStep::Rerender);
        assert_eq!(commit_text(&e, &mut d, q, "y", true), FormStep::Navigate(String::from("http://e/s?q=y&l=a")));
        // POST の form は Post（body で送る）
        let mut p = e.parse_html(br#"<form method=post action=/login><input name=u></form>"#, "http://e/p");
        let u = target(&p, "u");
        assert_eq!(
            commit_text(&e, &mut p, u, "me", true),
            FormStep::Post { url: String::from("http://e/login"), body: b"u=me".to_vec() }
        );
        // 別の文書の指し先は何もしない
        let mut other = e.parse_html(br#"<form action=/t><input name=q></form>"#, "http://e/o");
        assert_eq!(commit_text(&e, &mut other, q, "z", true), FormStep::Nothing);
    }
}
