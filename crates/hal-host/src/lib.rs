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
