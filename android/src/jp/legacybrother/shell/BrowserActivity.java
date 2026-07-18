package jp.legacybrother.shell;

import android.app.Activity;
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
import android.widget.LinearLayout;

/**
 * 単一 Activity のブラウザ UI（roadmap/02 §Java shell 層）。
 * 上部バー（URL 入力＋Go）＋ SurfaceView。描画・ヒットテストは {@link EngineThread} に委譲する。
 * engine thread と Session は {@link BrowserApp}（Application）が保持し、回転で破棄されない。
 */
public final class BrowserActivity extends Activity
        implements SurfaceHolder.Callback, EngineThread.Listener {
    private static final String TAG = "legacy_brother";
    private static final String INITIAL_URL = "http://example.com/";

    private BrowserApp app;
    private EngineThread engine;
    private EditText addressBar;
    private SurfaceView surfaceView;
    private GestureDetector gestures;

    private float scale = 1f;
    private int cssWidth = 1;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        app = (BrowserApp) getApplication();
        engine = app.engine();
        engine.setListener(this);
        scale = getResources().getDisplayMetrics().density;

        setContentView(buildUi());

        gestures = new GestureDetector(this, new GestureDetector.SimpleOnGestureListener() {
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

        Button goButton = new Button(this);
        goButton.setText("Go");
        goButton.setOnClickListener(v -> go());

        bar.addView(addressBar);
        bar.addView(goButton);

        surfaceView = new SurfaceView(this);
        surfaceView.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        surfaceView.getHolder().addCallback(this);
        surfaceView.setOnTouchListener((v, event) -> gestures.onTouchEvent(event));

        root.addView(bar);
        root.addView(surfaceView);
        root.setGravity(Gravity.TOP);
        return root;
    }

    private void go() {
        String url = addressBar.getText().toString().trim();
        if (!url.isEmpty()) {
            loadUrl(url, true);
        }
    }

    /** 新規ナビゲーションは pushHistory=true、BACK からの復帰は false（push しない）。 */
    private void loadUrl(String url, boolean pushHistory) {
        if (pushHistory) {
            app.pushForNavigation();
        }
        engine.navigate(url, cssWidth, scale);
    }

    @Override
    public void onBackPressed() {
        String url = app.popBack();
        if (url != null) {
            loadUrl(url, false); // 戻る先へ push せず navigate
        } else {
            super.onBackPressed(); // スタック空＝アプリ終了
        }
    }

    // ---- SurfaceHolder.Callback ----

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        engine.attachSurface(holder);
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        engine.attachSurface(holder);
        // cssWidth = round(surfaceWidth / density)・scale = density（roadmap/02:152）。
        cssWidth = Math.max(1, Math.round(width / scale));
        if (app.currentUrl() == null) {
            loadUrl(INITIAL_URL, true); // 初回ロード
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
    public void onNavigated(String url, String title, int code, boolean truncated, int contentHeight) {
        app.setCurrentUrl(url);
        if (!url.isEmpty()) {
            addressBar.setText(url);
        }
        setTitle(title.isEmpty() ? "legacy_brother" : title);
        if (code < 0) {
            Log.e(TAG, "navigate error code=" + code + " url=" + url);
        }
    }

    @Override
    public void onLink(String href) {
        if (href != null) {
            loadUrl(href, true);
        }
    }
}
