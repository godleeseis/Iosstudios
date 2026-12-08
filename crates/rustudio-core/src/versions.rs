//! Place versions: every save of a local place first copies the file it's
//! about to replace into `<data>/Versions/<name>-<hash>/`, so the project
//! hub can list earlier versions and put one back. The newest [`KEEP`]
//! are kept. (An iosStudios 2.0 feature; Studio's own version history lives
//! on Roblox's servers.)

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Versions kept per place (estimate: a day of saving every half hour).
pub const KEEP: usize = 20;
/// Saves closer together than this keep one version, so a burst of saves
/// (an agent saving after every step) doesn't push the history out.
const MIN_GAP_SECS: u64 = 120;

fn is_place(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rbxl") || e.eq_ignore_ascii_case("rbxlx"))
}

/// A stable short id for a place file's location.
pub fn path_key(p: &Path) -> String {
    let full = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in full.to_string_lossy().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:08x}", h as u32)
}

pub fn versions_dir(place: &Path) -> PathBuf {
    let stem = place.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "place".into());
    crate::paths::data().join("Versions").join(format!("{stem}-{}", path_key(place)))
}

/// Versions of a place, newest first: (file, when saved, bytes).
pub fn list(place: &Path) -> Vec<(PathBuf, SystemTime, u64)> {
    let Ok(rd) = std::fs::read_dir(versions_dir(place)) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .flatten()
        .filter(|e| is_place(&e.path()))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.path(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

/// Before `place` is overwritten: copy what's there now into its versions.
pub fn snapshot_before_overwrite(place: &Path) {
    if !is_place(place) {
        return;
    }
    let Ok(meta) = std::fs::metadata(place) else { return };
    if meta.len() == 0 {
        return;
    }
    let existing = list(place);
    if let Some((_, newest, _)) = existing.first() {
        if newest.elapsed().map(|d| d.as_secs() < MIN_GAP_SECS).unwrap_or(false) {
            return;
        }
    }
    let dir = versions_dir(place);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let stem = place.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "place".into());
    let ext = place.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "rbxl".into());
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
    let dest = dir.join(format!("{stem}_{stamp}.{ext}"));
    if std::fs::copy(place, &dest).is_ok() {
        for (old, _, _) in list(place).into_iter().skip(KEEP) {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Puts a saved version back as `place` (what's there now becomes a version
/// first, so a restore can be undone).
pub fn restore(place: &Path, version: &Path) -> Result<(), String> {
    let data = std::fs::read(version).map_err(|e| format!("{}: {e}", version.display()))?;
    if std::fs::metadata(place).is_ok() {
        let dir = versions_dir(place);
        let _ = std::fs::create_dir_all(&dir);
        let stem = place.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = place.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "rbxl".into());
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
        let _ = std::fs::copy(place, dir.join(format!("{stem}_{stamp}_before-restore.{ext}")));
    }
    std::fs::write(place, data).map_err(|e| format!("{}: {e}", place.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_stable_and_short() {
        let a = path_key(Path::new("/x/y/Game.rbxl"));
        assert_eq!(a, path_key(Path::new("/x/y/Game.rbxl")));
        assert_ne!(a, path_key(Path::new("/x/z/Game.rbxl")));
        assert_eq!(a.len(), 8);
    }
}
