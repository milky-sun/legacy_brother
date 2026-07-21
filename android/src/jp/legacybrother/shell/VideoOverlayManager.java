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

        Overlay(VideoInfo info, TextureView view) {
            this.info = info;
            this.view = view;
        }
    }

    /**
     * 新しい動画リストでオーバーレイを再構築（navigate/rerender の onVideos から）。
     * 旧オーバーレイは release してから作り直す。scrollY を受けて初期配置まで行う（Major-1）。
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
        int playing = 0;
        for (Overlay o : overlays) {
            int top = o.info.pageY - scrollY;
            boolean visible = (top + o.info.pageH > 0) && (viewportH == 0 || top < viewportH);
            o.view.setX(o.info.pageX);
            o.view.setY(top);
            if (visible && playing < MAX_CONCURRENT_PLAYBACK) {
                o.view.setVisibility(View.VISIBLE);
                o.shouldPlay = true;
                playing++;
                startIfReady(o);
            } else {
                // 不可視 or 同時上限超過。上限超過は VISIBLE のまま静止（poster/1 フレーム）にし、
                // 完全不可視は GONE。どちらも再生は止める。
                o.view.setVisibility(visible ? View.VISIBLE : View.GONE);
                o.shouldPlay = false;
                pauseIfPlaying(o);
            }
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
        try {
            Surface surface = new Surface(st);
            MediaPlayer mp = new MediaPlayer();
            mp.setSurface(surface);
            mp.setDataSource(o.info.src);
            mp.setLooping(true);
            mp.setVolume(0f, 0f); // ミュート自動再生（current）
            mp.setOnPreparedListener(p -> {
                o.prepared = true;
                if (o.shouldPlay) {
                    p.start();
                }
            });
            mp.setOnErrorListener((p, what, extra) -> {
                Log.e(TAG, "MediaPlayer error what=" + what + " extra=" + extra
                        + " src=" + o.info.src);
                return true; // ハンドル済（onCompletion を呼ばせない）
            });
            o.surface = surface;
            o.player = mp;
            mp.prepareAsync();
        } catch (Exception e) {
            Log.e(TAG, "openPlayer 失敗 src=" + o.info.src + ": " + e);
            releaseOverlay(o);
        }
    }

    private void startIfReady(Overlay o) {
        if (o.player != null && o.prepared && !o.player.isPlaying()) {
            try {
                o.player.start();
            } catch (IllegalStateException e) {
                Log.e(TAG, "start 失敗: " + e);
            }
        }
    }

    private void pauseIfPlaying(Overlay o) {
        if (o.player != null && o.prepared) {
            try {
                if (o.player.isPlaying()) {
                    o.player.pause();
                }
            } catch (IllegalStateException e) {
                Log.e(TAG, "pause 失敗: " + e);
            }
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
