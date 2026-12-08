//! Keeping the MCP server working while Rustudio is in the background.
//!
//! An iPhone has no split screen: the moment the person switches to the
//! Claude app, iOS suspends Rustudio, its tunnel goes quiet and the relay
//! answers Claude with 503. So while the MCP server is on:
//!
//! * **The process stays alive.** The app plays silence through an audio
//!   session that mixes with other apps (Info.plist `UIBackgroundModes` =
//!   `audio`), which iOS lets run in the background. Nothing is heard and
//!   other apps' sound is not interrupted. It stops when the MCP server is
//!   turned off.
//! * **Calls still run.** In the background UIKit never asks the window to
//!   draw, so eframe runs no frames and the editor's frame loop (which is
//!   where MCP calls are answered, `Editor::mcp_tick`) would stand still.
//!   A pump on the main thread runs `mcp_tick` itself every
//!   [`PUMP_EVERY`] while the app is in the background, without drawing
//!   (no GPU work is allowed in the background). Calls that need frames —
//!   Play sessions ticking, screenshots — wait until the app is back in
//!   front; editing the place, scripts and Luau work.

use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::time::Duration;

use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::NSString;

/// How often queued MCP calls are run while in the background.
const PUMP_EVERY: Duration = Duration::from_millis(40);

/// The running app (eframe boxes it once; the address doesn't move).
static APP: AtomicPtr<crate::app::RustudioApp> = AtomicPtr::new(std::ptr::null_mut());
/// The MCP server is on: keep the app alive in the background.
static WANTED: AtomicBool = AtomicBool::new(false);
/// A pump is queued on the main thread and hasn't run yet.
static QUEUED: AtomicBool = AtomicBool::new(false);
/// The app just came back on screen: the network may have changed while
/// it was away, so the tunnel is checked right away (`take_foreground_kick`).
static FOREGROUND_KICK: AtomicBool = AtomicBool::new(false);
static PUMP_THREAD: std::sync::Once = std::sync::Once::new();

thread_local! {
    /// The silent output stream, while kept alive.
    static SINK: std::cell::RefCell<Option<rodio::MixerDeviceSink>> = const { std::cell::RefCell::new(None) };
}

/// Called once, from the closure that makes the app, with the boxed app.
pub fn register(app: *mut crate::app::RustudioApp) {
    APP.store(app, Ordering::Release);
    PUMP_THREAD.call_once(|| {
        let _ = std::thread::Builder::new().name("ios-background-pump".into()).spawn(|| loop {
            std::thread::sleep(PUMP_EVERY);
            if !WANTED.load(Ordering::Relaxed) || !super::lifecycle::is_backgrounded() {
                continue;
            }
            if QUEUED.swap(true, Ordering::AcqRel) {
                continue;
            }
            dispatch2::DispatchQueue::main().exec_async(pump);
        });
    });
}

/// On the main thread, outside eframe's own callbacks (a main-queue block
/// runs between run-loop events): the queued MCP calls, answered.
fn pump() {
    QUEUED.store(false, Ordering::Release);
    if !super::lifecycle::is_backgrounded() || super::lifecycle::LOOP_DONE.load(Ordering::SeqCst) {
        return;
    }
    let app = APP.load(Ordering::Acquire);
    let Some(ctx) = super::lifecycle::context() else { return };
    if app.is_null() {
        return;
    }
    // SAFETY: the app lives in eframe's box for the life of the process
    // (iOS never returns from the event loop); this runs on the main
    // thread, between run-loop events, so eframe isn't using the app now.
    unsafe { (*app).ed.mcp_tick(&ctx) };
}

/// Each frame from `mcp_tick`: whether the MCP server is on. Starts or
/// stops the background keep-alive on a change.
pub fn set_wanted(on: bool) {
    if WANTED.swap(on, Ordering::AcqRel) == on {
        return;
    }
    if on {
        start();
    } else {
        stop();
    }
}

/// Back in front: an audio interruption (a call, an app that took the
/// audio for itself) may have stopped the stream; start it again.
pub(crate) fn on_foreground() {
    FOREGROUND_KICK.store(true, Ordering::Release);
    if WANTED.load(Ordering::Acquire) {
        stop();
        start();
    }
}

fn start() {
    activate_session(true);
    SINK.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_some() {
            return;
        }
        match rodio::DeviceSinkBuilder::open_default_sink() {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                let silence = rodio::source::Zero::new(
                    std::num::NonZero::new(2).expect("2"),
                    std::num::NonZero::new(44_100).expect("44100"),
                );
                sink.mixer().add(silence);
                *s = Some(sink);
                log::info!("MCP: keeping iosStudios running in the background while the server is on");
            }
            Err(e) => log::warn!("MCP: background keep-alive audio didn't start: {e}"),
        }
    });
}

fn stop() {
    SINK.with(|s| s.borrow_mut().take());
    activate_session(false);
}

/// `AVAudioSession`: the playback category, mixing with other apps (so
/// Rustudio's silence never stops anyone's music), made active or not.
fn activate_session(active: bool) {
    let Some(class) = AnyClass::get(c"AVAudioSession") else {
        log::warn!("MCP: no AVAudioSession");
        return;
    };
    const MIX_WITH_OTHERS: usize = 1;
    // SAFETY: AVAudioSession's documented class method and setters; the
    // error out-parameters may be null.
    unsafe {
        let session: *mut AnyObject = msg_send![class, sharedInstance];
        if session.is_null() {
            return;
        }
        if active {
            let category = NSString::from_str("AVAudioSessionCategoryPlayback");
            let ok: Bool = msg_send![session, setCategory: &*category, withOptions: MIX_WITH_OTHERS, error: std::ptr::null_mut::<*mut AnyObject>()];
            if !ok.as_bool() {
                log::warn!("MCP: audio session category refused");
            }
        }
        let ok: Bool = msg_send![session, setActive: Bool::new(active), error: std::ptr::null_mut::<*mut AnyObject>()];
        if !ok.as_bool() && active {
            log::warn!("MCP: audio session didn't become active");
        }
    }
}

/// Whether the app came back on screen since the last call.
pub fn take_foreground_kick() -> bool {
    FOREGROUND_KICK.swap(false, Ordering::AcqRel)
}
