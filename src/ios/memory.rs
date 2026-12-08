//! Memory pressure: a memory warning (lifecycle.rs) trims the heap at the
//! next frame, as Android's `onTrimMemory` does.

pub fn log_trim(level: i32, critical: bool) {
    log::warn!("memory warning (level {level}{})", if critical { ", critical" } else { "" });
}

/// Once a frame or so: a pending memory warning gives freed pages back.
pub fn tick(doing: &str) {
    if super::lifecycle::take_low_memory() {
        log::warn!("memory warning while {doing}: trimming the heap");
        rustudio_core::heap::trim();
    }
}
