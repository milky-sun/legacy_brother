//! Clock 実装 — SystemTime の UNIX ms。

use std::time::{SystemTime, UNIX_EPOCH};

use hal::Clock;

pub struct HostClock;

impl Clock for HostClock {
    fn unix_millis(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_returns_plausible_time() {
        // 2020-01-01 より後であること
        assert!(HostClock.unix_millis() > 1_577_836_800_000);
    }
}
