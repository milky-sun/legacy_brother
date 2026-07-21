package jp.legacybrother.shell;

import android.graphics.SurfaceTexture;
import android.media.MediaPlayer;
import android.util.Log;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.widget.FrameLayout;

import java.util.ArrayList;
import java.util.List;

/**
 * 動画オーバーレイ（第2 closure・roadmap/03 §2「再生は shell 層責務」）。
 *
 * <p>エンジンは復号せず {@code Frame.videos}（矩形＋src＋poster）を出すだけ（{@link VideoInfo}）。
 * 本クラスが各動画矩形へ {@link TextureView}＋{@link MediaPlayer} を重ね、スクロールに追従させる。
 * TextureView は通常 View としてビュー階層内で合成される（SurfaceView コンテンツの上に出る＝
 * {@code setZOrderMediaOverlay} 不要）。非 clickable ゆえタッチは下の SurfaceView へ透過し、
 * リンク内動画は従前どおり hitLink で遷移する（第1 closure）。
 *
 * <p><b>スレッド</b>: すべて UI（メイン）スレッドからのみ触る。{@link EngineThread} から
 * {@code onVideos}/{@code onScroll} 経由で駆動される。
 *
 * <p><b>target/current skew</b>（DEVELOPMENT §1.2）: current は「ミュート自動ループ再生」。
 * タップ play/pause・裸動画のリンク非透過制御は次段（target）。
 */
final class VideoOverlayManager {
    private static final String TAG = "legacy_brother";

    /**
     * 同時再生本数の上限（Android 4.x 実機の HW デコーダは 1〜2 本が普通・Plan Minor-6）。
     * 可視でも先頭この本数のみ start し、超過は poster/プレースホルダ表示に留める。実機実測で調整。
     */
    private static final int MAX_CONCURRENT_PLAYBACK = 2;

    private final FrameLayout container;
    private final List<Overlay> overlays = new ArrayList<>();
    private int scrollY;

    VideoOverlayManager(FrameLayout container) {
        this.container = container;
    }

    /** 1 動画分の状態（View＋MediaPlayer＋Surface）。 */
    private static final class Overlay {
        final VideoInfo info;
        final TextureView view;
        MediaPlayer player; // SurfaceTexture 準備後に生成
        Surface surface;    // SurfaceTexture から作る（release 対で管理）
        boolean prepared;
        boolean shouldPlay; // 可視かつ同時再生上限内
        boolean errored;    // onError 済（以後 start/isPlaying を呼ばない）

        Overlay(VideoInfo info, TextureView view) {
            this.info = info;
            this.view = view;
        }
    }

    /**
     * 新しい動画リストでオーバーレイを再構築（navigate/rerender の onVideos から）。
     * 旧オーバーレイは release してから作り直す。scrollY を受けて初期配置まで行う（Major-1）。
     *
     * <p><b>割り切り（Minor-4）</b>: rerender（回転・幅変更）でも矩形同一か問わず全 player を
     * release→再生成するため、回転で再生位置が先頭へ戻る。current（ミュート自動ループ）では
     * 実害小。target 段で src 同一 overlay の diff 再利用を検討する。
     */
    void setVideos(List<VideoInfo> videos, int scrollY) {
        clear();
        this.scrollY = scrollY;
        for (VideoInfo v : videos) {
            TextureView tv = new TextureView(container.getContext());
            tv.setClickable(false); // タッチを下の SurfaceView へ透過
            tv.setLayoutParams(new FrameLayout.LayoutParams(
                    Math.max(1, v.pageW), Math.max(1, v.pageH)));
            tv.setOpaque(true);
            final Overlay o = new Overlay(v, tv);
            tv.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                @Override
                public void onSurfaceTextureAvailable(SurfaceTexture st, int w, int h) {
                    openPlayer(o, st);
                }

                @Override
                public void onSurfaceTextureSizeChanged(SurfaceTexture st, int w, int h) {}

                @Override
                public boolean onSurfaceTextureDestroyed(SurfaceTexture st) {
                    // 自前で player/surface は release 済み（clear）。SurfaceTexture 解放は
                    // システムに委ねる（true 返し）。
                    return true;
                }

                @Override
                public void onSurfaceTextureUpdated(SurfaceTexture st) {}
            });
            container.addView(tv);
            overlays.add(o);
        }
        reposition(scrollY);
    }

    /**
     * スクロール/リサイズ時に各オーバーレイの画面位置を再計算（roadmap/03 §5）。
     * 画面Y（container 内）= pageY − scrollY。ビューポート外は GONE＋pause。可視は先頭
     * {@link #MAX_CONCURRENT_PLAYBACK} 本のみ再生。
     */
    void reposition(int scrollY) {
        this.scrollY = scrollY;
        int viewportH = container.getHeight();
        // レイアウト前（getHeight()==0）は可視域を判定できない。表示は残して SurfaceTexture を
        // 初期化させつつ再生判定は保留し、レイアウト後に再評価する（画面外動画の誤 start 回避・Minor-6）。
        boolean laidOut = viewportH > 0;
        int playing = 0;
        for (Overlay o : overlays) {
            int top = o.info.pageY - scrollY;
            boolean onScreen = laidOut && (top + o.info.pageH > 0) && (top < viewportH);
            o.view.setX(o.info.pageX);
            o.view.setY(top);
            // レイアウト前 or 画面内は表示（surface 初期化）。レイアウト済みで完全に画面外なら GONE。
            o.view.setVisibility((onScreen || !laidOut) ? View.VISIBLE : View.GONE);
            if (onScreen && playing < MAX_CONCURRENT_PLAYBACK) {
                o.shouldPlay = true;
                playing++;
                startIfReady(o);
            } else {
                // 不可視 / 同時上限超過 / レイアウト前は再生しない（上限超過は VISIBLE 静止）。
                o.shouldPlay = false;
                pauseIfPlaying(o);
            }
        }
        if (!laidOut && !overlays.isEmpty()) {
            container.post(() -> reposition(this.scrollY)); // レイアウト後に再評価
        }
    }

    /** onPause: 全再生を止める（省電力・音声解放）。 */
    void pauseAll() {
        for (Overlay o : overlays) {
            pauseIfPlaying(o);
        }
    }

    /** onResume: 可視オーバーレイの再生を再開（現 scrollY で再評価）。 */
    void resumeVisible() {
        reposition(scrollY);
    }

    /** onDestroy/新ナビゲーション: 全オーバーレイを release して除去。 */
    void clear() {
        for (Overlay o : overlays) {
            releaseOverlay(o);
            container.removeView(o.view);
        }
        overlays.clear();
    }

    // ---- 内部 ----

    private void openPlayer(Overlay o, SurfaceTexture st) {
        // 生成した資源は fallible 呼び出し（setDataSource が IOException 等）より前に field へ
        // 代入し、失敗時に releaseOverlay が必ず掴めるようにする（リーク防止・レビュー Major-1）。
        try {
            o.surface = new Surface(st);
            o.player = new MediaPlayer();
            o.player.setSurface(o.surface);
            o.player.setDataSource(o.info.src);
            o.player.setLooping(true);
            o.player.setVolume(0f, 0f); // ミュート自動再生（current）
            o.player.setOnPreparedListener(p -> {
                o.prepared = true;
                if (o.shouldPlay) {
                    p.start();
                }
            });
            o.player.setOnErrorListener((p, what, extra) -> {
                Log.e(TAG, "MediaPlayer error what=" + what + " extra=" + extra
                        + " src=" + o.info.src);
                // Error 状態の player へ以後 start/isPlaying を呼ばない（ISE 回避・Minor-3/Nit-7）。
                o.errored = true;
                o.prepared = false;
                return true; // ハンドル済（onCompletion を呼ばせない）
            });
            o.player.prepareAsync();
        } catch (Exception e) {
            Log.e(TAG, "openPlayer 失敗 src=" + o.info.src + ": " + e);
            releaseOverlay(o);
        }
    }

    private void startIfReady(Overlay o) {
        if (o.player == null || !o.prepared || o.errored) {
            return;
        }
        // isPlaying() も Error 状態で ISE を投げ得るため try 内に置く（pauseIfPlaying と対称・Minor-3）。
        try {
            if (!o.player.isPlaying()) {
                o.player.start();
            }
        } catch (IllegalStateException e) {
            Log.e(TAG, "start 失敗: " + e);
        }
    }

    private void pauseIfPlaying(Overlay o) {
        if (o.player == null || !o.prepared || o.errored) {
            return;
        }
        try {
            if (o.player.isPlaying()) {
                o.player.pause();
            }
        } catch (IllegalStateException e) {
            Log.e(TAG, "pause 失敗: " + e);
        }
    }

    private void releaseOverlay(Overlay o) {
        if (o.player != null) {
            try {
                o.player.release(); // stop 含む
            } catch (Exception e) {
                Log.e(TAG, "player.release: " + e);
            }
            o.player = null;
        }
        if (o.surface != null) {
            o.surface.release();
            o.surface = null;
        }
        o.prepared = false;
    }
}
