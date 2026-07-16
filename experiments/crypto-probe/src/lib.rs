//! 暗号 provider の armv7/API19 クロスビルド実証（P3）。
//! ring / aws-lc-rs を feature で切り替え、コンパイル・リンクが通るかだけを測る。
//! （std 依存の有無も同時に判明する——ビルドが std を要求すれば失敗として現れる）

#[cfg(feature = "probe-ring")]
pub fn digest_probe(data: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

#[cfg(feature = "probe-aws-lc")]
pub fn digest_probe(data: &[u8]) -> [u8; 32] {
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}
