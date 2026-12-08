//! The built-in AI build chat: talk to Claude inside iosStudios, no
//! connector setup. The person's own Anthropic API key is kept on the
//! device; requests go straight from the phone to api.anthropic.com. Claude
//! gets a focused set of the app's MCP tools, and its calls take the same
//! path as calls from a connected MCP client (the MCP panel's tool groups,
//! confirmations and activity log apply): they're queued on
//! `Mcp::local_sender` and answered on the UI thread.

mod ui;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value as J};

use crate::mcp::server::{Job, ToolResult};

const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2023-06-01";
/// Tool rounds Claude gets for one message before it has to stop and
/// report (keeps a confused loop from running up the person's bill).
const MAX_ROUNDS: usize = 40;
/// Longest tool output passed back in one result.
const MAX_TOOL_TEXT: usize = 30_000;
const TOOL_TIMEOUT: Duration = Duration::from_secs(300);

/// Models offered in the picker: (API id, label).
pub const MODELS: &[(&str, &str)] = &[
    ("claude-sonnet-5-5", "Sonnet 5.5 · fast"),
    ("claude-opus-5-5", "Opus 5.5 · best builds"),
    ("claude-haiku-5-5", "Haiku 5.5 · cheapest"),
];

/// The tools Claude gets in the chat: building, scripting, checking and
/// files. A focused set keeps each request small (the full MCP catalog has
/// hundreds of tools); `run_luau` covers the rest.
const TOOLS: &[&str] = &[
    "session_info",
    "get_tree",
    "get_properties",
    "set_properties",
    "create_instance",
    "delete_instances",
    "clone_instance",
    "move_instance",
    "find_by_class",
    "get_bounding_box",
    "run_luau",
    "check_luau",
    "list_scripts",
    "get_source",
    "set_source",
    "create_script",
    "grep_scripts",
    "read_output",
    "screenshot",
    "camera_frame_instance",
    "get_lighting",
    "set_lighting",
    "insert_model",
    "export_model",
    "save_place",
    "list_files",
    "read_file",
    "write_file",
    "undo",
    "redo",
    "play",
    "stop",
];

const SYSTEM: &str = "You are the builder inside iosStudios, a Roblox Studio–style editor running on the person's iPhone. \
You change the open place directly with your tools; there is no other way for you to see or touch it. \
Instances are addressed by GetFullName paths (\"Workspace.Map.Door\"). For anything bigger than a few parts, write one run_luau script that builds it, \
rather than many single-part calls. Check new or edited scripts with check_luau before saving. Take a screenshot to look at your work when it matters. \
Save with save_place when a piece of work is done. Never publish to Roblox, and ask before changing a live Team Create place. \
Make original designs only: no copyrighted characters, logos or real car brands. \
The person reads your replies on a phone: keep them short, lead with what you did, and say plainly what you couldn't do or test.";

/// What the chat shows.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum Item {
    User(String),
    Assistant(String),
    Tool { id: String, name: String, detail: String, state: ToolState },
    Note(String),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ToolState {
    Running,
    Ok,
    Failed,
}

/// Events from the worker thread.
enum Ev {
    Text(String),
    ToolStart { id: String, name: String, detail: String },
    ToolEnd { id: String, ok: bool },
    Done { messages: Vec<J>, input_tokens: u64, output_tokens: u64 },
    Error { messages: Vec<J>, error: String },
}

struct Worker {
    rx: Receiver<Ev>,
    stop: Arc<AtomicBool>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    model: String,
}

pub struct AiChat {
    pub open: bool,
    pub items: Vec<Item>,
    pub input: String,
    pub model: String,
    api_key: String,
    pub key_draft: String,
    pub editing_key: bool,
    /// The conversation in API form.
    messages: Vec<J>,
    worker: Option<Worker>,
    pub tokens: (u64, u64),
    loaded: bool,
}

impl Default for AiChat {
    fn default() -> Self {
        AiChat {
            open: std::env::var_os("IOSSTUDIOS_SHOT_AI").is_some(),
            items: Vec::new(),
            input: String::new(),
            model: MODELS[0].0.into(),
            api_key: String::new(),
            key_draft: String::new(),
            editing_key: false,
            messages: Vec::new(),
            worker: None,
            tokens: (0, 0),
            loaded: false,
        }
    }
}

/// The last chat, so it's still there after the app restarts.
fn history_file() -> PathBuf {
    rustudio_core::paths::config().join("iosstudios").join("ai_chat_history.json")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct History {
    items: Vec<Item>,
    messages: Vec<J>,
    tokens: (u64, u64),
}

fn settings_file() -> PathBuf {
    rustudio_core::paths::config().join("iosstudios").join("ai_chat.json")
}

impl AiChat {
    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if let Ok(text) = std::fs::read_to_string(settings_file()) {
            if let Ok(s) = serde_json::from_str::<Saved>(&text) {
                self.api_key = s.api_key;
                if MODELS.iter().any(|(id, _)| *id == s.model) {
                    self.model = s.model;
                }
            }
        }
        if let Some(h) = std::fs::read_to_string(history_file()).ok().and_then(|t| serde_json::from_str::<History>(&t).ok()) {
            self.items = h.items;
            self.messages = h.messages;
            self.tokens = h.tokens;
            // A tool that was running when the app closed never finished.
            for it in &mut self.items {
                if let Item::Tool { state, .. } = it {
                    if *state == ToolState::Running {
                        *state = ToolState::Failed;
                    }
                }
            }
        }
    }

    fn save_history(&self) {
        let h = History { items: self.items.clone(), messages: self.messages.clone(), tokens: self.tokens };
        let f = history_file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string(&h) {
            let _ = std::fs::write(f, t);
        }
    }

    fn save(&self) {
        let f = settings_file();
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let s = Saved { api_key: self.api_key.clone(), model: self.model.clone() };
        if let Ok(text) = serde_json::to_string_pretty(&s) {
            let _ = std::fs::write(&f, text);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    pub fn has_key(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    pub fn set_key(&mut self, key: &str) {
        self.api_key = key.trim().to_string();
        self.save();
    }

    pub fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
        self.save();
    }

    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub fn new_chat(&mut self) {
        self.stop();
        self.items.clear();
        self.messages.clear();
        self.tokens = (0, 0);
        let _ = std::fs::remove_file(history_file());
    }

    pub fn stop(&mut self) {
        if let Some(w) = &self.worker {
            w.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Sends the person's message and starts Claude working.
    pub fn send(&mut self, text: String, jobs: Sender<Job>) {
        let text = text.trim().to_string();
        if text.is_empty() || self.busy() || !self.has_key() {
            return;
        }
        self.items.push(Item::User(text.clone()));
        self.messages.push(json!({ "role": "user", "content": [{ "type": "text", "text": text }] }));
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = RunCtx {
            key: self.api_key.clone(),
            model: self.model.clone(),
            messages: self.messages.clone(),
            tx,
            jobs,
            stop: stop.clone(),
        };
        let _ = std::thread::Builder::new().name("ai-chat".into()).spawn(move || run(ctx));
        self.worker = Some(Worker { rx, stop });
    }

    /// Takes in what the worker reported; true when something changed.
    pub fn poll(&mut self) -> bool {
        self.load();
        let Some(w) = &self.worker else { return false };
        let mut changed = false;
        let mut finished = false;
        while let Ok(ev) = w.rx.try_recv() {
            changed = true;
            match ev {
                Ev::Text(t) => self.items.push(Item::Assistant(t)),
                Ev::ToolStart { id, name, detail } => {
                    self.items.push(Item::Tool { id, name, detail, state: ToolState::Running })
                }
                Ev::ToolEnd { id, ok } => {
                    for it in self.items.iter_mut().rev() {
                        if let Item::Tool { id: i, state, .. } = it {
                            if *i == id {
                                *state = if ok { ToolState::Ok } else { ToolState::Failed };
                                break;
                            }
                        }
                    }
                }
                Ev::Done { messages, input_tokens, output_tokens } => {
                    self.messages = messages;
                    self.tokens.0 += input_tokens;
                    self.tokens.1 += output_tokens;
                    finished = true;
                }
                Ev::Error { messages, error } => {
                    self.messages = messages;
                    self.items.push(Item::Error(error));
                    finished = true;
                }
            }
        }
        if finished {
            self.worker = None;
            self.save_history();
        }
        changed
    }
}

struct RunCtx {
    key: String,
    model: String,
    messages: Vec<J>,
    tx: Sender<Ev>,
    jobs: Sender<Job>,
    stop: Arc<AtomicBool>,
}

/// The tool definitions Claude gets, from the MCP catalog.
fn tool_defs() -> Vec<J> {
    let mut out: Vec<J> = crate::mcp::tools::list()
        .into_iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| TOOLS.contains(&n)))
        .map(|t| {
            json!({
                "name": t["name"],
                "description": t["description"],
                "input_schema": t["inputSchema"],
            })
        })
        .collect();
    // One cache breakpoint after the tools: they're the same every request.
    if let Some(last) = out.last_mut() {
        last["cache_control"] = json!({ "type": "ephemeral" });
    }
    out
}

/// Moves the rolling cache breakpoint to the end of the conversation.
fn mark_cache(messages: &mut [J]) {
    for m in messages.iter_mut() {
        if let Some(blocks) = m["content"].as_array_mut() {
            for b in blocks {
                if let Some(o) = b.as_object_mut() {
                    o.remove("cache_control");
                }
            }
        }
    }
    if let Some(last) = messages.last_mut() {
        if let Some(b) = last["content"].as_array_mut().and_then(|a| a.last_mut()) {
            b["cache_control"] = json!({ "type": "ephemeral" });
        }
    }
}

/// A short line for the chat about what a tool call does.
fn describe(name: &str, input: &J) -> String {
    for key in ["path", "paths", "file", "parent", "class", "name"] {
        if let Some(v) = input.get(key) {
            let s = match v {
                J::String(s) => s.clone(),
                J::Array(a) => format!("{} items", a.len()),
                other => other.to_string(),
            };
            return truncate(&s, 60);
        }
    }
    if name == "run_luau" || name == "check_luau" {
        if let Some(code) = input.get("code").and_then(|c| c.as_str()) {
            return format!("{} lines of Luau", code.lines().count());
        }
    }
    String::new()
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// A tool result in the Messages API's form.
fn tool_result_blocks(r: &ToolResult) -> Vec<J> {
    let mut out = Vec::new();
    for c in &r.content {
        match c["type"].as_str() {
            Some("image") => out.push(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": c["mimeType"].as_str().unwrap_or("image/png"),
                    "data": c["data"],
                }
            })),
            _ => {
                let t = c["text"].as_str().map(str::to_string).unwrap_or_else(|| c.to_string());
                let t = if t.len() > MAX_TOOL_TEXT {
                    format!("{}\n… (cut: {} more characters)", &t[..t.floor_char_boundary(MAX_TOOL_TEXT)], t.len() - MAX_TOOL_TEXT)
                } else {
                    t
                };
                out.push(json!({ "type": "text", "text": t }));
            }
        }
    }
    if out.is_empty() {
        out.push(json!({ "type": "text", "text": "(no output)" }));
    }
    out
}

fn post(key: &str, body: &J) -> Result<J, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .post(API_URL)
        .header("content-type", "application/json")
        .header("x-api-key", key)
        .header("anthropic-version", API_VERSION)
        .send(body.to_string())
        .map_err(|e| format!("Couldn't reach Claude ({e}). Check your internet connection."))?;
    let status = resp.status().as_u16();
    let text = resp
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_string()
        .map_err(|e| format!("Claude's answer didn't arrive whole: {e}"))?;
    let v: J = serde_json::from_str(&text).map_err(|_| format!("Unexpected answer from Claude (HTTP {status})"))?;
    if (200..300).contains(&status) {
        return Ok(v);
    }
    let msg = v["error"]["message"].as_str().unwrap_or("unknown error").to_string();
    Err(match status {
        401 => "That API key was refused. Check it in the chat's key settings.".into(),
        402 | 403 => format!("Your Anthropic account can't run this request: {msg}"),
        429 => format!("Rate limited by Anthropic; wait a moment and try again. ({msg})"),
        529 | 503 => "Claude is overloaded right now; try again in a minute.".into(),
        _ => format!("Claude returned an error (HTTP {status}): {msg}"),
    })
}

fn run(mut c: RunCtx) {
    let tools = tool_defs();
    let system = json!([{ "type": "text", "text": SYSTEM, "cache_control": { "type": "ephemeral" } }]);
    let (mut tin, mut tout) = (0u64, 0u64);
    for round in 0..MAX_ROUNDS {
        if c.stop.load(Ordering::Relaxed) {
            let _ = c.tx.send(Ev::Error { messages: c.messages, error: "Stopped.".into() });
            return;
        }
        mark_cache(&mut c.messages);
        let body = json!({
            "model": c.model,
            "max_tokens": 8192,
            "system": system,
            "tools": tools,
            "messages": c.messages,
        });
        let resp = match post(&c.key, &body) {
            Ok(v) => v,
            Err(e) => {
                // The last message is the person's (or tool results): drop
                // nothing, so "try again" picks up where it stopped.
                let _ = c.tx.send(Ev::Error { messages: c.messages, error: e });
                return;
            }
        };
        tin += resp["usage"]["input_tokens"].as_u64().unwrap_or(0)
            + resp["usage"]["cache_read_input_tokens"].as_u64().unwrap_or(0)
            + resp["usage"]["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        tout += resp["usage"]["output_tokens"].as_u64().unwrap_or(0);
        let content = resp["content"].as_array().cloned().unwrap_or_default();
        c.messages.push(json!({ "role": "assistant", "content": content }));
        let mut results = Vec::new();
        for block in &content {
            match block["type"].as_str() {
                Some("text") => {
                    if let Some(t) = block["text"].as_str().filter(|t| !t.trim().is_empty()) {
                        let _ = c.tx.send(Ev::Text(t.trim().to_string()));
                    }
                }
                Some("tool_use") => {
                    let id = block["id"].as_str().unwrap_or_default().to_string();
                    let name = block["name"].as_str().unwrap_or_default().to_string();
                    let input = block["input"].clone();
                    let _ = c.tx.send(Ev::ToolStart { id: id.clone(), name: name.clone(), detail: describe(&name, &input) });
                    let r = if c.stop.load(Ordering::Relaxed) {
                        ToolResult::error("Stopped by the person before this ran.")
                    } else {
                        call_tool(&c.jobs, &name, input)
                    };
                    let _ = c.tx.send(Ev::ToolEnd { id: id.clone(), ok: !r.is_error });
                    results.push(json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "is_error": r.is_error,
                        "content": tool_result_blocks(&r),
                    }));
                }
                _ => {}
            }
        }
        if results.is_empty() {
            let _ = c.tx.send(Ev::Done { messages: c.messages, input_tokens: tin, output_tokens: tout });
            return;
        }
        c.messages.push(json!({ "role": "user", "content": results }));
        if round + 1 == MAX_ROUNDS {
            let _ = c.tx.send(Ev::Error {
                messages: c.messages,
                error: format!("Paused after {MAX_ROUNDS} steps. Say \"keep going\" to continue."),
            });
            return;
        }
    }
}

fn call_tool(jobs: &Sender<Job>, name: &str, args: J) -> ToolResult {
    let (reply, rx) = channel();
    let job = Job { tool: name.to_string(), args, client: "iosStudios AI".into(), reply };
    if jobs.send(job).is_err() {
        return ToolResult::error("iosStudios closed.");
    }
    rx.recv_timeout(TOOL_TIMEOUT)
        .unwrap_or_else(|_| ToolResult::error("The editor didn't answer in 5 minutes (is the app in the background?)."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chat_tool_exists() {
        let defs = tool_defs();
        for name in TOOLS {
            assert!(defs.iter().any(|d| d["name"] == *name), "{name} isn't an MCP tool");
        }
        assert!(defs.last().unwrap().get("cache_control").is_some());
    }

    #[test]
    fn one_rolling_cache_mark() {
        let mut m = vec![
            json!({ "role": "user", "content": [{ "type": "text", "text": "a" }] }),
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "b" }] }),
        ];
        mark_cache(&mut m);
        mark_cache(&mut m);
        let marks = m.iter().flat_map(|x| x["content"].as_array().unwrap().clone()).filter(|b| b.get("cache_control").is_some()).count();
        assert_eq!(marks, 1);
        assert!(m[1]["content"][0].get("cache_control").is_some());
    }

    #[test]
    fn images_become_image_blocks() {
        let r = ToolResult {
            content: vec![json!({ "type": "image", "data": "AAAA", "mimeType": "image/png" }), json!({ "type": "text", "text": "x" })],
            is_error: false,
        };
        let b = tool_result_blocks(&r);
        assert_eq!(b[0]["source"]["media_type"], "image/png");
        assert_eq!(b[1]["text"], "x");
    }
}
