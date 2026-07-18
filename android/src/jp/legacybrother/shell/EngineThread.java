package jp.legacybrother.shell;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.util.Log;
import android.view.SurfaceHolder;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CountDownLatch;

/**
 * エンジン専用の単一スレッド。{@link NativeEngine}（Session）への<b>唯一の</b>呼び手で、
 * これにより Rust 側の「単一 engine thread」契約を機械的に守る（roadmap/02 §スレッド契約）。
 *
 * <p>描画経路（roadmap/02 §描画経路）: engine thread 上で navigate/rerender → framePixels で
 * フルページ Bitmap(ARGB_8888) を更新 → SurfaceHolder.lockCanvas → drawBitmap(0,-scrollY) → unlock。
 * スクロールは scrollY 変更＋再 blit のみ（再レイアウトしない）。Bitmap/ByteBuffer は寸法不変なら使い回す。
 *
 * <p>ライフサイクル: Application スコープのシングルトンが保持し、Activity 再生成（回転）で破棄されない。
 */
final class EngineThread {
    private static final String TAG = "legacy_brother";
    private static final int MAX_PAGE_HEIGHT_PX = 8192; // paint の描画高さ上限（Frame はこれ以下）

    /** UI へ状態を返すリスナ（メインスレッドで呼ぶ）。 */
    interface Listener {
        /** navigate/rerender 完了。code=エラーコード（0=成功・負でもエラーページ表示済み）。 */
        void onNavigated(String url, String title, int code, boolean truncated, int contentHeight);
        /** hitLink の結果（href、ヒット無しは null）。 */
        void onLink(String href);
    }

    private final HandlerThread thread;
    private final Handler engineHandler;
    private final Handler mainHandler;
    private volatile Listener listener;

    // 以下は engine thread 上でのみ触る（holder のクリアは runSync 経由）。
    private long handle;
    private Bitmap bitmap;
    private ByteBuffer buffer;
    private int bmpW, bmpH;
    private SurfaceHolder holder;
    private int scrollY;

    EngineThread() {
        thread = new HandlerThread("legacy_brother-engine");
        thread.start();
        engineHandler = new Handler(thread.getLooper());
        mainHandler = new Handler(Looper.getMainLooper());
    }

    void setListener(Listener l) {
        this.listener = l;
    }

    boolean isReady() {
        return handle != 0;
    }

    /** フォント TTF を渡して Session を確保（engine thread 上で一度だけ）。 */
    void createSession(final byte[] fontTtf) {
        engineHandler.post(() -> {
            if (handle == 0) {
                handle = NativeEngine.create(fontTtf);
                Log.i(TAG, "createSession handle=" + handle);
            }
        });
    }

    /** Surface を engine thread へ結び付ける（surfaceCreated/Changed）。 */
    void attachSurface(final SurfaceHolder h) {
        engineHandler.post(() -> holder = h);
    }

    /**
     * Surface を切り離す（surfaceDestroyed）。in-flight の blit を待ってから戻る（握手）。
     * これ以後 lockCanvas を呼ばないことを保証する。
     */
    void detachSurface() {
        runSync(() -> holder = null);
    }

    /** load＋render（失敗でもエラーページを描画）。完了後に blit＋onNavigated を通知。 */
    void navigate(final String url, final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                return;
            }
            byte[] u = url.getBytes(StandardCharsets.UTF_8);
            int code = NativeEngine.navigate(handle, u, cssWidth, scale);
            if (code < 0) {
                Log.e(TAG, "navigate code=" + code + " url=" + url);
            }
            scrollY = 0;
            refreshBitmap();
            blit();
            notifyNavigated(code);
        });
    }

    /** 再フェッチせず再レイアウト（回転・幅変更）。 */
    void rerender(final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                return;
            }
            int code = NativeEngine.rerender(handle, cssWidth, scale);
            refreshBitmap();
            clampScroll();
            blit();
            notifyNavigated(code);
        });
    }

    /** スクロール量を加算して再 blit（再レイアウトしない）。scrollY の唯一の所有者は engine thread。 */
    void scrollBy(final int dy) {
        engineHandler.post(() -> {
            scrollY += dy;
            clampScroll();
            blit();
        });
    }

    /**
     * ヒットテスト。引数は SurfaceView 相対の view 座標で、engine 側で scrollY を足して
     * ページ座標に直す（scrollY を UI と二重管理しないため）。結果を onLink で通知。
     */
    void hitLink(final int viewX, final int viewY) {
        engineHandler.post(() -> {
            if (handle == 0) {
                return;
            }
            int pageX = viewX;
            int pageY = viewY + scrollY;
            byte[] href = NativeEngine.hitLink(handle, pageX, pageY);
            final String s = (href == null) ? null : new String(href, StandardCharsets.UTF_8);
            final Listener l = listener;
            if (l != null) {
                mainHandler.post(() -> l.onLink(s));
            }
        });
    }

    /** プロセス終了時（通常はプロセス回収に任せるが、明示解放したい時用）。 */
    void shutdown() {
        engineHandler.post(() -> {
            if (handle != 0) {
                NativeEngine.destroy(handle);
                handle = 0;
            }
        });
    }

    // ---- engine thread 内部 ----

    /** 現在 Frame の寸法に合わせて Bitmap/ByteBuffer を（必要なら）確保し直し、ピクセルを流し込む。 */
    private void refreshBitmap() {
        int w = NativeEngine.frameWidth(handle);
        int h = NativeEngine.frameHeight(handle);
        if (w <= 0 || h <= 0) {
            return;
        }
        if (bitmap == null || bmpW != w || bmpH != h) {
            bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
            bitmap.setHasAlpha(false); // engine 出力は不透明（A=0xFF）が契約
            buffer = ByteBuffer.allocateDirect(w * h * 4);
            bmpW = w;
            bmpH = h;
        }
        buffer.rewind();
        int copied = NativeEngine.framePixels(handle, buffer);
        if (copied < 0) {
            Log.e(TAG, "framePixels code=" + copied);
            return;
        }
        buffer.rewind();
        bitmap.copyPixelsFromBuffer(buffer);
    }

    /** フルページ Bitmap を scrollY オフセットで Surface へ blit（lockCanvas の null を必ずガード）。 */
    private void blit() {
        SurfaceHolder h = holder;
        if (h == null || bitmap == null) {
            return;
        }
        Canvas c = h.lockCanvas();
        if (c == null) {
            return; // surface 破棄中など
        }
        try {
            c.drawColor(Color.WHITE);
            c.drawBitmap(bitmap, 0f, -scrollY, null);
        } finally {
            h.unlockCanvasAndPost(c);
        }
    }

    private void clampScroll() {
        int max = Math.max(0, bmpH - viewHeight());
        if (scrollY < 0) {
            scrollY = 0;
        } else if (scrollY > max) {
            scrollY = max;
        }
    }

    private int viewHeight() {
        SurfaceHolder h = holder;
        if (h == null) {
            return bmpH;
        }
        return h.getSurfaceFrame().height();
    }

    private void notifyNavigated(final int code) {
        final Listener l = listener;
        if (l == null) {
            return;
        }
        final boolean truncated = NativeEngine.frameTruncated(handle);
        final int contentHeight = bmpH;
        byte[] title = NativeEngine.currentTitleUtf8(handle);
        byte[] url = NativeEngine.currentUrlUtf8(handle);
        final String t = (title == null) ? "" : new String(title, StandardCharsets.UTF_8);
        final String u = (url == null) ? "" : new String(url, StandardCharsets.UTF_8);
        mainHandler.post(() -> l.onNavigated(u, t, code, truncated, contentHeight));
    }

    private void runSync(final Runnable r) {
        if (Looper.myLooper() == thread.getLooper()) {
            r.run();
            return;
        }
        final CountDownLatch latch = new CountDownLatch(1);
        engineHandler.post(() -> {
            try {
                r.run();
            } finally {
                latch.countDown();
            }
        });
        try {
            latch.await();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
