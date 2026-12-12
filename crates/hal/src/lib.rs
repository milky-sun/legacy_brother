//! HAL — エンジンと shell が借りる OS 機能の trait 境界。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md。
//! エンジンが借りるのは [`Net`] と [`FontProvider`]、
//! [`Storage`] と [`Clock`] の呼び手は shell。
//! 実装（hal-host / hal-android）は shell が起動時に注入する。

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// fetch の結果。最終 URL はリダイレクト後（相対リンク解決の基底）。
#[derive(Debug)]
pub struct Response {
    pub body: Vec<u8>,
    pub final_url: String,
    pub content_type: Option<String>,
    /// フォームの送信（POST）の結果か（最後の hop が POST）。shell は戻る・再読み込みで
    /// この結果を再送しない（architecture/02 §6.6）
    pub post_result: bool,
}

/// 1 つの要求（architecture/02 §6.6）。[`Net::fetch_request`] に渡す
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub url: &'a str,
    /// 要求を起こした文書の最終 URL（リンク・フォームの移動、文書の CSS・画像）。Net 実装は
    /// これを基準に Referer・Origin・Cookie の SameSite を決める。None＝文書の無い移動
    /// （アドレスバー・ブックマーク・戻る）
    pub initiator: Option<&'a str>,
    /// トップレベルの移動（文書の取得）か。CSS・画像は false
    pub top_level: bool,
    /// POST の body と Content-Type（`application/x-www-form-urlencoded`）。None なら GET
    pub post: Option<(&'a [u8], &'a str)>,
    /// 直前の hop の URL（`<meta http-equiv=refresh>` のように、文書が起こした自動の移動の元）。
    /// Some なら最初の hop も redirect の hop として egress の分類（同意・tracking の除去・
    /// cross-site の Cookie の抑止）に掛ける（architecture/02 §6.3。新しい取得の hop 0 として
    /// 素通りさせない＝2026-12-12 の T-37 のレビュー Major-1）
    pub redirected_from: Option<&'a str>,
}

/// 通信エラー。種別を区別する（architecture/02 §trait 契約）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    Dns,
    Connect,
    Tls,
    Timeout,
    Io,
    UnsupportedScheme,
    /// egress gate が redirect 追従を停止した（architecture/02 §6.3）。Copy・payload 無しの
    /// シグナル——gate 対象の送出記述子は Net 実装の inherent getter で回収する
    /// （`take_pending_request`）。engine は opaque wrap ゆえロジック無改変。
    EgressBlocked,
}

/// ページ・外部 CSS の取得。呼び手はエンジン。
pub trait Net {
    fn fetch(&self, url: &str) -> Result<Response, NetError>;

    /// 参照元を添えた取得（Referer・architecture/02 §6.6）。`referrer` は要求を起こした文書の最終 URL
    /// （リンク・フォームの移動、文書の CSS・画像）。何をどこへ送るかは Net 実装の規則が決める。
    /// 既定は参照元を捨てて `fetch` する＝**送らない**（実装が対応しなくても少なく送る側に倒れる）
    fn fetch_from(&self, url: &str, referrer: Option<&str>) -> Result<Response, NetError> {
        let _ = referrer;
        self.fetch(url)
    }

    /// 要求を送る（POST・Origin・SameSite を含む。architecture/02 §6.6）。既定の実装は GET を
    /// `fetch_from` に渡し、**POST は送らない**（`NetError::Io`）＝対応していない Net 実装は
    /// フォームの送信もサブリソースの区別もしない側に倒れる（`HostNet`・`AndroidNet` が上書き）
    fn fetch_request(&self, req: &Request<'_>) -> Result<Response, NetError> {
        if req.post.is_some() {
            return Err(NetError::Io);
        }
        self.fetch_from(req.url, req.initiator)
    }
}

/// key-value 永続化（ブックマーク・履歴・Cookie/キャッシュ）。
/// 呼び手は shell と Net 実装（HTTP 状態層——architecture/02 §5）。
pub trait Storage {
    fn get(&self, key: &str) -> Option<Vec<u8>>;
    fn put(&mut self, key: &str, value: &[u8]);
    /// キーごと削除（キャッシュ eviction に必須）。無いキーは何もしない
    fn remove(&mut self, key: &str);
}

/// 現在時刻（履歴タイムスタンプ）。呼び手は shell。
pub trait Clock {
    fn unix_millis(&self) -> u64;
}

/// フォントバイト列（TTF/OTF）の供給。CJK グリフを含むことが契約。
/// 呼び手はエンジン。
pub trait FontProvider {
    fn sans_font(&self) -> &[u8];
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn response_holds_fields() {
        let r = Response {
            body: b"<html>".to_vec(),
            final_url: "https://example.com/".to_string(),
            content_type: Some("text/html".to_string()),
            post_result: false,
        };
        assert_eq!(r.body.len(), 6);
        assert_eq!(r.final_url, "https://example.com/");
    }

    #[test]
    fn net_error_is_distinguishable() {
        assert_ne!(NetError::Dns, NetError::Tls);
    }
}
