//! `hal::Net` 実装が内側に持つ **HTTP 状態の束**（Cookie jar・キャッシュの永続先・egress guard・
//! fetch ログ・対話 gate のアンカー・リロードの強制検証）。
//!
//! `HostNet`（hal-host）と `AndroidNet`（hal-android）は同じ状態を同じ意味で扱う。以前は両方が
//! 同じ本体のアクセサを持ち、片方だけ直す改修が起き得た（実際に `arm_egress_gate` の解除時の
//! 意味が両 shell でずれていた）。**解釈と適用はここに 1 つ**、OS 依存（connector・時刻・
//! 永続の byte I/O・ログの上限値）は呼び手が渡す（T-04）。
//!
//! 内部可変性（`RefCell`/`Cell`）は `Net::fetch(&self)` の trait 面を保つため。呼び手は
//! **単一スレッド**（host は単一イベントループ・Android は単一 engine thread）からだけ呼ぶ契約で、
//! 並行アクセスは構造的に無い。`state`/`jar`/`egress`/`log` は別 `RefCell` ゆえ同時に
//! `borrow_mut` しても衝突しない。

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use httpmin::spec::RequestSpec;
use httpmin::{Connector, FetchError, FetchResponse};

use crate::{
    load_jar, persist_cookie_policy, CookiePolicy, CookieView, EgressGuard, EgressPolicy, Jar,
    Mode, OnceDecision, RequestRecord, StateStore,
};

/// Net 実装の内側の HTTP 状態。`S` は永続先（`HostStorage`／`AndroidStorage`）。
///
/// fetch 本体（`Net::fetch`）は OS ごとに観測の出し方（host は file:// の記録・Android は logcat）が
/// 違うので各 Net 実装に残し、ここのフィールドを借りて組む。フィールドを公開しているのはそのため。
pub struct NetState<S: StateStore> {
    /// Cookie/キャッシュ/policy の永続先。
    pub state: RefCell<S>,
    /// Cookie jar（生成時に永続先から復元）。
    pub jar: RefCell<Jar>,
    /// egress ポリシー hook（per-destination policy＋gate 捕捉——architecture/02 §6.3）。
    pub egress: RefCell<EgressGuard>,
    /// net-inspector の fetch ログ（`about:network` が読む・記録順）。
    pub log: RefCell<Vec<RequestRecord>>,
    /// 対話 gate 対象の top-level URL（arm 済み）。fetch チェーンの起点がこれと **byte 一致**
    /// する時だけ interactive gate を有効にする（URL アンカー方式・architecture/02 §6.3）。
    armed: RefCell<Option<String>>,
    /// リロード（fresh でもキャッシュ検証を強制）。寿命は 1 ナビゲーション・解除は shell 責務。
    force_revalidate: Cell<bool>,
    /// ログの上限件数。**資源予算は OS 依存の量なので共有しない**——呼び手が渡す
    /// （host は全画像の一括取得で 1 ナビの record が多い・Android は tap-to-load で少ない）。
    max_log: usize,
}

impl<S: StateStore> NetState<S> {
    /// 永続先から Cookie jar と egress policy を復元する（Net 実装の生成時に 1 度）。
    pub fn new(store: S, now_unix: u64, max_log: usize) -> Self {
        let jar = load_jar(&store, now_unix);
        let egress = EgressGuard::load(&store);
        NetState {
            state: RefCell::new(store),
            jar: RefCell::new(jar),
            egress: RefCell::new(egress),
            log: RefCell::new(Vec::new()),
            armed: RefCell::new(None),
            force_revalidate: Cell::new(false),
            max_log,
        }
    }

    /// リロード時の強制検証を切り替える（1 ナビゲーションの間だけ true にする）。
    pub fn set_force_revalidate(&self, on: bool) {
        self.force_revalidate.set(on);
    }

    /// 今の fetch のキャッシュ方針（`set_force_revalidate` の反映）。
    pub fn mode(&self) -> Mode {
        if self.force_revalidate.get() {
            Mode::ForceRevalidate
        } else {
            Mode::Normal
        }
    }

    /// egress gate: 対話 gate 対象の top-level URL をアンカーする（`None` で解除）。
    /// shell が `engine.load` へ渡すのと **byte 同一**の URL で呼ぶ（配線不変条件）。
    ///
    /// ⚠️ **`clear_pending` は arm 時だけ**行う（stale pending の窓を閉じる）。解除時に消すと、
    /// `engine.load` が `EgressBlocked` を返した直後の解除で **gate hop の spec を消してしまい**、
    /// 同意ページの決定リンクが 1 本も出ない（Android 実機検証 2026-08-29 で検出）。
    /// `once` は消さない（決定ハンドラが再ナビ前に set 済み）。
    pub fn arm_egress_gate(&self, top_url: Option<&str>) {
        *self.armed.borrow_mut() = top_url.map(String::from);
        if top_url.is_some() {
            self.egress.borrow_mut().clear_pending();
        }
    }

    /// fetch の開始: チェーンの起点 `url` が arm 済み top-level URL と byte 一致するときだけ
    /// 対話 gate を有効にする。`engine.load` は同じ url を `net.fetch` へ素通しするので
    /// top-level だけに効き、サブリソース（CSS/画像）は非対話 strip になる。
    pub fn begin_fetch(&self, url: &str) {
        let interactive = self.armed.borrow().as_deref() == Some(url);
        self.egress.borrow_mut().interactive = interactive;
    }

    /// fetch の終了: `once` は 1-fetch 限定なので消費の有無に関わらず消し、ログを上限まで詰める。
    pub fn end_fetch(&self) {
        self.egress.borrow_mut().once = None;
        self.cap_log();
    }

    /// egress gate: 停止した hop の送出記述子を回収（1 回・以降 None——architecture/02 §6.3）。
    pub fn take_pending_request(&self) -> Option<RequestSpec> {
        self.egress.borrow_mut().take_pending()
    }

    /// egress gate: consent 決定の 1-fetch オーバーライドを set（再ナビ前に呼ぶ）。
    pub fn set_egress_once(&self, once: OnceDecision) {
        self.egress.borrow_mut().set_once(once);
    }

    /// egress gate: per-destination policy を設定して**永続**する。永続まで行わないと
    /// 「常に許可」が再起動で消える。
    pub fn set_egress_policy(&self, host: &str, policy: EgressPolicy) {
        self.egress.borrow_mut().set_policy(host, policy);
        let mut state = self.state.borrow_mut();
        self.egress.borrow_mut().persist(&mut *state);
    }

    /// cookie-policy: per-host cookie ポリシーを設定して**永続**する（architecture/02 §6.2）。
    pub fn set_cookie_policy(&self, host: &str, policy: CookiePolicy) {
        self.jar.borrow_mut().set_policy(host, policy);
        let mut state = self.state.borrow_mut();
        let mut jar = self.jar.borrow_mut();
        persist_cookie_policy(&mut *state, &mut jar);
    }

    /// 利用者が Cookie（domain, name）を送るか送らないかを選んで**永続**する（T-38）
    pub fn set_cookie_withheld(&self, domain: &str, name: &str, withheld: bool) {
        self.jar.borrow_mut().set_withheld(domain, name, withheld);
        let mut state = self.state.borrow_mut();
        let mut jar = self.jar.borrow_mut();
        persist_cookie_policy(&mut *state, &mut jar);
    }

    /// cookie-policy: 非既定ポリシーの一覧（UI 用・host 昇順）。
    pub fn cookie_policy_list(&self) -> Vec<(String, CookiePolicy)> {
        self.jar.borrow().policy_list()
    }

    /// cookie-policy: 保管 cookie のサマリ（UI 用・**値は含めない**）。
    pub fn cookie_views(&self) -> Vec<CookieView> {
        self.jar.borrow().views()
    }

    /// net-inspector: 直近 fetch ログのスナップショット（**記録順**・新しい順への並べ替えは
    /// ページ側＝`pagemin::network_page`）。
    pub fn request_log(&self) -> Vec<RequestRecord> {
        self.log.borrow().clone()
    }

    /// net-inspector: ログを空にする。
    pub fn clear_request_log(&self) {
        self.log.borrow_mut().clear();
    }

    /// request-spec forward: ログ済み／編集済み spec を再送する（architecture/02 §6.4）。
    /// cache は読まない/書かない（`crate::fetch_spec`）。egress guard は **非対話**: 再送は arm
    /// された top-level ナビでない＝cross-site 追跡 redirect は silent strip（Stop 不発＝pending
    /// 回収の再入 gate 不要）。`once` は触れない（次の arm 済み再ナビ用に温存・Stop 不発ゆえ
    /// 消費もされない）。帰結はログに残る。
    pub fn fetch_spec(
        &self,
        connector: &mut dyn Connector,
        now_unix: u64,
        spec: &RequestSpec,
    ) -> Result<FetchResponse, FetchError> {
        // 直前の armed 状態に依らず決定的に非対話へ倒す。
        self.egress.borrow_mut().interactive = false;
        let res = crate::fetch_spec(
            &mut *self.state.borrow_mut(),
            &mut self.jar.borrow_mut(),
            connector,
            now_unix,
            spec,
            Some(&mut self.log.borrow_mut()),
            Some(&mut self.egress.borrow_mut()),
        );
        self.cap_log();
        res
    }

    /// ログを上限まで詰める（超過ぶんを**先頭から**捨てる＝新しい記録を残す）。
    pub fn cap_log(&self) {
        cap_log_vec(&mut self.log.borrow_mut(), self.max_log);
    }
}

/// リングバッファの詰め（純関数＝上限を小さくして単体テストできる）。
pub fn cap_log_vec(log: &mut Vec<RequestRecord>, max: usize) {
    if log.len() > max {
        let drop = log.len() - max;
        log.drain(..drop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Disposition;

    #[derive(Default)]
    struct Mem(alloc::collections::BTreeMap<String, Vec<u8>>);
    impl StateStore for Mem {
        fn get(&self, key: &str) -> Option<Vec<u8>> {
            self.0.get(key).cloned()
        }
        fn put(&mut self, key: &str, value: &[u8]) {
            self.0.insert(String::from(key), value.to_vec());
        }
        fn remove(&mut self, key: &str) {
            self.0.remove(key);
        }
    }

    /// arm の寿命は 1 ナビゲーション: arm した URL の fetch だけ対話 gate・解除後は同じ URL でも
    /// 非対話（サブリソースの URL が偶然一致しても gate を立てない）。両 shell の共通の意味（T-05）。
    #[test]
    fn arm_makes_only_the_anchored_url_interactive_until_unarmed() {
        let n = NetState::new(Mem::default(), 0, 8);
        let u = "https://e.jp/";
        n.arm_egress_gate(Some(u));
        n.begin_fetch(u);
        assert!(n.egress.borrow().interactive, "arm した URL は対話");
        n.begin_fetch("https://e.jp/a.css");
        assert!(!n.egress.borrow().interactive, "別 URL は非対話");
        n.arm_egress_gate(None);
        n.begin_fetch(u);
        assert!(!n.egress.borrow().interactive, "解除後は同じ URL でも非対話");
    }

    /// once は 1-fetch 限定（消費の有無に関わらず end_fetch で消える）。
    #[test]
    fn end_fetch_clears_once() {
        let n = NetState::new(Mem::default(), 0, 8);
        n.set_egress_once(OnceDecision::Strip);
        n.end_fetch();
        assert!(n.egress.borrow().once.is_none());
    }

    /// 上限超過は古いもの（先頭）から捨てる（hal-android から移設・T-04）。
    #[test]
    fn cap_log_drops_oldest() {
        let mut log: Vec<RequestRecord> = (0..5)
            .map(|i| RequestRecord {
                url: alloc::format!("http://e/{i}"),
                final_url: String::new(),
                disposition: Disposition::Network,
                redirected: false,
                status: 200,
                body_len: 0,
                spec: None,
                later_hops: Vec::new(),
            })
            .collect();
        cap_log_vec(&mut log, 3);
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].url, "http://e/2", "古いものから捨てる");
        cap_log_vec(&mut log, 10);
        assert_eq!(log.len(), 3, "上限未満は触らない");
    }
}
