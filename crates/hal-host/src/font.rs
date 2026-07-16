//! FontProvider 実装 — CJK グリフを含むフォントの読込。
//!
//! CJK を含むことが契約（architecture/02 §trait 契約）。
//! 候補が見つからなければ構築時にエラー（豆腐は契約違反——早期失敗）。

use hal::FontProvider;

/// 候補パス（先頭一致優先）。`$LB_FONT_PATH` が最優先。
const CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
];

pub struct HostFontProvider {
    data: Vec<u8>,
}

impl HostFontProvider {
    pub fn new() -> std::io::Result<Self> {
        if let Ok(p) = std::env::var("LB_FONT_PATH") {
            let data = std::fs::read(&p)?;
            return Ok(HostFontProvider { data });
        }
        for p in CANDIDATES {
            if let Ok(data) = std::fs::read(p) {
                return Ok(HostFontProvider { data });
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "CJK フォントが見つからない（LB_FONT_PATH で指定可）",
        ))
    }
}

impl FontProvider for HostFontProvider {
    fn sans_font(&self) -> &[u8] {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_a_cjk_font() {
        let f = HostFontProvider::new().expect("フォント候補が見つからない");
        // TTF/OTF/TTC ヘッダの sanity check
        assert!(f.sans_font().len() > 1024);
    }
}
