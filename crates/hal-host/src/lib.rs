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

/// net-inspector（roadmap/22 §7.3・roadmap/23 §4.3）の記録型。shell（about:network）が
/// fetch ログを読むために hal-host 越しに再エクスポート（shell は fetchmin/httpmin 非依存）。
pub use fetchmin::{
    CookiePolicy, CookieView, Disposition, EgressPolicy, Header, OnceDecision, Param,
    RequestRecord, Source,
};
pub use httpmin::spec::{build_spec, to_curl, RequestSpec};
/// egress の tracking 除去純関数（shell が strip 後 URL を組む・roadmap/21 §5）。
pub use fetchmin::policy::strip_tracking;
