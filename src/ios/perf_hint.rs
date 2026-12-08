//! Android's performance-hint session has no iOS counterpart (the system
//! schedules for the frame rate on its own).

use std::time::Duration;

pub fn wanted() -> bool {
    false
}

pub fn frame(_actual: Duration, _target: Duration) {}

pub fn stop() {}
