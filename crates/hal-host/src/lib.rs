//! hal-host — ホスト（macOS 等）の HAL 実装。std 可。
//!
//! 契約の正準は docs/design/architecture/02_hal_contract.md §ホスト実装。
//! 実装 Plan は docs/implement/03_stage6_hal_host.md。

mod clock;
mod connector;
mod font;
mod net;
mod storage;

pub use clock::HostClock;
pub use font::HostFontProvider;
pub use net::HostNet;
pub use storage::HostStorage;

/// net-inspector（roadmap/22 §7.3・architecture/02 §6.4）の記録型。shell（about:network）が
/// fetch ログを読むために hal-host 越しに再エクスポート（shell は fetchmin/httpmin 非依存）。
pub use fetchmin::{
    CookiePolicy, CookieView, Disposition, EgressPolicy, Header, OnceDecision, Param,
    RequestRecord, Source,
};
pub use httpmin::spec::{build_spec, to_curl, RequestSpec};
/// request-spec forward（architecture/02 §6.4）: shell が spec を drop/strip 編集して再送するための
/// 純関数群（shell は httpmin 非依存ゆえ hal-host 越しに必須の再エクスポート）。
pub use httpmin::spec::{apply_edit, strip, Edit};
/// egress の tracking 除去純関数（shell が strip 後 URL を組む・architecture/02 §6.3）。
pub use fetchmin::policy::strip_tracking;
