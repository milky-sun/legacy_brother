//! resource — per-site リソース・フィルタのポリシー（roadmap/22 §4）。
//!
//! **純ロジック＋行指向テキストの直列化**。永続（`hal::Storage`）は各 shell が担う。
//! 前身 `autofetch-policy`（architecture/02 §6.5）の二値（placeholder / 常に全取得）を、
//! per-site の {画像モード＋URL blacklist} へ発展させたもの。**engine の状態にも
//! fetchmin の状態層にも属さない**（resource policy の store は cookie/egress の
//! fetchmin `StateStore` とは別）。
//!
//! site キーは host 近似（[`crate::site_key`]。PSL 不採用——architecture/02 §5.5・architecture/02 §6.3）。
//! auto-fetch は安全性でなく利便性の選択ゆえ host 近似で足りる。
//!
//! 出自: `crates/shell-host/src/resource_policy.rs`（closure `resource-policy`）から
//! closure `shell-state-core` で昇格。意図的変更＝直列化を JSON から行指向テキストへ・
//! 可視性（`insert_blacklist_pattern` の追加）・ポリシーの**適用**（[`apply_image_policy`]）の同居。

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use storemin::{escape_field, unescape_field};

use crate::{v1_lines, FORMAT_V1};

/// wildcard 昇格提案の閾値（同一 host の `Exact` がこの数以上で `HostSuffix` を提案）。
///
/// blacklist の作成・昇格適用は P2 `policy-panel`（overlay パネル）の UI が駆動する
/// （roadmap/22 §7.2）。本 module は純ロジックとデータモデルを提供しユニットテストで
/// 裏取りする（production の呼び手は P2 で加わる）。
const PROMOTE_THRESHOLD: usize = 3;

/// per-site の画像取得モード（§4 種別既定表の「画像」軸）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ImageMode {
    /// 現行既定: 未取得はプレースホルダ、タップ/許可で個別取得（architecture/01 §9）。
    #[default]
    Placeholder,
    /// この site は navigate 時に全画像を自動取得（ただし blacklist は除く）。
    /// 旧 `autofetch_sites` の「常に全取得」がここへ写像される（§4 移行）。
    Always,
}

/// blacklist の URL パターン（§4）。`Exact` 起点、閾値超で wildcard 昇格提案。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pattern {
    /// 絶対 URL 完全一致。
    Exact(String),
    /// host が `s` と一致、または `*.s`（サブドメイン）に一致（例 `doubleclick.net`）。
    HostSuffix(String),
    /// host 完全一致かつ path が `prefix` で始まる（例 host=`ads.example.com` prefix=`/banner`）。
    PathPrefix { host: String, prefix: String },
}

impl Pattern {
    /// 絶対 URL 文字列（`url_str`）と、その解析結果（`parsed`・解析不能は None）に
    /// 対してこのパターンが一致するか（純関数）。
    fn matches(&self, url_str: &str, parsed: Option<&urlmin::Url>) -> bool {
        match self {
            Pattern::Exact(u) => u == url_str,
            Pattern::HostSuffix(s) => {
                parsed.is_some_and(|u| host_suffix_match(&u.host, s))
            }
            Pattern::PathPrefix { host, prefix } => {
                parsed.is_some_and(|u| &u.host == host && path_has_prefix(&u.path, prefix))
            }
        }
    }
}

/// `path` が `prefix` を **パスセグメント境界で** 前置しているか。`/banner` は
/// `/banner`・`/banner/1` に一致するが `/bannerXYZ` には一致しない（over-block 回避）。
fn path_has_prefix(path: &str, prefix: &str) -> bool {
    let Some(rest) = path.strip_prefix(prefix) else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || prefix.ends_with('/')
}

/// `host` が `suffix` 自体、または `*.suffix`（サブドメイン）に該当するか。
fn host_suffix_match(host: &str, suffix: &str) -> bool {
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

/// per-site ポリシー（§4）。
#[derive(Clone, Default, Debug)]
pub struct SitePolicy {
    pub image: ImageMode,
    pub blacklist: Vec<Pattern>,
}

impl SitePolicy {
    /// 既定と同一（記憶する意味が無い）か。掃除判定に使う。
    fn is_default(&self) -> bool {
        self.image == ImageMode::Placeholder && self.blacklist.is_empty()
    }
}

/// リソース・フィルタのポリシー store（host 近似キー → per-site）。
#[derive(Clone, Default, Debug)]
pub struct ResourcePolicy {
    sites: BTreeMap<String, SitePolicy>,
}

impl ResourcePolicy {
    /// 当該 host の画像モード（未登録は既定 `Placeholder`）。
    pub fn image_mode(&self, host: &str) -> ImageMode {
        self.sites.get(host).map(|s| s.image).unwrap_or_default()
    }

    /// 当該 host が「常に全取得」か。
    pub fn is_always(&self, host: &str) -> bool {
        self.image_mode(host) == ImageMode::Always
    }

    /// 画像モードを Always⇄Placeholder でトグルし、遷移後に Always かを返す
    /// （旧 `toggle_autofetch` 相当）。Placeholder へ戻り blacklist も空なら
    /// site エントリを掃除（store 肥大化防止・冪等）。
    pub fn toggle_image_always(&mut self, host: &str) -> bool {
        if host.is_empty() {
            return false; // 空 host はキーにしない（`set_image_mode` 等と揃える）
        }
        let site = self.sites.entry(host.to_string()).or_default();
        site.image = match site.image {
            ImageMode::Always => ImageMode::Placeholder,
            ImageMode::Placeholder => ImageMode::Always,
        };
        let on = site.image == ImageMode::Always;
        if site.is_default() {
            self.sites.remove(host);
        }
        on
    }

    /// 当該 site の blacklist が空か（wiring の高速路判定に使う）。
    pub fn site_blacklist_empty(&self, host: &str) -> bool {
        self.sites.get(host).is_none_or(|s| s.blacklist.is_empty())
    }

    /// 当該 site のポリシーで `url`（絶対）が blacklist 該当（＝取得抑止）か。
    /// URL 解析不能でも `Exact` 一致は判定できる（host 系は不一致＝非ブロック
    /// ＝取得可・誤ブロック回避）。
    pub fn is_blacklisted(&self, host: &str, url: &str) -> bool {
        let Some(site) = self.sites.get(host) else {
            return false;
        };
        if site.blacklist.is_empty() {
            return false;
        }
        let parsed = urlmin::Url::parse(url);
        site.blacklist
            .iter()
            .any(|p| p.matches(url, parsed.as_ref()))
    }

    /// 当該 site の blacklist に `Exact` URL を追加（重複・既存 wildcard 包含は無視）。
    /// production の呼び手は P2 `policy-panel`（roadmap/22 §7.2）。
    pub fn add_blacklist_url(&mut self, host: &str, url: &str) {
        // 空 host はキーにしない（直列化に空 host 行を書ける口を残さない）
        if host.is_empty() {
            return;
        }
        // 既に該当 wildcard で塞がれているなら追加しない（冪等）
        if self.is_blacklisted(host, url) {
            return;
        }
        let site = self.sites.entry(host.to_string()).or_default();
        site.blacklist.push(Pattern::Exact(url.to_string()));
    }

    /// wildcard 昇格を提案（§4）: 当該 site の blacklist の `Exact` を host で集計し、
    /// 同一 host が閾値以上かつ既存 `HostSuffix` に未包含なら `HostSuffix(host)` を返す。
    /// 提案の適用（blacklist への追加）は UI/呼び出し側の判断（本関数は提案のみ）。
    /// production の呼び手は P2 `policy-panel`（roadmap/22 §7.2）。
    pub fn promotion_suggestions(&self, host: &str) -> Vec<Pattern> {
        let Some(site) = self.sites.get(host) else {
            return Vec::new();
        };
        let existing: Vec<&str> = site
            .blacklist
            .iter()
            .filter_map(|p| match p {
                Pattern::HostSuffix(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for p in &site.blacklist {
            if let Pattern::Exact(u) = p {
                if let Some(url) = urlmin::Url::parse(u) {
                    if !url.host.is_empty() {
                        *counts.entry(url.host).or_default() += 1;
                    }
                }
            }
        }
        counts
            .into_iter()
            .filter(|(h, n)| {
                *n >= PROMOTE_THRESHOLD
                    && !existing.iter().any(|e| host_suffix_match(h, e))
            })
            .map(|(h, _)| Pattern::HostSuffix(h))
            .collect()
    }

    /// blacklist へ**任意のパターン**を追加する（重複は無視）。
    ///
    /// `add_blacklist_url`（`Exact` 限定・既存 wildcard 包含なら追加しない）と違い、
    /// **`HostSuffix`/`PathPrefix` を外から入れられる唯一の口**。用途は
    /// ①直列化からの復元 ②旧 JSON からの移行（データを落とさない）③昇格提案の適用。
    /// これが無いと「移行でデータを失わない」と宣言できない（implement/37 §1.7）。
    pub fn insert_blacklist_pattern(&mut self, host: &str, p: Pattern) {
        if host.is_empty() {
            return;
        }
        let site = self.sites.entry(host.to_string()).or_default();
        if !site.blacklist.contains(&p) {
            site.blacklist.push(p);
        }
    }

    /// 当該 site の blacklist の `idx` 番目（[`ResourcePolicy::sites`] の並び）を外す。
    /// 外したら true。範囲外・site 無しは何もせず false。site が既定に戻れば掃除する
    /// （`toggle_image_always` と同基準）。呼び手は `about:blocklist` の「外す」（T-11）。
    pub fn remove_blacklist_at(&mut self, host: &str, idx: usize) -> bool {
        let Some(site) = self.sites.get_mut(host) else {
            return false;
        };
        if idx >= site.blacklist.len() {
            return false;
        }
        site.blacklist.remove(idx);
        if site.is_default() {
            self.sites.remove(host);
        }
        true
    }

    /// 昇格提案 `p` を適用する: `p` を足し、`p` が覆う `Exact` を消す（同じ URL を 2 度
    /// 数えない・一覧に冗長な行を残さない）。`insert_blacklist_pattern` は復元・移行用で
    /// 何も消さないので、UI からの昇格はこちらを使う（T-11）。
    pub fn apply_promotion(&mut self, host: &str, p: Pattern) {
        if host.is_empty() {
            return;
        }
        let site = self.sites.entry(host.to_string()).or_default();
        site.blacklist.retain(|q| match q {
            Pattern::Exact(u) => !p.matches(u, urlmin::Url::parse(u).as_ref()),
            _ => true,
        });
        if !site.blacklist.contains(&p) {
            site.blacklist.push(p);
        }
    }

    /// 当該 site の画像モードを直接指定する（直列化からの復元・移行用）。
    /// 既定（`Placeholder`）は記憶せず、site が空になれば掃除する（`toggle_image_always` と同基準）。
    pub fn set_image_mode(&mut self, host: &str, mode: ImageMode) {
        if host.is_empty() {
            return;
        }
        let site = self.sites.entry(host.to_string()).or_default();
        site.image = mode;
        if site.is_default() {
            self.sites.remove(host);
        }
    }

    /// 記憶している site の一覧（安定順＝BTreeMap 順）。UI・直列化・テスト用。
    pub fn sites(&self) -> Vec<(&str, ImageMode, &[Pattern])> {
        self.sites
            .iter()
            .map(|(h, s)| (h.as_str(), s.image, s.blacklist.as_slice()))
            .collect()
    }

    /// 移行（§4 実装契約・包含読み）: 旧 `autofetch_sites` の各 host を
    /// `image=Always` にする。**既存 SitePolicy の blacklist は保持**（上書きしない）
    /// ＝データ喪失回避。移行で書き換えたら呼び出し側が旧キーを撤去する。
    pub fn merge_autofetch(&mut self, hosts: &[String]) {
        for h in hosts {
            if h.is_empty() {
                continue;
            }
            self.sites.entry(h.clone()).or_default().image = ImageMode::Always;
        }
    }
}

/// 行の種別トークン（生成と解釈をこの 1 箇所に置く＝片方だけ変えられない）。
const KIND_IMAGE: &str = "image";
const KIND_BLOCK: &str = "block";
const MODE_ALWAYS: &str = "always";
const PAT_EXACT: &str = "exact";
const PAT_HOSTSUFFIX: &str = "hostsuffix";
const PAT_PATHPREFIX: &str = "pathprefix";

impl ResourcePolicy {
    /// 行指向テキスト（`v1` ヘッダ＋1 行 1 事実）へ直列化する。
    ///
    /// - `<host>\timage\talways`（**既定 `Placeholder` の行は書かない**＝store 肥大化防止）
    /// - `<host>\tblock\texact\t<url>` / `...\thostsuffix\t<suffix>` /
    ///   `...\tpathprefix\t<host>\t<prefix>`
    ///
    /// 1 行 1 パターンにするのは、壊れの影響を当該行だけに閉じ込めるため（JSON のネストだと全滅）。
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = String::from(FORMAT_V1);
        out.push('\n');
        for (host, site) in &self.sites {
            let h = escape_field(host);
            if site.image == ImageMode::Always {
                out.push_str(&format!("{h}\t{KIND_IMAGE}\t{MODE_ALWAYS}\n"));
            }
            for p in &site.blacklist {
                match p {
                    Pattern::Exact(u) => out.push_str(&format!(
                        "{h}\t{KIND_BLOCK}\t{PAT_EXACT}\t{}\n",
                        escape_field(u)
                    )),
                    Pattern::HostSuffix(sfx) => out.push_str(&format!(
                        "{h}\t{KIND_BLOCK}\t{PAT_HOSTSUFFIX}\t{}\n",
                        escape_field(sfx)
                    )),
                    Pattern::PathPrefix { host: ph, prefix } => out.push_str(&format!(
                        "{h}\t{KIND_BLOCK}\t{PAT_PATHPREFIX}\t{}\t{}\n",
                        escape_field(ph),
                        escape_field(prefix)
                    )),
                }
            }
        }
        out.into_bytes()
    }

    /// 直列化 blob から復元する。**壊れた行・未知の種別は skip して継続**
    /// （1 行の破損で全ポリシーを失わない＝寛容回復）。ヘッダ不一致は空ポリシー。
    pub fn deserialize(blob: &[u8]) -> ResourcePolicy {
        let mut p = ResourcePolicy::default();
        let Some(lines) = v1_lines(blob) else {
            return p;
        };
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let (Some(host), Some(kind)) = (f.first().and_then(|h| unescape_field(h)), f.get(1))
            else {
                continue;
            };
            match *kind {
                KIND_IMAGE if f.get(2) == Some(&MODE_ALWAYS) => {
                    p.set_image_mode(&host, ImageMode::Always);
                }
                KIND_BLOCK => {
                    let Some(pat) = parse_pattern(&f) else { continue };
                    p.insert_blacklist_pattern(&host, pat);
                }
                _ => {} // 未知の種別（前方互換）
            }
        }
        p
    }
}

/// `block` 行のフィールド列（`[host, "block", 種別, ...]`）を `Pattern` へ。
/// 生成（[`ResourcePolicy::serialize`]）と同じモジュールに置き、綴りを 1 箇所に保つ。
fn parse_pattern(f: &[&str]) -> Option<Pattern> {
    match *f.get(2)? {
        PAT_EXACT => Some(Pattern::Exact(unescape_field(f.get(3)?)?)),
        PAT_HOSTSUFFIX => Some(Pattern::HostSuffix(unescape_field(f.get(3)?)?)),
        PAT_PATHPREFIX => Some(Pattern::PathPrefix {
            host: unescape_field(f.get(3)?)?,
            prefix: unescape_field(f.get(4)?)?,
        }),
        _ => None,
    }
}

/// ポリシーに従って doc へ画像を載せる（**判定と適用を同居させる**＝implement/37 §1.1）。
///
/// blacklist が空なら現行どおり `load_all_images`（byte 一致・非回帰）、blacklist があれば
/// manifest を per-item にゲートして許可分のみ既存 `load_image` で取得（roadmap/22 §3.2）。
/// engine メソッドは全て `&self` ゆえ engine は不変借用のみ（doc は呼び手が可変借用を分離して渡す）。
///
/// 注: 解決不能 src の見え方は 2 経路でわずかに異なる（許容）。高速路（`load_all_images`）は
/// 解決不能 img を Failed 記録し alt 表示、gated 経路は `image_manifest` が解決不能候補を
/// 列挙除外するため placeholder のまま残る。blacklist を 1 件足すだけで壊れ img の表示が
/// 変わる内部差だが、既定（policy 無）経路の非回帰ではなく実害は無い（roadmap/22 §7）。
///
/// ユーザーが明示的に押す「全取得」も blacklist を守る（[`load_all_explicit`]・
/// [`load_images_explicit`]。T-11・2026-12-12）。blacklist を覆すのは 1 枚ずつのタップ取得だけ。
pub fn apply_image_policy(
    engine: &engine::Engine,
    net: &dyn hal::Net,
    doc: &mut engine::Document,
    host: &str,
    policy: &ResourcePolicy,
) {
    if policy.site_blacklist_empty(host) {
        engine.load_all_images(doc, net);
    } else {
        for c in engine.image_manifest(doc) {
            if !policy.is_blacklisted(host, &c.url) {
                engine.load_image(doc, c.node, net);
            }
        }
    }
}

/// 明示の「全取得」（host の Cmd+I・「今回だけ」）。**blacklist を守る**（T-11・2026-12-12）:
/// blacklist は利用者自身の「このサイトでこの URL は取らない」という決定で、「全取得」はそれを
/// 1 件ずつ覆す意図までは持たない。1 枚だけ見たいときの逃げ道はタップ取得（`load_image`）に残す。
/// site を持たない文書（`file://` 等）は blacklist の対象外＝全部取る。
pub fn load_all_explicit(
    engine: &engine::Engine,
    net: &dyn hal::Net,
    doc: &mut engine::Document,
    policy: &ResourcePolicy,
) {
    match crate::site_key(&doc.final_url) {
        Some(host) => apply_image_policy(engine, net, doc, &host, policy),
        None => engine.load_all_images(doc, net),
    }
}

/// 明示の一括取得（Android のパネルの「全取得」＝利用者が見た候補の node の列）。
/// [`load_all_explicit`] と同じく blacklist に入った URL の node は取らない。候補に無い node
/// （範囲外・取得済み）は engine の `load_image` が無害に扱う（既存の契約）ので、そのまま渡す。
pub fn load_images_explicit(
    engine: &engine::Engine,
    net: &dyn hal::Net,
    doc: &mut engine::Document,
    nodes: &[usize],
    policy: &ResourcePolicy,
) {
    let host = crate::site_key(&doc.final_url);
    let blocked: Vec<usize> = match &host {
        Some(h) if !policy.site_blacklist_empty(h) => engine
            .image_manifest(doc)
            .into_iter()
            .filter(|c| policy.is_blacklisted(h, &c.url))
            .map(|c| c.node)
            .collect(),
        _ => Vec::new(),
    };
    for &node in nodes {
        if !blocked.contains(&node) {
            engine.load_image(doc, node, net);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 取得した URL を記録する模擬 Net（どの URL にも 1x1 の GIF を返す）。
    struct RecNet(core::cell::RefCell<Vec<String>>);
    impl hal::Net for RecNet {
        fn fetch(&self, url: &str) -> Result<hal::Response, hal::NetError> {
            self.0.borrow_mut().push(String::from(url));
            Ok(hal::Response {
                body: b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec(),
                final_url: String::from(url),
                content_type: Some(String::from("image/gif")),
                post_result: false,
            })
        }
    }

    /// 明示の「全取得」（host の Cmd+I）は blacklist を守る。site を持たない文書は全部取る（T-11）。
    #[test]
    fn load_all_explicit_respects_blacklist() {
        let mut engine = engine::Engine::new();
        let html = br#"<body><img src="/a.gif"><img src="/ads.gif"></body>"#;
        let mut policy = ResourcePolicy::default();
        policy.add_blacklist_url("ex.jp", "http://ex.jp/ads.gif");
        let net = RecNet(Default::default());
        let mut doc = engine.parse_html(html, "http://ex.jp/");
        load_all_explicit(&engine, &net, &mut doc, &policy);
        assert_eq!(*net.0.borrow(), vec![String::from("http://ex.jp/a.gif")]);
        // file:// は site を持たない＝blacklist の対象外
        let net = RecNet(Default::default());
        let mut doc = engine.parse_html(html, "file:///tmp/x.html");
        load_all_explicit(&engine, &net, &mut doc, &policy);
        assert_eq!(net.0.borrow().len(), 2);
        // node 指定の一括取得も同じ（Android のパネル）
        let net = RecNet(Default::default());
        let mut doc = engine.parse_html(html, "http://ex.jp/");
        let nodes: Vec<usize> = engine.image_manifest(&doc).iter().map(|c| c.node).collect();
        load_images_explicit(&engine, &net, &mut doc, &nodes, &policy);
        assert_eq!(*net.0.borrow(), vec![String::from("http://ex.jp/a.gif")]);
    }

    #[test]
    fn image_mode_default_and_toggle() {
        let mut p = ResourcePolicy::default();
        assert_eq!(p.image_mode("ex.jp"), ImageMode::Placeholder);
        assert!(!p.is_always("ex.jp"));
        // OFF→ON→OFF、遷移後の Always? を返す
        assert!(p.toggle_image_always("ex.jp"));
        assert!(p.is_always("ex.jp"));
        assert!(!p.toggle_image_always("ex.jp"));
        assert!(!p.is_always("ex.jp"));
        // 別 host は独立
        assert!(p.toggle_image_always("other.jp"));
        assert!(!p.is_always("ex.jp"));
        assert!(p.is_always("other.jp"));
    }

    #[test]
    fn toggle_off_cleans_default_site_entry() {
        let mut p = ResourcePolicy::default();
        p.toggle_image_always("ex.jp"); // ON
        p.toggle_image_always("ex.jp"); // OFF・blacklist 空 → 掃除
        // 直列化は v1 ヘッダのみ（肥大化しない）
        assert_eq!(p.serialize(), b"v1\n".to_vec());
        // blacklist があれば掃除しない
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/x.png");
        p.toggle_image_always("ex.jp"); // ON
        p.toggle_image_always("ex.jp"); // OFF だが blacklist 残る → 掃除しない
        assert!(!p.site_blacklist_empty("ex.jp"));
    }

    #[test]
    fn pattern_matches_exact_hostsuffix_pathprefix() {
        let exact = Pattern::Exact(String::from("https://ex.jp/a.png"));
        let u = urlmin::Url::parse("https://ex.jp/a.png").unwrap();
        assert!(exact.matches("https://ex.jp/a.png", Some(&u)));
        assert!(!exact.matches("https://ex.jp/b.png", Some(&u)));

        let hs = Pattern::HostSuffix(String::from("doubleclick.net"));
        let sub = urlmin::Url::parse("https://ads.doubleclick.net/t.gif").unwrap();
        let bare = urlmin::Url::parse("http://doubleclick.net/").unwrap();
        let evil = urlmin::Url::parse("https://evildoubleclick.net/x").unwrap();
        assert!(hs.matches("", Some(&sub)), "*.doubleclick.net");
        assert!(hs.matches("", Some(&bare)), "bare host");
        assert!(!hs.matches("", Some(&evil)), "接尾辞境界（. 区切り）を守る");

        let pp = Pattern::PathPrefix {
            host: String::from("ads.ex.jp"),
            prefix: String::from("/banner"),
        };
        let hit = urlmin::Url::parse("https://ads.ex.jp/banner/1.png").unwrap();
        let hit_exact = urlmin::Url::parse("https://ads.ex.jp/banner").unwrap();
        let miss_path = urlmin::Url::parse("https://ads.ex.jp/img/1.png").unwrap();
        let miss_host = urlmin::Url::parse("https://cdn.ex.jp/banner/1.png").unwrap();
        // セグメント境界: /bannerXYZ は /banner に一致しない（over-block 回避）
        let miss_boundary = urlmin::Url::parse("https://ads.ex.jp/bannerXYZ.png").unwrap();
        assert!(pp.matches("", Some(&hit)));
        assert!(pp.matches("", Some(&hit_exact)));
        assert!(!pp.matches("", Some(&miss_path)));
        assert!(!pp.matches("", Some(&miss_host)));
        assert!(!pp.matches("", Some(&miss_boundary)));
    }

    #[test]
    fn is_blacklisted_and_add() {
        let mut p = ResourcePolicy::default();
        assert!(!p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert!(!p.is_blacklisted("ex.jp", "https://ads.ex.jp/b.png"));
        // 重複追加は無視
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        // 別 site には効かない
        assert!(!p.is_blacklisted("other.jp", "https://ads.ex.jp/a.png"));
    }

    #[test]
    fn remove_blacklist_at_and_prune() {
        let mut p = ResourcePolicy::default();
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/b.png");
        assert!(!p.remove_blacklist_at("ex.jp", 2), "範囲外は false");
        assert!(!p.remove_blacklist_at("none.jp", 0), "site 無しは false");
        assert!(p.remove_blacklist_at("ex.jp", 0));
        assert!(!p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/b.png"));
        assert!(p.remove_blacklist_at("ex.jp", 0));
        assert!(p.sites().is_empty(), "既定に戻った site は掃除する");
        // 画像モードが Always なら site は残る
        p.toggle_image_always("ex.jp");
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        assert!(p.remove_blacklist_at("ex.jp", 0));
        assert_eq!(p.sites().len(), 1);
    }

    #[test]
    fn apply_promotion_drops_covered_exacts() {
        let mut p = ResourcePolicy::default();
        for u in ["https://ads.trk.net/a.gif", "https://ads.trk.net/b.gif", "https://ads.trk.net/c.gif", "https://cdn.ex.jp/x.png"] {
            p.add_blacklist_url("ex.jp", u);
        }
        let sug = p.promotion_suggestions("ex.jp");
        assert_eq!(sug.len(), 1);
        p.apply_promotion("ex.jp", sug[0].clone());
        let list = p.sites()[0].2.to_vec();
        assert_eq!(
            list,
            vec![
                Pattern::Exact(String::from("https://cdn.ex.jp/x.png")),
                Pattern::HostSuffix(String::from("ads.trk.net")),
            ],
            "覆われた Exact 3 件は消え、覆われないものは残る"
        );
        assert!(p.is_blacklisted("ex.jp", "https://ads.trk.net/new.gif"));
        assert!(p.promotion_suggestions("ex.jp").is_empty(), "適用後は提案が消える");
    }

    #[test]
    fn add_blacklist_skips_when_wildcard_covers() {
        let mut p = ResourcePolicy::default();
        // 手動で HostSuffix を仕込む（本番は promotion→UI 適用経由）
        p.sites
            .entry(String::from("ex.jp"))
            .or_default()
            .blacklist
            .push(Pattern::HostSuffix(String::from("doubleclick.net")));
        // 既に *.doubleclick.net で塞がれているので Exact は足さない（冪等）
        p.add_blacklist_url("ex.jp", "https://ads.doubleclick.net/t.gif");
        assert_eq!(p.sites["ex.jp"].blacklist.len(), 1);
    }

    #[test]
    fn promotion_suggests_hostsuffix_at_threshold() {
        let mut p = ResourcePolicy::default();
        // 同一 host（ads.trk.net）の Exact を閾値未満（2 件）
        p.add_blacklist_url("ex.jp", "https://ads.trk.net/a.gif");
        p.add_blacklist_url("ex.jp", "https://ads.trk.net/b.gif");
        assert!(p.promotion_suggestions("ex.jp").is_empty(), "閾値未満は提案なし");
        // 3 件目で閾値到達 → HostSuffix(ads.trk.net) を提案
        p.add_blacklist_url("ex.jp", "https://ads.trk.net/c.gif");
        assert_eq!(
            p.promotion_suggestions("ex.jp"),
            vec![Pattern::HostSuffix(String::from("ads.trk.net"))]
        );
        // 昇格を適用済みなら再提案しない（冪等・既存 HostSuffix に包含）
        p.sites
            .get_mut("ex.jp")
            .unwrap()
            .blacklist
            .push(Pattern::HostSuffix(String::from("ads.trk.net")));
        assert!(p.promotion_suggestions("ex.jp").is_empty());
    }

    #[test]
    fn merge_autofetch_is_inclusive_preserves_blacklist() {
        let mut p = ResourcePolicy::default();
        // 既存 site に blacklist を持たせておく
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        assert_eq!(p.image_mode("ex.jp"), ImageMode::Placeholder);
        // 旧 autofetch_sites の移行: ex.jp と new.jp を Always に
        p.merge_autofetch(&[String::from("ex.jp"), String::from("new.jp")]);
        assert!(p.is_always("ex.jp"));
        assert!(p.is_always("new.jp"));
        // 既存 blacklist は保持（データ喪失なし）
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        // 空 host は無視
        p.merge_autofetch(&[String::new()]);
        assert!(!p.is_always(""));
    }

    #[test]
    fn text_roundtrip_keeps_all_pattern_kinds() {
        let mut p = ResourcePolicy::default();
        p.toggle_image_always("ex.jp");
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        p.insert_blacklist_pattern(
            "ex.jp",
            Pattern::PathPrefix {
                host: String::from("cdn.ex.jp"),
                prefix: String::from("/track"),
            },
        );
        p.insert_blacklist_pattern("other.jp", Pattern::HostSuffix(String::from("trk.net")));
        let blob = p.serialize();
        let back = ResourcePolicy::deserialize(&blob);
        assert!(back.is_always("ex.jp"));
        assert!(back.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert!(back.is_blacklisted("ex.jp", "https://cdn.ex.jp/track/1.js"));
        assert!(back.is_blacklisted("other.jp", "https://x.trk.net/t.gif"));
        // 再直列化で byte 一致（安定順・冪等）
        assert_eq!(back.serialize(), blob);
    }

    /// 既定（Placeholder）の site 行は書かない＝store が肥大化しない
    #[test]
    fn serialize_omits_default_image_mode() {
        let mut p = ResourcePolicy::default();
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        let text = String::from_utf8(p.serialize()).unwrap();
        assert!(!text.contains("image"), "既定モードの行は出ない: {text:?}");
        assert!(text.contains("block\texact"));
    }

    /// 区切り文字を含む URL も round-trip する（escape の要・storemin と同一実装）
    #[test]
    fn fields_with_separators_round_trip() {
        let nasty = "https://ex.jp/a?q=tab\there&lf=\n&cr=\r&pct=%20";
        let mut p = ResourcePolicy::default();
        p.insert_blacklist_pattern("ex.jp", Pattern::Exact(String::from(nasty)));
        let blob = p.serialize();
        let text = core::str::from_utf8(&blob).unwrap();
        assert_eq!(text.lines().count(), 2, "改行が行を割らない: {text:?}");
        assert!(ResourcePolicy::deserialize(&blob).is_blacklisted("ex.jp", nasty));
    }

    /// 寛容回復: 壊れた行・未知の種別・未知のバージョンで全損しない
    #[test]
    fn deserialize_is_tolerant() {
        // 壊れた行（フィールド不足・未知種別・壊れた %XX）に挟まれても有効行は生きる
        let blob = concat!(
            "v1\n",
            "ex.jp\timage\n",             // モード欠落 → skip
            "ex.jp\tfuture\tsomething\n", // 未知の種別 → skip（前方互換）
            "ex.jp\timage\talways\n",     // 有効
            "ex.jp\tblock\texact\n",      // URL 欠落 → skip
            "ex.jp\tblock\texact\thttps://ads.ex.jp/a.png\n", // 有効
            "%zz\timage\talways\n",       // 壊れた escape → skip
            "\n",                          // 空行 → skip
        );
        let p = ResourcePolicy::deserialize(blob.as_bytes());
        assert!(p.is_always("ex.jp"));
        assert!(p.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert_eq!(p.sites().len(), 1, "壊れた行から site を作らない");

        // ヘッダ不一致・空 blob は空ポリシー（起動不能にしない）
        assert!(ResourcePolicy::deserialize(b"v2\nex.jp\timage\talways\n").sites().is_empty());
        assert!(ResourcePolicy::deserialize(b"").sites().is_empty());
    }

    /// 空 host はどの入口からもキーにならない（直列化に空 host 行を出さない）
    #[test]
    fn empty_host_is_never_stored() {
        let mut p = ResourcePolicy::default();
        assert!(!p.toggle_image_always(""));
        p.add_blacklist_url("", "https://x/y.png");
        p.set_image_mode("", ImageMode::Always);
        p.insert_blacklist_pattern("", Pattern::HostSuffix(String::from("x")));
        assert!(p.sites().is_empty());
        assert_eq!(p.serialize(), b"v1\n".to_vec());
    }

    /// 重複パターンは足さない（冪等・store が単調増加しない）
    #[test]
    fn insert_blacklist_pattern_is_idempotent() {
        let mut p = ResourcePolicy::default();
        let pat = Pattern::HostSuffix(String::from("trk.net"));
        p.insert_blacklist_pattern("ex.jp", pat.clone());
        p.insert_blacklist_pattern("ex.jp", pat);
        assert_eq!(p.sites()[0].2.len(), 1);
        // 空 host は無視（キーにならない）
        p.insert_blacklist_pattern("", Pattern::Exact(String::from("https://x/")));
        assert_eq!(p.sites().len(), 1);
    }
}
