//! File tools: put files in the app's own folder (models, sounds, images,
//! place files) and look at what is there, and compile-check Luau without
//! running it. On a phone the app's folder is the only place the agent can
//! reach, and the person sees it in the Files app (Files ▸ On My iPhone ▸
//! Rustudio), so these are how a model or a sound gets onto the device.

use std::path::{Component, Path, PathBuf};

use rbx_dom_weak::types::Variant;
use serde_json::{json, Value as J};

use super::server::ToolResult;
use super::tree;
use crate::app::Editor;

type R<T> = Result<T, String>;

/// Largest file `write_file` takes in one call (the request body limit is
/// 64 MB and base64 adds a third; bigger files go in with `append`).
const MAX_WRITE: usize = 40 << 20;
/// Largest file `read_file` returns.
const MAX_READ: u64 = 8 << 20;

/// The folder relative paths are under: the app's data folder (Documents on
/// iOS, the external files folder on Android, `~/.local/share` elsewhere).
pub fn data_root() -> PathBuf {
    rustudio_core::paths::data()
}

/// A path from an agent: relative ones are under [`data_root`]; `..` is
/// refused either way.
fn resolve(p: &str) -> R<PathBuf> {
    let p = p.trim();
    if p.is_empty() {
        return Err("empty path".into());
    }
    let path = Path::new(p);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("\"..\" isn't allowed in a path".into());
    }
    Ok(if path.is_absolute() { path.to_path_buf() } else { data_root().join(path) })
}

fn b64_decode(s: &str) -> R<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let clean: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c).ok_or_else(|| format!("not base64 (character {:?})", c as char))? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        let keep = match chunk.len() {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => return Err("not base64 (truncated)".into()),
        };
        out.extend_from_slice(&bytes[..keep]);
    }
    Ok(out)
}

pub fn write_file(a: &J) -> R<ToolResult> {
    let file = resolve(a.get("file").and_then(|v| v.as_str()).ok_or("missing \"file\"")?)?;
    let bytes = match (a.get("text").and_then(|v| v.as_str()), a.get("base64").and_then(|v| v.as_str())) {
        (Some(t), None) => t.as_bytes().to_vec(),
        (None, Some(b)) => b64_decode(b)?,
        _ => return Err("give exactly one of \"text\" or \"base64\"".into()),
    };
    if bytes.len() > MAX_WRITE {
        return Err(format!("{} bytes in one call is too many (max {MAX_WRITE}); send it in parts with \"append\": true", bytes.len()));
    }
    let append = a.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    }
    if append {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .map_err(|e| format!("Couldn't open {}: {e}", file.display()))?;
        f.write_all(&bytes).map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
    } else {
        // Whole file, or nothing: write beside it, then rename over.
        let tmp = file.with_extension(format!(
            "{}.part",
            file.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
        ));
        std::fs::write(&tmp, &bytes).map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("Couldn't write {}: {e}", file.display()))?;
    }
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    Ok(ToolResult::json(&json!({
        "file": file.display().to_string(),
        "wrote": bytes.len(),
        "size": size,
        "appended": append,
    })))
}

pub fn read_file(a: &J) -> R<ToolResult> {
    let file = resolve(a.get("file").and_then(|v| v.as_str()).ok_or("missing \"file\"")?)?;
    let meta = std::fs::metadata(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a folder: use list_files", file.display()));
    }
    let offset = a.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
    let max = a.get("max_bytes").and_then(|v| v.as_u64()).unwrap_or(MAX_READ).min(MAX_READ);
    let data = {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        f.take(max).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        buf
    };
    let end = offset + data.len() as u64;
    let mut out = json!({
        "file": file.display().to_string(),
        "size": meta.len(),
        "offset": offset,
        "bytes": data.len(),
        "more": end < meta.len(),
    });
    match String::from_utf8(data) {
        Ok(t) if !a.get("base64").and_then(|v| v.as_bool()).unwrap_or(false) => out["text"] = json!(t),
        Ok(t) => out["base64"] = json!(super::exec::base64(t.as_bytes())),
        Err(e) => out["base64"] = json!(super::exec::base64(e.as_bytes())),
    }
    Ok(ToolResult::json(&out))
}

pub fn list_files(a: &J) -> R<ToolResult> {
    let dir = match a.get("folder").and_then(|v| v.as_str()) {
        Some(p) if !p.trim().is_empty() => resolve(p)?,
        _ => data_root(),
    };
    let depth = a.get("depth").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 6) as usize;
    let mut entries = Vec::new();
    fn walk(dir: &Path, root: &Path, depth: usize, out: &mut Vec<J>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut items: Vec<_> = rd.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            if out.len() >= 2000 {
                return;
            }
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            let rel = p.strip_prefix(root).unwrap_or(&p).display().to_string();
            if m.is_dir() {
                out.push(json!({ "path": rel + "/", "dir": true }));
                if depth > 1 {
                    walk(&p, root, depth - 1, out);
                }
            } else {
                out.push(json!({ "path": rel, "size": m.len() }));
            }
        }
    }
    if !dir.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    walk(&dir, &dir, depth, &mut entries);
    Ok(ToolResult::json(&json!({ "folder": dir.display().to_string(), "entries": entries })))
}

/// Compiles one chunk; Err(message) on a syntax error.
fn compile(source: &str) -> Result<(), String> {
    rustudio_engine::bytecode_cache::compiler().compile(source).map(|_| ()).map_err(|e| {
        let m = e.to_string();
        // "[string \"…\"]:12: Expected …" → ":12: Expected …" reads better.
        match m.find("]:") {
            Some(i) => format!("line {}", &m[i + 2..]),
            None => m,
        }
    })
}

impl Editor {
    pub(crate) fn mcp_check_luau(&self, a: &J) -> R<ToolResult> {
        if let Some(code) = a.get("code").and_then(|v| v.as_str()) {
            return Ok(ToolResult::json(&match compile(code) {
                Ok(()) => json!({ "ok": true }),
                Err(e) => json!({ "ok": false, "error": e }),
            }));
        }
        let doc = &self.game.doc;
        let targets: Vec<_> = match a.get("path").and_then(|v| v.as_str()) {
            Some(p) => {
                let root = tree::resolve(doc, p)?;
                doc.dom.descendants_of(root).map(|i| i.referent()).collect()
            }
            None => doc.dom.descendants().map(|i| i.referent()).collect(),
        };
        let mut checked = 0;
        let mut errors = Vec::new();
        for r in targets {
            let Some(inst) = doc.dom.get_by_ref(r) else { continue };
            if !rustudio_core::doc::is_a(inst.class.as_str(), "LuaSourceContainer") {
                continue;
            }
            let Some(Variant::String(src)) = doc.prop(r, "Source") else { continue };
            checked += 1;
            if let Err(e) = compile(src.as_str()) {
                errors.push(json!({ "script": tree::path(doc, r), "error": e }));
            }
        }
        Ok(ToolResult::json(&json!({ "ok": errors.is_empty(), "scripts_checked": checked, "errors": errors })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for s in ["", "a", "ab", "abc", "abcd", "hello world!"] {
            assert_eq!(b64_decode(&super::super::exec::base64(s.as_bytes())).unwrap(), s.as_bytes());
        }
    }

    #[test]
    fn refuses_parent_dirs() {
        assert!(resolve("../x").is_err());
        assert!(resolve("a/../../x").is_err());
        assert!(resolve("Models/car.rbxm").unwrap().ends_with("Models/car.rbxm"));
    }

    #[test]
    fn compile_reports_line() {
        assert!(compile("local x = 1").is_ok());
        let e = compile("local x = \nif").unwrap_err();
        assert!(e.contains('2') || e.contains("line"), "{e}");
    }
}
