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
import java.nio.charset.StandardCharsets;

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

    /** egress gate 停止＝同意ページ表示中（native の session.rs と対の値）。 */
    private static final int CODE_EGRESS_BLOCKED = -10;

    /** egress 同意で「やめる」＝画面は同意ページのまま（gate 前ページを再取得する）。 */
    private static final int CODE_EGRESS_CANCELLED = -12;

    /** フォームの POST を送らなかった（画面は今のページのまま・履歴を積まない）。 */
    private static final int CODE_NOT_SENT = -13;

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
        addressBar.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        addressBar.setSingleLine(true);
        addressBar.setImeOptions(EditorInfo.IME_ACTION_GO);
        // Activity 再生成（回転）でも現在 URL を保つ。`app.currentUrl()` は Application scope なので
        // 生き残る。⚠️ 同意ページ表示中は `onNavigated` が URL を反映しない（BLOCKED 枝）ため、
        // ここで初期化しないとアドレスバーだけ INITIAL_URL に戻る（実機検証 2026-08-29 で検出）。
        String initial = app.currentUrl();
        addressBar.setText(initial == null || initial.isEmpty() ? INITIAL_URL : initial);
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

    /** アドレスバーの文字を解釈して移動する（URL なら scheme を補い、それ以外は検索＝native の shellmin::address）。 */
    private void go() {
        String typed = addressBar.getText().toString();
        byte[] u = NativeEngine.typedUrlUtf8(typed.getBytes(StandardCharsets.UTF_8));
        if (u == null) {
            return;
        }
        String url = new String(u, StandardCharsets.UTF_8);
        if (loadUrl(url, true)) {
            addressBar.setText(url);
        }
    }

    /**
     * リロード＝現在ページを HTTP キャッシュの強制検証つきで再取得（architecture/02 §5.6）。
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
        if (app.currentPost()) {
            restoreUrl(url, true); // POST の結果は取り直さない（知らせを出す）
            return;
        }
        loadingPanel.hide();
        // `loadUrl` を通らない経路なので pendingPush を明示的に落とす（前のナビの取りこぼしが
        // 残っていると reload の着地で余計な履歴が積まれる＝コードレビュー MI-4）。
        app.setPendingPush(false);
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
            engine.requestImageAlwaysState(); // 応答は onImageAlwaysState（同上）
        }
    }

    /**
     * 新規ナビゲーションは pushHistory=true、BACK からの復帰は false（push しない）。
     * 戻り＝**受理したか**（ロード中は無視するので false）。呼び手は受理されたときだけ
     * アドレスバー等の UI を更新する（ロードしていない URL を表示しない）。
     */
    private boolean loadUrl(String url, boolean pushHistory) {
        return loadUrl(url, pushHistory, 0);
    }

    /**
     * fromDoc＝ページの中のリンク・フォームからの移動で、タップしたときの文書の通し番号（その
     * 文書が今も表示中なら native が参照元にする＝Referer・architecture/02 §6.6）。入力・ブックマーク・
     * 戻るは 0（参照元なし）。
     */
    /**
     * 戻る・復帰（push しない）。post＝その履歴がフォームの送信（POST）の結果なら、取り直さず
     * 知らせを出す（POST の再送も、黙った GET もしない・architecture/02 §6.6）。
     */
    private boolean restoreUrl(String url, boolean post) {
        if (!post) {
            return loadUrl(url, false);
        }
        if (navInFlight) {
            return false;
        }
        loadingPanel.hide();
        app.setPendingPush(false);
        navInFlight = true;
        engine.showPostNotice(url, cssWidth, scale);
        return true;
    }

    private boolean loadUrl(String url, boolean pushHistory, int fromDoc) {
        if (navInFlight) {
            return false; // ロード中の二重発行は無視（重複 push・二重初回ロード防止）
        }
        loadingPanel.hide(); // 新ナビゲーション開始でパネルを閉じる（古い候補の表示を残さない）
        // **着地してから積む**（implement/35 §1.5）: gate で着地しなかったナビが戻るスタックに
        // 幽霊エントリを残さないよう、push は onNavigated へ遅延する。
        app.setPendingPush(pushHistory);
        navInFlight = true;
        if (pushHistory && fromDoc != 0) {
            engine.navigateFromPage(url, fromDoc, cssWidth, scale);
        } else if (pushHistory) {
            engine.navigate(url, cssWidth, scale);
        } else {
            // BACK／egress cancel 後の復帰は**新しい訪問ではない**ので閲覧履歴に記録しない
            // （host shell の back()/forward() と同じ意味論・implement/37 §2.2）。
            // push 性は Java が持っているので、判断を**発火側で確定**して native へ渡す。
            engine.navigateRestore(url, cssWidth, scale);
        }
        return true;
    }

    @Override
    public void onBackPressed() {
        if (navInFlight) {
            return; // ロード中は戻る操作を無視（back スタックを消費しない）
        }
        if (app.isEgressShown()) {
            // 同意ページでの BACK は「やめる」と同義（Android のダイアログ作法）。
            // pop しない——gate ナビは履歴を積んでいないので、pop すると gate 前ページを飛ばして
            // その 1 つ前へ行き、gate 前ページが履歴からも消える。
            app.setEgressShown(false);
            String back = app.currentUrl();
            if (back == null || back.isEmpty()) {
                back = INITIAL_URL;
            }
            if (restoreUrl(back, app.currentPost())) {
                app.setRestoreScroll(true);
            }
            return;
        }
        BrowserApp.BackEntry e = app.popBack();
        if (e != null) {
            restoreUrl(e.url, e.post); // 戻る先へ push せず navigate（POST の結果なら知らせ）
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
        } else if (app.currentUrl() == null && !app.isEgressShown()) {
            loadUrl(INITIAL_URL, true); // 初回ロード（ランチャー起動）
        } else {
            // ⚠️ 初回ナビが gate された状態（currentUrl == null かつ同意ページ表示中）でも
            // ここへ来る＝再生成された surface へ blit するため rerender が必要（撃たないと白画面）。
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
    public void onNavigated(String url, String title, int code, boolean truncated, boolean postResult) {
        // **この通知がナビゲーション由来か再レイアウト（rerender）由来か**。rerender は
        // loadUrl を通らないので navInFlight を立てない。同意ページ表示中の回転・HOME 復帰は
        // rerender→CODE_EGRESS_BLOCKED で再入するため、この区別が無いと gate の退避値
        // （gatePush）を「ナビでない通知」が上書きしてしまう（コードレビュー MA-1）。
        boolean fromNavigation = navInFlight;
        navInFlight = false;
        // pendingPush は必ず先頭で消費する（cancel 経路で持ち越すと再取得先自身を積んでしまう）。
        boolean push = app.takePendingPush();
        if (code == CODE_EGRESS_BLOCKED) {
            // 同意ページ表示中: URL 反映も履歴も**しない**（アドレスバーは gate 前 URL のまま）。
            // scroll 退避は false→true の遷移のときだけ（回転で rerender が再び BLOCKED を返すため、
            // 毎回退避すると gate 後の scrollY=0 で上書きされて復元が無意味になる）。
            if (!app.isEgressShown()) {
                app.setSavedScrollY(lastScrollY);
            }
            // gate で中断したナビの push 性を退避する（決定リンクが onLink で引き継ぐ）。捨てると、
            // BACK 由来や ⟳ 由来（push しないナビ）が gate された後の着地で**余計な履歴が積まれる**。
            // ⚠️ **ナビ由来の通知でだけ書く**——rerender 由来（回転・復帰）では push が常に false
            // （pendingPush は最初の gate で消費済み）で、書くと退避値が潰れて逆に**履歴が
            // 1 ページ消える**（コードレビュー MA-1・実機は「リンクで gate→回転→許可→BACK」で再現）。
            if (fromNavigation) {
                app.setGatePush(push);
            }
            app.setEgressShown(true);
            // cancel の再取得**自身が gate した**場合、この枝で早期 return するため、
            // 復元フラグを落としておかないと次に着地した別ページへ scrollTo が飛ぶ。
            app.setRestoreScroll(false);
            setTitle(title.isEmpty() ? "legacy_brother" : title);
            return;
        }
        if (code == CODE_EGRESS_CANCELLED) {
            // 「やめる」＝画面は同意ページのまま native から戻る。**URL 反映も push もせず**
            // gate 前ページを再取得する（app.currentUrl() は URL 反映より前に読む）。
            app.setEgressShown(false);
            String back = app.currentUrl();
            if (back == null || back.isEmpty()) {
                back = INITIAL_URL; // 初回ナビが gate された場合の脱出先
            }
            if (restoreUrl(back, app.currentPost())) {
                app.setRestoreScroll(true); // 受理されたときだけ復元する
            }
            return;
        }
        if (code == CODE_NOT_SENT) {
            // フォームの POST を送らなかった（押した文書が替わっていた）: 画面は今のページのまま。
            // URL も履歴も変えない（積むと同じページが戻るの履歴に 2 つ並ぶ・レビュー m-5）
            return;
        }
        app.setEgressShown(false);
        if (!url.isEmpty()) {
            // **このナビ自身の push 性だけを見る**。決定リンクのナビは onLink が
            // gatePush を引き継がせているので、ここで gate を特別扱いする必要は無い
            // （特別扱いすると、同意ページから ≡ パネル・アドレスバーで離脱したときに
            // 中断中のナビの push 性が誤適用され、履歴が 1 ページ消える＝implement/36 §1.7）。
            // push は setCurrentUrl より**前**（pushForNavigation は「現在 URL」を積むため）。
            if (push) {
                app.pushForNavigation();
            }
            app.setCurrentUrl(url, postResult);
            addressBar.setText(url);
        }
        if (app.isRestoreScroll()) {
            app.setRestoreScroll(false);
            engine.scrollTo(app.savedScrollY()); // 再 render せず blit のみ
        }
        String shown = title.isEmpty() ? "legacy_brother" : title;
        if (truncated) {
            shown = shown + "（一部のみ表示）"; // 高さ上限で切り詰め＝内容が途中で切れている
        }
        setTitle(shown);
        if (code < 0) {
            Log.e(TAG, "navigate error code=" + code + " url=" + EngineThread.redactQuery(url));
        }
    }

    /**
     * ≡ パネルからの内部ページ・決定リンク遷移（{@code about:network} / {@code about:cookies} /
     * {@code about:bookmarks} / {@code about:history} / {@code about:bookmark/add}）。
     * ページ本体は native が {@code pagemin} で組む（Java 側に表は無い＝host と同じページ）。
     * <p>⚠️ 綴りのずれ方で失敗の見え方が違う: <b>一覧ページ</b>（{@code about:bookmarks} 等）は
     * ずれるとエラーページで大きく失敗するが、<b>決定リンク</b>（{@code about:bookmark/...}）は
     * prefix さえ合っていれば native 側が「不正形＝安全 no-op で一覧へ」に倒すため、
     * <b>押せるのに効かない</b>形で黙って壊れる（architecture/01 §7 で塞いだ欠陥と同形）。
     * ∴ 綴りは Java 側で持たず、`pagemin` の定数と一致することを
     * {@code hal-android} の {@code java_entry_urls_match_pagemin_constants} が固定する。
     * <p>ロード中（{@code navInFlight}）は {@code loadUrl} が false を返し、パネルも閉じない
     * ＝「何も起きていない」ことが見えるので、そのまま何もしない。
     */
    @Override
    public void onOpenPage(String url) {
        if (destroyed) {
            return;
        }
        loadUrl(url, true);
    }

    /**
     * ≡ パネルの「常に画像取得」トグル（per-site・永続）。判定・掃除・blacklist 尊重は
     * native 側（`shellmin`）で、Java は真偽 1 個を受け取ってラベルにするだけ。
     * <p>**ページ遷移を伴わない**——画像を見るための設定でページから離れないため、
     * 決定リンクでなく狭い JNI 操作にした（implement/37 §2.5）。
     */
    @Override
    public void onToggleImageAlways() {
        if (destroyed) {
            return;
        }
        engine.toggleImageAlways(cssWidth, scale); // 応答は onImageAlwaysState
    }

    @Override
    public void onLink(String href, int anchorY, int imageNode, int controlNode, int docSerial,
            int pageX, int pageY) {
        if (destroyed) {
            return; // 破棄後に届いた遅延 hitLink post は無視（onVideos/onScroll と対称・Nit）
        }
        // 1 タップの解決順＝link → anchor → video → image（roadmap/13・20・動画 §9 と同居）。
        // 各 hit 領域は互いに素だが documented 順序を保つ。
        if (href != null) {
            // 同意ページ上のリンク＝決定リンクは「gate で中断したナビの再開」なので、
            // **中断中のナビの push 性を引き継ぐ**（常に true で積むと BACK 由来・⟳ 由来の
            // ナビが gate された後の着地で余計な履歴が増える＝コードレビュー MI-2）。
            // 再 gate されても BLOCKED 枝が同じ値を gatePush へ書き戻すので連鎖しても保たれる。
            boolean push = app.isEgressShown() ? app.isGatePush() : true;
            loadUrl(href, push, docSerial); // link 優先（link 内動画/画像はここで遷移＝取得/トグルしない）
            return;
        }
        // 同一ページアンカー（#foo）＝絶対スクロール（navigate しない＝reload 退行防止・roadmap/13）。
        if (anchorY >= 0) {
            engine.scrollTo(anchorY);
            return;
        }
        // フォーム部品（architecture/01 §4 forms-get）。判定は engine（host と同じ）。
        if (controlNode >= 0) {
            if (navInFlight) {
                return; // 読込中は部品を操作しない（native も文書の通し番号で弾く・二重の守り）
            }
            engine.activateControl(docSerial, controlNode, cssWidth, scale);
            return;
        }
        // 裸動画（link 矩形なし）のタップ＝play/pause トグル（roadmap/03 §9.2）。ヒットしたら消費。
        if (videoOverlays.togglePlaybackAt(pageX, pageY)) {
            return;
        }
        // 未取得画像プレースホルダのタップ＝当該画像だけ取得（architecture/01 §9）。
        if (imageNode >= 0) {
            engine.loadImage(imageNode, cssWidth, scale);
        }
    }

    /**
     * フォームの文字入力: ダイアログで値を受け取る。「送信」は値を入れて form を送り、「OK」は値だけ
     * 入れる（IME の確定キーも送信）。判定と URL は engine。
     */
    @Override
    public void onEditControl(final int docSerial, final int node, String value, boolean password) {
        if (destroyed || navInFlight) {
            return;
        }
        final EditText field = new EditText(this);
        field.setSingleLine(true);
        field.setInputType(password
                ? InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD
                : InputType.TYPE_CLASS_TEXT);
        field.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        field.setText(value);
        field.setSelection(field.getText().length());
        final android.app.AlertDialog dialog = new android.app.AlertDialog.Builder(this)
                .setView(field)
                .setPositiveButton("送信", (d, w) ->
                        engine.setControlValue(docSerial, node, field.getText().toString(), true, cssWidth, scale))
                .setNeutralButton("OK", (d, w) ->
                        engine.setControlValue(docSerial, node, field.getText().toString(), false, cssWidth, scale))
                .setNegativeButton("取消", null)
                .create();
        field.setOnEditorActionListener((v, actionId, ev) -> {
            if (actionId == EditorInfo.IME_ACTION_SEARCH || actionId == EditorInfo.IME_ACTION_DONE) {
                engine.setControlValue(docSerial, node, field.getText().toString(), true, cssWidth, scale);
                dialog.dismiss();
                return true;
            }
            return false;
        });
        dialog.getWindow().setSoftInputMode(
                android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        dialog.show();
    }

    @Override
    public void onFormNavigate(String url, int docSerial) {
        if (destroyed) {
            return;
        }
        loadUrl(url, true, docSerial); // リンクと同じ経路（履歴・egress の gate・参照元を含む）
    }

    @Override
    public void onFormPost(String url, int docSerial) {
        if (destroyed || navInFlight) {
            engine.dropPendingPost(); // ロード中は送らない。置いた POST（body）も残さない（m-4）
            return;
        }
        loadingPanel.hide();
        app.setPendingPush(true); // 着地してから積む（loadUrl と同じ）
        navInFlight = true;
        engine.navigatePost(url, docSerial, cssWidth, scale);
    }

    @Override
    public void onFormUnsupported() {
        if (destroyed) {
            return;
        }
        android.widget.Toast.makeText(this, "このフォームは送れません（ファイルの送信・https から http への送信など）",
                android.widget.Toast.LENGTH_SHORT).show();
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
        // 画像取得の reflow に伴う動画矩形の非破壊更新（再生/音声/pause 状態を保つ・architecture/01 §9）。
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

    @Override
    public void onImageAlwaysState(int state) {
        if (destroyed) {
            return;
        }
        loadingPanel.setImageAlwaysState(state);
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
