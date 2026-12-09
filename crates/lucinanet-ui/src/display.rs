//! The monitor's refresh rate, as winit reports it for the window: the frame timer's period when the platform
//! gives no vsync of its own (`crates/lucinanet-servo/src/vsync.rs`), the way Chromium falls back to a
//! `DelayBasedBeginFrameSource` at the display's interval.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static REFRESH_MHZ: AtomicU32 = AtomicU32::new(0);

/// Notes the window's monitor refresh rate, in millihertz, and hands it back unchanged. Rates outside 20-500 Hz
/// are not believed.
pub fn note_refresh(rate_mhz: Option<u32>) -> Option<u32> {
    if let Some(rate) = rate_mhz.filter(|rate| (20_000..=500_000).contains(rate)) {
        REFRESH_MHZ.store(rate, Ordering::Relaxed);
    }
    rate_mhz
}

/// One refresh of the window's monitor, if winit has told it.
pub fn refresh_period() -> Option<Duration> {
    match REFRESH_MHZ.load(Ordering::Relaxed) {
        0 => None,
        mhz => Some(Duration::from_nanos(1_000_000_000_000 / mhz as u64)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_hertz_is_a_sixtieth_of_a_second() {
        note_refresh(Some(60_000));
        assert_eq!(refresh_period(), Some(Duration::from_nanos(16_666_666)));
        note_refresh(Some(5)); // not believed
        assert_eq!(refresh_period(), Some(Duration::from_nanos(16_666_666)));
    }
}
