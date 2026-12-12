//! shellmin — shell が持つ**永続状態のモデル**（ブックマーク・閲覧履歴・per-site
//! リソースポリシー）と、その直列化・適用。
//!
//! 設計正典: docs/implement/37_shell_state_android_plan.md §1。
//!
//! **なぜ crate として切るか**: これらは host（shell-host）と Android（hal-android）の
//! **両 shell が同じ意味で持つ**状態で、engine のパイプラインにも net の状態層にも属さない。
//! 片方の shell（特に Java）へ再実装すると、判定・掃除・昇格の述語が drift し
//! 「片方だけ直る」バグ族（DEVELOPMENT §4.1）に落ちる。
//!
//! - `pagemin` は内部ページ（HTML と決定リンク）の crate＝モデルの家ではない。
//! - `fetchmin` は **net の状態層**（Cookie/キャッシュ/egress）。リソースポリシーは fetchmin 非依存。
//! - `storemin` は **byte とファイル名の正しさ**（値の意味を知らないのが取り柄）。
//!
//! `#![no_std]`＋alloc。依存＝`urlmin`（site キー抽出）・`storemin`（フィールド escape）・
//! `engine`＋`hal`（ポリシーの**適用**＝どの画像を取るか）。
//!
//! ## 直列化（implement/37 §1.2）
//! 行指向テキスト＋`v1` ヘッダ＋**寛容回復**（壊れた行・未知の種別は skip して継続）。
//! フィールド区切りは `\t`・レコード区切りは `\n`・値は [`storemin::escape_field`] で
//! TAB/CR/LF/`%` を `%XX` 化する（`fetchmin` の cookie jar と同一実装＝壊れ方を 1 つに保つ）。
//! **既定値の行は書かない**（store 肥大化防止・`Jar::serialize_policies` が Allow を落とすのと同型）。
//!
//! ## 削除の作法（implement/37 §1.3）
//! 「全消去」は `Storage::remove` でなく **空の `v1` blob を put** する。キーの存在が
//! 「旧形式からの移行済み」の証拠なので、消すと旧 JSON から復活し得る。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod address;
pub mod band;
pub mod bookmarks;
pub mod form;
pub mod history;
pub mod persist;
pub mod resource;

pub use band::{band_around, band_covers, BAND_SCREENS};
pub use bookmarks::{Bookmark, Bookmarks};
pub use form::{commit_text, press_control, FormStep};
pub use history::{HistoryLog, HistoryRecord, HISTORY_CAP};
pub use persist::{load, save, update, Persisted};
pub use resource::{
    apply_image_policy, load_all_explicit, load_images_explicit, ImageMode, Pattern, ResourcePolicy,
};

use alloc::string::String;

/// 直列化フォーマットのバージョン行（全キー共通）。
pub(crate) const FORMAT_V1: &str = "v1";

/// 永続キー（`hal::Storage`）。**綴りは書式と同じ場所に置く**——キーが shell ごとに
/// 違うと、同じモデルなのに読めない store ができる（`storemin` のキー字種契約に適合）。
/// 旧 JSON キー（`bookmarks`/`history`/`resource_policy`/`autofetch_sites`）からの移行は
/// host shell の `legacy_state`（Android は旧キーを持ったことが無い）。
pub const BOOKMARKS_KEY: &str = "bookmarks_v1";
pub const HISTORY_KEY: &str = "history_v1";
pub const RESOURCE_POLICY_KEY: &str = "resource_policy_v1";

/// URL から per-site の操作キー（host 近似）を得る。`about:`・host 空（`file://`）・
/// parse 不能は `None`（記憶対象外）。
///
/// **cookie/egress の enforce キー（request host）と現時点で同一の近似**を採る——
/// UI の表示キーと enforce キーが同一キー空間でないと silently ineffective になる
/// （architecture/02 §6.2 の設計 Major-1）。
///
/// ⚠️ ただし**「仕様として同一」ではない**: auto-fetch は安全性でなく**利便性**の選択ゆえ
/// host 近似で足りる（`resource` モジュール冒頭）が、cookie/egress は安全性の選択で
/// 登録ドメイン厳密性（PSL）が課題として残っている（architecture/02 §6.3）。
/// **PSL を採るときは呼び出し点ごとに再判断する**（片方の厳密化がもう片方を黙って変えない）。
pub fn site_key(url: &str) -> Option<String> {
    let u = urlmin::Url::parse(url)?;
    if u.host.is_empty() {
        return None;
    }
    Some(u.host)
}

/// 直列化 blob の先頭 `v1` 行を検証し、残りの行を返す（不一致・非 UTF-8 は `None`）。
pub(crate) fn v1_lines(blob: &[u8]) -> Option<alloc::vec::Vec<&str>> {
    let text = core::str::from_utf8(blob).ok()?;
    let mut lines = text.lines();
    if lines.next() != Some(FORMAT_V1) {
        return None;
    }
    Some(lines.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn site_key_extracts_host_and_skips_internal() {
        assert_eq!(site_key("https://ex.jp/a"), Some("ex.jp".to_string()));
        assert_eq!(site_key("http://ex.jp:8080/"), Some("ex.jp".to_string()));
        // urlmin が host を小文字化する（出自＝shell-host::site_key_extracts_host_only）
        assert_eq!(
            site_key("http://Sub.Example.COM:8080/"),
            Some("sub.example.com".to_string())
        );
        assert_eq!(site_key("about:home"), None);
        assert_eq!(site_key("file:///tmp/a.html"), None);
        assert_eq!(site_key("ぐちゃぐちゃ"), None);
    }

    #[test]
    fn v1_lines_requires_header() {
        assert_eq!(v1_lines(b"v1\na\nb"), Some(alloc::vec!["a", "b"]));
        assert_eq!(v1_lines(b"v1\n"), Some(alloc::vec![]));
        assert_eq!(v1_lines(b""), None, "空 blob はヘッダ無し扱い");
        assert_eq!(v1_lines(b"v2\nx"), None, "未知バージョンは読まない");
        assert_eq!(v1_lines(&[0xff, 0xfe]), None, "非 UTF-8");
    }
}
