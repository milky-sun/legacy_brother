package jp.legacybrother.shell;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.text.InputType;
import android.util.Log;
import android.view.GestureDetector;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;

/**
 * 単一 Activity のブラウザ UI（roadmap/02 §Java shell 層）。
 * 上部バー（URL 入力＋Go）＋ SurfaceView。描画・ヒットテストは {@link EngineThread} に委譲する。
 * engine thread と Session は {@link BrowserApp}（Application）が保持し、回転で破棄されない。
 */
public final class BrowserActivity extends Activity
        implements SurfaceHolder.Callback, EngineThread.Listener, LoadingPanel.Host {
    private static final String TAG = "legacy_brother";
    private static final String INITIAL_URL = "http://example.com/";

    private BrowserApp app;
    private EngineThread engine;
    private EditText addressBar;
    private SurfaceView surfaceView;
    private FrameLayout contentFrame;
    private VideoOverlayManager videoOverlays;
    private LoadingPanel loadingPanel;
    private GestureDetector gestures;

    private float scale = 1f;
    private int cssWidth = 1;
    // 動画オーバーレイ配置に使う最新スクロール量（engine thread から onScroll で受ける）。
    private int lastScrollY;
    // onDestroy 済みフラグ。engine thread が post 済みの onVideos/onScroll が破棄後に走っても
    // 破棄済み manager 上へオーバーレイを再構築しない（リーク/破棄済み Activity 再生防止・Major-2）。
    private boolean destroyed;
    // 発行〜onNavigated 到達までの二重ナビゲーション（重複 push・二重初回ロード）を抑止する。
    private boolean navInFlight;

    /**
     * この Activity インスタンスがまだロードしていない起動 URL（VIEW インテント由来）。
     * surfaceChanged が消費する（Surface が出来るまでロードできないため）。
     * <p>回転（savedInstanceState != null）では設定しない＝再取得しない。
     */
    private String pendingUrl;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        app = (BrowserApp) getApplication();
        engine = app.engine();
        engine.setListener(this);
        scale = getResources().getDisplayMetrics().density;
        // VIEW インテントの URL は**この時点で控える**。surfaceChanged の
        // 「currentUrl == null なら初回ロード」だけに頼ると、戻るで Activity を破棄した後
        // （プロセスはキャッシュ生存で currentUrl が残る）に他アプリのリンクを踏んだとき、
        // rerender に落ちて**古いページが出る**（コードレビュー M-1）。
        // 回転は savedInstanceState != null ゆえ控えない＝再取得しない。
        if (savedInstanceState == null) {
            pendingUrl = urlFromIntent(getIntent(), null);
        }

        setContentView(buildUi());

        gestures = new GestureDetector(this, new GestureDetector.SimpleOnGestureListener() {
            @Override
            public boolean onDown(MotionEvent e) {
                // ACTION_DOWN を消費しないと後続の MOVE/UP がリスナへ届かず
                // onScroll/onSingleTapUp が発火しない（SimpleOnGestureListener の既定 onDown=false）。
                return true;
            }

            @Override
            public boolean onScroll(MotionEvent e1, MotionEvent e2, float dx, float dy) {
                engine.scrollBy(Math.round(dy)); // dy=old-new＝下スクロールで正
                return true;
            }

            @Override
            public boolean onSingleTapUp(MotionEvent e) {
                engine.hitLink(Math.round(e.getX()), Math.round(e.getY()));
                return true;
            }
        });
    }

    private View buildUi() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // app_icon（左端）＝この site の読み込み制御パネルを開閉する（roadmap/22 §2）。
        // Go ボタンは撤去し navigate はアドレスバーの IME action へ一本化（機能欠落なし・§2 Nit）。
        Button appIcon = new Button(this);
        appIcon.setText("≡");
        appIcon.setOnClickListener(v -> togglePanel());

        // リロード（HTTP キャッシュを強制検証）＝キャッシュ導入で必要になった回復導線
        // （fresh な誤エントリを掴んだとき、これが無いとアプリのデータ削除しか手が無い）。
        Button reloadButton = new Button(this);
        reloadButton.setText("⟳");
        reloadButton.setOnClickListener(v -> reloadCurrent());

        addressBar = new EditText(this);
        addressBar.setInputType(InputType.TYPE_TEXT_VARIATION_URI);
        addressBar.setSingleLine(true);
        addressBar.setImeOptions(EditorInfo.IME_ACTION_GO);
        addressBar.setText(INITIAL_URL);
        LinearLayout.LayoutParams addrLp = new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        addressBar.setLayoutParams(addrLp);
        addressBar.setOnEditorActionListener((v, actionId, ev) -> {
            if (actionId == EditorInfo.IME_ACTION_GO) {
                go();
                return true;
            }
            return false;
        });

        bar.addView(appIcon);
        bar.addView(reloadButton);
        bar.addView(addressBar);

        // content 領域は FrameLayout（第1子＝描画 SurfaceView・以降に動画オーバーレイを重ねる）。
        contentFrame = new FrameLayout(this);
        contentFrame.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        surfaceView = new SurfaceView(this);
        surfaceView.setLayoutParams(new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        surfaceView.getHolder().addCallback(this);
        surfaceView.setOnTouchListener((v, event) -> gestures.onTouchEvent(event));
        contentFrame.addView(surfaceView);

        videoOverlays = new VideoOverlayManager(contentFrame);
        // 読み込みパネル（overlay ボトムシート）は SurfaceView/動画 overlay の上に重ねる（roadmap/22 §2）。
        loadingPanel = new LoadingPanel(contentFrame, this);

        root.addView(bar);
        root.addView(contentFrame);
        root.setGravity(Gravity.TOP);
        return root;
    }

    private void go() {
        String url = addressBar.getText().toString().trim();
        if (!url.isEmpty()) {
            loadUrl(url, true);
        }
    }

    /**
     * リロード＝現在ページを HTTP キャッシュの強制検証つきで再取得（roadmap/06 §7）。
     * 履歴には積まない（同じページ）。現在 URL 未確定ならアドレスバーの値を使う。
     */
    private void reloadCurrent() {
        String url = app.currentUrl();
        if (url == null || url.isEmpty()) {
            url = addressBar.getText().toString().trim();
        }
        if (url.isEmpty() || navInFlight) {
            return;
        }
        loadingPanel.hide();
        navInFlight = true;
        engine.reload(url, cssWidth, scale);
    }

    /** app_icon タップ＝読み込みパネルの開閉。開く時に現ページの画像 manifest を要求する。 */
    private void togglePanel() {
        if (loadingPanel.isVisible()) {
            loadingPanel.hide();
        } else {
            loadingPanel.show();
            engine.requestImageManifest(); // 応答は onImageManifest（メインスレッド）
        }
    }

    /**
     * 新規ナビゲーションは pushHistory=true、BACK からの復帰は false（push しない）。
     * 戻り＝**受理したか**（ロード中は無視するので false）。呼び手は受理されたときだけ
     * アドレスバー等の UI を更新する（ロードしていない URL を表示しない）。
     */
    private boolean loadUrl(String url, boolean pushHistory) {
        if (navInFlight) {
            return false; // ロード中の二重発行は無視（重複 push・二重初回ロード防止）
        }
        loadingPanel.hide(); // 新ナビゲーション開始でパネルを閉じる（古い候補の表示を残さない）
        if (pushHistory) {
            app.pushForNavigation();
        }
        navInFlight = true;
        engine.navigate(url, cssWidth, scale);
        return true;
    }

    @Override
    public void onBackPressed() {
        if (navInFlight) {
            return; // ロード中は戻る操作を無視（back スタックを消費しない）
        }
        String url = app.popBack();
        if (url != null) {
            loadUrl(url, false); // 戻る先へ push せず navigate
        } else {
            super.onBackPressed(); // スタック空＝アプリ終了
        }
    }

    @Override
    protected void onPause() {
        videoOverlays.pauseAll(); // バックグラウンドでは再生停止（省電力・音声解放）
        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();
        videoOverlays.resumeVisible(); // 復帰で可視オーバーレイの自動ループを再開
    }

    @Override
    protected void onDestroy() {
        destroyed = true; // 以後 onVideos/onScroll が走っても再構築しない（Major-2）
        engine.clearListenerIf(this); // 破棄済み Activity への callback を防ぐ
        videoOverlays.clear(); // MediaPlayer/Surface を release（リーク防止）
        super.onDestroy();
    }

    // ---- SurfaceHolder.Callback ----

    /**
     * インテントの URL（{@code ACTION_VIEW} の data）を取り出す。無ければ {@code fallback}。
     * http/https 以外はマニフェストの filter で来ないが、直接起動もあり得るので scheme を確認する。
     */
    private static String urlFromIntent(Intent intent, String fallback) {
        if (intent == null || intent.getData() == null) {
            return fallback;
        }
        String url = intent.getData().toString();
        if (url.startsWith("http://") || url.startsWith("https://")) {
            return url;
        }
        return fallback;
    }

    /**
     * 起動中に別の URL インテントを受けたとき（singleTop）＝そのページへ遷移する。
     * 履歴には積む（他アプリからの遷移も「戻る」で戻れる）。
     */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String url = urlFromIntent(intent, null);
        // ロード中は loadUrl が無視するので、**受理されたときだけ**アドレスバーを更新する
        // （ロードしていない URL を表示すると嘘になる＝コードレビュー m-5）。
        if (url != null && loadUrl(url, true)) {
            addressBar.setText(url);
        }
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        engine.attachSurface(holder);
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        engine.attachSurface(holder);
        // cssWidth = round(surfaceWidth / density)・scale = density（roadmap/02:152）。
        cssWidth = Math.max(1, Math.round(width / scale));
        if (pendingUrl != null) {
            String url = pendingUrl;
            pendingUrl = null; // 1 回だけ消費（回転で再ロードしない）
            addressBar.setText(url);
            loadUrl(url, true); // 他アプリからの遷移も履歴に積む（戻るで前ページへ）
        } else if (app.currentUrl() == null) {
            loadUrl(INITIAL_URL, true); // 初回ロード（ランチャー起動）
        } else {
            engine.rerender(cssWidth, scale); // 回転・幅変更＝再レイアウトのみ
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        // in-flight blit を待って holder をクリア（握手・以後 lockCanvas しない）。
        engine.detachSurface();
    }

    // ---- EngineThread.Listener（メインスレッド）----

    @Override
    public void onNavigated(String url, String title, int code, boolean truncated) {
        navInFlight = false;
        if (!url.isEmpty()) {
            app.setCurrentUrl(url);
            addressBar.setText(url);
        }
        String shown = title.isEmpty() ? "legacy_brother" : title;
        if (truncated) {
            shown = shown + "（一部のみ表示）"; // 高さ上限で切り詰め＝内容が途中で切れている
        }
        setTitle(shown);
        if (code < 0) {
            Log.e(TAG, "navigate error code=" + code + " url=" + url);
        }
    }

    @Override
    public void onLink(String href, int anchorY, int imageNode, int pageX, int pageY) {
        if (destroyed) {
            return; // 破棄後に届いた遅延 hitLink post は無視（onVideos/onScroll と対称・Nit）
        }
        // 1 タップの解決順＝link → anchor → video → image（roadmap/13・20・動画 §9 と同居）。
        // 各 hit 領域は互いに素だが documented 順序を保つ。
        if (href != null) {
            loadUrl(href, true); // link 優先（link 内動画/画像はここで遷移＝取得/トグルしない）
            return;
        }
        // 同一ページアンカー（#foo）＝絶対スクロール（navigate しない＝reload 退行防止・roadmap/13）。
        if (anchorY >= 0) {
            engine.scrollTo(anchorY);
            return;
        }
        // 裸動画（link 矩形なし）のタップ＝play/pause トグル（roadmap/03 §9.2）。ヒットしたら消費。
        if (videoOverlays.togglePlaybackAt(pageX, pageY)) {
            return;
        }
        // 未取得画像プレースホルダのタップ＝当該画像だけ取得（roadmap/20）。
        if (imageNode >= 0) {
            engine.loadImage(imageNode, cssWidth, scale);
        }
    }

    @Override
    public void onVideos(java.util.List<VideoInfo> videos) {
        if (destroyed) {
            return; // 破棄後に届いた post は無視（Major-2）
        }
        // 最新 scrollY（onScroll 先着で更新済み）で初期配置まで行う。
        videoOverlays.setVideos(videos, lastScrollY);
    }

    @Override
    public void onScroll(int scrollY) {
        lastScrollY = scrollY;
        if (destroyed) {
            return;
        }
        videoOverlays.reposition(scrollY);
    }

    @Override
    public void onVideoRects(java.util.List<VideoInfo> videos) {
        if (destroyed) {
            return; // 破棄後に届いた post は無視（onVideos/onScroll と対称）
        }
        // 画像取得の reflow に伴う動画矩形の非破壊更新（再生/音声/pause 状態を保つ・roadmap/20）。
        videoOverlays.updateRects(videos, lastScrollY);
    }

    @Override
    public void onImageManifest(java.util.List<ImageCandidate> candidates) {
        if (destroyed) {
            return; // 破棄後に届いた post は無視（他 callback と対称）
        }
        // パネルが閉じられていても差し替えは無害（次回開いた時に見える）。
        loadingPanel.setCandidates(candidates);
    }

    // ---- LoadingPanel.Host（メインスレッド・roadmap/22 §3 loading-panel）----

    @Override
    public void onLoadImage(int node) {
        if (destroyed) {
            return;
        }
        engine.loadImage(node, cssWidth, scale); // 既存 placeholder タップと同経路
    }

    @Override
    public void onLoadAllImages(int[] nodes) {
        if (destroyed) {
            return;
        }
        engine.loadImages(nodes, cssWidth, scale); // バッチ取得（1 render）
    }
}
