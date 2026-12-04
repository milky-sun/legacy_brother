package jp.legacybrother.shell;

import android.graphics.Color;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.util.List;

/**
 * 読み込みパネル（overlay ボトムシート・roadmap/22 §2・loading-panel = policy-panel 第1増分）。
 *
 * <p>app_icon タップで {@code contentFrame} の子として下からせり上がる（背後のページは描画継続＝
 * ユーザー確定の overlay 形式）。動画オーバーレイ（{@link VideoOverlayManager}）と同じく通常 View
 * として SurfaceView コンテンツの上に合成される。本増分は **Loading タブ（画像）のみ**——
 * 現ページの画像候補 manifest を列挙し、per-item「取得」＋「全取得」で opt-in ローダーとして
 * 取得させる（本文リストは画像のみ。診断/設定は下記の入口ボタン 2 つ）（roadmap/22 §3・§6 no-JS では自動取得しない＝止まっているので「Pause して選ぶ」が自明）。
 *
 * <p><b>繰り延べ（follow-up policy-store-android）</b>: 「常に全取得」の再訪保持・blacklist・
 * wildcard 昇格は Android 永続層（未実装）が要るため本増分では出さない。
 *
 * <p><b>診断/設定（closure `android-diagnostics`）</b>: roadmap/22 §2・§7.3 は Cookies/Network を
 * **パネルのタブ**として計画していたが、**内部ページ**（{@code about:network} /
 * {@code about:cookies}）として出す方式に変更した——タブにすると同じ表を Java でもう一度書くことに
 * なり host と drift するため（`pagemin` を作った理由そのもの）。パネルは**入口だけ**を担う。
 *
 * <p><b>スレッド</b>: すべて UI（メイン）スレッドからのみ触る。永続/ネイティブ資源を持たないため
 * {@link VideoOverlayManager} のような release は不要（Activity 破棄で View 階層ごと GC）。
 */
final class LoadingPanel {
    /** ボタン押下を Activity へ返すホスト（Activity が destroyed/navInFlight を見て engine へ委譲）。 */
    interface Host {
        /** 単一候補の取得（既存 placeholder タップと同じ engine.loadImage 経路）。 */
        void onLoadImage(int node);
        /** 候補の一括取得（バッチ engine.loadImages）。 */
        void onLoadAllImages(int[] nodes);
        /**
         * 内部ページ・決定リンクへの遷移（{@code about:network} / {@code about:cookies} /
         * {@code about:bookmarks} / {@code about:history} / {@code about:bookmark/add}）。
         */
        void onOpenPage(String url);
        /** 「常に画像取得」のトグル（per-site・永続。判定と適用は native 側）。 */
        void onToggleImageAlways();
    }

    /** 通信ログ（診断）ページの URL。native の {@code pagemin::NETWORK_PAGE_URL} と対の綴り。 */
    private static final String URL_NETWORK = "about:network";

    /** Cookie 設定ページの URL。native の {@code pagemin::COOKIES_PAGE_URL} と対の綴り。 */
    private static final String URL_COOKIES = "about:cookies";

    /**
     * 画像のブロック（T-11）。native の {@code pagemin::BLOCKLIST_PAGE_URL} と対の綴り。
     * 対象は「今表示しているページ」で、開く瞬間に native が控える。
     */
    private static final String URL_BLOCKLIST = "about:blocklist";

    /** ブックマーク一覧（ページ本体は native が pagemin で組む）。 */
    private static final String URL_BOOKMARKS = "about:bookmarks";

    /** 閲覧履歴。 */
    private static final String URL_HISTORY = "about:history";

    /**
     * 「このページを追加」の決定リンク。**これが無いと Android でブックマークを 1 件も作れない**
     * （一覧ページ上で押しても対象が about: なので何も起きない＝独立設計レビュー Blocker）。
     * 追加対象は「今表示しているページ」で、判定（about: の拒否・重複排除）は Rust 側。
     */
    private static final String URL_BOOKMARK_ADD = "about:bookmark/add";

    private final FrameLayout container;
    private final Host host;
    private final LinearLayout root;      // ボトムシート本体（初期 GONE）
    private final LinearLayout listBox;   // 候補行のコンテナ
    private final TextView emptyLabel;    // 候補ゼロ時の表示
    private final Button loadAllButton;
    /** 「常に画像取得」トグル（site を持たないページでは隠す）。 */
    private final Button alwaysImagesButton;

    /** 直近に表示した候補（「全取得」で使う node 配列の出所）。 */
    private List<ImageCandidate> candidates;

    LoadingPanel(FrameLayout container, Host host) {
        this.container = container;
        this.host = host;

        root = new LinearLayout(container.getContext());
        root.setOrientation(LinearLayout.VERTICAL);
        // 不透明に近い白背景（背後ページと視覚分離しつつ overlay と分かる程度）。
        root.setBackgroundColor(0xF2FFFFFF);
        root.setVisibility(View.GONE);
        // シート面の余白タッチを消費し、背後ページ（SurfaceView）へ透過してスクロールさせない。
        root.setClickable(true);
        // 画面下部の一定割合を占めるボトムシート（残り上部で背後ページが見える）。
        int screenH = container.getResources().getDisplayMetrics().heightPixels;
        int panelH = Math.max(1, (int) (screenH * 0.55f));
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, panelH, Gravity.BOTTOM);
        root.setLayoutParams(lp);
        int pad = dp(8);
        root.setPadding(pad, pad, pad, pad);

        // ヘッダ: タイトル ＋ 全取得 ＋ 閉じる。
        LinearLayout header = new LinearLayout(container.getContext());
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        TextView title = new TextView(container.getContext());
        title.setText("読み込み — 画像");
        title.setTextColor(Color.BLACK);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f);
        title.setLayoutParams(new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        title.setGravity(Gravity.CENTER_VERTICAL);

        loadAllButton = new Button(container.getContext());
        loadAllButton.setText("全取得");
        loadAllButton.setOnClickListener(v -> onLoadAll());

        Button closeButton = new Button(container.getContext());
        closeButton.setText("閉じる");
        closeButton.setOnClickListener(v -> hide());

        header.addView(title);
        header.addView(loadAllButton);
        header.addView(closeButton);

        // 候補リスト（スクロール可）。
        ScrollView scroll = new ScrollView(container.getContext());
        scroll.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        listBox = new LinearLayout(container.getContext());
        listBox.setOrientation(LinearLayout.VERTICAL);
        listBox.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        scroll.addView(listBox);

        emptyLabel = new TextView(container.getContext());
        emptyLabel.setText("画像候補はありません");
        emptyLabel.setTextColor(Color.DKGRAY);
        emptyLabel.setPadding(pad, pad, pad, pad);
        emptyLabel.setVisibility(View.GONE);

        // 診断/設定ページへの入口（roadmap/22 §2 のパネルは「この site の制御＋診断」が役割）。
        // ページ本体は native が pagemin で組む＝**Java 側に表を作らない**（host と同じページを
        // 描く＝文言・選択肢・決定リンクの綴りが drift しない・implement/36 §1.6）。
        LinearLayout tools = new LinearLayout(container.getContext());
        tools.setOrientation(LinearLayout.HORIZONTAL);
        tools.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        Button networkButton = new Button(container.getContext());
        networkButton.setText("通信ログ");
        networkButton.setOnClickListener(v -> host.onOpenPage(URL_NETWORK));

        Button cookiesButton = new Button(container.getContext());
        cookiesButton.setText("Cookie 設定");
        cookiesButton.setOnClickListener(v -> host.onOpenPage(URL_COOKIES));

        // 画像のブロック（T-11）。一覧・追加・外す・まとめるは内部ページ（pagemin）が持つ。
        // 3 つ目のボタンは短い文言にする（360dp 幅で横 1 行に収める・policyRow の注記と同じ理由）。
        Button blocklistButton = new Button(container.getContext());
        blocklistButton.setText("ブロック");
        blocklistButton.setOnClickListener(v -> host.onOpenPage(URL_BLOCKLIST));

        tools.addView(networkButton);
        tools.addView(cookiesButton);
        tools.addView(blocklistButton);

        // shell 永続状態への入口（closure `android-shell-state`）。ここも**表は Java に書かない**
        // ——一覧は内部ページ（pagemin）で、Java は遷移させるだけ。
        LinearLayout stateTools = new LinearLayout(container.getContext());
        stateTools.setOrientation(LinearLayout.HORIZONTAL);
        stateTools.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        Button addBookmarkButton = new Button(container.getContext());
        addBookmarkButton.setText("このページを追加");
        addBookmarkButton.setOnClickListener(v -> host.onOpenPage(URL_BOOKMARK_ADD));

        Button bookmarksButton = new Button(container.getContext());
        bookmarksButton.setText("ブックマーク");
        bookmarksButton.setOnClickListener(v -> host.onOpenPage(URL_BOOKMARKS));

        Button historyButton = new Button(container.getContext());
        historyButton.setText("履歴");
        historyButton.setOnClickListener(v -> host.onOpenPage(URL_HISTORY));

        stateTools.addView(addBookmarkButton);
        stateTools.addView(bookmarksButton);
        stateTools.addView(historyButton);

        // 「常に画像取得」トグル（per-site・永続）。**決定リンクにしない**——画像を見るための
        // 設定なのに押すとページから離れてしまうため、狭い JNI 操作で行う（implement/37 §2.5）。
        // 状態（ラベル）は native が返す真偽 1 個だけ＝Java はポリシーを持たない。
        // ⚠️ **独立した行に置く**——横 1 行に 4 つ並べると 360dp 幅で最後のボタンが画面外へ
        // はみ出し、実機で「押せないボタン」になる（実機検証 2026-08-29 で検出）。
        LinearLayout policyRow = new LinearLayout(container.getContext());
        policyRow.setOrientation(LinearLayout.HORIZONTAL);
        policyRow.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        alwaysImagesButton = new Button(container.getContext());
        alwaysImagesButton.setText("常に画像取得");
        alwaysImagesButton.setVisibility(View.GONE); // 状態が来るまで出さない
        alwaysImagesButton.setOnClickListener(v -> host.onToggleImageAlways());
        policyRow.addView(alwaysImagesButton);

        root.addView(header);
        root.addView(tools);
        root.addView(stateTools);
        root.addView(policyRow);
        root.addView(emptyLabel);
        root.addView(scroll);

        container.addView(root); // SurfaceView/動画 overlay の上（最後に addView）
    }

    /**
     * 「常に画像取得」の状態を反映する（1=ON／0=OFF／-1=この site には設定できない＝隠す）。
     * ラベルの真偽は native が唯一の出所（Java 側にポリシーの複製を持たない）。
     */
    void setImageAlwaysState(int state) {
        if (state < 0) {
            alwaysImagesButton.setVisibility(View.GONE);
            return;
        }
        alwaysImagesButton.setVisibility(View.VISIBLE);
        alwaysImagesButton.setText(state == 1 ? "常に画像取得: ON" : "常に画像取得: OFF");
    }

    boolean isVisible() {
        return root.getVisibility() == View.VISIBLE;
    }

    /** 表示（内容は空のまま——Activity が直後に manifest を要求し {@link #setCandidates} で埋める）。 */
    void show() {
        root.setVisibility(View.VISIBLE);
    }

    void hide() {
        root.setVisibility(View.GONE);
        // 古い候補を残さない（再オープンは manifest 応答が来るまで空表示・Minor-1 回収）。
        // emptyLabel は出さない——「候補なし」は本当に空の応答が来た時（setCandidates）だけにする。
        listBox.removeAllViews();
        candidates = null;
        emptyLabel.setVisibility(View.GONE);
        loadAllButton.setEnabled(false);
    }

    /** 候補一覧を差し替えて行を再構築する（manifest 応答＝onImageManifest から呼ぶ）。 */
    void setCandidates(List<ImageCandidate> list) {
        this.candidates = list;
        listBox.removeAllViews();
        boolean empty = (list == null || list.isEmpty());
        emptyLabel.setVisibility(empty ? View.VISIBLE : View.GONE);
        loadAllButton.setEnabled(!empty);
        if (empty) {
            return;
        }
        for (ImageCandidate c : list) {
            listBox.addView(buildRow(c));
        }
    }

    /** 1 行 = [取得] ＋ URL（省略表示）。取得押下で当該 node を取得し行を「取得済」表示に。 */
    private View buildRow(ImageCandidate c) {
        LinearLayout row = new LinearLayout(container.getContext());
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setLayoutParams(new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        int p = dp(4);
        row.setPadding(0, p, 0, p);

        Button get = new Button(container.getContext());
        get.setText("取得");

        TextView url = new TextView(container.getContext());
        url.setText(c.url);
        url.setTextColor(Color.BLACK);
        url.setSingleLine(true);
        url.setEllipsize(android.text.TextUtils.TruncateAt.MIDDLE);
        url.setLayoutParams(new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        url.setGravity(Gravity.CENTER_VERTICAL);

        get.setOnClickListener(v -> {
            host.onLoadImage(c.node);
            // 楽観的フィードバック（実状の再取得は次回パネル開閉で）。
            get.setEnabled(false);
            get.setText("取得済");
            url.setTextColor(Color.GRAY);
        });

        row.addView(get);
        row.addView(url);
        return row;
    }

    private void onLoadAll() {
        if (candidates == null || candidates.isEmpty()) {
            return;
        }
        int[] nodes = new int[candidates.size()];
        for (int i = 0; i < nodes.length; i++) {
            nodes[i] = candidates.get(i).node;
        }
        host.onLoadAllImages(nodes);
        hide();
    }

    private int dp(int v) {
        float d = container.getResources().getDisplayMetrics().density;
        return Math.round(v * d);
    }
}
