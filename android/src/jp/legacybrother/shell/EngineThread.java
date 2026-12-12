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
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * エンジン専用の単一スレッド。{@link NativeEngine}（Session）への<b>唯一の</b>呼び手で、
 * これにより Rust 側の「単一 engine thread」契約を機械的に守る（roadmap/02 §スレッド契約）。
 *
 * <p>描画経路（roadmap/02 §描画経路・architecture/01 §6）: engine thread 上で navigate/rerender → ページの
 * 寸法だけを取り、帯（画面の 3 倍）を paintBand で Bitmap(ARGB_8888) に描く → SurfaceHolder.lockCanvas →
 * drawBitmap(0, bandY0-scrollY) → unlock。スクロールは scrollY 変更＋再 blit のみ（再レイアウトしない）。
 * 見える範囲が帯からはみ出したときだけ帯を描き直す。Bitmap/ByteBuffer は帯の寸法が不変なら使い回す。
 *
 * <p>ライフサイクル: Application スコープのシングルトンが保持し、Activity 再生成（回転）で破棄されない。
 */
final class EngineThread {
    private static final String TAG = "legacy_brother";
    /** create 失敗（フォント不在等）で handle=0 のまま navigate された時に返す内部エラーコード。 */
    private static final int CODE_ENGINE_UNAVAILABLE = -9;

    /** UI へ状態を返すリスナ（メインスレッドで呼ぶ）。 */
    interface Listener {
        /** navigate/rerender 完了。code=エラーコード（0=成功・負でもエラーページ表示済み）。 */
        /** postResult＝表示中の文書がフォームの送信（POST）の結果か（戻る・再読み込みで取り直さない）。 */
        void onNavigated(String url, String title, int code, boolean truncated, boolean postResult);
        /**
         * hitLink＋hitAnchor＋hitImage の結果。href＝ヒットしたリンク（無しは null）。anchorY＝同一
         * ページアンカーの目標スクロール Y（無しは -1・>=0=絶対スクロール先・roadmap/13）。imageNode＝
         * 未取得画像プレースホルダのヒットノード index（無しは -1・architecture/01 §9）。pageX/pageY＝各ヒット
         * テストが使ったページ座標（物理 px・view 座標＋権威 scrollY）。href==null のとき pageX/pageY で
         * 裸動画の play/pause 判定に使う（roadmap/03 §9.2）。UI は link→anchor→video→image の順で 1 タップ
         * を解決する。座標を 1 往復でエコーバックし共有フィールド退避を避ける（連続タップ取り違え/scrollY
         * 二重出所を排除）。
         */
        void onLink(String href, int anchorY, int imageNode, int controlNode, int docSerial,
                int pageX, int pageY);
        /**
         * フォームの文字入力を押した（architecture/01 §4 forms-get）。UI が入力ダイアログを出し、
         * 結果を {@link #setControlValue} で返す。
         */
        void onEditControl(int docSerial, int node, String value, boolean password);
        /** フォームの送信先 URL（GET）。UI はリンクと同じ経路で移動する。 */
        void onFormNavigate(String url, int docSerial);

        /** フォームの POST: navigatePost で送る（url は宛先・表示用）。 */
        void onFormPost(String url, int docSerial);
        /** 送信できないフォーム（POST など未対応）。UI は伝えるだけ。 */
        void onFormUnsupported();
        /**
         * navigate/rerender 完了時の動画オーバーレイ矩形リスト（無ければ空）。
         * shell がこの矩形にネイティブ動画サーフェスを重ねる（roadmap/03 §2）。破壊的 rebuild。
         */
        void onVideos(List<VideoInfo> videos);
        /**
         * 画像取得（loadImage）後の reflow に伴う動画オーバーレイ矩形の**非破壊**更新（architecture/01 §9）。
         * 構造同一（本数/順序/src 一致）なら既存オーバーレイの矩形だけ差し替え再配置し、tap-play/pause
         * （§9）・unmute（§10）の再生状態を保つ（onVideos の rebuild と違い clear しない）。
         */
        void onVideoRects(List<VideoInfo> videos);
        /**
         * 現在のスクロール量（物理 px）。動画オーバーレイの追従に使う（roadmap/03 §5）。
         * scrollBy／navigate（0）／rerender（保持値）で emit。scrollY の所有は engine thread。
         */
        void onScroll(int scrollY);
        /**
         * 現在 doc の画像候補 manifest（roadmap/22 §3・loading-panel）。{@link #requestImageManifest}
         * の応答で emit。パネル（Loading タブ）がこの一覧を表示し、取得を opt-in させる。
         */
        void onImageManifest(List<ImageCandidate> candidates);
        /**
         * 「常に画像取得」の現在状態（1=ON／0=OFF／-1=この site には設定できない）。
         * パネルを開いた時と、トグル実行後に emit（implement/37 §2.5）。
         */
        void onImageAlwaysState(int state);
    }

    private final HandlerThread thread;
    private final Handler engineHandler;
    private final Handler mainHandler;
    private volatile Listener listener;

    // handle/bitmap/buffer/scrollY は engine thread 上でのみ触る。
    private long handle;
    private Bitmap bitmap;
    private ByteBuffer buffer;
    /** Bitmap/ByteBuffer の寸法（＝帯の幅と高さ）。 */
    private int bmpW, bmpH;
    /** 現在ページの寸法（物理 px・全ページ）。 */
    private int pageW, pageH;
    /** 帯の上端のページ座標。bandValid=false なら帯は今のページのものでない（描き直す）。 */
    private int bandY0;
    private boolean bandValid;
    private int scrollY;

    // Surface アクセスは surfaceLock で保護し、task キューとは独立にガードする（Major 回収）:
    // surfaceDestroyed は in-flight blit（短時間）の完了だけを待てばよく、キュー内の
    // ブロッキング navigate を待つ必要はない（ANR 防止）。holder/surfaceValid は両フィールドとも
    // surfaceLock 下でのみ read/write する。
    private final Object surfaceLock = new Object();
    private SurfaceHolder holder;
    private boolean surfaceValid;

    EngineThread() {
        thread = new HandlerThread("legacy_brother-engine");
        thread.start();
        engineHandler = new Handler(thread.getLooper());
        mainHandler = new Handler(Looper.getMainLooper());
    }

    void setListener(Listener l) {
        this.listener = l;
    }

    /** Activity 破棄時に、自分が登録したリスナだけを外す（破棄済み Activity への callback 防止）。 */
    void clearListenerIf(Listener l) {
        if (listener == l) {
            listener = null;
        }
    }

    /**
     * フォント TTF と永続先ディレクトリを渡して Session を確保（engine thread 上で一度だけ）。
     * filesDir 配下に Cookie/キャッシュ/ポリシーの state が置かれる（architecture/02 §5.7）。
     */
    void createSession(final byte[] fontTtf, final byte[] filesDirUtf8) {
        engineHandler.post(() -> {
            if (handle == 0) {
                handle = NativeEngine.create(fontTtf, filesDirUtf8);
                Log.i(TAG, "createSession handle=" + handle);
            }
        });
    }

    /**
     * Surface を結び付ける（surfaceCreated/Changed・メインスレッドから同期呼び）。
     * surfaceLock 下で holder/surfaceValid を立てる。
     */
    void attachSurface(final SurfaceHolder h) {
        synchronized (surfaceLock) {
            holder = h;
            surfaceValid = true;
        }
    }

    /**
     * Surface を切り離す（surfaceDestroyed・メインスレッドから同期呼び）。
     * surfaceLock を取り surfaceValid=false・holder=null にする。ロックは in-flight blit の間だけ
     * 待てばよく（blit も同ロックを取る）、キュー内の navigate は待たない＝ANR を避ける。
     * これ以後 blit は surfaceValid=false で lockCanvas をスキップする。
     */
    void detachSurface() {
        synchronized (surfaceLock) {
            surfaceValid = false;
            holder = null;
        }
    }

    /** load＋render（失敗でもエラーページを描画）。完了後に blit＋onNavigated を通知。 */
    void navigate(final String url, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_VISIT, 0);
    }

    /**
     * BACK／復帰のためのナビ（**閲覧履歴に記録しない**）。記録するかどうかは Java が持つ
     * push 性から**発火側で確定**して native へ渡す（implement/37 §2.2）。
     */
    void navigateRestore(final String url, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_RESTORE, 0);
    }

    /** リロード（HTTP キャッシュを強制検証して再取得・architecture/02 §5.6）。 */
    void reload(final String url, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_RELOAD, 0);
    }

    /**
     * ページの中のリンク・フォームからの新しい訪問（履歴に記録し、今の文書を参照元にする＝
     * Referer・architecture/02 §6.6）。
     */
    void navigateFromPage(final String url, final int fromDoc, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_FROM_PAGE, fromDoc);
    }

    /** フォームの POST（履歴に記録・参照元つき。body は native の中だけ）。 */
    void navigatePost(final String url, final int fromDoc, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_POST, fromDoc);
    }

    /** POST の結果へ戻る・再読み込みするときの知らせ（取り直さない・履歴に記録しない）。 */
    void showPostNotice(final String url, final int cssWidth, final float scale) {
        postNavigate(url, cssWidth, scale, NAV_POST_NOTICE, 0);
    }

    /** 送らなかった POST（body）を捨てる（読込中で受け付けなかったとき）。 */
    void dropPendingPost() {
        engineHandler.post(() -> {
            if (handle != 0) {
                NativeEngine.dropPendingPost(handle);
            }
        });
    }

    /** 新しい訪問（履歴に記録する）。 */
    private static final int NAV_VISIT = 0;
    /** POST の結果の知らせ。 */
    private static final int NAV_POST_NOTICE = 5;
    /** フォームの POST。 */
    private static final int NAV_POST = 4;
    /** ページの中からの新しい訪問（参照元つき）。 */
    private static final int NAV_FROM_PAGE = 3;
    /** リロード（HTTP キャッシュ強制検証・履歴に記録しない）。 */
    private static final int NAV_RELOAD = 1;
    /** BACK／復帰（履歴に記録しない）。 */
    private static final int NAV_RESTORE = 2;

    /** navigate/reload/restore の共通本体（差は native 呼び先だけ＝分岐を 1 箇所に閉じる）。 */
    private void postNavigate(
            final String url, final int cssWidth, final float scale, final int kind,
            final int fromDoc) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            byte[] u = url.getBytes(StandardCharsets.UTF_8);
            int code;
            String what;
            if (kind == NAV_RELOAD) {
                code = NativeEngine.reload(handle, u, cssWidth, scale);
                what = "reload";
            } else if (kind == NAV_RESTORE) {
                code = NativeEngine.navigateRestore(handle, u, cssWidth, scale);
                what = "navigateRestore";
            } else if (kind == NAV_POST_NOTICE) {
                code = NativeEngine.showPostNotice(handle, u, cssWidth, scale);
                what = "showPostNotice";
            } else if (kind == NAV_POST) {
                code = NativeEngine.navigatePost(handle, fromDoc, cssWidth, scale);
                what = "navigatePost";
            } else if (kind == NAV_FROM_PAGE) {
                code = NativeEngine.navigateFromPage(handle, u, fromDoc, cssWidth, scale);
                what = "navigateFromPage";
            } else {
                code = NativeEngine.navigate(handle, u, cssWidth, scale);
                what = "navigate";
            }
            if (code < 0) {
                Log.e(TAG, what + " code=" + code + " url=" + redactQuery(url));
            }
            scrollY = 0;
            refreshBitmap();
            blit();
            notifyNavigated(code);
            notifyScroll(); // onVideos より先に scrollY を UI へ（初期配置の整合・Major-1）
            notifyVideos();
        });
    }

    /** 再フェッチせず再レイアウト（回転・幅変更）。 */
    void rerender(final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            int code = NativeEngine.rerender(handle, cssWidth, scale);
            refreshBitmap();
            clampScroll();
            blit();
            notifyNavigated(code);
            notifyScroll(); // 回転/幅変更は scrollY を保持＝現在値で再配置（Major-1）
            notifyVideos();
        });
    }

    /** スクロール量を加算して再 blit（再レイアウトしない）。scrollY の唯一の所有者は engine thread。 */
    void scrollBy(final int dy) {
        engineHandler.post(() -> {
            scrollY += dy;
            clampScroll();
            blit();
            notifyScroll(); // 動画オーバーレイをスクロールに追従（roadmap/03 §5）
        });
    }

    /**
     * 同一ページアンカー（#foo）の絶対スクロール（roadmap/13）。目標 Y（physical px・page 座標）へ
     * scrollY を設定し clamp して再 blit のみ（再フェッチ・再 render しない＝reload 退行防止）。
     * scrollY の唯一の所有者は engine thread（scrollBy と対称・絶対指定）。
     */
    void scrollTo(final int targetY) {
        engineHandler.post(() -> {
            scrollY = targetY;
            clampScroll();
            blit();
            notifyScroll(); // 動画オーバーレイをスクロールに追従（roadmap/03 §5）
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
            final int pageX = viewX;
            final int pageY = viewY + scrollY;
            byte[] href = NativeEngine.hitLink(handle, pageX, pageY);
            // 同一 pageX/pageY でアンカー・画像プレースホルダも引く（1 往復・座標一貫）。無し/無効は -1。
            final int anchorY = NativeEngine.hitAnchor(handle, pageX, pageY);
            final int imageNode = NativeEngine.hitImage(handle, pageX, pageY);
            final int controlNode = NativeEngine.hitControl(handle, pageX, pageY);
            // タップした時点の文書の通し番号（リンク・部品の操作と組にして返す＝その間に文書が
            // 替わっていれば native 側で効かない・参照元も付かない）
            final int docSerial = NativeEngine.docSerial(handle);
            final String s = (href == null) ? null : new String(href, StandardCharsets.UTF_8);
            final Listener l = listener;
            if (l != null) {
                // 座標＋アンカー Y＋画像ノード＋フォーム部品をエコーバック（UI が link→anchor→control→
                // video→image の順で解決）。
                mainHandler.post(() -> l.onLink(s, anchorY, imageNode, controlNode, docSerial,
                        pageX, pageY));
            }
        });
    }

    /**
     * フォーム部品を押した（architecture/01 §4 forms-get）。判定は native（engine）で、ここは結果に
     * 従うだけ: 状態の変化は再 blit・文字入力は UI にダイアログを頼む・送信は UI に URL を渡す。
     */
    void activateControl(final int docSerial, final int node, final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            handleFormResult(docSerial, node,
                    NativeEngine.activateControl(handle, docSerial, node, cssWidth, scale));
        });
    }

    /** 入力ダイアログの結果を返す（submit＝送信ボタンで閉じた）。 */
    void setControlValue(final int docSerial, final int node, final String value, final boolean submit,
            final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            byte[] v = value.getBytes(StandardCharsets.UTF_8);
            handleFormResult(docSerial, node,
                    NativeEngine.setControlValue(handle, docSerial, node, v, submit, cssWidth, scale));
        });
    }

    /**
     * ログに出す URL から query 以降を落とす（フォームの入力値・token を logcat に出さない。
     * native の AndroidNet の redact_query と同じ扱い）。
     */
    static String redactQuery(String url) {
        if (url == null) {
            return null;
        }
        int i = url.indexOf('?');
        return i < 0 ? url : url.substring(0, i) + "?…";
    }

    /** engine thread 上。FORM_* に従う（負はエラーとしてログだけ）。 */
    private void handleFormResult(final int docSerial, final int node, final int code) {
        final Listener l = listener;
        if (code < 0) {
            Log.e(TAG, "form code=" + code + " node=" + node);
            return;
        }
        byte[] p = NativeEngine.controlPayloadUtf8(handle);
        final String payload = (p == null) ? "" : new String(p, StandardCharsets.UTF_8);
        switch (code) {
            case NativeEngine.FORM_CHANGED:
                refreshBitmap();
                clampScroll();
                blit();
                break;
            case NativeEngine.FORM_EDIT:
            case NativeEngine.FORM_EDIT_PASSWORD:
                if (l != null) {
                    final boolean pw = code == NativeEngine.FORM_EDIT_PASSWORD;
                    mainHandler.post(() -> l.onEditControl(docSerial, node, payload, pw));
                }
                break;
            case NativeEngine.FORM_NAVIGATE:
                refreshBitmap();
                blit();
                if (l != null) {
                    mainHandler.post(() -> l.onFormNavigate(payload, docSerial));
                }
                break;
            case NativeEngine.FORM_POST:
                refreshBitmap();
                blit();
                if (l != null) {
                    mainHandler.post(() -> l.onFormPost(payload, docSerial));
                }
                break;
            case NativeEngine.FORM_UNSUPPORTED:
                refreshBitmap(); // 入れた値は描き直す（送れなくても欄に見える）
                blit();
                if (l != null) {
                    mainHandler.post(l::onFormUnsupported);
                }
                break;
            default:
                break;
        }
    }

    /**
     * 未取得画像プレースホルダのクリック取得（architecture/01 §9）。当該 node を取得して再フェッチせず
     * 再 render し、**scrollY をリセットせず**現位置のまま再 blit する（rerender と同順だが scrollY 保持）。
     * 画像取得でページが reflow し動画矩形が動くため、動画オーバーレイは**非破壊**の
     * {@link #notifyVideoRects}（onVideoRects）で追従する（onVideos の rebuild は呼ばない＝
     * 再生/音声/pause 状態を保つ・設計レビュー Major 回収）。
     */
    void loadImage(final int node, final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            int code = NativeEngine.loadImage(handle, node, cssWidth, scale);
            if (code < 0) {
                Log.e(TAG, "loadImage code=" + code + " node=" + node);
            }
            refreshBitmap();
            clampScroll(); // 高さ変化に対し scrollY を新境界へ（reset しない）
            blit();
            notifyScroll();     // 動画オーバーレイの追従（位置再評価）
            notifyVideoRects(); // 非破壊で矩形だけ更新（再生状態保持）
        });
    }

    /**
     * 複数の未取得画像 node を **一括取得**し 1 回だけ再 render（roadmap/22 §3.2・loading-panel の
     * 「全取得」／許可分バッチ）。{@link #loadImage} 単数の複数回でなくバッチで n 回 reflow を避ける。
     * 完了後は scrollY を保持したまま再 blit＋動画オーバーレイを**非破壊**更新（再生状態を保つ）。
     * null/空配列は fetch 無しで再 render のみ（冪等）。
     */
    void loadImages(final int[] nodes, final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            if (handle == 0) {
                notifyEngineUnavailable();
                return;
            }
            int code = NativeEngine.loadImages(handle, nodes, cssWidth, scale);
            if (code < 0) {
                Log.e(TAG, "loadImages code=" + code + " n=" + (nodes == null ? 0 : nodes.length));
            }
            refreshBitmap();
            clampScroll();
            blit();
            notifyScroll();
            notifyVideoRects();
        });
    }

    /**
     * 現在 doc の画像候補 manifest を pull して UI へ通知する（roadmap/22・loading-panel）。
     * パネル（Loading タブ）を開く時に要求する。engine thread 上で count→index を引くため
     * index 空間は安定（単一スレッド契約・pullVideos と同型）。handle 未確保なら空を返す。
     */
    void requestImageManifest() {
        engineHandler.post(() -> {
            final Listener l = listener;
            if (l == null) {
                return;
            }
            final List<ImageCandidate> immutable = pullImageManifest();
            mainHandler.post(() -> l.onImageManifest(immutable));
        });
    }

    /**
     * 「常に画像取得」の現在状態を pull して UI へ通知する（パネルを開く時）。
     * handle 未確保は -1（＝ボタンを出さない）。
     */
    void requestImageAlwaysState() {
        engineHandler.post(() -> {
            final Listener l = listener;
            if (l == null) {
                return;
            }
            final int state = handle == 0 ? -1 : NativeEngine.imageAlwaysState(handle);
            mainHandler.post(() -> l.onImageAlwaysState(state));
        });
    }

    /**
     * 「常に画像取得」をトグルする（永続は Rust 側・ON なら即取得＋再 render）。
     * 完了後は scrollY を保持したまま再 blit＋動画オーバーレイを**非破壊**更新
     * （`loadImages` と同型＝取得で reflow するため）。新しい状態を UI へ返す。
     */
    void toggleImageAlways(final int cssWidth, final float scale) {
        engineHandler.post(() -> {
            final Listener l = listener;
            if (handle == 0) {
                notifyEngineUnavailable();
                // **状態も返す**（-1＝出さない）。返さないとボタンが押す前のラベルのまま残り、
                // ユーザーには「押したのに何も起きない」に見える（独立コードレビュー MI-2）。
                if (l != null) {
                    mainHandler.post(() -> l.onImageAlwaysState(-1));
                }
                return;
            }
            int state = NativeEngine.toggleImageAlways(handle, cssWidth, scale);
            if (state < 0) {
                Log.e(TAG, "toggleImageAlways code=" + state);
            }
            refreshBitmap();
            clampScroll();
            blit();
            notifyScroll();
            notifyVideoRects();
            if (l != null) {
                final int s = state;
                mainHandler.post(() -> l.onImageAlwaysState(s));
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

    /**
     * render の後に呼ぶ。ページの寸法を取り直し、帯を無効にする（次の blit で今の scrollY のまわりに
     * 描き直す）。帯の画素はここでは描かない（clampScroll の後の scrollY で描くため）。
     */
    private void refreshBitmap() {
        pageW = NativeEngine.frameWidth(handle);
        pageH = NativeEngine.frameHeight(handle);
        bandValid = false;
    }

    /**
     * 見える範囲が帯に収まっていなければ、今の scrollY のまわりに帯を描き直す（architecture/01 §6）。
     * 帯の置き方と覆うかの判定は Rust（shellmin）が唯一の定義。
     */
    private void ensureBand(int viewH) {
        if (handle == 0 || pageW <= 0 || pageH <= 0 || viewH <= 0) {
            return;
        }
        if (bandValid && NativeEngine.bandCovers(handle, bandY0, bmpH, scrollY, viewH)) {
            return;
        }
        int bh = NativeEngine.bandHeight(handle, viewH);
        if (bh <= 0) {
            return;
        }
        if (bitmap == null || bmpW != pageW || bmpH != bh) {
            bitmap = Bitmap.createBitmap(pageW, bh, Bitmap.Config.ARGB_8888);
            bitmap.setHasAlpha(false); // engine 出力は不透明（A=0xFF）が契約
            buffer = ByteBuffer.allocateDirect(pageW * bh * 4);
            bmpW = pageW;
            bmpH = bh;
        }
        buffer.rewind();
        int y0 = NativeEngine.paintBand(handle, scrollY, viewH, buffer);
        if (y0 < 0) {
            Log.e(TAG, "paintBand code=" + y0);
            bandValid = false;
            return;
        }
        buffer.rewind();
        bitmap.copyPixelsFromBuffer(buffer);
        bandY0 = y0;
        bandValid = true;
    }

    /**
     * 帯の Bitmap を scrollY オフセットで Surface へ blit。surfaceLock 下で行い、
     * surfaceValid=false（surfaceDestroyed 済み）なら lockCanvas を呼ばない。lockCanvas の null もガード。
     * ロック保持は 1 回の blit の間だけ（surfaceDestroyed はこの間だけ待つ）。帯の描き直しはロックの
     * 外で行う（surfaceDestroyed を描画の間待たせない）。
     */
    private void blit() {
        int viewH;
        synchronized (surfaceLock) {
            if (!surfaceValid || holder == null) {
                return; // surface 破棄済み or 未接続（帯も描かない）
            }
            viewH = holder.getSurfaceFrame().height();
        }
        ensureBand(viewH);
        if (bitmap == null || !bandValid) {
            return;
        }
        synchronized (surfaceLock) {
            if (!surfaceValid || holder == null) {
                return; // surface 破棄済み or 未接続
            }
            Canvas c = holder.lockCanvas();
            if (c == null) {
                return;
            }
            try {
                c.drawColor(Color.WHITE);
                c.drawBitmap(bitmap, 0f, bandY0 - scrollY, null);
            } finally {
                holder.unlockCanvasAndPost(c);
            }
        }
    }

    private void clampScroll() {
        int max = Math.max(0, pageH - viewHeight());
        if (scrollY < 0) {
            scrollY = 0;
        } else if (scrollY > max) {
            scrollY = max;
        }
    }

    private int viewHeight() {
        synchronized (surfaceLock) {
            if (holder == null) {
                return pageH;
            }
            return holder.getSurfaceFrame().height();
        }
    }

    private void notifyNavigated(final int code) {
        final Listener l = listener;
        if (l == null) {
            return;
        }
        final boolean truncated = NativeEngine.frameTruncated(handle);
        final boolean postResult = NativeEngine.isPostResult(handle);
        byte[] title = NativeEngine.currentTitleUtf8(handle);
        byte[] url = NativeEngine.currentUrlUtf8(handle);
        final String t = (title == null) ? "" : new String(title, StandardCharsets.UTF_8);
        final String u = (url == null) ? "" : new String(url, StandardCharsets.UTF_8);
        mainHandler.post(() -> l.onNavigated(u, t, code, truncated, postResult));
    }

    /**
     * 現在 Frame の動画オーバーレイ矩形を pull し、UI へ通知する。engine thread 上で count→各 index を
     * 引くため index 空間は安定（同一 render 後・単一スレッド契約）。main へは immutable な
     * {@link VideoInfo} List だけを渡す（Session を main で触らせない）。
     */
    private void notifyVideos() {
        final Listener l = listener;
        if (l == null) {
            return;
        }
        final List<VideoInfo> immutable = pullVideos();
        mainHandler.post(() -> l.onVideos(immutable)); // 破壊的 rebuild（navigate/rerender）
    }

    /**
     * 画像取得後の非破壊な動画オーバーレイ矩形更新（architecture/01 §9・onVideos の rebuild と対比）。
     * 同じ pull を通すが post 先が onVideoRects＝構造同一なら矩形だけ差し替えて再生状態を保つ。
     */
    private void notifyVideoRects() {
        final Listener l = listener;
        if (l == null) {
            return;
        }
        final List<VideoInfo> immutable = pullVideos();
        mainHandler.post(() -> l.onVideoRects(immutable));
    }

    /**
     * 現在 Frame の動画オーバーレイ矩形を pull し immutable な {@link VideoInfo} List を返す
     * （engine thread 上で count→各 index を引くため index 空間は安定・単一スレッド契約）。
     * notifyVideos（rebuild）と notifyVideoRects（非破壊更新）が同一 pull／同一フィルタを共有する
     * （範囲外/未解決 skip の二重管理を避ける・設計レビュー Nit 回収）。
     */
    private List<VideoInfo> pullVideos() {
        int n = NativeEngine.frameVideoCount(handle);
        final List<VideoInfo> videos = new ArrayList<>(n);
        for (int i = 0; i < n; i++) {
            int[] r = NativeEngine.frameVideoRect(handle, i);
            byte[] src = NativeEngine.frameVideoSrc(handle, i);
            if (r == null || r.length != 4 || src == null) {
                continue; // 範囲外/未解決は載せない（src 無し video は engine 側で既に除外済み）
            }
            byte[] poster = NativeEngine.frameVideoPoster(handle, i);
            String posterStr = (poster == null) ? null : new String(poster, StandardCharsets.UTF_8);
            videos.add(new VideoInfo(
                    r[0], r[1], r[2], r[3],
                    new String(src, StandardCharsets.UTF_8), posterStr));
        }
        return Collections.unmodifiableList(videos);
    }

    /**
     * 現在 doc の画像候補 manifest を pull し immutable な {@link ImageCandidate} List を返す
     * （engine thread 上で count→各 index を引くため index 空間は安定・pullVideos と同型）。
     * URL が null（範囲外/無効）の要素は載せない（count と index の間で doc が変わらない単一
     * スレッド契約下では起きないが防御的に skip）。
     */
    private List<ImageCandidate> pullImageManifest() {
        if (handle == 0) {
            return Collections.emptyList();
        }
        int n = NativeEngine.imageManifestCount(handle);
        final List<ImageCandidate> out = new ArrayList<>(n);
        for (int i = 0; i < n; i++) {
            int node = NativeEngine.imageManifestNode(handle, i);
            byte[] url = NativeEngine.imageManifestUrl(handle, i);
            if (node < 0 || url == null) {
                continue; // 範囲外/無効は載せない
            }
            out.add(new ImageCandidate(node, new String(url, StandardCharsets.UTF_8)));
        }
        return Collections.unmodifiableList(out);
    }

    /** 現在の scrollY（物理 px）を UI へ通知（動画オーバーレイ追従用・値のコピーのみ渡す）。 */
    private void notifyScroll() {
        final Listener l = listener;
        if (l == null) {
            return;
        }
        final int sy = scrollY;
        mainHandler.post(() -> l.onScroll(sy));
    }

    /** create 失敗（handle=0）で navigate/rerender されたとき、白画面のままにせず UI へ通知する。 */
    private void notifyEngineUnavailable() {
        Log.e(TAG, "engine unavailable (handle=0・フォント読込失敗の可能性)");
        final Listener l = listener;
        if (l != null) {
            mainHandler.post(() ->
                    l.onNavigated("", "エンジン初期化に失敗しました", CODE_ENGINE_UNAVAILABLE, false, false));
        }
    }
}
