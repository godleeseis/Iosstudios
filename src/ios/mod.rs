//! The iPhone / iPad app. `main` (src/main.rs) calls [`run`], which sets the
//! process up and hands it to eframe; winit runs its event loop inside
//! `UIApplicationMain`, and from there on it is the same `RustudioApp` as on
//! Android, with the same touch-first editor.
//!
//! This module is mounted as `crate::android` (src/lib.rs), so the phone
//! code the two systems share keeps calling `crate::android::…`. The
//! Android files with no Java in them are used as they are (`#[path]`
//! below): the soft keyboard's room ([`keyboard`]), the text input queue
//! ([`ime_bridge`]), the clipboard cache ([`clipboard`]), the in-app file
//! picker ([`storage`]), the text bar and long-press menu, the start-up
//! bootstrapper. What Android does through JNI is done here through UIKit
//! ([`uikit`], behind the same function names in [`jni`]).
//!
//! The folders: the app's `Documents` is the data folder, so places,
//! models, crash reports and Studio's downloaded content show in the Files
//! app under On My iPhone ▸ Rustudio (Info.plist `UIFileSharingEnabled`,
//! `LSSupportsOpeningDocumentsInPlace`); settings and caches live in
//! `Library`.

pub mod awake;
pub mod background;
#[path = "../android/bootstrapper.rs"]
pub mod bootstrapper;
#[path = "../android/clipboard.rs"]
pub mod clipboard;
pub mod crash_export;
#[path = "../android/ime_bridge.rs"]
pub mod ime_bridge;
pub mod jni;
#[path = "../android/keyboard.rs"]
pub mod keyboard;
pub mod lifecycle;
pub mod memory;
pub mod orientation;
pub mod perf_hint;
pub mod sensors;
#[path = "../android/storage.rs"]
pub mod storage;
pub mod system_bars;
#[path = "../android/text_bar.rs"]
pub mod text_bar;
#[path = "../android/text_menu.rs"]
pub mod text_menu;
pub mod uikit;

use std::path::{Path, PathBuf};

/// Stands in for Android's activity handle where the shared code asks for
/// one (the soft keyboard: `show_soft_input` / `hide_soft_input`).
pub struct App;

impl App {
    pub fn show_soft_input(&self, _implicit: bool) {
        uikit::set_keyboard(true);
    }

    pub fn hide_soft_input(&self, _implicit: bool) {
        uikit::set_keyboard(false);
    }
}

/// (the name the shared code uses)
pub type AndroidApp = App;

/// The app, always there on iOS.
pub fn app() -> Option<&'static App> {
    Some(&App)
}

/// The app's folders (crates/rustudio-core/src/android_dirs.rs), told to the
/// core crate by [`run`] before any path is read.
pub use rustudio_core::android_dirs::{cache_dir, config_dir, data_dir, files_dir, pictures_dir, resource_dir, state_dir};

/// The app's container: `HOME` is set to it in every iOS process.
fn container() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// `Library/Rustudio` for the app's own files (settings, state; its
/// sibling `Library/cache` the caches), `Documents` for the user's.
fn init_dirs() {
    let home = container();
    let files = home.join("Library").join("Rustudio");
    let documents = home.join("Documents");
    rustudio_core::android_dirs::init(files, Some(documents));
}

/// Sets the environment the desktop code and the `dirs` crate read
/// (rustudio-account's config / cache folders, `TMPDIR` for
/// `std::env::temp_dir`).
fn export_env() {
    let cache = cache_dir();
    let set = |k: &str, v: &Path| {
        // SAFETY: called once, at the start of `run`, before this process
        // has any Rust thread that reads the environment.
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var(k, v)
        };
    };
    set("XDG_CONFIG_HOME", &config_dir());
    set("XDG_STATE_HOME", &state_dir());
    set("XDG_CACHE_HOME", &cache);
    set("XDG_DATA_HOME", &data_dir());
    let tmp = container().join("tmp");
    let _ = std::fs::create_dir_all(&tmp);
    set("TMPDIR", &tmp);
    // iOS doesn't let an app make executable memory, so Luau's native
    // code generator (--!native scripts) is off: every script interpreted.
    if std::env::var_os("RUSTUDIO_NO_NATIVE").is_none() {
        set("RUSTUDIO_NO_NATIVE", Path::new("1"));
    }
}

/// Android's system properties don't exist here: always "".
pub(crate) fn system_property(_name: &str) -> String {
    String::new()
}

/// Logging to stderr, which Xcode's console and Console.app show (and a
/// sideloading tool's device log).
fn install_logging() {
    struct Stderr;
    impl log::Log for Stderr {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Info || m.target().starts_with("rustudio")
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                eprintln!("[{} {}] {}", r.level(), r.target(), r.args());
            }
        }
        fn flush(&self) {}
    }
    static LOGGER: Stderr = Stderr;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// `main`: the editor, until the app is closed (never returns: winit's
/// loop runs inside `UIApplicationMain`).
pub fn run() {
    install_logging();
    log::info!(
        "rustudio {} starting (iOS; {} build, {})",
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) { "debug" } else { "release" },
        std::env::consts::ARCH,
    );
    init_dirs();
    export_env();
    crate::crash::install();
    crate::crash::sync_unexported_crashes_to_downloads();
    // Keyboard, app state and memory-warning notifications (before the
    // event loop, on the main thread `main` runs on).
    uikit::install();
    rustudio_engine::device_sensors::install(sensors::source());
    rustudio_engine::mouse_lock::install_capture(jni::set_pointer_capture);
    rustudio_engine::mouse_lock::install_cursor_visible(|visible| ime_bridge::set_cursor_hidden(!visible));
    rustudio_engine::runtime::domains::gui_input::set_haptic_handler(|ms, strength| {
        let res = if ms == 0 || strength <= 0.0 { jni::cancel_vibration() } else { jni::vibrate(ms, strength) };
        if let Err(e) = res {
            log::warn!("haptics: {e}");
        }
    });
    if let Ok(hw) = jni::hardware_input_devices() {
        rustudio_engine::touch_input::set_hardware_kbm(hw.keyboard, hw.mouse);
    }
    log::info!(
        "files {} / data {} / cache {}",
        files_dir().display(),
        data_dir().display(),
        cache_dir().display()
    );
    crate::studio_hooks::install();
    // api-dump.json is in the app bundle, next to the executable, where
    // `paths::resource` looks.
    let _ = std::thread::Builder::new().name("rustudio-api-dump".into()).spawn(|| {
        let _ = rustudio_core::api::get();
    });
    let _ = rustudio_engine::runtime::process_start();
    rustudio_engine::runtime::luau_flags();
    rustudio_render::matpack::init_from_env();
    network_check();
    crate::studio_settings::init(true);
    rustudio_core::rustudio_settings::init(true);

    let wgpu_options = crate::offscreen::wgpu_options_with(false, crate::wgpu_setup);
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default().with_title("rustudio").with_app_id("rustudio"),
        wgpu_options,
        persistence_path: Some(files_dir().join("eframe.ron")),
        ..Default::default()
    };
    let result = eframe::run_native(
        "rustudio",
        options,
        Box::new(move |cc| {
            lifecycle::note_context(&cc.egui_ctx);
            let mut app = crate::app::RustudioApp::new(cc, None, crate::app::Harness::interactive(), false);
            touch::setup(&mut app, &cc.egui_ctx);
            let mut app = Box::new(app);
            // (the box's address is the app's for good: the background
            // pump answers MCP calls through it, background.rs)
            background::register(&mut *app);
            Ok(app)
        }),
    );
    // (only reached if the loop couldn't start: a window or GPU device
    // eframe couldn't make)
    lifecycle::LOOP_DONE.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Err(e) = result {
        log::error!("eframe: {e}");
        crate::crash::record_fatal_message("eframe Error", &format!("{e}"));
    }
    crate::crash::begin_shutdown();
    rustudio_core::crash::begin_shutdown();
    std::process::exit(2);
}

/// GPU errors go to the log instead of ending the process (as on
/// Android: src/android/mod.rs `install_gpu_error_handler`).
pub fn install_gpu_error_handler(device: &egui_wgpu::wgpu::Device) {
    device.on_uncaptured_error(std::sync::Arc::new(|e: egui_wgpu::wgpu::Error| {
        rustudio_render::gpu_health::record_uncaptured(&e);
        let n = GPU_ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if matches!(e, egui_wgpu::wgpu::Error::OutOfMemory { .. }) {
            GPU_OOM.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if n <= GPU_ERRORS_LOGGED {
            log::error!("rustudio: wgpu error {n} (the frame goes on): {e}");
            rustudio_core::crash::note(format!("wgpu error {n}: {e}"));
        } else if n == GPU_ERRORS_LOGGED + 1 {
            log::error!("rustudio: wgpu error {n}: {e} — further ones are counted, not logged");
        }
    }));
    device.set_device_lost_callback(|reason, message| {
        let line = format!("rustudio: the GPU device is lost ({reason:?}: {message})");
        log::error!("{line}");
        rustudio_core::crash::note(line);
        GPU_LOST.store(true, std::sync::atomic::Ordering::Release);
    });
}

/// How many GPU errors' texts go to the log in full.
pub const GPU_ERRORS_LOGGED: usize = 20;
static GPU_ERRORS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static GPU_OOM: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static GPU_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn gpu_errors() -> usize {
    GPU_ERRORS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn gpu_oom_errors() -> usize {
    GPU_OOM.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn gpu_lost() -> bool {
    GPU_LOST.load(std::sync::atomic::Ordering::Acquire)
}

/// Once a frame: a lost GPU device saves the open place to
/// `Documents/recovery/` and ends the run (iOS apps can't relaunch
/// themselves; the user opens it again). Returns true when the frame
/// should draw nothing.
pub fn gpu_watch(ed: &mut crate::app::Editor) -> bool {
    use std::sync::atomic::Ordering;
    static HANDLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if HANDLED.load(Ordering::Relaxed) {
        return true;
    }
    if !gpu_lost() {
        return false;
    }
    HANDLED.store(true, Ordering::Relaxed);
    let open = !(ed.start.visible && ed.game.doc.id == ed.start.doc_id);
    let doc = ed.game.play_saved_doc().unwrap_or(&ed.game.doc);
    let saved = if open {
        let dir = data_dir().join("recovery");
        let _ = std::fs::create_dir_all(&dir);
        let mut name: String = doc
            .title
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .take(60)
            .collect();
        if name.is_empty() {
            name = "place".into();
        }
        let path = dir.join(format!("{name}-{}.rbxl", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        match doc.encode_all(false).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
            Ok(()) => format!("The open place was saved to {}", path.display()),
            Err(e) => format!("The open place could not be saved ({e})"),
        }
    } else {
        "No place was open".to_string()
    };
    let why = "the GPU device was lost";
    let line = format!("rustudio: {why}; nothing more can be drawn. {saved}. Open iosStudios again.");
    log::error!("{line}");
    let _ = rustudio_core::crash::write_event(why, &line);
    crate::crash::record_fatal_message("GPU Watchdog", &line);
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::process::exit(0);
}

/// Touch-first settings for the egui chrome (as on Android).
pub mod touch {
    /// The window width (points) the first-run zoom aims for.
    pub const FIT_POINTS: f32 = 1350.0;
    pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.60..=0.70;

    pub fn setup(app: &mut crate::app::RustudioApp, ctx: &egui::Context) {
        let saved = crate::layout_store::load();
        let explicit_scale = rustudio_core::rustudio_settings::ui_scale();
        app.ed.auto_zoom = explicit_scale.is_none() && saved.as_ref().and_then(|l| l.zoom).is_none();
        ctx.options_mut(|o| {
            o.input_options.max_click_dist = 12.0;
            o.input_options.max_double_click_delay = 0.35;
            o.input_options.line_scroll_speed = 60.0;
        });
        ctx.all_styles_mut(|s| {
            s.spacing.interact_size = egui::vec2(44.0, 30.0);
            s.spacing.button_padding = egui::vec2(8.0, 6.0);
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.scroll = egui::style::ScrollStyle::solid();
            s.interaction.interact_radius = 8.0;
            s.interaction.resize_grab_radius_side = 10.0;
            s.interaction.resize_grab_radius_corner = 14.0;
            s.interaction.tooltip_delay = 0.6;
        });
    }

    /// The first frame with a window: the zoom that fits [`FIT_POINTS`]
    /// across the longer side of the screen, once per fresh layout.
    pub fn auto_zoom(ed: &mut crate::app::Editor, ctx: &egui::Context) {
        if let Some(scale) = rustudio_core::rustudio_settings::ui_scale() {
            ed.ui.zoom = scale;
            ed.auto_zoom = false;
            return;
        }
        if !ed.auto_zoom {
            return;
        }
        let rect = ctx.content_rect();
        if !rect.is_positive() {
            return;
        }
        let native = ctx.native_pixels_per_point().unwrap_or(1.0).max(0.5);
        let longer_px = rect.width().max(rect.height()) * ctx.pixels_per_point();
        let zoom = (longer_px / (native * FIT_POINTS)).clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
        let zoom = (zoom * 20.0).round() / 20.0;
        log::info!("first run: {longer_px:.0} px across at density {native:.2}: zoom {zoom:.2}");
        ed.ui.zoom = zoom;
        ed.auto_zoom = false;
    }
}

/// One request to Roblox at start, so Output says whether HTTPS works.
fn network_check() {
    let _ = std::thread::Builder::new().name("network-check".into()).spawn(|| {
        for url in [
            "https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64",
            "https://assetdelivery.roblox.com/v1/asset/?id=1",
        ] {
            let (err, line) = match rustudio_account::http::probe(url) {
                Ok(s) => (false, format!("network check: {s}")),
                Err(e) => (true, format!("network check: {e}; nothing from Roblox — sign-in, assets, Studio content — can work until this does")),
            };
            if err { log::warn!("{line}") } else { log::info!("{line}") }
            rustudio_core::studio_content::note(err, line);
        }
    });
}
