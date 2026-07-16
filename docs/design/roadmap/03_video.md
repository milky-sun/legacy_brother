# 動画 — プラットフォームサーフェス合成 [2026-7-16-video-overlay]

> 状態: 設0 調査済 · 最終更新: 2026-07-16 · SoT: このdoc
> **昇格予約**: 設計確定で [`architecture/02 §trait 契約`](../architecture/02_hal_contract.md)（VideoSurface 行の追加）と [`architecture/01 §描画`](../architecture/01_engine_pipeline.md)（video 矩形の合成）へ吸収し、本 doc を撤去。

## 方針（調査済の骨子） [2026-7-16-video-overlay]

🔗依存: hal-boundary（VideoSurface スロット）; render-pipeline（ディスプレイリストに video 矩形）

- **エンジンは動画を復号しない**。`<video>` はレイアウト上「プラットフォームの動画サーフェスを重ねる矩形」として扱い、エンジンは矩形の位置・サイズだけを出力する。
- 再生の実体はプラットフォーム: Android=`MediaPlayer`+Surface、ホスト=後日選定。
- ディスプレイリストを描画の中間表現に挟んである（[`architecture/01 §描画`](../architecture/01_engine_pipeline.md)）のはこの合成への進化点を確保するため。

## 未設計 [2026-7-16-video-overlay]

- スクロールと動画矩形の追従（サーフェス位置の同期）。
- HAL `VideoSurface` trait の具体契約（生成・破棄・再生制御）。
- ホスト側の再生実体の選定。
