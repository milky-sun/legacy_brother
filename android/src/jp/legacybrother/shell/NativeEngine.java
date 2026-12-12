package jp.legacybrother.shell;

import java.nio.ByteBuffer;

/**
 * hal-android（liblegacy_brother.so）への JNI 面。
 *
 * <p>全 native メソッドは <b>static</b>（Rust 側は {@code Java_..._<method>(env, jclass, ...)} の
 * 静的解決・RegisterNatives 不使用）。Session は Send/Sync でないため、これらは
 * {@link EngineThread} の単一 HandlerThread からのみ呼ぶ契約（roadmap/02 §スレッド契約）。
 * 契約を機械的に守るため本クラスは package-private とし、呼び手を EngineThread に限定する。
 *
 * <p>文字列は方向を問わず生 UTF-8 の {@code byte[]}（Modified UTF-8 の落とし穴回避・roadmap/02:144）。
 * エラーコード表: 0=成功／-1 Dns／-2 Connect／-3 Tls／-4 Timeout／-5 Io／-6 UnsupportedScheme／
 * -7 UnsupportedContent／-8 InvalidUrl／-9 内部状態エラー（paintBand は加えて -10 非 direct／-11 容量不足）。
 */
final class NativeEngine {
    static {
        System.loadLibrary("legacy_brother");
    }

    private NativeEngine() {}

    /**
     * フォント TTF と <b>永続先ディレクトリ</b>（{@code getFilesDir()} の絶対パス・UTF-8）を渡して
     * Session を確保。失敗はハンドル 0。native 側は {@code <filesDir>/state} を掘り、
     * Cookie・HTTP キャッシュ・per-site ポリシーの永続先にする（architecture/02 §5.7）。
     */
    static native long create(byte[] fontTtf, byte[] filesDirUtf8);

    /** load＋render。戻り＝エラーコード（0=成功）。エラーでも Frame は有効（エラーページ）。 */
    static native int navigate(long h, byte[] urlUtf8, int cssWidth, float scale);
    /** アドレスバーに打った文字 → 移動する URL（URL なら scheme を補い、それ以外は検索）。空なら null。純関数。 */
    static native byte[] typedUrlUtf8(byte[] inputUtf8);

    /** navigate と同じだが <b>HTTP キャッシュを強制検証</b>する（リロード・architecture/02 §5.6）。 */
    static native int reload(long h, byte[] urlUtf8, int cssWidth, float scale);

    /**
     * navigate と同じだが <b>閲覧履歴に記録しない</b>（BACK／egress cancel 後の復帰＝
     * 新しい訪問ではない。host shell の back()/forward() と同じ意味論・implement/37 §2.2）。
     */
    /**
     * ページの中のリンク・フォームからの移動。fromDoc＝タップしたときの {@link #docSerial}
     * （その文書が今も表示中なら参照元にする＝Referer・architecture/02 §6.6）。
     */
    static native int navigateFromPage(long h, byte[] urlUtf8, int fromDoc, int cssWidth, float scale);
    /** フォームの POST を送る（FORM_POST の後）。body は native の中だけにある。 */
    static native int navigatePost(long h, int fromDoc, int cssWidth, float scale);
    /** 送らなかった POST（body）を捨てる。 */
    static native void dropPendingPost(long h);
    /** 表示中の文書がフォームの送信（POST）の結果か（戻るの履歴の 1 件ごとに持つ）。 */
    static native boolean isPostResult(long h);
    /** POST の結果へ戻る・再読み込みするときの知らせ（取り直さない）。 */
    static native int showPostNotice(long h, byte[] urlUtf8, int cssWidth, float scale);

    /** 表示中の文書の通し番号（タップの時点で控え、リンク・部品の操作と組にして返す。無しは 0）。 */
    static native int docSerial(long h);

    static native int navigateRestore(long h, byte[] urlUtf8, int cssWidth, float scale);

    /** 再フェッチせず再レイアウト（回転・幅変更）。Document 未保持は -9。 */
    static native int rerender(long h, int cssWidth, float scale);

    /** 現在ページの幅（物理 px）。 */
    static native int frameWidth(long h);

    /** 現在ページの高さ（物理 px・全ページ。画素は帯だけ＝paintBand）。 */
    static native int frameHeight(long h);

    /** レイアウトの高さの上限で切り詰めたか。 */
    static native boolean frameTruncated(long h);

    /** 見える範囲の高さ viewH に対する帯の高さ（scroll に依らない・architecture/01 §6）。ページ無しは 0。 */
    static native int bandHeight(long h, int viewH);

    /** 帯 (y0, bandH) が見える範囲 [scroll, scroll+viewH) のうちページの中の部分を覆うか。 */
    static native boolean bandCovers(long h, int y0, int bandH, int scroll, int viewH);

    /**
     * 見える範囲のまわりの帯を direct ByteBuffer へ直接描き、帯の上端のページ座標を返す。
     * 書くのは先頭の frameWidth×bandHeight(viewH)×4 バイト。-10 非 direct／-11 容量不足／-9 内部。
     */
    static native int paintBand(long h, int scroll, int viewH, ByteBuffer dst);

    /** ページ座標のヒットテスト。href(UTF-8) or null。 */
    static native byte[] hitLink(long h, int pageX, int pageY);

    /** 未取得画像プレースホルダのヒットテスト。対象 img の DOM ノード index。無し/無効は -1。 */
    static native int hitImage(long h, int pageX, int pageY);

    /** 同一ページアンカー（#foo）のヒットテスト。目標スクロール Y（physical px・非負）。無し/無効は -1。 */
    static native int hitAnchor(long h, int pageX, int pageY);

    /** フォーム部品のヒットテスト（architecture/01 §4 forms-get）。部品の node・無しは -1。 */
    static native int hitControl(long h, int pageX, int pageY);

    /** フォーム部品を押した。戻りは FORM_*（下）か負のエラーコード。 */
    static native int activateControl(long h, int fromDoc, int node, int cssWidth, float scale);

    /** 文字入力の値を変え、submit なら送る URL を用意する。戻りは FORM_* か負のエラーコード。 */
    static native int setControlValue(long h, int fromDoc, int node, byte[] valueUtf8, boolean submit,
            int cssWidth, float scale);

    /** フォームの結果の文字（入力の初期値か送信の URL・UTF-8）。 */
    static native byte[] controlPayloadUtf8(long h);

    /** activateControl・setControlValue の戻り（hal-android session.rs の FORM_* と同じ値）。 */
    static final int FORM_NONE = 0;
    static final int FORM_CHANGED = 1;
    static final int FORM_EDIT = 2;
    static final int FORM_EDIT_PASSWORD = 3;
    static final int FORM_NAVIGATE = 4;
    static final int FORM_UNSUPPORTED = 5;
    /** POST の送信: navigatePost で送る（controlPayloadUtf8 は宛先の URL）。 */
    static final int FORM_POST = 6;

    /** node の未取得画像を取得して再フェッチせず再 render。戻り＝エラーコード（0=成功）。 */
    static native int loadImage(long h, int node, int cssWidth, float scale);

    /** 現在 Frame の動画オーバーレイ矩形の数（無効/Frame 無し=0）。 */
    static native int frameVideoCount(long h);

    /** index の動画矩形＝[x,y,w,h]（ページ座標・物理 px）。範囲外/無効は null。 */
    static native int[] frameVideoRect(long h, int index);

    /** index の再生元 src（絶対 URL・UTF-8）。範囲外/無効は null。 */
    static native byte[] frameVideoSrc(long h, int index);

    /** index の poster（絶対 URL・UTF-8）。poster 無し/範囲外/無効は null。 */
    static native byte[] frameVideoPoster(long h, int index);

    /** 現在 doc の画像候補 manifest の件数（roadmap/22・loading-panel）。navigate 前/無効=0。 */
    static native int imageManifestCount(long h);

    /** index の候補ノード（loadImages/loadImage に渡す dom index）。範囲外/無効は -1。 */
    static native int imageManifestNode(long h, int index);

    /** index の候補 URL（絶対・UTF-8・表示用）。範囲外/無効は null。 */
    static native byte[] imageManifestUrl(long h, int index);

    /** nodes を一括取得して 1 回だけ再 render。戻り＝エラーコード（0=成功）。null/空は再 render のみ。 */
    static native int loadImages(long h, int[] nodes, int cssWidth, float scale);

    /**
     * 表示中ページの site が「常に画像取得」か（1=ON／0=OFF／-1=site を持たない）。
     * パネルのボタン表示用。**判定は Rust 側（shellmin）**で、Java はポリシーを持たない。
     */
    static native int imageAlwaysState(long h);

    /**
     * 表示中ページの site の「常に画像取得」をトグルして永続し、ON なら即取得＋再 render。
     * 戻り＝トグル後の状態（1/0）か負のエラーコード（implement/37 §2.5）。
     */
    static native int toggleImageAlways(long h, int cssWidth, float scale);

    static native byte[] currentTitleUtf8(long h);

    static native byte[] currentUrlUtf8(long h);

    static native void destroy(long h);
}
