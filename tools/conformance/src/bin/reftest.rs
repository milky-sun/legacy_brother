//! engine の描画を WPT `css/CSS2` の reftest で測る（T-20）。
//!
//! 使い方: `reftest <wpt>/css/CSS2 <wpt>/fonts/Ahem.ttf [-v] [--png DIR] [--only 部分文字列]`
//!
//! reftest は「テストと参照（`<link rel="match">`）を描いた結果が画素で一致するか」で判定する
//! （`rel="mismatch"` は一致しないことを求める）。ここでは engine の `load` と `render` で
//! 両方を CSS 幅 800・倍率 1 で描き、WPT と同じ 800×600 の範囲を比べる（下にはみ出した部分は
//! 見ない・足りない部分は白で埋める）。`<meta name="fuzzy">` の許容は使わない（完全一致）。
//! `--png DIR` で不一致のテストと参照の画像を書き出す（分類用）。
//!
//! フォントは全テストで Ahem（WPT の `fonts/Ahem.ttf`）にする。engine は書体を 1 つしか
//! 持たないので、テストと参照は常に同じ書体で描かれる。CSS2 のテストの多くは Ahem の
//! 「字が正方形の黒い箱になる」性質で参照と比べるように作られている。
//!
//! --- 範囲の切り方（測る前に固定） ---
//! テストと参照（とそれらが読む外部 CSS）の CSS が、engine の対応セット
//! （architecture/01 §3）だけでできているものを範囲内とする:
//! - プロパティは [`SUPPORTED`] のどれか（`!important` を含むものは範囲外）
//! - セレクタは型・クラス・ID・子孫結合子・`,` だけ（`>`・`+`・`~`・`:`・`[`・`*` は範囲外。
//!   engine は `>` を子孫で近似するが、近似は対応と呼ばない）
//! - `@font-face` 以外の @ 規則（`@media`・`@import` など）は範囲外
//! - `<script>` を含むものは範囲外
//! - `<meta name="flags">` に `http` を持つものは範囲外（HTTP の応答ヘッダが前提。ここは file:// で
//!   読むので与えられない）
use engine::Engine;
use hal::{FontProvider, Net, NetError, Response};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// engine が解釈するプロパティ（crates/style・crates/css が名前で照合しているもの）。
const SUPPORTED: [&str; 22] = [
    "display",
    "color",
    "background",
    "background-color",
    "font-size",
    "font-weight",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "border",
    "border-width",
    "border-color",
    "border-collapse",
    "width",
    // font-family は engine が無視する（書体は 1 つ）。テストは Ahem を指定するのがふつうで、
    // ここでは全テストを Ahem で描くので、指定の有無で結果は変わらない。
    "font-family",
];

const VIEW_W: u32 = 800;
const VIEW_H: u32 = 600;

struct Ahem(Vec<u8>);
impl FontProvider for Ahem {
    fn sans_font(&self) -> &[u8] {
        &self.0
    }
}

/// file:// だけを読む Net（拡張子で Content-Type を決める）。
struct FileNet;
impl Net for FileNet {
    fn fetch(&self, url: &str) -> Result<Response, NetError> {
        let path = url.strip_prefix("file://").ok_or(NetError::UnsupportedScheme)?;
        let path = path.split(['?', '#']).next().unwrap_or(path);
        let path = percent_decode(path);
        let body = std::fs::read(&path).map_err(|_| NetError::Io)?;
        let ext = Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let ct = match ext.as_str() {
            "html" | "htm" => "text/html",
            "xht" | "xhtml" | "xml" => "application/xhtml+xml",
            "css" => "text/css",
            "png" => "image/png",
            "gif" => "image/gif",
            "jpg" | "jpeg" => "image/jpeg",
            "svg" => "image/svg+xml",
            _ => "application/octet-stream",
        };
        Ok(Response { body, final_url: url.to_string(), content_type: Some(ct.to_string()) })
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- テストの列挙と範囲 ----

fn is_doc(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("html" | "htm" | "xht" | "xhtml"))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if name != "support" && name != "reference" {
                walk(&p, out);
            }
        } else if is_doc(&p) {
            out.push(p);
        }
    }
}

/// `<tag ...>` の属性値を素朴に拾う（`name="v"`・`name='v'`・`name=v`）。
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = lower[at + name.len()..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag.len() - rest.len() + 1;
        let v = tag[vstart..].trim_start();
        let (q, body) = match v.chars().next() {
            Some(c @ ('"' | '\'')) => (Some(c), &v[1..]),
            _ => (None, v),
        };
        let end = match q {
            Some(c) => body.find(c).unwrap_or(body.len()),
            None => body.find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/').unwrap_or(body.len()),
        };
        return Some(body[..end].to_string());
    }
    None
}

/// 文書中の開始タグ（`<link ...>` など）を列挙する。
fn tags<'a>(src: &'a str, name: &str) -> Vec<&'a str> {
    let lower = src.to_ascii_lowercase();
    let pat = format!("<{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&pat) {
        let s = from + i;
        let after = lower.as_bytes().get(s + pat.len()).copied().unwrap_or(b'>');
        let e = lower[s..].find('>').map_or(src.len(), |e| s + e + 1);
        if after.is_ascii_whitespace() || after == b'>' || after == b'/' {
            out.push(&src[s..e]);
        }
        from = e.max(s + 1);
    }
    out
}

/// 参照（match / mismatch）を拾う。
fn refs(src: &str, base: &Path) -> Vec<(bool, PathBuf)> {
    let mut out = Vec::new();
    for t in tags(src, "link") {
        let rel = attr(t, "rel").unwrap_or_default().to_ascii_lowercase();
        let want = match rel.as_str() {
            "match" => true,
            "mismatch" => false,
            _ => continue,
        };
        if let Some(h) = attr(t, "href") {
            if !h.contains("://") {
                out.push((want, resolve(base, &h)));
            }
        }
    }
    out
}

/// WPT のルート（`css/CSS2` の 2 つ上）。`/fonts/ahem.css` のような絶対パスの解決に使う。
static WPT_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 文書 `base` から見た href を、ファイルのパスにする（`/` 始まりは WPT のルートから）。
fn resolve(base: &Path, href: &str) -> PathBuf {
    let href = href.split(['#', '?']).next().unwrap_or(href);
    match href.strip_prefix('/') {
        Some(abs) => WPT_ROOT.get().unwrap().join(abs),
        None => base.parent().unwrap().join(href),
    }
}

fn strip_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = match rest[i + 2..].find("*/") {
            Some(j) => &rest[i + 2 + j + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// 宣言ブロックのプロパティを調べ、範囲外の理由を返す。
fn check_decls(decls: &str, why: &mut Vec<String>) {
    for d in decls.split(';') {
        let Some((name, value)) = d.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        if value.to_ascii_lowercase().contains("!important") {
            why.push("!important".into());
        }
        if !SUPPORTED.contains(&name.as_str()) {
            why.push(format!("prop:{name}"));
        }
    }
}

/// 文書（とその外部 CSS）の範囲外の理由を集める。空なら範囲内。
fn scope_reasons(src: &str, path: &Path, why: &mut Vec<String>) {
    let lower = src.to_ascii_lowercase();
    if lower.contains("<script") {
        why.push("script".into());
    }
    for t in tags(src, "meta") {
        if attr(t, "name").is_some_and(|n| n.eq_ignore_ascii_case("flags"))
            && attr(t, "content").unwrap_or_default().split_whitespace().any(|f| f == "http")
        {
            why.push("flags:http".into());
        }
    }
    let mut sheets: Vec<String> = Vec::new();
    // <style>...</style>
    let mut from = 0;
    while let Some(i) = lower[from..].find("<style") {
        let s = from + i;
        let Some(gt) = lower[s..].find('>') else { break };
        let body_start = s + gt + 1;
        let end = lower[body_start..].find("</style").map_or(src.len(), |e| body_start + e);
        sheets.push(src[body_start..end].to_string());
        from = end.max(body_start);
    }
    for t in tags(src, "link") {
        let rel = attr(t, "rel").unwrap_or_default().to_ascii_lowercase();
        if rel.split_whitespace().any(|r| r == "stylesheet") {
            if let Some(h) = attr(t, "href") {
                match std::fs::read_to_string(resolve(path, &h)) {
                    Ok(css) => sheets.push(css),
                    Err(_) => why.push(format!("外部 CSS が読めない:{h}")),
                }
            }
        }
    }
    for css in sheets {
        let css = strip_comments(&css).replace("<!--", "").replace("-->", "");
        // `@import url(...);` のように波括弧を持たない @ 規則も拾う（下の規則単位の走査は
        // `{` の前しか見ないので、文の @ 規則が次の規則のセレクタに紛れていた）
        for (i, _) in css.match_indices('@') {
            let kw: String = css[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            if !kw.is_empty() && !kw.eq_ignore_ascii_case("font-face") {
                why.push(format!("@規則:@{}", kw.to_ascii_lowercase()));
            }
        }
        let mut rest = css.as_str();
        while let Some(open) = rest.find('{') {
            let sel = rest[..open].trim();
            // EOF で閉じていないブロックも中身を調べる（engine は EOF で閉じたものとして読む）
            let close = rest[open..].find('}').unwrap_or(rest.len() - open);
            let body = &rest[open + 1..open + close];
            if sel.starts_with('@') {
                if !sel.to_ascii_lowercase().starts_with("@font-face") {
                    why.push(format!("@規則:{}", sel.split_whitespace().next().unwrap_or("@")));
                    // @media などの中身を読み飛ばす（入れ子の } を数える）
                    let mut depth = 0i32;
                    let mut end = rest.len();
                    for (k, c) in rest[open..].char_indices() {
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = open + k + 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    rest = &rest[end..];
                    continue;
                }
            } else {
                if sel.chars().any(|c| matches!(c, '>' | '+' | '~' | ':' | '[' | '*')) {
                    why.push("セレクタ".into());
                }
                check_decls(body, why);
            }
            rest = &rest[(open + close + 1).min(rest.len())..];
        }
    }
    // style="..." 属性
    let mut from = 0;
    while let Some(i) = lower[from..].find("style=") {
        let at = from + i;
        from = at + 6;
        if at > 0 && !lower.as_bytes()[at - 1].is_ascii_whitespace() {
            continue;
        }
        let v = &src[at + 6..];
        let (q, body) = match v.chars().next() {
            Some(c @ ('"' | '\'')) => (c, &v[1..]),
            _ => continue,
        };
        let end = body.find(q).unwrap_or(body.len());
        check_decls(&body[..end], why);
    }
}

// ---- 描画と比較 ----

fn file_url(p: &Path) -> String {
    format!("file://{}", p.display())
}

/// 800×600 の範囲を RGBA で取り出す（足りない部分は白）。
fn render(engine: &mut Engine, p: &Path) -> Option<Vec<u8>> {
    let net = FileNet;
    let mut doc = engine.load(&file_url(p), &net).ok()?;
    engine.load_all_images(&mut doc, &net);
    let f = engine.render(&doc, VIEW_W, 1.0);
    let mut out = vec![255u8; (VIEW_W * VIEW_H * 4) as usize];
    let w = f.width.min(VIEW_W) as usize;
    let h = f.height.min(VIEW_H) as usize;
    for y in 0..h {
        let src = &f.pixels[y * f.width as usize * 4..][..w * 4];
        out[y * VIEW_W as usize * 4..][..w * 4].copy_from_slice(src);
    }
    Some(out)
}

/// 白一色の行を除いた行の並び。2 枚がこれで一致するなら「縦の間隔だけが違う」
/// （engine はマージンを相殺しない＝architecture/01 §4 の宣言済みの簡略。CSS2 の参照の多くは
/// 2 つ目の行に `<p>` を使い、テストは `<div>` を使うので、相殺の有無で行間だけがずれる）。
fn non_blank_rows(img: &[u8]) -> Vec<&[u8]> {
    img.chunks(VIEW_W as usize * 4).filter(|row| row.iter().any(|&b| b != 255)).collect()
}

fn write_png(path: &Path, rgba: &[u8]) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), VIEW_W, VIEW_H);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(&args[1]);
    WPT_ROOT.set(root.join("../..")).unwrap();
    let ahem = std::fs::read(&args[2]).expect("Ahem.ttf");
    let verbose = args.iter().any(|a| a == "-v");
    let png_dir = args.iter().position(|a| a == "--png").map(|i| PathBuf::from(&args[i + 1]));
    let only = args.iter().position(|a| a == "--only").map(|i| args[i + 1].clone());
    if let Some(d) = &png_dir {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut engine = Engine::new();
    engine.ensure_font(&Ahem(ahem)).unwrap();
    std::panic::set_hook(Box::new(|_| {}));

    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut cnt: BTreeMap<&str, usize> = BTreeMap::new();
    let mut why_cnt: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_dir: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut rows: Vec<String> = Vec::new();
    let mut slow = 0usize;
    for p in &files {
        let rel = p.strip_prefix(&root).unwrap().display().to_string();
        if only.as_ref().is_some_and(|o| !rel.contains(o.as_str())) {
            continue;
        }
        let Ok(src) = std::fs::read_to_string(p) else { continue };
        let rs = refs(&src, p);
        if rs.is_empty() {
            continue; // 参照の無い文書（参照そのもの・手動テスト・crash テスト）
        }
        *cnt.entry("reftest").or_default() += 1;
        let mut why = Vec::new();
        scope_reasons(&src, p, &mut why);
        for (_, r) in &rs {
            match std::fs::read_to_string(r) {
                Ok(rsrc) => scope_reasons(&rsrc, r, &mut why),
                Err(_) => why.push("参照が読めない".into()),
            }
        }
        if !why.is_empty() {
            why.sort();
            why.dedup();
            for w in why {
                *why_cnt.entry(w).or_default() += 1;
            }
            *cnt.entry("範囲外").or_default() += 1;
            continue;
        }
        let dir = rel.split('/').next().unwrap_or("").to_string();
        let t0 = Instant::now();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let test = render(&mut engine, p)?;
            let mut ok = true;
            let mut first_ref = None;
            for (want_match, r) in &rs {
                let rimg = render(&mut engine, r)?;
                let same = rimg == test;
                if same != *want_match {
                    ok = false;
                    first_ref.get_or_insert((rimg, *want_match));
                }
            }
            Some((ok, test, first_ref))
        }));
        if t0.elapsed().as_millis() > 2000 {
            slow += 1;
        }
        let e = by_dir.entry(dir).or_default();
        match result {
            Err(_) => {
                *cnt.entry("panic").or_default() += 1;
                rows.push(format!("panic {rel}"));
            }
            Ok(None) => {
                *cnt.entry("読めない").or_default() += 1;
                rows.push(format!("読めない {rel}"));
            }
            Ok(Some((true, _, _))) => {
                *cnt.entry("一致").or_default() += 1;
                e.0 += 1;
                e.1 += 1;
            }
            Ok(Some((false, test, r))) => {
                *cnt.entry("不一致").or_default() += 1;
                e.1 += 1;
                let kind = match &r {
                    Some((rimg, true)) if non_blank_rows(rimg) == non_blank_rows(&test) => {
                        *cnt.entry("うち縦の間隔だけ違う").or_default() += 1;
                        "縦の間隔だけ違う"
                    }
                    Some((_, true)) => "参照と違う",
                    _ => "mismatch 参照と同じ",
                };
                rows.push(format!("{kind} {rel}"));
                if let (Some(d), Some((rimg, _))) = (&png_dir, r) {
                    let stem = rel.replace('/', "__");
                    write_png(&d.join(format!("{stem}.test.png")), &test);
                    write_png(&d.join(format!("{stem}.ref.png")), &rimg);
                }
            }
        }
    }
    for (k, v) in &cnt {
        println!("  {k}: {v}");
    }
    println!("  2 秒を超えた: {slow}");
    println!("  ディレクトリ別（一致/範囲内）:");
    for (d, (ok, n)) in &by_dir {
        println!("    {d}: {ok}/{n}");
    }
    let mut whys: Vec<(&String, &usize)> = why_cnt.iter().collect();
    whys.sort_by(|a, b| b.1.cmp(a.1));
    println!("  範囲外の理由（上位 15・1 件のテストが複数の理由を持つ）:");
    for (w, n) in whys.iter().take(15) {
        println!("    {w}: {n}");
    }
    let shown = if verbose { rows.len() } else { rows.len().min(30) };
    for r in &rows[..shown] {
        println!("    {r}");
    }
    if shown < rows.len() {
        println!("    …ほか {} 件（-v で全件）", rows.len() - shown);
    }
    let g = |k: &str| cnt.get(k).copied().unwrap_or(0);
    println!(
        "SCORE css_ok={} css_total={} css_panic={} css_slow={slow}",
        g("一致"),
        g("一致") + g("不一致") + g("panic") + g("読めない"),
        g("panic")
    );
}
