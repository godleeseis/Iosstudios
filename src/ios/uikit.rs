//! UIKit, through objc2: what the rest of src/ios answers with.
//!
//! * The soft keyboard. winit 0.30's iOS view takes no text, so a small
//!   view of ours ([`KeyInput`], `UIKeyInput`) sits in the window: making
//!   it first responder brings the keyboard up, resigning takes it down,
//!   and what is typed into it (or on a hardware keyboard) goes into the
//!   same queue Android's input connection feeds (ime_bridge.rs). Its
//!   traits turn autocorrection, smart quotes and capitals off, as a code
//!   editor wants.
//! * The keyboard's height, from `UIKeyboardWillChangeFrameNotification`,
//!   pushed to ime_bridge as Android's insets listener pushes it.
//! * The app going to the background and back, and memory warnings
//!   (lifecycle.rs). Going to the background asks iOS for the extra half
//!   minute or so it gives a finishing task, so an MCP call under way (or
//!   a save) can complete.
//! * The clipboard (`UIPasteboard`), links (`UIApplication.openURL`),
//!   haptics (`UIImpactFeedbackGenerator`), the safe area and refresh rate.
//! * The document picker (`UIDocumentPickerViewController`, import mode:
//!   iOS hands over copies), for the in-app picker's System Picker button.
//!
//! Everything here runs on the main thread, which is the editor's thread
//! on iOS (winit's loop is UIKit's); a call from another thread is
//! refused (`MainThreadMarker::new()` is None) or sent to the main queue.

// UIDocumentPickerMode / initWithDocumentTypes (iOS 11+, deprecated in 14
// for UTType initializers) and UIImpactFeedbackGenerator.initWithStyle
// (deprecated in 17.5) still work on every iOS this app supports (16+).
#![allow(deprecated)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSDictionary, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_ui_kit::{
    UIApplication, UIApplicationDidEnterBackgroundNotification, UIApplicationDidReceiveMemoryWarningNotification,
    UIApplicationWillEnterForegroundNotification, UIDocumentPickerDelegate, UIDocumentPickerMode, UIDocumentPickerViewController,
    UIImpactFeedbackGenerator, UIImpactFeedbackStyle, UIKeyInput, UIKeyboardFrameEndUserInfoKey, UIKeyboardType,
    UIKeyboardWillChangeFrameNotification, UIKeyboardWillHideNotification, UIPasteboard, UIResponder, UIReturnKeyType,
    UISceneActivationState, UIScreen, UITextAutocapitalizationType, UITextAutocorrectionType, UITextInputTraits,
    UITextSmartDashesType, UITextSmartInsertDeleteType, UITextSmartQuotesType, UITextSpellCheckingType, UIView, UIWindow,
    UIWindowScene,
};

use super::jni::KeyboardState;

// ------------------------------------------------------------------ state

/// The keyboard as the last notification left it (window pixels).
static KB_VISIBLE: AtomicBool = AtomicBool::new(false);
static KB_HEIGHT_PX: AtomicI32 = AtomicI32::new(0);
/// The background task asked for on going to the background
/// (`UIBackgroundTaskInvalid` = 0 when none).
static BG_TASK: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The text view (made on the first keyboard request, once there is
    /// a window to put it in).
    static INPUT: RefCell<Option<Retained<KeyInput>>> = const { RefCell::new(None) };
    /// The notification observer (lives for the process).
    static OBSERVER: RefCell<Option<Retained<Observer>>> = const { RefCell::new(None) };
    /// The picker's delegate (the picker holds it weakly).
    static PICKER_DELEGATE: RefCell<Option<Retained<PickerDelegate>>> = const { RefCell::new(None) };
    static HAPTICS: RefCell<Option<Retained<UIImpactFeedbackGenerator>>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ classes

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustudioObserver"]
    struct Observer;

    impl Observer {
        #[unsafe(method(keyboardWillChangeFrame:))]
        fn keyboard_will_change_frame(&self, note: &NSNotification) {
            keyboard_frame_changed(note);
        }

        #[unsafe(method(keyboardWillHide:))]
        fn keyboard_will_hide(&self, _note: &NSNotification) {
            set_keyboard_state(false, 0);
        }

        #[unsafe(method(didEnterBackground:))]
        fn did_enter_background(&self, _note: &NSNotification) {
            super::lifecycle::set_backgrounded(true);
            super::awake::on_background();
            begin_background_task();
        }

        #[unsafe(method(willEnterForeground:))]
        fn will_enter_foreground(&self, _note: &NSNotification) {
            end_background_task();
            super::lifecycle::set_backgrounded(false);
            super::background::on_foreground();
        }

        #[unsafe(method(didReceiveMemoryWarning:))]
        fn did_receive_memory_warning(&self, _note: &NSNotification) {
            super::lifecycle::memory_warning();
        }
    }

    unsafe impl NSObjectProtocol for Observer {}
);

define_class!(
    // SAFETY: UIView may be subclassed; no Drop.
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustudioKeyInput"]
    struct KeyInput;

    impl KeyInput {
        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }
    }

    unsafe impl NSObjectProtocol for KeyInput {}

    unsafe impl UITextInputTraits for KeyInput {
        #[unsafe(method(autocapitalizationType))]
        fn autocapitalization_type(&self) -> UITextAutocapitalizationType {
            UITextAutocapitalizationType::None
        }

        #[unsafe(method(autocorrectionType))]
        fn autocorrection_type(&self) -> UITextAutocorrectionType {
            UITextAutocorrectionType::No
        }

        #[unsafe(method(spellCheckingType))]
        fn spell_checking_type(&self) -> UITextSpellCheckingType {
            UITextSpellCheckingType::No
        }

        #[unsafe(method(smartQuotesType))]
        fn smart_quotes_type(&self) -> UITextSmartQuotesType {
            UITextSmartQuotesType::No
        }

        #[unsafe(method(smartDashesType))]
        fn smart_dashes_type(&self) -> UITextSmartDashesType {
            UITextSmartDashesType::No
        }

        #[unsafe(method(smartInsertDeleteType))]
        fn smart_insert_delete_type(&self) -> UITextSmartInsertDeleteType {
            UITextSmartInsertDeleteType::No
        }

        #[unsafe(method(keyboardType))]
        fn keyboard_type(&self) -> UIKeyboardType {
            UIKeyboardType::ASCIICapable
        }

        #[unsafe(method(returnKeyType))]
        fn return_key_type(&self) -> UIReturnKeyType {
            UIReturnKeyType::Default
        }
    }

    unsafe impl UIKeyInput for KeyInput {
        /// Always: so Backspace on an "empty" view still reaches the
        /// editor, whose field has the text.
        #[unsafe(method(hasText))]
        fn has_text(&self) -> bool {
            true
        }

        #[unsafe(method(insertText:))]
        fn insert_text(&self, text: &NSString) {
            super::ime_bridge::on_commit_text(text.to_string());
        }

        #[unsafe(method(deleteBackward))]
        fn delete_backward(&self) {
            super::ime_bridge::on_delete(1, 0);
        }
    }
);

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustudioPickerDelegate"]
    struct PickerDelegate;

    unsafe impl NSObjectProtocol for PickerDelegate {}

    unsafe impl UIDocumentPickerDelegate for PickerDelegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn did_pick(&self, _controller: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let picked: Vec<PathBuf> = urls.iter().filter_map(|u| u.path().map(|p| PathBuf::from(p.to_string()))).collect();
            super::storage::deliver_picked(import_picked(&picked));
            PICKER_DELEGATE.with(|d| d.borrow_mut().take());
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn was_cancelled(&self, _controller: &UIDocumentPickerViewController) {
            super::storage::deliver_picked(Ok(Vec::new()));
            PICKER_DELEGATE.with(|d| d.borrow_mut().take());
        }
    }
);

impl KeyInput {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0));
        // SAFETY: UIView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

impl Observer {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

impl PickerDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

// ------------------------------------------------------------------ setup

/// Registers for the keyboard, app state and memory notifications. Called
/// by `run` on the main thread, before the event loop.
pub fn install() {
    let Some(mtm) = MainThreadMarker::new() else {
        log::error!("uikit::install off the main thread");
        return;
    };
    let observer = Observer::new(mtm);
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the selectors are Observer's own methods, each taking the
    // notification; the observer lives as long as the process (OBSERVER).
    unsafe {
        let obs: &AnyObject = &observer;
        center.addObserver_selector_name_object(obs, sel!(keyboardWillChangeFrame:), Some(UIKeyboardWillChangeFrameNotification), None);
        center.addObserver_selector_name_object(obs, sel!(keyboardWillHide:), Some(UIKeyboardWillHideNotification), None);
        center.addObserver_selector_name_object(obs, sel!(didEnterBackground:), Some(UIApplicationDidEnterBackgroundNotification), None);
        center.addObserver_selector_name_object(obs, sel!(willEnterForeground:), Some(UIApplicationWillEnterForegroundNotification), None);
        center.addObserver_selector_name_object(
            obs,
            sel!(didReceiveMemoryWarning:),
            Some(UIApplicationDidReceiveMemoryWarningNotification),
            None,
        );
    }
    OBSERVER.with(|o| *o.borrow_mut() = Some(observer));
}

/// The foreground scene's key window (what egui-winit's safe area reads).
fn key_window(mtm: MainThreadMarker) -> Option<Retained<UIWindow>> {
    let app = UIApplication::sharedApplication(mtm);
    for scene in app.connectedScenes().iter() {
        if !matches!(scene.activationState(), UISceneActivationState::ForegroundActive | UISceneActivationState::ForegroundInactive) {
            continue;
        }
        if let Ok(ws) = scene.downcast::<UIWindowScene>() {
            if let Some(w) = ws.keyWindow() {
                return Some(w);
            }
        }
    }
    #[allow(deprecated)]
    app.keyWindow()
}

fn screen_scale(mtm: MainThreadMarker) -> f64 {
    #[allow(deprecated)]
    UIScreen::mainScreen(mtm).scale()
}

// ------------------------------------------------------------------ keyboard

/// Brings the soft keyboard up (`open`) or takes it down. False when it
/// couldn't be done (no window yet, off the main thread).
pub fn set_keyboard(open: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    INPUT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            if !open {
                return true;
            }
            let Some(window) = key_window(mtm) else {
                log::warn!("soft keyboard: no window yet");
                return false;
            };
            let view = KeyInput::new(mtm);
            view.setAlpha(0.0);
            view.setUserInteractionEnabled(false);
            window.addSubview(&view);
            *slot = Some(view);
        }
        let view = slot.as_ref().expect("made above");
        if open {
            if !view.isFirstResponder() && !view.becomeFirstResponder() {
                log::warn!("soft keyboard: the text view didn't become first responder");
                return false;
            }
        } else if view.isFirstResponder() {
            view.resignFirstResponder();
        }
        true
    })
}

fn keyboard_frame_changed(note: &NSNotification) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(info) = note.userInfo() else { return };
    // SAFETY: the key is UIKit's own constant.
    let key: &AnyObject = unsafe { UIKeyboardFrameEndUserInfoKey };
    let Some(value) = info.objectForKey(key) else { return };
    // SAFETY: UIKeyboardFrameEndUserInfoKey's value is an NSValue holding
    // a CGRect (screen coordinates, points).
    let frame: CGRect = unsafe { msg_send![&*value, CGRectValue] };
    #[allow(deprecated)]
    let screen = UIScreen::mainScreen(mtm).bounds();
    let covered = (screen.size.height - frame.origin.y).clamp(0.0, screen.size.height);
    let px = (covered * screen_scale(mtm)).round() as i32;
    set_keyboard_state(px > 0, px);
}

fn set_keyboard_state(visible: bool, height_px: i32) {
    KB_VISIBLE.store(visible, Ordering::Relaxed);
    KB_HEIGHT_PX.store(height_px, Ordering::Relaxed);
    super::ime_bridge::on_ime_visibility(visible, height_px);
}

/// The keyboard's state as the notifications last reported it.
pub fn keyboard_state() -> KeyboardState {
    KeyboardState { visible: KB_VISIBLE.load(Ordering::Relaxed), height_px: KB_HEIGHT_PX.load(Ordering::Relaxed) }
}

// ------------------------------------------------------------------ background

fn begin_background_task() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if BG_TASK.load(Ordering::SeqCst) != 0 {
        return;
    }
    let app = UIApplication::sharedApplication(mtm);
    let expired = block2::RcBlock::new(|| {
        log::info!("background time is up");
        end_background_task();
    });
    let id = app.beginBackgroundTaskWithExpirationHandler(Some(&expired));
    BG_TASK.store(id as usize, Ordering::SeqCst);
}

fn end_background_task() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let id = BG_TASK.swap(0, Ordering::SeqCst);
    if id != 0 {
        UIApplication::sharedApplication(mtm).endBackgroundTask(id as _);
    }
}

// ------------------------------------------------------------------ clipboard, links, haptics

pub fn clipboard_get() -> Result<Option<String>, String> {
    if MainThreadMarker::new().is_none() {
        return Err("clipboard: not on the main thread".into());
    }
    // SAFETY: the general pasteboard, read on the main thread.
    Ok(unsafe { UIPasteboard::generalPasteboard().string() }.map(|s| s.to_string()))
}

/// Whether the clipboard holds text, asked without reading it (reading
/// it makes iOS show its "Rustudio would like to paste" prompt).
pub fn clipboard_has_text() -> bool {
    // SAFETY: the general pasteboard, asked on the main thread.
    MainThreadMarker::new().is_some() && unsafe { UIPasteboard::generalPasteboard().hasStrings() }
}

pub fn clipboard_set(text: &str) -> Result<(), String> {
    if MainThreadMarker::new().is_none() {
        return Err("clipboard: not on the main thread".into());
    }
    // SAFETY: the general pasteboard, written on the main thread.
    unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
    Ok(())
}

pub fn open_url(url: &str) -> Result<(), String> {
    let url = url.to_string();
    let open = move |mtm: MainThreadMarker| {
        let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(&url)) else {
            log::warn!("open_url: not a URL: {url}");
            return;
        };
        let options = NSDictionary::new();
        // SAFETY: an empty options dictionary; no completion handler.
        unsafe { UIApplication::sharedApplication(mtm).openURL_options_completionHandler(&nsurl, &options, None) };
    };
    match MainThreadMarker::new() {
        Some(mtm) => open(mtm),
        None => dispatch2::DispatchQueue::main().exec_async(move || open(MainThreadMarker::new().expect("main queue"))),
    }
    Ok(())
}

/// A tap of the Taptic Engine at `strength` (0..1).
pub fn haptic(strength: f32) {
    let tap = move |mtm: MainThreadMarker| {
        HAPTICS.with(|h| {
            let mut h = h.borrow_mut();
            let g = h.get_or_insert_with(|| {
                UIImpactFeedbackGenerator::initWithStyle(UIImpactFeedbackGenerator::alloc(mtm), UIImpactFeedbackStyle::Medium)
            });
            g.impactOccurredWithIntensity(strength.clamp(0.0, 1.0) as f64);
        });
    };
    match MainThreadMarker::new() {
        Some(mtm) => tap(mtm),
        None => dispatch2::DispatchQueue::main().exec_async(move || tap(MainThreadMarker::new().expect("main queue"))),
    }
}

// ------------------------------------------------------------------ screen

/// The key window's safe area `[left, top, right, bottom]` in pixels.
pub fn safe_area_px() -> Option<[i32; 4]> {
    let mtm = MainThreadMarker::new()?;
    let window = key_window(mtm)?;
    let i = window.safeAreaInsets();
    let s = screen_scale(mtm);
    let px = |v: f64| (v * s).round() as i32;
    Some([px(i.left), px(i.top), px(i.right), px(i.bottom)])
}

pub fn refresh_rate() -> Option<f32> {
    let mtm = MainThreadMarker::new()?;
    #[allow(deprecated)]
    let fps = UIScreen::mainScreen(mtm).maximumFramesPerSecond();
    Some(fps as f32)
}

// ------------------------------------------------------------------ document picker

/// Presents the system's document picker (import mode: what is picked is
/// copied for the app). The answer comes through storage.rs
/// `deliver_picked`.
pub fn open_document_picker(multi: bool, _exts: &[String]) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("the document picker needs the main thread")?;
    let window = key_window(mtm).ok_or("no window to show the document picker over")?;
    let root = window.rootViewController().ok_or("no view controller to show the document picker from")?;
    let types = NSArray::from_retained_slice(&[NSString::from_str("public.item")]);
    #[allow(deprecated)]
    let picker = UIDocumentPickerViewController::initWithDocumentTypes_inMode(
        UIDocumentPickerViewController::alloc(mtm),
        &types,
        UIDocumentPickerMode::Import,
    );
    picker.setAllowsMultipleSelection(multi);
    let delegate = PickerDelegate::new(mtm);
    picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    PICKER_DELEGATE.with(|d| *d.borrow_mut() = Some(delegate));
    root.presentViewController_animated_completion(&picker, true, None);
    Ok(())
}

/// Moves the picker's copies (in a temporary Inbox iOS may empty) into
/// `Documents/Imported`.
fn import_picked(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let dir = super::data_dir().join("Imported");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    let mut last_err = None;
    for p in paths {
        let Some(name) = p.file_name() else { continue };
        let dest = unique(&dir.join(name));
        match std::fs::rename(p, &dest).or_else(|_| std::fs::copy(p, &dest).map(|_| ())) {
            Ok(()) => out.push(dest),
            Err(e) => last_err = Some(format!("{}: {e}", p.display())),
        }
    }
    match (out.is_empty(), last_err) {
        (true, Some(e)) => Err(e),
        _ => Ok(out),
    }
}

/// `p`, or `name (2).ext` and on, the first that doesn't exist.
fn unique(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new("."));
    (2..10_000).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| !c.exists()).unwrap_or_else(|| p.to_path_buf())
}
