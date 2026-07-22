//! resource_policy — per-site リソース・フィルタのポリシー（roadmap/22 §4）。
//!
//! 純ロジック＋serde。永続（`hal::Storage`）は `EngineWorker` が担う
//! （architecture/02: 値の JSON 化は shell 責務）。前身 `autofetch-policy`
//! （roadmap/21 §6）の二値（placeholder / 常に全取得）を、per-site の
//! {画像モード＋URL blacklist} へ発展させる。**engine/fetchmin 非依存**
//! （resource_policy store は cookie/egress の fetchmin `StateStore` とは別）。
//!
//! site キーは host 近似（`urlmin::Url::host`。PSL 不採用——roadmap/06 §6・
//! roadmap/21 §2）。auto-fetch は安全性でなく利便性の選択ゆえ host 近似で足りる。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// wildcard 昇格提案の閾値（同一 host の `Exact` がこの数以上で `HostSuffix` を提案）。
///
/// blacklist の作成・昇格適用は P2 `policy-panel`（Android overlay パネル）の UI が
/// 駆動する（roadmap/22 §7.2）。P1（host）はこの純ロジックとデータモデルを提供し
/// ユニットテストで裏取りする（§7.1 の deliverable）が、production の呼び手は P2 で
/// 加わるため、それまで dead_code を許容する（`add_blacklist_url`/`promotion_suggestions`）。
#[allow(dead_code)]
const PROMOTE_THRESHOLD: usize = 3;

/// per-site の画像取得モード（§4 種別既定表の「画像」軸）。
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ImageMode {
    /// 現行既定: 未取得はプレースホルダ、タップ/許可で個別取得（roadmap/20）。
    #[default]
    Placeholder,
    /// この site は navigate 時に全画像を自動取得（ただし blacklist は除く）。
    /// 旧 `autofetch_sites` の「常に全取得」がここへ写像される（§4 移行）。
    Always,
}

/// blacklist の URL パターン（§4）。`Exact` 起点、閾値超で wildcard 昇格提案。
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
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
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct SitePolicy {
    #[serde(default)]
    pub image: ImageMode,
    #[serde(default)]
    pub blacklist: Vec<Pattern>,
}

impl SitePolicy {
    /// 既定と同一（記憶する意味が無い）か。掃除判定に使う。
    fn is_default(&self) -> bool {
        self.image == ImageMode::Placeholder && self.blacklist.is_empty()
    }
}

/// リソース・フィルタのポリシー store（host 近似キー → per-site）。
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct ResourcePolicy {
    #[serde(default)]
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
    #[allow(dead_code)]
    pub fn add_blacklist_url(&mut self, host: &str, url: &str) {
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
    #[allow(dead_code)]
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // JSON へ空 sites で落ちる（肥大化しない）
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(json, r#"{"sites":{}}"#);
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
    fn json_roundtrip() {
        let mut p = ResourcePolicy::default();
        p.toggle_image_always("ex.jp");
        p.add_blacklist_url("ex.jp", "https://ads.ex.jp/a.png");
        p.sites.get_mut("ex.jp").unwrap().blacklist.push(Pattern::PathPrefix {
            host: String::from("cdn.ex.jp"),
            prefix: String::from("/track"),
        });
        let json = serde_json::to_vec(&p).unwrap();
        let back: ResourcePolicy = serde_json::from_slice(&json).unwrap();
        assert!(back.is_always("ex.jp"));
        assert!(back.is_blacklisted("ex.jp", "https://ads.ex.jp/a.png"));
        assert!(back.is_blacklisted("ex.jp", "https://cdn.ex.jp/track/1.js"));
    }

    /// 前方互換: 未知フィールドを無視し、欠落フィールドは default で埋まる
    #[test]
    fn deserialize_tolerates_partial_json() {
        // sites だけ・SitePolicy は image 省略（default=Placeholder）
        let json = r#"{"sites":{"ex.jp":{"blacklist":[]}}}"#;
        let p: ResourcePolicy = serde_json::from_str(json).unwrap();
        assert_eq!(p.image_mode("ex.jp"), ImageMode::Placeholder);
        // 空オブジェクトも default
        let p2: ResourcePolicy = serde_json::from_str("{}").unwrap();
        assert!(!p2.is_always("ex.jp"));
    }
}
