//! "Stay awake while building": while the MCP server is on (and the
//! setting is on), the screen doesn't auto-lock — a locked iPhone suspends
//! Rustudio, and with it the tunnel Claude calls through. To save the
//! battery and the screen, after [`DIM_AFTER`] without a touch the screen
//! dims to [`DIM_LEVEL`]; the next touch brings the brightness back. The
//! person's brightness is also put back when the app leaves the screen or
//! the server is turned off.

use std::cell::Cell;
use std::time::{Duration, Instant};

use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject, Bool};

/// Estimate: long enough not to dim while someone is reading the screen.
const DIM_AFTER: Duration = Duration::from_secs(60);
/// UIScreen brightness 0–1 (estimate: readable in a dark room, near off).
const DIM_LEVEL: f64 = 0.05;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static LAST_TOUCH: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The brightness to put back, while dimmed.
    static SAVED: Cell<Option<f64>> = const { Cell::new(None) };
}

/// Each foreground frame, from `mcp_tick`, on the main thread.
pub fn update(ctx: &egui::Context, wanted: bool) {
    if super::lifecycle::is_backgrounded() {
        return;
    }
    if ON.with(|o| o.replace(wanted)) != wanted {
        set_idle_timer_disabled(wanted);
        LAST_TOUCH.with(|t| t.set(Some(Instant::now())));
        if !wanted {
            restore();
        }
    }
    if !wanted {
        return;
    }
    let touched = ctx.input(|i| {
        i.pointer.any_down()
            || i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Touch { .. }
                        | egui::Event::PointerButton { .. }
                        | egui::Event::PointerMoved(_)
                        | egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::MouseWheel { .. }
                )
            })
    });
    let now = Instant::now();
    if touched {
        LAST_TOUCH.with(|t| t.set(Some(now)));
        restore();
    } else {
        let last = LAST_TOUCH.with(|t| t.get()).unwrap_or(now);
        if now.duration_since(last) >= DIM_AFTER && SAVED.with(|s| s.get()).is_none() {
            if let Some(b) = brightness() {
                SAVED.with(|s| s.set(Some(b)));
                if b > DIM_LEVEL {
                    set_brightness(DIM_LEVEL);
                }
            }
        }
    }
    // Wake once in a while so the dim timer runs without input.
    ctx.request_repaint_after(Duration::from_secs(2));
}

/// Puts the person's brightness back if it was dimmed.
pub fn restore() {
    if let Some(b) = SAVED.with(|s| s.take()) {
        set_brightness(b);
    }
}

/// The app is leaving the screen: brightness back (iOS keeps an app's
/// brightness for the whole phone).
pub(crate) fn on_background() {
    restore();
}

fn main_screen() -> Option<*mut AnyObject> {
    let class = AnyClass::get(c"UIScreen")?;
    // SAFETY: UIScreen's documented class property, on the main thread.
    let s: *mut AnyObject = unsafe { msg_send![class, mainScreen] };
    (!s.is_null()).then_some(s)
}

fn brightness() -> Option<f64> {
    let s = main_screen()?;
    // SAFETY: `brightness` is a CGFloat (f64 on 64-bit iOS) property.
    Some(unsafe { msg_send![s, brightness] })
}

fn set_brightness(b: f64) {
    if let Some(s) = main_screen() {
        // SAFETY: documented setter, main thread.
        unsafe {
            let _: () = msg_send![s, setBrightness: b.clamp(0.0, 1.0)];
        }
    }
}

fn set_idle_timer_disabled(off: bool) {
    let Some(class) = AnyClass::get(c"UIApplication") else { return };
    // SAFETY: documented UIApplication property and setter, main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class, sharedApplication];
        if !app.is_null() {
            let _: () = msg_send![app, setIdleTimerDisabled: Bool::new(off)];
        }
    }
    log::info!("screen auto-lock {}", if off { "paused while MCP is on" } else { "back to normal" });
}
