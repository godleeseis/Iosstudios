//! The device calls the shared phone code makes through
//! `crate::android::jni` on Android, answered here by UIKit ([`super::uikit`])
//! or, where iOS has nothing like it, with the neutral answer. Same names
//! and types as src/android/jni.rs, so the callers are the same on both.

use std::sync::{Arc, Mutex};

pub type Result<T> = std::result::Result<T, String>;

// ------------------------------------------------------------- display

/// The screen's refresh rate (`UIScreen.maximumFramesPerSecond`: 60, or
/// 120 on ProMotion iPhones).
pub fn display_refresh_rate() -> Result<f32> {
    super::uikit::refresh_rate().ok_or_else(|| "not on the main thread".to_string())
}

/// Edge insets in pixels; `ime_bottom` is the keyboard's height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub ime_bottom: i32,
}

/// The window's safe area (notch / Dynamic Island, home indicator), in
/// pixels, plus the keyboard.
pub fn window_insets() -> Result<Insets> {
    let [left, top, right, bottom] = super::uikit::safe_area_px().ok_or_else(|| "no window yet".to_string())?;
    let kb = super::uikit::keyboard_state();
    Ok(Insets { left, top, right, bottom, ime_bottom: kb.height_px })
}

/// (Android's cutout modes; on iOS the safe area is always padded.)
pub fn set_display_cutout_mode(_avoid_cutout: bool) {}

/// The safe area `[left, top, right, bottom]` in pixels.
pub fn display_cutout_insets() -> [i32; 4] {
    super::uikit::safe_area_px().unwrap_or([0; 4])
}

// ------------------------------------------------------------- keyboard

/// Soft keyboard visibility and height in window pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyboardState {
    pub visible: bool,
    pub height_px: i32,
}

pub type KeyboardAnswer = Arc<Mutex<Option<Result<KeyboardState>>>>;

/// The keyboard's state as UIKit's keyboard notifications last told it
/// (answered at once: nothing to wait for here).
pub fn keyboard_height_later() -> KeyboardAnswer {
    Arc::new(Mutex::new(Some(Ok(super::uikit::keyboard_state()))))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HardwareInput {
    pub keyboard: bool,
    pub mouse: bool,
}

/// Not probed on iOS (both false): with a hardware keyboard connected iOS
/// doesn't show the soft one, and its typing reaches the editor through
/// the same text view (uikit.rs) either way.
pub fn hardware_input_devices() -> Result<HardwareInput> {
    Ok(HardwareInput { keyboard: false, mouse: false })
}

/// (pointer capture is Android's; iPadOS's pointer lock needs a view
/// controller override winit doesn't make)
pub fn set_pointer_capture(_capture: bool) {}

// ------------------------------------------------------------- haptics

#[derive(Clone, Copy, Debug, Default)]
pub struct VibratorInfo {
    pub present: bool,
    pub amplitude: bool,
}

pub fn vibrator_info() -> VibratorInfo {
    VibratorInfo { present: true, amplitude: true }
}

/// HapticService:SetMotor: a Taptic Engine impact at `strength` (iPhones
/// have no continuous motor to run for `millis`).
pub fn vibrate(_millis: u32, strength: f32) -> Result<()> {
    super::uikit::haptic(strength);
    Ok(())
}

pub fn cancel_vibration() -> Result<()> {
    Ok(())
}

// ------------------------------------------------------------- network / urls

/// iOS has no cheap "is there a network" call without the Network
/// framework's monitor; the requests themselves say so when there isn't.
pub fn network_available() -> Option<bool> {
    None
}

/// Opens a link in Safari (or the app that handles it).
pub fn open_url(url: &str) -> Result<()> {
    super::uikit::open_url(url)
}

// ------------------------------------------------------------- clipboard

pub type ClipboardAnswer = Arc<Mutex<Option<Result<Option<String>>>>>;

/// `UIPasteboard.generalPasteboard.string = text`.
pub fn clipboard_set(text: &str) -> Result<()> {
    super::uikit::clipboard_set(text)
}

pub fn clipboard_get_now() -> Result<Option<String>> {
    super::uikit::clipboard_get()
}

pub fn clipboard_get_later() -> ClipboardAnswer {
    Arc::new(Mutex::new(Some(super::uikit::clipboard_get())))
}

// ------------------------------------------------------------- storage

/// The app's own folders need no permission.
pub fn has_storage_access() -> bool {
    true
}

pub fn request_storage_access() -> Result<()> {
    Ok(())
}

// ------------------------------------------------------------- the app

/// iOS apps aren't installed from inside themselves.
pub fn install_apk(_apk_path: &std::path::Path) -> Result<String> {
    Err("updates on iPhone are installed by sideloading the new IPA".to_string())
}

/// An iOS app can't start itself again: it ends, and the user opens it.
pub fn restart_app() {
    exit_app();
}

pub fn relaunch() -> Result<()> {
    Err("iOS apps can't relaunch themselves".to_string())
}

pub fn exit_app() {
    crate::crash::begin_shutdown();
    rustudio_core::crash::begin_shutdown();
    std::process::exit(0);
}
