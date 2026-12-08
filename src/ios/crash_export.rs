//! Saving crash reports and backups where the user can reach them: on
//! iOS, folders in the app's Documents, which the Files app shows under
//! On My iPhone ▸ Rustudio.

use std::path::PathBuf;

/// Result / status update from a crash report export attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportStatus {
    Success(String),
    Cancelled,
    Error(String),
}

/// (Android's save dialog answers later; here the save is immediate.)
pub fn poll_export_status() -> Option<ExportStatus> {
    None
}

/// Writes the report into `Documents/Crash Reports`.
pub fn export_crash_txt_saf(suggested_name: &str, content: String) -> ExportStatus {
    match save_bytes_to_downloads("Crash Reports", suggested_name, "text/plain", content.as_bytes()) {
        Ok(p) => ExportStatus::Success(format!("Saved to Files ▸ On My iPhone ▸ iosStudios ▸ {p}")),
        Err(e) => ExportStatus::Error(e),
    }
}

/// `Documents/<relative_dir>/<file_name>` (an Android `Download/…` path
/// loses its `Download/` prefix). Returns the path under Documents.
pub fn save_bytes_to_downloads(relative_dir: &str, file_name: &str, _mime_type: &str, bytes: &[u8]) -> super::jni::Result<String> {
    let rel = relative_dir.trim_start_matches("Download/").trim_matches('/');
    let dir: PathBuf = super::data_dir().join(if rel.is_empty() { "Downloads" } else { rel });
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name: String = file_name.chars().map(|c| if c == '/' || c == '\\' { '_' } else { c }).collect();
    let path = dir.join(&name);
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.strip_prefix(super::data_dir()).map(|p| p.display().to_string()).unwrap_or_else(|_| path.display().to_string()))
}

/// Crash reports carried over from the last run.
pub fn save_to_downloads_android(file_name: &str, bytes: &[u8]) -> super::jni::Result<String> {
    save_bytes_to_downloads("Crash Reports", file_name, "text/plain", bytes)
}
