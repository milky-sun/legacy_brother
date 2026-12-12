package jp.legacybrother.shell;

import android.app.Application;
import android.util.Log;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;

/**
 * Application スコープのシングルトン。engine thread と Session・戻るスタックを保持し、
 * Activity 再生成（回転）を跨いで生存させる（roadmap/02 §ライフサイクル）。
 */
public final class BrowserApp extends Application {
    private static final String TAG = "legacy_brother";

    /** システムフォント候補（CJK フォールバック優先・roadmap/02 §Storage/FontProvider）。 */
    private static final String[] FONT_CANDIDATES = {
        "/system/fonts/DroidSansJapanese.ttf",   // 日本語字形（一部機種のみ）
        "/system/fonts/NotoSansCJK-Regular.ttc", // Noto CJK（新しめの機種）
        "/system/fonts/DroidSansFallback.ttf",   // Han 統合フォールバック（広く存在）
        "/system/fonts/DroidSans.ttf",           // 最低限（CJK 欠く可能性）
    };

    private EngineThread engine;

    // 戻るスタック（roadmap/02:206-211）: 新規ナビゲーション直前に「遷移前の現在 URL」を push、
    // BACK は pop した URL へ push しない navigate で戻る（off-by-one 回避）。
    // 1 件ごとにフォームの送信（POST）の結果かを持つ（戻るで取り直さず知らせを出すため。URL で
    // 覚えると同じ URL の GET のページまで戻れなくなる＝forms-post レビュー M-2）。
    private final ArrayDeque<BackEntry> backStack = new ArrayDeque<>();
    private String currentUrl;
    private boolean currentPost;

    /** 戻る先 1 件（URL と、POST の結果か）。 */
    static final class BackEntry {
        final String url;
        final boolean post;

        BackEntry(String url, boolean post) {
            this.url = url;
            this.post = post;
        }
    }

    // ---- egress 同意（closure `egress-consent-android`・implement/35 §1.5）----
    // ⚠️ これらは **Application scope** に置く。Activity フィールドにすると、ナビ発行〜着地の間の
    // 回転（Activity 再生成）で値が失われ、履歴 push が落ちたり scroll 退避が壊れる。

    /** 発行済みナビゲーションが「着地したら履歴に積む」ものか（着地してから積む＝幽霊エントリ防止）。 */
    private boolean pendingPush;

    /** 同意ページ表示中か（native の CODE_EGRESS_BLOCKED から導出＝独立した状態は持たない）。 */
    private boolean egressShown;

    /** gate 直前のスクロール位置（「やめる」で復元する）。 */
    private int savedScrollY;

    /** cancel の再取得が着地したら退避スクロールを復元する（1 回だけ）。 */
    private boolean restoreScroll;

    /**
     * gate で中断中のナビの push 性（着地したら積むはずだった値）。
     * <p><b>読むのは決定リンクを踏むときだけ</b>——同意ページのリンクは「中断中のナビの再開」なので、
     * その push 性を{@link #pendingPush}へ引き継がせる（{@code BrowserActivity.onLink}）。
     * こうすると着地側は常に「このナビ自身の push 性」だけを見ればよく、
     * 同意ページから決定リンク以外（≡ パネル・アドレスバー）で離脱したときに
     * 中断中のナビの push 性が誤適用されない（implement/36 §1.7）。
     */
    private boolean gatePush;

    void setPendingPush(boolean v) {
        pendingPush = v;
    }

    /** 消費（1 回だけ有効）。 */
    boolean takePendingPush() {
        boolean v = pendingPush;
        pendingPush = false;
        return v;
    }

    boolean isEgressShown() {
        return egressShown;
    }

    void setEgressShown(boolean v) {
        egressShown = v;
    }

    int savedScrollY() {
        return savedScrollY;
    }

    void setSavedScrollY(int y) {
        savedScrollY = y;
    }

    boolean isRestoreScroll() {
        return restoreScroll;
    }

    void setRestoreScroll(boolean v) {
        restoreScroll = v;
    }

    boolean isGatePush() {
        return gatePush;
    }

    void setGatePush(boolean v) {
        gatePush = v;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        engine = new EngineThread();
        byte[] font = loadSystemFont();
        // 永続先＝アプリ内部ストレージ（native が <filesDir>/state を掘る・architecture/02 §5.7）。
        byte[] filesDir = getFilesDir().getAbsolutePath().getBytes(StandardCharsets.UTF_8);
        Log.i(TAG, "onCreate: font bytes=" + font.length + " filesDir=" + getFilesDir());
        engine.createSession(font, filesDir);
    }

    EngineThread engine() {
        return engine;
    }

    // ---- 戻るスタック ----

    /** 新規ナビゲーション（リンク/Go）の直前に呼ぶ。現在 URL を戻る先として積む。 */
    void pushForNavigation() {
        if (currentUrl != null && !currentUrl.isEmpty()) {
            backStack.push(new BackEntry(currentUrl, currentPost));
        }
    }

    boolean canGoBack() {
        return !backStack.isEmpty();
    }

    /** BACK 用: 戻る先 URL を取り出す（無ければ null）。呼び手は push しない navigate をする。 */
    BackEntry popBack() {
        return backStack.isEmpty() ? null : backStack.pop();
    }

    /** post＝その文書がフォームの送信（POST）の結果か。 */
    void setCurrentUrl(String url, boolean post) {
        currentUrl = url;
        currentPost = post;
    }

    /** 現在の文書がフォームの送信（POST）の結果か（再読み込み・復帰で取り直さない）。 */
    boolean currentPost() {
        return currentPost;
    }

    String currentUrl() {
        return currentUrl;
    }

    // ---- フォント読込 ----

    private byte[] loadSystemFont() {
        for (String path : FONT_CANDIDATES) {
            File f = new File(path);
            if (f.exists()) {
                try {
                    byte[] data = readAll(f);
                    Log.i(TAG, "font: " + path + " (" + data.length + " bytes)");
                    return data;
                } catch (IOException e) {
                    Log.e(TAG, "font read failed: " + path, e);
                }
            }
        }
        Log.e(TAG, "no system font found");
        return new byte[0]; // create はハンドル 0 を返す（Activity がエラー表示）
    }

    private static byte[] readAll(File f) throws IOException {
        try (InputStream in = new FileInputStream(f)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream((int) f.length());
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        }
    }
}
