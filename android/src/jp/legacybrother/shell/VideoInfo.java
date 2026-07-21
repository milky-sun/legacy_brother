package jp.legacybrother.shell;

/**
 * エンジンの {@code Frame.videos}（動画オーバーレイ矩形）1 件を Java へ運ぶ immutable 値。
 *
 * <p>矩形は<b>ページ座標・物理 px</b>（{@code framePixels}/{@code hitLink} と同じ正準）。
 * shell（{@code VideoOverlayManager}）がこの矩形にネイティブ動画サーフェスを重ね、スクロールに
 * 追従させる（エンジンは復号しない——roadmap/03 §2「動画サーフェスは shell 層責務」）。
 * JNI getter（{@link NativeEngine#frameVideoRect}/{@code Src}/{@code Poster}）の pull 結果を束ねる。
 */
final class VideoInfo {
    /** ページ座標・物理 px の矩形。 */
    final int pageX, pageY, pageW, pageH;
    /** 再生元 src（絶対 URL）。src 解決可能な video のみ載るため非 null。 */
    final String src;
    /** 静止画 poster（絶対 URL）。無ければ null。 */
    final String poster;

    VideoInfo(int pageX, int pageY, int pageW, int pageH, String src, String poster) {
        this.pageX = pageX;
        this.pageY = pageY;
        this.pageW = pageW;
        this.pageH = pageH;
        this.src = src;
        this.poster = poster;
    }
}
