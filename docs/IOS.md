# Rustudio on iPhone / iPad (iOS port)

A port of Rustudio Android 1.1.2r2 to iOS 16+ (arm64). It runs the same
touch-first editor as the Android build, drawn with Metal.

## Getting the IPA

`.github/workflows/ios-ipa.yml` builds an unsigned IPA on a GitHub macOS
runner on every push to `main` (or by hand: Actions ▸ iOS IPA Build ▸ Run
workflow). Download it from the run's **Artifacts**; a `v*` tag also
attaches it to that tag's Release.

Install it with Sideloadly, AltStore, SideStore or TrollStore (they sign
it for your device; with a free Apple ID the app expires after 7 days and
must be refreshed).

## Files

The app's `Documents` folder is the data folder: in the Files app it is
**On My iPhone ▸ Rustudio**. Put `.rbxl` / `.rbxm` files there, or use the
in-app file picker's **System Picker** button to import from iCloud Drive
and other apps (copies land in `Imported/`). Crash reports go to
`Crash Reports/`, Studio's downloaded content to `content/`.

## MCP (connecting Claude)

The MCP server, its public tunnel and the relay work as on Android. iPhones
have no split screen, so while the MCP server is on Rustudio keeps running
in the background (silent audio that mixes with other apps; Info.plist
`UIBackgroundModes`), and its calls are answered without drawing
(src/ios/background.rs). Editing the place, scripts and Luau work from the
Claude app; Play sessions and screenshots wait until Rustudio is back on
screen. Turning the MCP server off ends the keep-alive.

## How the port is put together

* `src/ios/` is the platform layer, mounted as `crate::android` so the
  phone code the two systems share is unchanged. It reuses the Android
  files without Java in them (keyboard room, text input queue, clipboard
  cache, in-app file picker, text bar, bootstrapper) and answers the JNI
  calls with UIKit (`src/ios/uikit.rs`, objc2).
* Code shared by both phones is behind
  `any(target_os = "android", target_os = "ios")`; Android-only code
  (Vulkan/Turnip probes, JNI, the APK updater) stays behind
  `target_os = "android"`.
* `ios/Info.plist` is the bundle's plist; the workflow fills in the version.

## Not done yet

* Motion sensors (Core Motion): games see no accelerometer / gyroscope.
* Hardware-keyboard shortcuts (Cmd+C etc.): typing works, shortcuts don't.
* Luau native code (`--!native`) is off: iOS forbids executable memory.
* "Open in Rustudio" from other apps: import through the picker instead.
* In-app updates: install new IPAs by sideloading.
