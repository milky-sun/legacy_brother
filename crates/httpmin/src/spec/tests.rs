//! request-spec-core 単体テスト（architecture/02 §6.4）。
//!
//! - byte 一致（M1・回帰の芯）: 未編集 spec の to_wire が旧 send_request 相当の wire に一致。
//! - adversarial query verbatim（M1）: 空 param・`=`無しキー・重複/末尾 `&`・percent-encoding・順序。
//! - 注入ガード（M2）: UserEdited への CR/LF・param 編集後の再構成 query。
//! - 純関数遷移: strip / apply_edit / 由来タグ / to_curl。

use super::*;

/// fetch_with と同じ port/default_port 計算で spec を組む（テスト用）。
fn spec_for(url_str: &str, cookie: Option<&str>, extra: &[(&str, &str)]) -> RequestSpec {
    let url = Url::parse(url_str).unwrap();
    let default_port: u16 = if url.scheme == "https" { 443 } else { 80 };
    let port = url.port.unwrap_or(default_port);
    build_spec(&url, port, default_port, cookie, extra)
}

fn wire_str(spec: &RequestSpec) -> String {
    String::from_utf8(to_wire(spec).unwrap()).unwrap()
}

// ---- byte 一致（M1・回帰の芯） ----

#[test]
fn wire_matches_minimal_get() {
    let spec = spec_for("http://example.com/", None, &[]);
    assert_eq!(
        wire_str(&spec),
        "GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\
         Accept-Encoding: gzip\r\nUser-Agent: legacy_brother/0.1\r\n\r\n"
    );
}

#[test]
fn wire_matches_nondefault_port_and_query() {
    let spec = spec_for("https://example.com:8443/a/b?x=1", None, &[]);
    assert_eq!(
        wire_str(&spec),
        "GET /a/b?x=1 HTTP/1.1\r\nHost: example.com:8443\r\nConnection: close\r\n\
         Accept-Encoding: gzip\r\nUser-Agent: legacy_brother/0.1\r\n\r\n"
    );
}

#[test]
fn wire_matches_with_cookie_and_conditional() {
    let spec = spec_for(
        "http://example.com/p",
        Some("sid=1; tok=9"),
        &[("If-None-Match", "\"etag1\"")],
    );
    // ヘッダ順: Intrinsic → Cookie → Conditional（旧 send_request と同順）
    assert_eq!(
        wire_str(&spec),
        "GET /p HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\
         Accept-Encoding: gzip\r\nUser-Agent: legacy_brother/0.1\r\n\
         Cookie: sid=1; tok=9\r\nIf-None-Match: \"etag1\"\r\n\r\n"
    );
}

#[test]
fn empty_query_dropped_like_url_layer() {
    // urlmin は空 query（"?" だけ）を None に落とす。build_spec は url.query を
    // そのまま使うので旧 send_request と byte 一致＝"?" は出ない（非回帰の確認）。
    let spec = spec_for("http://example.com/x?", None, &[]);
    assert!(wire_str(&spec).starts_with("GET /x HTTP/1.1\r\n"));
}

// ---- adversarial query verbatim（M1） ----

#[test]
fn adversarial_query_preserved_verbatim() {
    for q in [
        "a=1&&b=",           // 空 param・末尾 `=`
        "x",                 // `=` 無しキー
        "a=1&a=2&a=3",       // 重複キー
        "p=1&",              // 末尾 `&`
        "s=%20%2F&t=caf%C3%A9", // percent-encoding
        "z=9&a=1&m=5",       // 順序保存
    ] {
        let spec = spec_for(&format!("http://h/p?{q}"), None, &[]);
        let wire = wire_str(&spec);
        assert!(
            wire.starts_with(&format!("GET /p?{q} HTTP/1.1\r\n")),
            "verbatim 崩れ: {q:?} => {wire:?}"
        );
    }
}

#[test]
fn parse_params_view_reflects_query_shapes() {
    let spec = spec_for("http://h/p?a=1&x&b=", None, &[]);
    let p = spec.query.params();
    assert_eq!(p.len(), 3);
    assert_eq!(p[0].value.as_deref(), Some("1")); // a=1
    assert_eq!(p[1].value, None); // x（= 無し）
    assert_eq!(p[2].value.as_deref(), Some("")); // b=（空値）
    assert!(p.iter().all(|p| p.source == Source::QueryParam));
}

// ---- 由来タグ割当 ----

#[test]
fn source_tags_assigned() {
    let spec = spec_for(
        "http://h/?u=1",
        Some("c=1"),
        &[("If-Modified-Since", "yesterday")],
    );
    let by = |n: &str| spec.headers.iter().find(|h| h.name == n).unwrap().source;
    assert_eq!(by("Host"), Source::Intrinsic);
    assert_eq!(by("User-Agent"), Source::Intrinsic);
    assert_eq!(by("Cookie"), Source::Cookie);
    assert_eq!(by("If-Modified-Since"), Source::Conditional);
    assert_eq!(spec.query.params()[0].source, Source::QueryParam);
}

// ---- 注入ガード（M2） ----

#[test]
fn user_edited_header_with_crlf_rejected() {
    let spec = spec_for("http://h/", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetHeader {
            name: "X-Custom".to_string(),
            value: "a\r\nEvil: 1".to_string(),
        },
    );
    assert_eq!(to_wire(&spec), Err(FetchError::Io));
}

#[test]
fn edited_param_with_crlf_rejected() {
    let spec = spec_for("http://h/p?a=1", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetParam {
            key: "a".to_string(),
            value: Some("x\r\nHost: evil".to_string()),
        },
    );
    assert_eq!(to_wire(&spec), Err(FetchError::Io));
}

#[test]
fn edited_param_with_space_rejected() {
    // 生の空白は request 行を壊す（正当なら %20）→ 編集時ガードで Io
    let spec = spec_for("http://h/p?a=1", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetParam {
            key: "a".to_string(),
            value: Some("has space".to_string()),
        },
    );
    assert_eq!(to_wire(&spec), Err(FetchError::Io));
}

#[test]
fn safe_edit_reserializes_query() {
    let spec = spec_for("http://h/p?a=1&b=2", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetParam {
            key: "a".to_string(),
            value: Some("9".to_string()),
        },
    );
    assert!(wire_str(&spec).starts_with("GET /p?a=9&b=2 HTTP/1.1\r\n"));
}

// ---- strip / apply_edit 遷移 ----

#[test]
fn strip_removes_cookies_and_query_params() {
    let spec = spec_for("http://h/p?utm=x&id=5", Some("track=1"), &[]);
    let stripped = strip(spec, true, true);
    // Cookie ヘッダが消える
    assert!(!stripped.headers.iter().any(|h| h.name == "Cookie"));
    // QueryParam が消える → 編集扱いで query が空に
    assert!(wire_str(&stripped).starts_with("GET /p HTTP/1.1\r\n"));
}

#[test]
fn strip_keeps_user_edited_params() {
    // UserEdited param は QueryParam でないので strip で残る
    let spec = spec_for("http://h/p?utm=x", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetParam {
            key: "keep".to_string(),
            value: Some("1".to_string()),
        },
    );
    let stripped = strip(spec, false, true);
    let wire = wire_str(&stripped);
    assert!(wire.starts_with("GET /p?keep=1 HTTP/1.1\r\n"), "{wire}");
}

#[test]
fn drop_header_and_param() {
    let spec = spec_for("http://h/p?a=1&b=2", Some("c=1"), &[]);
    let spec = apply_edit(spec, &Edit::DropHeader("Cookie".to_string()));
    let spec = apply_edit(spec, &Edit::DropParam("a".to_string()));
    let wire = wire_str(&spec);
    assert!(!wire.contains("Cookie:"));
    assert!(wire.starts_with("GET /p?b=2 HTTP/1.1\r\n"), "{wire}");
}

#[test]
fn drop_all_params_removes_query() {
    let spec = spec_for("http://h/p?a=1", None, &[]);
    let spec = apply_edit(spec, &Edit::DropParam("a".to_string()));
    assert!(wire_str(&spec).starts_with("GET /p HTTP/1.1\r\n"));
}

#[test]
fn drop_param_at_removes_one_of_duplicate_keys() {
    // 重複キー a=1&a=2&b=3 で位置 0 だけ外す（key 単位 DropParam との差＝片方温存）。
    let spec = spec_for("http://h/p?a=1&a=2&b=3", None, &[]);
    let spec = apply_edit(spec, &Edit::DropParamAt(0));
    // canonical 再直列化（edited=true）で a=2&b=3 が残る
    assert!(wire_str(&spec).starts_with("GET /p?a=2&b=3 HTTP/1.1\r\n"), "{}", wire_str(&spec));
    // 対比: key 単位 DropParam は同名を全削除
    let spec2 = spec_for("http://h/p?a=1&a=2&b=3", None, &[]);
    let spec2 = apply_edit(spec2, &Edit::DropParam("a".to_string()));
    assert!(wire_str(&spec2).starts_with("GET /p?b=3 HTTP/1.1\r\n"), "{}", wire_str(&spec2));
}

#[test]
fn drop_param_at_out_of_range_is_noop() {
    // 範囲外 index は spec 不変（edited も立たない＝生 query を verbatim 温存）。
    let spec = spec_for("http://h/p?a=1&b=2", None, &[]);
    let before = wire_str(&spec);
    let spec = apply_edit(spec, &Edit::DropParamAt(9));
    assert_eq!(wire_str(&spec), before);
    assert!(!spec.query.edited);
}

#[test]
fn set_header_replaces_existing_and_retags() {
    // 既存ヘッダの差し替え分岐（source→UserEdited・値置換）
    let spec = spec_for("http://h/", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetHeader {
            name: "user-agent".to_string(), // 大小無視で既存 User-Agent に一致
            value: "custom/9".to_string(),
        },
    );
    let h = spec
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("user-agent"))
        .unwrap();
    assert_eq!(h.value, "custom/9");
    assert_eq!(h.source, Source::UserEdited);
    // 差し替えであって追加ではない（本数は増えない）
    assert_eq!(
        spec.headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case("user-agent"))
            .count(),
        1
    );
}

#[test]
fn set_param_replaces_existing_and_retags() {
    let spec = spec_for("http://h/p?a=1&b=2", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetParam {
            key: "a".to_string(),
            value: Some("9".to_string()),
        },
    );
    let p = spec.query.params().iter().find(|p| p.key == "a").unwrap();
    assert_eq!(p.value.as_deref(), Some("9"));
    assert_eq!(p.source, Source::UserEdited);
    assert_eq!(spec.query.params().len(), 2); // 追加でなく差し替え
}

#[test]
fn drop_header_is_case_insensitive() {
    let spec = spec_for("http://h/", Some("c=1"), &[]);
    let spec = apply_edit(spec, &Edit::DropHeader("cOoKiE".to_string()));
    assert!(!spec.headers.iter().any(|h| h.name.eq_ignore_ascii_case("cookie")));
}

#[test]
fn dropping_cookie_sets_omit_credentials() {
    // T-27: Cookie を外す編集だけが omit を立てる（他のヘッダ・param の編集は立てない）
    let base = spec_for("http://e.com/a?x=1", Some("sid=1"), &[]);
    assert!(!base.omit_credentials);
    assert!(strip(base.clone(), true, false).omit_credentials);
    assert!(!strip(base.clone(), false, true).omit_credentials);
    assert!(apply_edit(base.clone(), &Edit::DropHeader(String::from("COOKIE"))).omit_credentials);
    assert!(!apply_edit(base.clone(), &Edit::DropHeader(String::from("Accept"))).omit_credentials);
    assert!(!apply_edit(base, &Edit::DropParamAt(0)).omit_credentials);
}

#[test]
fn strip_cookies_only_keeps_query() {
    let spec = spec_for("http://h/p?utm=x", Some("c=1"), &[]);
    let stripped = strip(spec, true, false);
    assert!(!stripped.headers.iter().any(|h| h.name == "Cookie"));
    // query は温存（drop_query_params=false）
    assert!(wire_str(&stripped).starts_with("GET /p?utm=x HTTP/1.1\r\n"));
}

#[test]
fn strip_query_params_only_keeps_cookie() {
    let spec = spec_for("http://h/p?utm=x", Some("c=1"), &[]);
    let stripped = strip(spec, false, true);
    assert!(stripped.headers.iter().any(|h| h.name == "Cookie"));
    assert!(wire_str(&stripped).starts_with("GET /p HTTP/1.1\r\n"));
}

// ---- to_curl ----

#[test]
fn to_curl_basic() {
    let spec = spec_for("https://example.com:8443/a?x=1", Some("sid=1"), &[]);
    let curl = to_curl(&spec);
    // Host は除外・URL は port/query 込みで再構成
    assert!(!curl.contains("-H 'Host:"), "{curl}");
    assert!(curl.contains("-H 'Cookie: sid=1'"), "{curl}");
    assert!(curl.contains("-H 'User-Agent: legacy_brother/0.1'"), "{curl}");
    assert!(curl.ends_with("'https://example.com:8443/a?x=1'"), "{curl}");
}

#[test]
fn to_curl_single_quote_escaped() {
    let spec = spec_for("http://h/", None, &[]);
    let spec = apply_edit(
        spec,
        &Edit::SetHeader {
            name: "X-Q".to_string(),
            value: "a'b".to_string(),
        },
    );
    let curl = to_curl(&spec);
    assert!(curl.contains(r"-H 'X-Q: a'\''b'"), "{curl}");
}

#[test]
fn to_curl_reflects_edited_query() {
    let spec = spec_for("http://h/p?a=1", None, &[]);
    let spec = apply_edit(spec, &Edit::DropParam("a".to_string()));
    assert!(to_curl(&spec).ends_with("'http://h/p'"));
}

/// 非 ASCII の path/query は wire に出す直前でだけ percent-encode（`Url` は日本語のまま・T-22）。
#[test]
fn non_ascii_target_is_percent_encoded_on_wire_only() {
    let spec = spec_for("http://example.com/日本?q=語&x=%41", None, &[]);
    assert!(
        wire_str(&spec).starts_with("GET /%E6%97%A5%E6%9C%AC?q=%E8%AA%9E&x=%41 HTTP/1.1\r\n"),
        "{}",
        wire_str(&spec)
    );
    assert_eq!(spec.url.path, "/日本", "表示用の Url は変えない");
}
