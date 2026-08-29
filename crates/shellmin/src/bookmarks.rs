//! bookmarks — ブックマーク（URL＋タイトル）のモデルと直列化。
//!
//! 出自: `crates/shell-host/src/main.rs` の `Bookmark`／`add_bookmark`（closure `nav-shell`）。
//! closure `shell-state-core` で両 shell の共有物へ昇格した。
//!
//! **意味論は 1 箇所**: 「同じ URL は重複させずタイトルを更新する」「`about:` は記憶しない」は
//! ブックマークの定義そのもので、shell ごとに書くと片方だけ重複を許す実装になる。

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use storemin::{escape_field, unescape_field};

use crate::{v1_lines, FORMAT_V1};

/// 1 件のブックマーク。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
}

/// ブックマーク一覧（追加順＝表示順）。
#[derive(Clone, Default, Debug)]
pub struct Bookmarks {
    items: Vec<Bookmark>,
}

impl Bookmarks {
    /// 表示・直列化のための参照（追加順）。
    pub fn list(&self) -> &[Bookmark] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 追加する。**同一 URL があればタイトルを更新**（重複を作らない）。
    /// 記憶できない対象（空 URL・`about:` の内部ページ）は `false` を返して何もしない
    /// ——内部ページをブックマークしても再訪の意味が無く、一覧が自分自身で埋まる。
    pub fn add(&mut self, url: &str, title: &str) -> bool {
        if url.is_empty() || url.starts_with("about:") {
            return false;
        }
        if let Some(b) = self.items.iter_mut().find(|b| b.url == url) {
            b.title = title.to_string();
        } else {
            self.items.push(Bookmark {
                url: url.to_string(),
                title: title.to_string(),
            });
        }
        true
    }

    /// `idx` 番目を削除する。範囲外は no-op で `false`（stale なリンク・二重タップの安全側）。
    pub fn remove(&mut self, idx: usize) -> bool {
        if idx >= self.items.len() {
            return false;
        }
        self.items.remove(idx);
        true
    }

    /// `v1` ヘッダ＋`<url>\t<title>` 行（crate doc の書式）。
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = String::from(FORMAT_V1);
        out.push('\n');
        for b in &self.items {
            out.push_str(&format!(
                "{}\t{}\n",
                escape_field(&b.url),
                escape_field(&b.title)
            ));
        }
        out.into_bytes()
    }

    /// 復元。**壊れた行は skip して継続**（1 行の破損で全ブックマークを失わない）。
    pub fn deserialize(blob: &[u8]) -> Bookmarks {
        let mut out = Bookmarks::default();
        let Some(lines) = v1_lines(blob) else {
            return out;
        };
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let Some((u, t)) = line.split_once('\t') else {
                continue;
            };
            let (Some(url), Some(title)) = (unescape_field(u), unescape_field(t)) else {
                continue;
            };
            if url.is_empty() {
                continue;
            }
            out.items.push(Bookmark { url, title });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_dedups_by_url_and_updates_title() {
        let mut b = Bookmarks::default();
        assert!(b.add("https://ex.jp/", "旧題"));
        assert!(b.add("https://ex.jp/", "新題"));
        assert_eq!(b.len(), 1);
        assert_eq!(b.list()[0].title, "新題");
        assert!(b.add("https://other.jp/", "別"));
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn add_refuses_internal_and_empty() {
        let mut b = Bookmarks::default();
        assert!(!b.add("about:bookmarks", "ブックマーク"));
        assert!(!b.add("", "空"));
        assert!(b.is_empty());
    }

    #[test]
    fn remove_is_safe_out_of_range() {
        let mut b = Bookmarks::default();
        b.add("https://ex.jp/", "a");
        assert!(!b.remove(1), "範囲外は no-op");
        assert!(b.remove(0));
        assert!(b.is_empty());
        assert!(!b.remove(0), "空でも落ちない");
    }

    #[test]
    fn round_trip_preserves_order_and_separators() {
        let mut b = Bookmarks::default();
        b.add("https://ex.jp/a?x=1\ttab", "タブ\t入り\n改行");
        b.add("https://ex.jp/b", "二番目");
        let blob = b.serialize();
        assert_eq!(
            core::str::from_utf8(&blob).unwrap().lines().count(),
            3,
            "ヘッダ 1 行＋2 件（区切り文字が行を割らない）"
        );
        let back = Bookmarks::deserialize(&blob);
        assert_eq!(back.list(), b.list());
        assert_eq!(back.serialize(), blob, "再直列化で byte 一致");
    }

    #[test]
    fn deserialize_is_tolerant() {
        let blob = "v1\nno-tab-line\nhttps://ex.jp/\tよい\n%zz\tこわれ\n\t空URL\n";
        let back = Bookmarks::deserialize(blob.as_bytes());
        assert_eq!(back.len(), 1);
        assert_eq!(back.list()[0].url, "https://ex.jp/");
        // ヘッダ無しは空（起動不能にしない）
        assert!(Bookmarks::deserialize(b"").is_empty());
        assert!(Bookmarks::deserialize(b"v9\nx\ty\n").is_empty());
    }

    /// 空一覧でも **ヘッダ行は書く**——「キーが在る＝旧形式から移行済み」の証拠を残すため
    /// （空 blob を put するのが削除の作法＝implement/37 §1.3）。
    #[test]
    fn empty_serializes_to_header_only() {
        assert_eq!(Bookmarks::default().serialize(), b"v1\n".to_vec());
    }
}
