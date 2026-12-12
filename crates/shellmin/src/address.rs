//! アドレスバーに打った文字の解釈（URL か検索語か）。host と Android の両 shell が同じ規則を使う
//! （共有 crate に寄せる＝解釈まで寄せる。architecture/00 の shell 層）。
//!
//! 規則（一般のブラウザの omnibox の縮約。辞書・履歴による推測はしない）。**迷ったら検索に
//! 送らない側へ倒す**（検索語は第三者へ出るので、URL のつもりの入力・資格情報を出さない）:
//! 1. 前後の空白を除く。空なら何もしない（None）
//! 2. `?` で始まる → 残りを検索語（Chromium の「強制検索」と同じ）
//! 3. 移動しない scheme（`javascript:`・`data:`・`mailto:`・`intent:`・`magnet:`・`bitcoin:`・`otpauth:`
//!    など。`scheme://` の形も）→ 何もしない（None）。検索にも送らない（宛先・秘密を第三者へ出さない）
//! 4. 資格情報の読み方を 1 か所（`credential_reading`）で決める: 資格情報の形（`ユーザー名:password@…`・
//!    host の無い `メールアドレス:password`）なら、読み方が 1 つに決まるときだけ userinfo を落として移動、
//!    迷えば None（`:` の直後に空白・host の側に空白・1 label と port の曖昧な形・弱い 1 label・git の
//!    宛先など）。**検索の URL を作るのは最後の関門 `search_unless_secret` だけ**（`?` を除く）。関門は
//!    語ごとに見る（`:` と `@` の両方を含む語・`:` を含む語の次の語が `@` を含む・`:` で始まる語の前の
//!    語が `@` を含む → 検索しない＝`secret_shaped`）。代価: `site:me@example.com`・`npm:lodash@4`・
//!    `user@host:~/path` なども検索しない（`?` を頭に付ければ検索）。検索の演算子（`site:` など）は検索。ただし演算子と同名の
//!    ユーザー名で空白が無く行き先が LAN・port つきなら移動（`site:Passw0rd@192.168.1.1`）
//! 5. `scheme://` → そのまま（scheme は小文字・userinfo は落とす）。`about:` → そのまま。
//!    `//` を欠いた `http:`・`https:`・`file:` は直す。それ以外の `scheme:…` で空白の無い 1 語の
//!    うち、後ろが URI の形（`/` `?` `=` `&` `#` を含む・`host:port` でない）→ None。
//!    `re:zero`・`std::vector`・検索の演算子（`site:`・`inurl:` など）は検索
//! 6. `//` で始まる → `https:` を付ける。`/` で始まる → `file://`（host のローカル file）
//! 7. 最初の `/`・`?`・`#` までを authority とし、その中に空白があれば検索語。authority の
//!    `@` までは userinfo（落とす）。host が
//!    - `localhost`・IPv4（4 つ組）・`[` で始まる IPv6・port（`:数字`）付きの名前 → `http://`。
//!      4 つ組でない数字の並び（`3.14`・`1.2.3`・`192.168.1`）は数・版・日付なので検索
//!      （手元の開発サーバ・LAN の機器・イントラの名前は http が普通）
//!    - `.` で区切った label（英数字・`-`・非 ASCII）で、最後の label が 2 文字以上の英字・`xn--`・
//!      非 ASCII（末尾の `.` は 1 つ許す）→ `https://`
//! 8. それ以外（`foo`・`v1.2`・日本語の語など）→ 検索語。`node.js` のように URL と取り違える
//!    語は https に補われる（04_backlog「検索バー統合」の残り: DNS で失敗したら検索の案内）
//!
//! 検索は [`SEARCH_BASE`]（DuckDuckGo の HTML 版＝JavaScript 無しで結果が読める・追跡をしない）へ、
//! 検索語を `application/x-www-form-urlencoded`（UTF-8）の `q` で送る。

use alloc::string::String;

use engine::form_urlencode;

/// 検索の送り先（query の前まで）。JavaScript を持たないので、HTML だけで結果を返す版を使う
pub const SEARCH_BASE: &str = "https://html.duckduckgo.com/html/?";

/// 打った文字 → 移動する URL。空・移動しない scheme・解釈できない資格情報つきの入力なら None。
/// 返す URL は userinfo（`user:pass@`）を落としてある（urlmin も送らないが、ログ・アドレスバーにも
/// 残さない）
pub fn interpret(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(q) = t.strip_prefix('?') {
        return search_url(q);
    }
    // 移動しない scheme（`mailto:a@b.jp`・`javascript://…` も）は何もしない
    if scheme_end(t).is_some_and(|c| NON_NAVIGABLE.contains(&t[..c].to_ascii_lowercase().as_str())) {
        return None;
    }
    // 資格情報の読み方を 1 か所で決める（移動・何もしない・資格情報でない）。原則: 資格情報の形
    // なら検索（第三者）には決して落ちない。読み方が 1 つに決まるときだけ userinfo を落として移動し、
    // 迷えば None。最後の関門（`search_unless_secret`）でも同じ形を検索へ出さない
    let operator = scheme_end(t).is_some_and(|c| SEARCH_OPERATORS.contains(&t[..c].to_ascii_lowercase().as_str()));
    match credential_reading(t) {
        // 検索の演算子と同名のユーザー名（`site:Passw0rd@192.168.1.1`）は、行き先が LAN・port つきの
        // ときだけ移動する。`site:me@example.com`・`intext:john@gmail.com` は検索の語
        Credential::Go(url, local) if !operator || (local && !t.contains(char::is_whitespace)) => return Some(url),
        Credential::Go(..) => return search_unless_secret(t),
        Credential::Ambiguous if operator && !t.contains(char::is_whitespace) => return search_unless_secret(t),
        Credential::Ambiguous if !operator => return None,
        _ => {}
    }
    // 検索の演算子（`site:github.com/rust-lang`・`site:twitter.com @elonmusk`）は検索
    if operator {
        return search_unless_secret(t);
    }
    if let Some(colon) = scheme_end(t) {
        let scheme = t[..colon].to_ascii_lowercase();
        let rest = &t[colon + 1..];
        if NON_NAVIGABLE.contains(&scheme.as_str()) {
            return None;
        }
        if rest.starts_with("//") {
            return strip_userinfo(&alloc::format!("{scheme}:{rest}"));
        }
        match scheme.as_str() {
            "about" => return Some(alloc::format!("about:{rest}")),
            // `//` を欠いた書き損じ（`http:example.com`・`https:/example.com`・`file:/etc/hosts`）
            "http" | "https" => {
                return strip_userinfo(&alloc::format!("{scheme}://{}", rest.trim_start_matches('/')))
            }
            "file" => return Some(alloc::format!("file:///{}", rest.trim_start_matches('/'))),
            _ => {}
        }
        // 空白の無い 1 語の `scheme:…` で、後ろが URI の形（`/`・`?`・`=`・`&`・`#` を含み、最初の `=`
        // までが ASCII。`otpauth:totp/x?secret=…`・`xyz:?token=秘密`）なら、中身が秘密や識別子のことが
        // 多いので検索へ送らない。`re:zero`・`std::vector`・`Rust:所有権とは?` のような語は検索する
        let uri_like = !rest.starts_with(':')
            && rest.contains(['/', '?', '=', '&', '#'])
            && rest[..rest.find('=').unwrap_or(rest.len())].is_ascii()
            && !t.chars().any(char::is_whitespace);
        if uri_like {
            let port_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let is_port = !rest[..port_end].is_empty() && rest[..port_end].bytes().all(|b| b.is_ascii_digit());
            if !is_port {
                return None;
            }
        }
    }
    if t.starts_with("//") {
        return strip_userinfo(&alloc::format!("https:{t}"));
    }
    if t.starts_with('/') {
        return Some(alloc::format!("file://{t}"));
    }
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    let authority = &t[..end];
    if authority.chars().any(char::is_whitespace) {
        return search_unless_secret(t);
    }
    // `user@host`（メールアドレスの形）は userinfo を落として host へ
    let rest = authority.rfind('@').map_or(t, |at| &t[at + 1..]);
    let host_port = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    match host_kind(host_port) {
        Some(HostKind::Local) => Some(alloc::format!("http://{rest}")),
        Some(HostKind::Domain) => Some(alloc::format!("https://{rest}")),
        None => search_unless_secret(t),
    }
}

/// 資格情報の読み方（[`credential_reading`]）
enum Credential {
    /// 資格情報の形ではない
    Not,
    /// userinfo を落とした行き先（LAN・port つきの host なら true）
    Go(String, bool),
    /// 資格情報の形だが読み方が決まらない＝何もしない
    Ambiguous,
}

/// 入力が資格情報の形か、その行き先を 1 か所で決める
fn credential_reading(t: &str) -> Credential {
    let Some(colon) = t.find(':') else {
        return Credential::Not;
    };
    let (user, pass) = (&t[..colon], &t[colon + 1..]);
    // host の無い `メールアドレス:password`（パスワードマネージャから貼った形）。password に空白・
    // `/` があっても、git・scp の宛先（`git@github.com:rust-lang/rust.git`）でも、読み方が決まらない
    // ので何もしない。`a@nas:5000`（LAN の名前と port）だけは URL
    if is_email_pair(user, pass) {
        let port = pass.len() <= 5 && pass.parse::<u32>().is_ok_and(|n| n <= 65535);
        // `:` の直後の空白は資格情報の貼り付けとしか読めない（port でもない）
        let lan = user.rsplit_once('@').is_some_and(|(_, d)| !looks_like_domain(d));
        return if port && lan { Credential::Not } else { Credential::Ambiguous };
    }
    if !looks_like_credentials(user, pass) {
        return Credential::Not;
    }
    // `:` の直後に空白（`admin: Passw0rd@router`・`Email: john@gmail.com`）は文とも資格情報とも読める
    if pass.starts_with(char::is_whitespace) {
        return Credential::Ambiguous;
    }
    match credentials_target(user, pass) {
        // ユーザー名がメールアドレスなら「host の無い `メールアドレス:password`」とも読めるので、
        // 行き先が IPv4・localhost・port つきのときだけ移動する（`me@gmail.com:p@ss.word` は None）
        Some(url) if is_email(user) && !is_strong_local(&url) => Credential::Ambiguous,
        Some(url) => {
            let local = url.starts_with("http://");
            Credential::Go(url, local)
        }
        None => Credential::Ambiguous,
    }
}

/// 行き先の host が IPv4・localhost・port つきか（1 label だけの名前より強い）
fn is_strong_local(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host_port = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = host_port.rsplit_once(':').map_or(host_port, |(h, _)| h);
    host_port.contains(':') || is_ipv4(host) || host.eq_ignore_ascii_case("localhost")
}

/// host の無い `メールアドレス:password` の形か（`@` の後ろがドメインでない `user@host:5000` も
/// port の判定のために拾う）
fn is_email_pair(user: &str, pass: &str) -> bool {
    let email_like = user.rsplit_once('@').is_some_and(|(local, d)| {
        !local.is_empty() && !local.contains(char::is_whitespace) && !d.is_empty() && !d.contains(char::is_whitespace)
    });
    email_like
        && (is_email(user) || pass.bytes().all(|b| b.is_ascii_digit()))
        && !pass.trim_start().is_empty()
        // `:` の直後の空白は、残りが 1 語（`me@corp.jp: Passw0rd`）のときだけ
        && (!pass.starts_with(char::is_whitespace) || !pass.trim_start().contains(char::is_whitespace))
        && !pass.contains('@')
}

/// 最後の関門: `interpret` が検索の URL を作るのはここだけ（`?` の強制検索を除く）。資格情報の
/// 形は、どの規則から来ても検索へ出さない（構造での保証）。判定は語（空白で区切った断片）ごと
/// [`secret_shaped`]
fn search_unless_secret(t: &str) -> Option<String> {
    if secret_shaped(t) {
        return None;
    }
    search_url(t)
}

/// 検索へ出してはいけない形か（語ごとに見る。前置の語・演算子・`:` の前後の空白に左右されない）:
/// - `:` と `@` の両方を含む語（`admin:pass@router`・`me@gmail.com:Passw0rd`・`root@192.168.1.1:pw`・
///   `site:me@gmail.com:pw`）
/// - `:` で始まる語の前の語が `@` を含む（`me@gmail.com :Passw0rd`）
/// - `:` を含む語（`:` の後ろがドメイン・path でない）の次の語が `@` を含む（`Email: john@gmail.com`・
///   `admin : pw@nas`・`admin:my pass@nas`。`site:github.com foo@bar` は検索。
///   `@jack` のように `@` で始まり `@` が 1 つだけの語は mention として除く。`twitter:@jack` も文）
/// - `:` で始まり `@` を含む語（`admin :Passw0rd@router`）は 1 つ目に含まれる
///
/// 代価: `site:me@example.com`・`npm:lodash@4.17.21`・`user@host:~/path`・`nginx@sha256:…` も検索
/// しない（`?` を頭に付ければ検索できる）
fn secret_shaped(t: &str) -> bool {
    // 全角の `：`・`＠`（日本語の IME で打ちやすい）も同じに読む。関門の中だけ（移動の規則は変えない）
    let t: String = t.chars().map(|c| match c {
        '\u{FF1A}' => ':',
        '\u{FF20}' => '@',
        c => c,
    }).collect();
    let words: alloc::vec::Vec<&str> = t.split_whitespace().collect();
    let mention = |w: &str| {
        // handle は英数字と `_` だけ（`@192.168.1.1`・`@nas.local`・`@nas.` は mention ではない）。
        // decorator の引数（`@dataclass(frozen=True)`）は `(` から先を見ない。npm の scope
        // （`@types/node`）も mention と同じに扱う
        let w = w.trim_start_matches(['"', '\'', '(']).trim_end_matches(['"', '\'', ')', ',', '!', '?']);
        let w = w.split_once('(').map_or(w, |(h, _)| h);
        let handle = |h: &str| !h.is_empty() && h.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
        w.strip_prefix('@').is_some_and(|h| {
            handle(h) || h.split_once('/').is_some_and(|(sc, pkg)| handle(sc) && !pkg.is_empty() && !pkg.contains('@'))
        })
    };
    // `@` の後ろが LAN の host（IPv4・localhost・port つき・1 label）か
    let lan_at = |n: &&str| {
        n.rsplit_once('@').is_some_and(|(_, h)| {
            let h = &h[..h.find(['/', '?', '#']).unwrap_or(h.len())];
            let (name, port) = h.rsplit_once(':').map_or((h, None), |(a, b)| (a, Some(b)));
            port.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                || is_ipv4(name)
                || name.eq_ignore_ascii_case("localhost")
                || is_label(name)
        })
    };
    words.iter().enumerate().any(|(i, w)| {
        // `twitter:@jack`（`:` の前に `@` が無く、後ろが mention）は文。`me@gmail.com:@Passw0rd` は違う
        let after_colon_mention = w.split_once(':').is_some_and(|(l, r)| !l.contains('@') && mention(r));
        // 検索の演算子の後ろがドメイン・path（`site:github.com foo@bar`）なら、次の語は別の語。
        // 時刻・比率（`10:30 bob@example.com`）も。password（`admin:my.pass word@nas`）は別の語にしない
        let after_colon_plain = w.split_once(':').is_some_and(|(l, r)| {
            let operator = SEARCH_OPERATORS.contains(&l.to_ascii_lowercase().as_str()) && r.contains(['.', '/']);
            let clock = !l.is_empty() && !r.is_empty() && l.bytes().chain(r.bytes()).all(|b| b.is_ascii_digit());
            !operator && !clock
        });
        let at_word = |n: &&str| n.contains('@') && !mention(n);
        // `:` の直後に文字が続く語（`admin:correct`）は password が空白で切れているかもしれないので、
        // 次の 1 語でなく後ろのどの語の `@` も見る（`admin:correct horse battery staple@nas`）。
        // `:` で終わる語（`note:`）は次の 1 語だけ（`note: hello there bob@x` は検索）
        let password_runs_on = w.split_once(':').is_some_and(|(_, r)| !r.is_empty());
        let later_at = if password_runs_on { &words[i + 1..] } else { &words[i + 1..(i + 2).min(words.len())] };
        // `:` で終わる語でも、後ろで最初に `@` を含む語の `@` の後ろが LAN の host なら止める
        // （`admin: my pass@192.168.1.1`。`note: hello there bob@example.com` は検索）
        let first_at_lan = words[i + 1..].iter().find(|n| at_word(n)).is_some_and(lan_at);
        (w.contains(':') && w.contains('@') && !after_colon_mention)
            || (after_colon_plain && (later_at.iter().any(at_word) || first_at_lan))
            // `me@gmail.com :Passw0rd`・`me@gmail.com : Passw0rd`（`:` で始まる語の前の語が `@` を含む）
            || (w.starts_with(':') && i > 0 && words.get(i - 1).is_some_and(at_word))
    })
}

/// 打っても移動しない scheme（検索にも送らない。`scheme://` の形でも）
const NON_NAVIGABLE: &[&str] = &[
    "javascript", "data", "mailto", "tel", "sms", "blob", "vbscript", "intent", "market", "magnet",
    "sip", "xmpp", "bitcoin", "otpauth", "view-source",
];

/// 検索の演算子（1 語の `scheme:…` に見えても検索する）
const SEARCH_OPERATORS: &[&str] = &["site", "inurl", "intitle", "intext", "filetype", "ext"];

/// メールアドレスの形か（`@` の後ろがドメイン）
fn is_email(s: &str) -> bool {
    s.rsplit_once('@').is_some_and(|(local, domain)| {
        !local.is_empty() && !local.contains(char::is_whitespace) && looks_like_domain(domain)
    })
}

/// 資格情報の形か: `ユーザー名:password@…`。ユーザー名は空でなく空白・`/` を含まない（数字・`_`・
/// 非 ASCII・メールアドレスでもよい）。password は空白・`@`・`//` で始まらず、後ろに `@` がある。
/// ただし `host:port/…@…`（ユーザー名が host として読め、`:` の後が数字の port で `/?#` が続く。
/// `localhost:5173/@vite/client`・`192.168.1.1:8080/api?email=a@b.jp`）は URL。
/// `:` の直後の空白は、残りが空白を含まない 1 語（`admin: Passw0rd@router`）なら資格情報、
/// 文（`note: mail me@example.com`・`twitter: @jack`）なら違う。password が `@` で始まっても、後ろに
/// もう `@` があれば資格情報（`admin:@Passw0rd@router`。`twitter:@jack` は違う）
fn looks_like_credentials(user: &str, pass: &str) -> bool {
    let pw = pass.trim_start();
    if pw.len() != pass.len() && pw.contains(char::is_whitespace) {
        return false;
    }
    let pass = pw;
    if user.is_empty()
        || user.contains(|c: char| c.is_whitespace() || c == '/')
        || (pass.starts_with('@') && !pass[1..].contains('@'))
        || pass.starts_with("//")
        || !pass.contains('@')
    {
        return false;
    }
    let port_then_path = pass.find(['/', '?', '#', '@']).is_some_and(|k| {
        k > 0 && pass[..k].bytes().all(|b| b.is_ascii_digit()) && pass.as_bytes()[k] != b'@'
    });
    !(port_then_path && host_kind(user).is_some())
}

/// 資格情報の形の入力の行き先（userinfo を落とした URL）。読み方が 1 つに決まらなければ None
fn credentials_target(user: &str, pass: &str) -> Option<String> {
    let pass = pass.trim_start();
    // `nas:5000/share@x`（1 label の host と port）と `admin:1234/5678@nas`（password）は形で
    // 見分けられない
    let port_then_path = pass.find(['/', '?', '#', '@']).is_some_and(|k| {
        k > 0 && pass[..k].bytes().all(|b| b.is_ascii_digit()) && pass.as_bytes()[k] != b'@'
    });
    if port_then_path && is_label(user) {
        return None;
    }
    // `:` の後の `@` のうち、後ろが host として読める最初のもので区切る（password に `/`・`#`・`@`）
    for (at, _) in pass.match_indices('@') {
        let after = &pass[at + 1..];
        let host = &after[..after.find(['/', '?', '#']).unwrap_or(after.len())];
        if host.contains('@') {
            continue;
        }
        // host の側に空白（メモの付いた貼り付け `…@192.168.1.1 office`・文の `Re:dinner@Tokyo station`）
        // は読み方が決まらない
        if host.contains(char::is_whitespace) {
            return None;
        }
        match host_kind(host) {
            // ドメインの後ろの path にまだ `@` があれば、ドメインは password の断片かもしれない
            // （`me@gmail.com:p@ss.word/x@router`。DNS・SNI に出さない）。query の `@` はよい
            Some(HostKind::Domain) if !tail_at_is_query_value(&after[host.len()..]) => return None,
            Some(HostKind::Domain) => return Some(alloc::format!("https://{after}")),
            Some(HostKind::Local) => return Some(alloc::format!("http://{after}")),
            // `.` も port も無い 1 label（`router`・`nas`）は弱い。ユーザー名が英字で始まる ASCII で、
            // host が数字だけでない ASCII で、後ろにもう `@` が無いときだけ移動する
            // （`10:30@shibuya`・`Re:lunch@12`・`memo:田中@会議室`・`admin:p@ss/1@nas` は None）
            None if is_label(host) => {
                let user_ok = user.bytes().next().is_some_and(|b| b.is_ascii_alphabetic()) && user.is_ascii();
                let host_ok = host.is_ascii() && !host.bytes().all(|b| b.is_ascii_digit());
                return (user_ok && host_ok && !after.contains('@')).then(|| alloc::format!("http://{after}"));
            }
            None => {}
        }
    }
    None
}

/// host の後ろ（path・query・fragment）の `@` が、どれも query の `key=value` の値の中にあるか
/// （`?email=a@b.jp` はよい。path・fragment・`=` の無い query の `@` は password の断片かもしれない）
fn tail_at_is_query_value(tail: &str) -> bool {
    if !tail.contains('@') {
        return true;
    }
    let (before_frag, frag) = tail.split_once('#').map_or((tail, ""), |(a, b)| (a, b));
    let (path, query) = before_frag.split_once('?').map_or((before_frag, ""), |(a, b)| (a, b));
    !path.contains('@')
        && !frag.contains('@')
        // 値の `@` は 1 つで、後ろがドメインのときだけ（`?mail=a@b.jp`。`?x=1@router` は password の断片かも）
        && query.split('&').all(|kv| match kv.find('@') {
            Some(at) => {
                let domain = &kv[at + 1..];
                kv[..at].contains('=') && !domain.contains('@') && looks_like_domain(domain)
            }
            None => true,
        })
}

/// `scheme://userinfo@host…` の userinfo を落とす
/// 読み方が決まらない（1 label と port の後ろに `@`）なら None
fn strip_userinfo(url: &str) -> Option<String> {
    let Some(i) = url.find("://") else {
        return Some(String::from(url));
    };
    let auth_start = i + 3;
    let auth_end = url[auth_start..].find(['/', '?', '#']).map_or(url.len(), |e| auth_start + e);
    let authority = &url[auth_start..auth_end];
    if let Some(at) = authority.rfind('@') {
        return Some(alloc::format!("{}{}", &url[..auth_start], &url[auth_start + at + 1..]));
    }
    // password に `/`・`?`・`#` があると authority が `user:pa` で切れる（port が数字でない）。
    // その後ろの最初の `@` までを userinfo として落とす（`http://ex.jp:8080/a@b` は落とさない）
    // IPv6（`[::1]`）は `]` の後ろだけで port を見る
    let after_host = match authority.strip_prefix('[') {
        Some(v6) => v6.find(']').map_or(authority, |b| &v6[b + 1..]),
        None => authority,
    };
    let port = after_host.rsplit_once(':').map(|(_, p)| p);
    let port_like = port.is_none_or(|p| p.bytes().all(|b| b.is_ascii_digit()));
    match url[auth_start..].find('@') {
        Some(at) if !port_like => Some(alloc::format!("{}{}", &url[..auth_start], &url[auth_start + at + 1..])),
        // 1 label の名前（localhost は除く）と数字の port の後ろの path に `@`（`http://admin:1234/5678@nas`）
        // は password かもしれない。`http://localhost:5173/@vite/client`・`http://intranet/u/@me` は URL
        Some(_) => {
            let name = authority.split(':').next().unwrap_or("");
            let ambiguous = port.is_some_and(|p| !p.is_empty())
                && is_label(name)
                && !name.eq_ignore_ascii_case("localhost");
            (!ambiguous).then(|| String::from(url))
        }
        None => Some(String::from(url)),
    }
}

/// 先頭の `scheme:` の `:` の位置（scheme は英字で始まり英数字と `+-.`）
fn scheme_end(t: &str) -> Option<usize> {
    let colon = t.find(':')?;
    let s = &t[..colon];
    let ok = s.bytes().next()?.is_ascii_alphabetic()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    ok.then_some(colon)
}

enum HostKind {
    /// http で補う（localhost・IP・port 付きの名前）
    Local,
    /// https で補う
    Domain,
}

fn host_kind(host_port: &str) -> Option<HostKind> {
    if host_port.starts_with('[') {
        return Some(HostKind::Local); // IPv6 リテラル（urlmin は未対応＝エラーになるが検索には送らない）
    }
    let (host, has_port) = match host_port.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (h, true),
        Some(_) => return None, // `a:b` など
        None => (host_port, false),
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return None;
    }
    // 4 つ組でない数字の並び（`3.14`・`1.2.3`・`192.168.1`・`2026.12.12`）は数・版・日付として検索する
    // （URL の規則〔WHATWG の IPv4 parser〕は `3.14` を `3.0.0.14` と読み、公開の IP へ平文で出る）
    if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some(HostKind::Local);
    }
    if looks_like_domain(host) {
        return Some(HostKind::Domain);
    }
    // 時刻・比率（`12:30`・`16:9`）は検索
    if has_port && is_label(host) && !host.bytes().all(|b| b.is_ascii_digit()) {
        return Some(HostKind::Local); // `nas:5000` など（port を付けるのは URL の意図）
    }
    None
}

fn is_ipv4(host: &str) -> bool {
    let parts: alloc::vec::Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

fn is_label(l: &str) -> bool {
    !l.is_empty()
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.chars().all(|c| c.is_alphanumeric() || c == '-')
}

/// 検索語 → 検索の URL。空白だけなら None。shell はこれを直接呼ばず `interpret` を通すこと
/// （資格情報の形を止める関門は `interpret` の中にある）
pub fn search_url(query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let mut url = String::from(SEARCH_BASE);
    url.push_str(&form_urlencode(&[(String::from("q"), String::from(q))]));
    Some(url)
}

fn looks_like_domain(host: &str) -> bool {
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    let tld_ok = (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
        || tld.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
        || !tld.is_ascii();
    tld_ok && host.split('.').all(is_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i(s: &str) -> Option<String> {
        interpret(s)
    }

    #[test]
    fn urls_get_a_scheme() {
        let u = |a: &str, b: &str| assert_eq!(i(a).as_deref(), Some(b), "{a}");
        u("  example.com ", "https://example.com");
        u("www.example.co.jp/a?b=c#d", "https://www.example.co.jp/a?b=c#d");
        u("example.com:8443/x", "https://example.com:8443/x");
        u("example.com.", "https://example.com.");
        u("example.xn--p1ai", "https://example.xn--p1ai");
        u("例え.jp", "https://例え.jp");
        u("例え.日本", "https://例え.日本");
        u("192.168.8.135:8099/postform", "http://192.168.8.135:8099/postform");
        u("localhost:8099", "http://localhost:8099");
        u("localhost.", "http://localhost.");
        u("LOCALHOST", "http://LOCALHOST");
        u("nas:5000", "http://nas:5000");
        u("[::1]:8080", "http://[::1]:8080");
        u("127.0.0.1:8080/a b", "http://127.0.0.1:8080/a b");
        u("web.archive.org/web/2020/https://example.com", "https://web.archive.org/web/2020/https://example.com");
        u("example.com/?next=https://x.jp", "https://example.com/?next=https://x.jp");
        u("HTTP://a b", "http://a b");
        u("About:history", "about:history");
        u("/tmp/a.html", "file:///tmp/a.html");
        u("//example.com/x", "https://example.com/x");
        u("http:example.com", "http://example.com");
        u("https:/example.com/a", "https://example.com/a");
        u("file:/etc/hosts", "file:///etc/hosts");
        u("http://user:pa/ss@example.com/", "http://example.com/");
        u("http://u:p#x@example.com", "http://example.com");
        u("https://u:p?x@ex.jp/", "https://ex.jp/");
        u("http://ex.jp:8080/a@b", "http://ex.jp:8080/a@b");
        u("admin:p@ss@nas", "http://nas");
        u("admin:pass@192.168.1.1/login?mail=a@b.jp", "http://192.168.1.1/login?mail=a@b.jp");
        // 4 回目のレビュー: port の後の path の `@` は資格情報ではない
        u("localhost:5173/@vite/client", "http://localhost:5173/@vite/client");
        u("localhost:3000/users/@me", "http://localhost:3000/users/@me");
        u("example.com:8080/a@b", "https://example.com:8080/a@b");
        u("192.168.1.1:8080/api?email=a@b.jp", "http://192.168.1.1:8080/api?email=a@b.jp");
        u("admin:1234@nas", "http://nas");
        u("1001:pa/ss@192.168.1.1", "http://192.168.1.1");
        u("_svc:pa/ss@host.example.com", "https://host.example.com");
        u("https://user:p]w/x@bank.example/", "https://bank.example/");
        u("root:@dm1n@192.168.1.1", "http://192.168.1.1");
        u("site:Passw0rd@192.168.1.1", "http://192.168.1.1");
        u("http://localhost:5173/@vite/client", "http://localhost:5173/@vite/client");
        u("http://localhost/@fs/x", "http://localhost/@fs/x");
        u("http://intranet/u/@me", "http://intranet/u/@me");
        u("user:pw@example.com/path?email=a@b.jp", "https://example.com/path?email=a@b.jp");
        u("a@nas:5000", "http://nas:5000");
        u("http://ex.jp:8080/a@b", "http://ex.jp:8080/a@b");
        u("http://[::1]/a@b", "http://[::1]/a@b");
        u("http://[fe80::1]/login?u=a@b.jp", "http://[fe80::1]/login?u=a@b.jp");
    }

    /// 最後の関門（検索の直前）は、前の規則を通り抜けた資格情報の形も止める（構造での保証。前の
    /// 規則が将来変わっても、資格情報の形は検索へ出ない＝7 回目のレビュー）
    #[test]
    fn last_gate_before_search_stops_credentials() {
        for t in ["admin:pass@router", "me@gmail.com:my pass", "admin: Passw0rd@nas", "1001:pa/ss@nas"] {
            assert_eq!(search_unless_secret(t), None, "{t}");
        }
        for t in ["rust language", "note: mail me@example.com", "twitter:@jack"] {
            assert!(search_unless_secret(t).is_some(), "{t}");
        }
    }

    /// 資格情報・URL のつもりの入力は検索（第三者）へ送らない（2026-12-12 のレビュー Major-1）
    #[test]
    fn credentials_and_urls_are_never_searched() {
        for t in ["user:pass@example.com", "admin:admin@192.168.1.1", "admin:admin@192.168.1.1/cgi", "a@nas:5000"] {
            let u = i(t).unwrap();
            assert!(!u.starts_with(SEARCH_BASE), "{t} → {u}");
        }
        // userinfo は落とす（ログ・アドレスバーにも残さない）
        assert_eq!(i("user:pass@example.com").as_deref(), Some("https://example.com"));
        assert_eq!(i("admin:my pass@192.168.1.1/cgi").as_deref(), Some("http://192.168.1.1/cgi"));
        assert_eq!(i("admin:admin@router").as_deref(), Some("http://router"));
        assert_eq!(i("http://u:p@ex.jp/a@b").as_deref(), Some("http://ex.jp/a@b"));
        assert_eq!(i("user@example.com").as_deref(), Some("https://example.com"));
        // 2026-12-12 の再レビューの入力: どれも検索へ送らない
        for t in [
            "admin:admin@router", "admin:password@nas", "user:pa/ss@example.com",
            "admin:pa#ss@192.168.1.1", "admin:my pass@192.168.1.1", "user:pass@my_nas.local",
            "admin:x@192.168.1", "admin:pass@host:", "admin:pass@", "admin:p@ss/1@nas", "admin:p@ss#1@nas",
            "admin:p@ss?1@nas", "me@corp.jp:Passw0rd",
            // 5 回目のレビュー
            "admin:Passw0rd@192.168.1.1 office", "root:secret@192.168.1.1 router", "admin:Passw0rd@nas (office)",
            "user:Passw0rd@router.local extra", "admin:pass@nas.local office", "admin:pass@[fe80::1] x",
            "1001:pa/ss@nas", "1001:pa/ss@192.168.1.1", "123:my pass@192.168.1.1", "_svc:pa/ss@host.example.com",
            "_svc:my pass@nas", "9admin:Passw0rd@router", "admin:1234/5678@nas", "admin:12345/abc@192.168.0.1",
            "admin:12#34@router", "root:2024?x@nas",
            // 7 回目のレビュー
            "me@gmail.com:my pass", "me@gmail.com:correct horse battery staple", "me@gmail.com:/Pass1",
            "me@gmail.com:~/Pass1", "me@gmail.com:Pass.git", "me@gmail.com:1234",
            // 6 回目のレビュー
            "me@gmail.com:My/Pass1", "me@corp.jp:pass/word", "admin:@Passw0rd@router", "admin:@Passw0rd@nas",
            "admin: Passw0rd@192.168.1.1", "admin: Passw0rd@router", "me@corp.jp: Passw0rd",
            "site:Passw0rd@192.168.1.1", "filetype:pw@nas", "ext:pass@router", "me@gmail.com:p@ss.word",
            "admin:Pass@word.com/x@router", "http://admin:1234/5678@nas", "https://user:12/34@host.example",
            "me@corp.jp:12345678",
            // 読み方が決まらないので何もしない（代価: 検索も移動もしない）
            "Email: john@gmail.com", "Contact: support@example.com", "TODO: call@3pm", "Re: lunch@noon",
            "mastodon: @Gargron@mastodon.social", "admin: Passw0rd@192.168.1.1", "git@github.com:rust-lang/rust.git",
            "http://nas:5000/share@x",
            "nas:5000/share@x",
            // 8 回目のレビュー: 演算子・前置の語・`:` の前後の空白・query/fragment の `@`・メールのユーザー名
            "site:x.com admin:pass@192.168.1.1", "inurl:x admin:pass@router", "site:github.com me@gmail.com:Passw0rd",
            "intext:me@gmail.com:Passw0rd", "filetype:me@gmail.com:hunter2", "intext:\"admin:admin@192.168.1.1\"",
            "site:admin:pa ss@192.168.1.1", "router admin:Passw0rd@192.168.1.1", "login admin:Passw0rd@router",
            "memo me@gmail.com:Passw0rd", "my login is me@gmail.com:Passw0rd", "admin :Passw0rd@router",
            "admin : Passw0rd@router", "me@gmail.com :Passw0rd", "me@gmail.com : Passw0rd", "me@gmail.com: my pass",
            "me@gmail.com: Pass word1", "admin:p@ss.word?1@router", "admin:p@ss.word?x@192.168.1.1",
            "admin:p@ss.word#1@192.168.1.1", "me@gmail.com:Pa@ss.io?7@nas", "me@gmail.com:p@ss.word?x=a@b",
            "root@192.168.1.1:Passw0rd", "root@192.168.1.1:my pass", "admin@router:Passw0rd", "me@localhost:Passw0rd",
            "me@gmail.com:p@ssword", "me@gmail.com:p@ss.word", "me@corp.jp:Passw0rd@nas", "taro@example.com:pw@router/x",
            "site:me@example.com", "intext:john@gmail.com",
            // 9 回目のレビュー
            "me@gmail.com:@Passw0rd", "site:x.com me@gmail.com:@Passw0rd", "router admin:my.pass word@192.168.1.1",
            "site:x.com admin:my.pass word@192.168.1.1", "login admin:a/b c@nas", "admin:p@ss.word?x=1@router",
            "admin:p@ss.word?x=a@b.jp@router", "admin\u{FF1A}Passw0rd@router", "me@gmail.com\u{FF1A}Passw0rd",
            "admin:Passw0rd\u{FF20}router", "me\u{FF20}gmail.com:Passw0rd", "router admin\u{FF1A}Passw0rd@192.168.1.1",
            // 10 回目のレビュー: 空白を 2 つ以上含む password・`@` の前の空白
            "router admin:correct horse battery staple@192.168.1.1",
            "site:x.com admin:correct horse battery staple@192.168.1.1", "router admin:my pass word@nas",
            "router admin:Passw0rd @192.168.1.1", "login admin:a b c d@nas.local",
            // 11 回目のレビュー: `:` の後ろの空白と空白入りの password・`@` の前の空白
            "admin: my pass@192.168.1.1", "admin: correct horse battery staple@192.168.1.1",
            "admin : my pass@192.168.1.1", "router admin : correct horse staple@nas", "router admin:Passw0rd @nas.",
            "see https://github.com/foo issue by bob@x.com",
            // 代価: エラーメッセージ（`?` を頭に付ければ検索）
            "git@github.com: Permission denied (publickey).", "go: github.com/foo/bar@v1.2.3: invalid version", "user@host:~/path", "npm:lodash@4.17.21", "nginx@sha256:0d17b5", "HEAD@{1}:src/main.rs", "filetype:pdf user@example.com", "メモ:田中@会議室", "10:30@shibuya", "Re:dinner@Tokyo station", "me@corp.jp:pw@my_nas.local",
        ] {
            // 移動するなら、行き先は最後の `@` の後ろだけ（password の断片を host・URL に残さない）
            if let Some(u) = i(t) {
                let host = t.rsplit('@').next().unwrap_or("");
                // 最後の `@` の後ろに `:` と port でない文字（`root@192.168.1.1:Passw0rd`）なら移動してはいけない
                let port_ok = host.rsplit_once(':').is_none_or(|(_, p)| p.bytes().all(|b| b.is_ascii_digit()));
                let ok = port_ok && [alloc::format!("http://{host}"), alloc::format!("https://{host}")].contains(&u);
                assert!(ok, "{t} → {u}");
            }
        }
        // 移動しない scheme・未知の 1 語の scheme は何もしない（検索にも送らない）
        for t in [
            "javascript:alert(1)", "JavaScript:x", "data:text/html,x", "mailto:a@b.jp", "tel:0120",
            "javascript://%0aalert(1)", "data://x", "intent://scan#Intent;end", "magnet:?xt=urn:btih:abc",
            "bitcoin:1abc?amount=1", "otpauth:totp/x?secret=ABC", "xyz:?token=abc",
        ] {
            assert_eq!(i(t), None, "{t}");
        }
    }

    #[test]
    fn other_input_is_searched() {
        let s = |q: &str| Some(alloc::format!("{SEARCH_BASE}q={q}"));
        assert_eq!(i("rust"), s("rust"));
        assert_eq!(i("日本 語"), s("%E6%97%A5%E6%9C%AC+%E8%AA%9E"));
        assert_eq!(i("what is example.com"), s("what+is+example.com"), "authority に空白");
        assert_eq!(i("what is https://x.jp"), s("what+is+https%3A%2F%2Fx.jp"));
        assert_eq!(i("v1.2"), s("v1.2"), "最後の label が英字でない");
        assert_eq!(i("?example.com"), s("example.com"), "? で始まれば強制検索");
        assert_eq!(i("-a.com"), s("-a.com"));
        assert_eq!(i("a..com"), s("a..com"));
        assert_eq!(i("c++"), s("c%2B%2B"));
        assert_eq!(i("note: hello"), s("note%3A+hello"), "空白のある文は scheme と見なさない");
        // 3 回目のレビュー: 普通の検索語・文が移動や無反応にならない
        for t in [
            "python: decorator @property", "note: mail me@example.com", "twitter: @jack",
            "Re: lunch @ 12", "std::vector", "re:zero", "Re:ゼロから始める異世界生活",
            "site:example.com", "a:b", "3.14", "1.5", "10.0", "2026.12.12", "999.1.1.1",
            // 4 回目のレビュー
            "3.10.4", "1.2.3", "17.2.1", "12.12.26", "192.168.1", "twitter:@jack",
            "site:github.com/rust-lang",
            // 6 回目のレビュー: 時刻・比率・文
            "12:30", "16:9", "3:16", "4:3", "24:00", "1920:1080", "note: mail me@example.com", "twitter: @jack",
            "python: decorator @property",
            // 7 回目のレビュー: @ を含む演算子の問い合わせは検索
            "site:twitter.com @elonmusk", "site:github.com foo@bar", "inurl:login @admin",
            "intitle:\"@home\"",
            // 5 回目のレビュー: 日本語の 1 語・git・docker の語
            "Rust:所有権とは?", "Q:これは何?", "Re:ゼロ/感想", "memo:明日/買い物",
            "note: hello @jack", "python: @dataclass(frozen=True)", "npm: @types/node install",
            "note: hello there bob@example.com", "meeting 10:30 bob@example.com", "site:github.com foo@bar",
        ] {
            assert!(i(t).is_some_and(|u| u.starts_with(SEARCH_BASE)), "{t} → {:?}", i(t));
        }
        assert_eq!(i("   "), None);
        assert_eq!(i("?  "), None);
    }
}
