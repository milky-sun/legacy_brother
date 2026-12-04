package jp.legacybrother.shell;

import android.content.Context;
import android.graphics.SurfaceTexture;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.util.Log;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.widget.FrameLayout;

import java.util.ArrayList;
import java.util.Collections;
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
 * <p><b>再生制御</b>: 自動再生はミュートループ（§10・autoplay 規約）。裸動画のタップで
 * play/pause トグル（§9）、手動 play した 1 本のみ音声を鳴らす（§10 unmute・音声フォーカス管理）。
 * リンク内動画はタッチ透過で hitLink 遷移（第1 closure）。device 検証は実機提供後（実機未接続）。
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
    /** タップ play/pause の手動再生優先度に使う単調増加カウンタ（トグル毎に ++・roadmap/03 §9.3）。 */
    private long playSeqCounter;
    /**
     * このページでユーザがタップ play/pause を一度でも行ったか（{@link #togglePlaybackAt} で立てる・
     * 新ページの {@link #setVideos} でリセット）。未タップ（＝共通ケース）は reposition を
     * 現行の挿入順単一走査へ短絡し、スクロール毎の確保／ソートを避ける（レビュー Minor-2）。
     */
    private boolean userInteracted;

    // ---- 音声（unmute・roadmap/03 §10）: 単一・一時的音源。UI スレッドのみで触る。 ----
    /** システムの AudioManager（getSystemService 失敗で null＝フォーカス管理不可＝ミュート維持）。 */
    private final AudioManager audioManager;
    /** 音声フォーカス変化リスナ（喪失で音源を durable pause）。null 可。 */
    private final AudioManager.OnAudioFocusChangeListener afListener;
    /** 現在の音源（高々 1 本・タップ再生中の動画のみ）。null＝全ミュート。 */
    private Overlay soundOverlay;
    /** 音声フォーカス保持中か（abandon 対称管理）。 */
    private boolean hasFocus;

    VideoOverlayManager(FrameLayout container) {
        this.container = container;
        Object svc = container.getContext().getSystemService(Context.AUDIO_SERVICE);
        this.audioManager = (svc instanceof AudioManager) ? (AudioManager) svc : null;
        this.afListener = focusChange -> {
            // フォーカス喪失（他アプリ再生等）: 音源を durable pause（次 reposition でも
            // 無音再開しない＝ユーザ pause と同格）。duck も pause 扱い（§10.3）。
            if (focusChange == AudioManager.AUDIOFOCUS_LOSS
                    || focusChange == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT
                    || focusChange == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
                if (soundOverlay != null) {
                    soundOverlay.userPaused = true; // Minor-1: durable
                    pauseIfPlaying(soundOverlay); // = clearSound + pause
                }
            }
        };
    }

    /** 1 動画分の状態（View＋MediaPlayer＋Surface）。 */
    private static final class Overlay {
        // 矩形（座標のみ）を運ぶ。画像取得の reflow で位置がずれた際、updateRects が差し替える
        // （player/surface/prepared/userPaused/… の状態は Overlay に紐づき保持される・architecture/01 §9）。
        VideoInfo info;
        final TextureView view;
        MediaPlayer player; // SurfaceTexture 準備後に生成
        Surface surface;    // SurfaceTexture から作る（release 対で管理）
        boolean prepared;
        boolean shouldPlay; // 可視かつ同時再生上限内
        boolean errored;    // onError 済（以後 start/isPlaying を呼ばない）
        boolean userPaused; // ユーザが明示 pause（sticky・自動再生から除外・§9.3）
        long userPlaySeq;   // ユーザ手動 play の優先度（大＝優先。既定 0＝未タップ・§9.3）
        boolean muted = true; // 音量（true=0・false=1）。既定ミュート・音源のみ false（§10）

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
        userInteracted = false; // 新ページ＝タップ介入をリセット（旧単一走査へ戻す）
        playSeqCounter = 0;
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
     * スクロール/リサイズ時に各オーバーレイの画面位置を再計算（roadmap/03 §5・§9.3）。
     * 画面Y（container 内）= pageY − scrollY。ビューポート外は GONE＋pause。可視かつ
     * {@code !userPaused} の候補を {@code (userPlaySeq desc, index asc)} で並べ、先頭
     * {@link #MAX_CONCURRENT_PLAYBACK} 本だけ再生する（手動 play 優先・§9.3）。
     *
     * <p><b>非回帰</b>: 未タップ時は全 overlay が {@code userPlaySeq=0} ゆえソートは index 昇順
     * ＝挿入順で、選ばれる集合は現行「先頭 N 本」と一致する。
     */
    void reposition(int scrollY) {
        this.scrollY = scrollY;
        int viewportH = container.getHeight();
        // レイアウト前（getHeight()==0）は可視域を判定できない。表示は残して SurfaceTexture を
        // 初期化させつつ再生判定は保留し、レイアウト後に再評価する（画面外動画の誤 start 回避・Minor-6）。
        boolean laidOut = viewportH > 0;

        if (!userInteracted) {
            // 高速路（未タップ＝共通ケース・レビュー Minor-2）: 現行の挿入順単一走査。毎フレームの
            // ヒープ確保／ソートを避け、タップ介入前は device 検証済みの旧挙動をそのまま保つ。
            int playing = 0;
            for (Overlay o : overlays) {
                int top = o.info.pageY - scrollY;
                boolean onScreen = laidOut && (top + o.info.pageH > 0) && (top < viewportH);
                o.view.setX(o.info.pageX);
                o.view.setY(top);
                o.view.setVisibility((onScreen || !laidOut) ? View.VISIBLE : View.GONE);
                if (onScreen && playing < MAX_CONCURRENT_PLAYBACK) {
                    o.shouldPlay = true;
                    playing++;
                    startIfReady(o); // errored は no-op だが slot は消費（旧挙動保存）
                } else {
                    o.shouldPlay = false;
                    pauseIfPlaying(o);
                }
            }
            if (!laidOut && !overlays.isEmpty()) {
                container.post(() -> reposition(this.scrollY));
            }
            return;
        }

        // タップ介入後: userPaused/errored を除外し、手動 play 優先で slot 割当（roadmap/03 §9.3）。
        // 1. 位置・可視性を全 overlay に設定し、再生候補（onScreen かつ !userPaused かつ !errored）を集める。
        final List<Integer> candidates = new ArrayList<>();
        for (int i = 0; i < overlays.size(); i++) {
            Overlay o = overlays.get(i);
            int top = o.info.pageY - scrollY;
            boolean onScreen = laidOut && (top + o.info.pageH > 0) && (top < viewportH);
            o.view.setX(o.info.pageX);
            o.view.setY(top);
            // レイアウト前 or 画面内は表示（surface 初期化）。レイアウト済みで完全に画面外なら GONE。
            // userPaused でも onScreen なら VISIBLE 静止（poster/最終フレームを残す）。
            o.view.setVisibility((onScreen || !laidOut) ? View.VISIBLE : View.GONE);
            // errored を候補から除けば、壊れた動画をタップしても slot を奪わず健全動画を止めない（Minor-1）。
            if (onScreen && !o.userPaused && !o.errored) {
                candidates.add(i);
            } else {
                // 不可視 / userPaused / errored / レイアウト前は再生しない（slot を消費しない）。
                o.shouldPlay = false;
                pauseIfPlaying(o);
            }
        }

        // 2. 手動 play 優先（userPlaySeq desc）→挿入順（index asc）で並べ、先頭 N 本に slot 割当。
        Collections.sort(candidates, (a, b) -> {
            Overlay oa = overlays.get(a);
            Overlay ob = overlays.get(b);
            if (oa.userPlaySeq != ob.userPlaySeq) {
                return Long.compare(ob.userPlaySeq, oa.userPlaySeq); // desc
            }
            return Integer.compare(a, b); // index asc（挿入順）
        });
        for (int rank = 0; rank < candidates.size(); rank++) {
            Overlay o = overlays.get(candidates.get(rank));
            if (rank < MAX_CONCURRENT_PLAYBACK) {
                o.shouldPlay = true;
                startIfReady(o);
            } else {
                // 同時上限を超えたあぶれ分は VISIBLE 静止（次段で N を実測調整）。
                o.shouldPlay = false;
                pauseIfPlaying(o);
            }
        }

        if (!laidOut && !overlays.isEmpty()) {
            container.post(() -> reposition(this.scrollY)); // レイアウト後に再評価
        }
    }

    /**
     * 裸動画のタップ play/pause トグル（roadmap/03 §9.2）。引数はページ座標（物理 px・
     * {@code onLink} がエコーバックした hitLink 使用座標）。内包する overlay を挿入順に探し、
     * 最初にヒットした 1 個をトグルする。ヒット無しは no-op。
     *
     * <ul>
     *   <li>再生中 → {@code userPaused=true}（sticky・自動再生から除外）。</li>
     *   <li>停止中 → {@code userPaused=false}＋手動優先度付与（{@code userPlaySeq})。</li>
     * </ul>
     * いずれも {@link #reposition} を再評価し、同時再生上限下で手動 play を最優先にし、
     * pause で空いた slot を他の候補に回す。
     */
    boolean togglePlaybackAt(int pageX, int pageY) {
        for (Overlay o : overlays) {
            VideoInfo v = o.info;
            boolean inside = pageX >= v.pageX && pageX < v.pageX + v.pageW
                    && pageY >= v.pageY && pageY < v.pageY + v.pageH;
            if (!inside) {
                continue;
            }
            userInteracted = true; // 以後 reposition は手動優先/除外を効かせる路へ（Minor-2 短絡を解除）
            if (isPlayingSafe(o)) {
                o.userPaused = true; // reposition が候補から外して pause する
            } else {
                o.userPaused = false;
                o.userPlaySeq = ++playSeqCounter; // 手動 play を最優先に
                setSound(o); // 手動 play は音声を鳴らす（単一音源・§10）
            }
            reposition(scrollY);
            return true; // 最初のヒットのみトグル＝動画を消費した（呼び手の link→video→image 順で使う）
        }
        return false; // 動画にヒットせず（呼び手は次段＝画像プレースホルダ判定へ）
    }

    /**
     * 画像取得（architecture/01 §9 loadImage）後の reflow で動画矩形がずれ得るケースの**非破壊**追従。
     * 構造同一（本数・順序・src 一致＝画像取得は {@code <video>} DOM を変えないため通常成立）なら
     * 各 {@link Overlay#info} を差し替え（座標のみ更新）、pageW/pageH 変化時は LayoutParams も更新し、
     * {@link #reposition} で再配置する。**{@code clear()} を呼ばない**＝再生/音声/pause/優先度・
     * MediaPlayer/Surface を保つ（tap-play/pause §9・unmute §10 の状態保全・設計レビュー Major 回収）。
     * 構造変化（画像取得では想定外）は安全側で {@link #setVideos}（rebuild）へフォールバックする。
     */
    void updateRects(List<VideoInfo> videos, int scrollY) {
        boolean sameStructure = videos.size() == overlays.size();
        if (sameStructure) {
            for (int i = 0; i < overlays.size(); i++) {
                if (!videos.get(i).src.equals(overlays.get(i).info.src)) {
                    sameStructure = false;
                    break;
                }
            }
        }
        if (!sameStructure) {
            setVideos(videos, scrollY); // 構造変化＝安全側で rebuild（想定外）
            return;
        }
        for (int i = 0; i < overlays.size(); i++) {
            Overlay o = overlays.get(i);
            VideoInfo v = videos.get(i);
            o.info = v; // 座標差し替え（状態フィールドは保持）
            // video 寸法は属性由来ゆえ画像取得では通常不変だが、変わっていれば View サイズも更新（防御）。
            android.view.ViewGroup.LayoutParams lp = o.view.getLayoutParams();
            int w = Math.max(1, v.pageW), h = Math.max(1, v.pageH);
            if (lp != null && (lp.width != w || lp.height != h)) {
                lp.width = w;
                lp.height = h;
                o.view.setLayoutParams(lp);
            }
        }
        reposition(scrollY); // 新座標で再配置・再生候補を再評価（非破壊）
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
                    applyVolume(o); // muted に従って音量を適用（音源なら音が出る・§10）
                    p.start();
                }
            });
            o.player.setOnErrorListener((p, what, extra) -> {
                Log.e(TAG, "MediaPlayer error what=" + what + " extra=" + extra
                        + " src=" + o.info.src);
                // Error 状態の player へ以後 start/isPlaying を呼ばない（ISE 回避・Minor-3/Nit-7）。
                o.errored = true;
                o.prepared = false;
                // 音源がエラーしたら即フォーカス放棄（次 reposition を待たない・§10 Minor-1）。
                if (o == soundOverlay) {
                    clearSound();
                }
                return true; // ハンドル済（onCompletion を呼ばせない）
            });
            o.player.prepareAsync();
        } catch (Exception e) {
            Log.e(TAG, "openPlayer 失敗 src=" + o.info.src + ": " + e);
            releaseOverlay(o);
        }
    }

    // ---- 音声（§10）----

    /**
     * o を唯一の音源に指定して音声フォーカスを取る（§10.2）。旧音源はミュート＋放棄。
     * AudioManager/リスナ不在やフォーカス拒否ならミュート維持（音源にしない）。
     */
    private void setSound(Overlay o) {
        clearSound(); // 旧音源をミュート＋フォーカス放棄
        if (audioManager == null || afListener == null) {
            return; // フォーカス管理不可＝ミュート維持（Minor-2）
        }
        int r = audioManager.requestAudioFocus(
                afListener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN);
        if (r == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            hasFocus = true;
            o.muted = false;
            soundOverlay = o;
            applyVolume(o); // 再生中なら即座に音が出る（未 prepared なら onPrepared/start で適用）
        }
        // 拒否ならミュート維持（o.muted は true のまま・soundOverlay 変えない）
    }

    /** 音源を解除: ミュートへ戻し音声フォーカスを放棄（冪等・§10.2）。 */
    private void clearSound() {
        if (soundOverlay != null) {
            soundOverlay.muted = true;
            applyVolume(soundOverlay);
            soundOverlay = null;
        }
        if (hasFocus && audioManager != null && afListener != null) {
            audioManager.abandonAudioFocus(afListener);
            hasFocus = false;
        }
    }

    /** muted フラグに従って音量を適用（2 引数・ISE ガード・§10.2）。 */
    private void applyVolume(Overlay o) {
        if (o.player == null || !o.prepared || o.errored) {
            return;
        }
        try {
            float v = o.muted ? 0f : 1f;
            o.player.setVolume(v, v);
        } catch (IllegalStateException e) {
            Log.e(TAG, "setVolume 失敗: " + e);
        }
    }

    /** Error/未 prepared/未生成を弾いた上で isPlaying を安全に問う（ISE ガード・§9.3 トグル判定用）。 */
    private boolean isPlayingSafe(Overlay o) {
        if (o.player == null || !o.prepared || o.errored) {
            return false;
        }
        try {
            return o.player.isPlaying();
        } catch (IllegalStateException e) {
            return false;
        }
    }

    private void startIfReady(Overlay o) {
        if (o.player == null || !o.prepared || o.errored) {
            return;
        }
        // isPlaying() も Error 状態で ISE を投げ得るため try 内に置く（pauseIfPlaying と対称・Minor-3）。
        try {
            if (!o.player.isPlaying()) {
                applyVolume(o); // 開始時に muted に従う音量（音源なら音が出る・§10）
                o.player.start();
            }
        } catch (IllegalStateException e) {
            Log.e(TAG, "start 失敗: " + e);
        }
    }

    private void pauseIfPlaying(Overlay o) {
        // どんな理由の pause でも音声を止めてフォーカスを放棄（§10・player 状態に依らず先に）。
        if (o == soundOverlay) {
            clearSound();
        }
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
        if (o == soundOverlay) {
            clearSound(); // 対象ガード付き（Nit-5・他音源のフォーカスを誤放棄しない）
        }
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
