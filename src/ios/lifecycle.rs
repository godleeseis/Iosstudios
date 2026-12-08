//! The app's state as UIKit reports it (uikit.rs notifications): in the
//! background (`is_backgrounded`, which the MCP server and the frame
//! watchdog read), memory warnings, and the repaint wake-up other threads
//! use.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// Set when eframe's loop has ended.
pub static LOOP_DONE: AtomicBool = AtomicBool::new(false);
static CTX: Mutex<Option<egui::Context>> = Mutex::new(None);
static BACKGROUNDED: AtomicBool = AtomicBool::new(false);
static TRIM_LEVEL: AtomicI32 = AtomicI32::new(0);
static LOW_MEMORY: AtomicBool = AtomicBool::new(false);

/// The editor's egui context, for [`wake`].
pub fn note_context(ctx: &egui::Context) {
    *CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
}

/// The editor's egui context, once the app exists.
pub(crate) fn context() -> Option<egui::Context> {
    CTX.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Asks for a frame (from any thread).
pub fn wake() {
    if let Some(ctx) = CTX.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        ctx.request_repaint();
    }
}

/// Whether the app is in the background (another app or the home screen
/// in front of it).
pub fn is_backgrounded() -> bool {
    BACKGROUNDED.load(Ordering::Relaxed)
}

pub(crate) fn set_backgrounded(bg: bool) {
    if BACKGROUNDED.swap(bg, Ordering::SeqCst) != bg {
        log::info!("app {}", if bg { "in the background" } else { "in the foreground" });
        super::sensors::set_backgrounded(bg);
        wake();
    }
}

/// `UIApplicationDidReceiveMemoryWarningNotification`, as Android's
/// `TRIM_MEMORY_RUNNING_CRITICAL` (15) or, in the background,
/// `TRIM_MEMORY_COMPLETE` (80).
pub(crate) fn memory_warning() {
    let level = if is_backgrounded() { 80 } else { 15 };
    TRIM_LEVEL.fetch_max(level, Ordering::SeqCst);
    LOW_MEMORY.store(true, Ordering::SeqCst);
    wake();
}

pub fn take_trim_level() -> Option<i32> {
    let level = TRIM_LEVEL.swap(0, Ordering::SeqCst);
    (level >= 10).then_some(level)
}

pub fn take_low_memory() -> bool {
    LOW_MEMORY.swap(false, Ordering::SeqCst)
}

/// Android's Back key; iPhones have none (the events pass through).
pub fn back_pressed(_ctx: &egui::Context, _raw: &mut egui::RawInput, _playing: bool) {}
