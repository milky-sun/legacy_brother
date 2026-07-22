package jp.legacybrother.shell;

/**
 * エンジンの画像候補 manifest（{@code Engine::image_manifest}）1 件を Java へ運ぶ immutable 値
 * （roadmap/22 §3・loading-panel）。
 *
 * <p>エンジンは fetch せず DOM の全 img/video(poster) を絶対 URL で列挙する（取得実行は
 * shell 主導——§1.2② 細粒度制御）。{@code node} は dom arena index で、取得時に
 * {@link NativeEngine#loadImage}/{@link NativeEngine#loadImages} へ渡す。JNI getter
 * （{@link NativeEngine#imageManifestNode}/{@code Url}）の pull 結果を束ねる。
 */
final class ImageCandidate {
    /** 対象ノードの dom arena index（loadImage/loadImages に渡す）。 */
    final int node;
    /** doc.final_url を基底に解決済みの絶対 URL（表示用）。非 null。 */
    final String url;

    ImageCandidate(int node, String url) {
        this.node = node;
        this.url = url;
    }
}
