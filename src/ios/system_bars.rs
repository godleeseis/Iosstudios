//! The status bar is hidden by Info.plist (`UIStatusBarHidden`) and the
//! home indicator stays where the safe area keeps it: nothing to do per
//! frame, unlike Android's immersive mode.

pub fn hide() {}

pub fn before_frame(_raw: &egui::RawInput) {}

pub fn keyboard_closed() {}
