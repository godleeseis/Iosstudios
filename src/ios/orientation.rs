//! Screen orientation. iOS follows the device (Info.plist lists the
//! allowed orientations); a request to lock one is noted only.

use std::sync::atomic::{AtomicBool, Ordering};

static PORTRAIT: AtomicBool = AtomicBool::new(false);

pub fn set_portrait(portrait: bool) {
    PORTRAIT.store(portrait, Ordering::Relaxed);
}

pub fn is_portrait_requested() -> bool {
    PORTRAIT.load(Ordering::Relaxed)
}
