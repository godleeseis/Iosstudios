//! Built-in pure-Rust public reverse tunnel + permanent relay registration for
//! the MCP server (no Termux, no external binaries).
//! Uses `https://localtunnel.me/?new` and bridges incoming HTTP/SSE connections
//! straight to `127.0.0.1:<local_port>`, while MCP's Bearer token enforces
//! authentication on every request. Once live, automatically registers the
//! tunnel with the configured permanent relay so Claude and ChatGPT can use a
//! stable URL and Connect Code.

use std::io;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::settings::normalize_relay_url;

/// Re-register with the relay every 30 minutes so the mapping TTL never expires.
const RELAY_REREGISTER_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
const RELAY_DELETE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the public tunnel is probed end to end (estimate: frequent
/// enough to recover within ~30 s, light enough to not matter on mobile data).
const HEALTH_INTERVAL: Duration = Duration::from_secs(15);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(8);
/// Consecutive failed probes before the tunnel is rebuilt.
const HEALTH_FAILS_TO_REBUILD: u32 = 2;
/// How often the relay's mapping is checked (it can go stale on its own).
const RELAY_CHECK_INTERVAL: Duration = Duration::from_secs(60);
/// Header every response from rustudio's MCP server carries, so a probe can
/// tell our server answering from the tunnel provider's own error page.
pub const ALIVE_HEADER: &str = "X-iosStudios-Mcp";

#[derive(Clone, Debug, Default)]
pub struct TunnelState {
    pub running: bool,
    pub connecting: bool,
    pub public_url: Option<String>,
    pub error: Option<String>,
    pub permanent_url: Option<String>,
    pub relay_registered: bool,
    pub relay_error: Option<String>,
    /// The last end-to-end probe through the public URL reached this app.
    pub healthy: bool,
    pub last_ok: Option<Instant>,
    /// Times the tunnel was rebuilt after going dead.
    pub reconnects: u32,
}

#[derive(Clone, Debug)]
struct RelayConfig {
    relay_url: String,
    connect_code: String,
    bearer_token: String,
}

impl RelayConfig {
    fn permanent_url(&self) -> String {
        let base = normalize_relay_url(&self.relay_url);
        format!("{}/api/mcp/{}", base.trim_end_matches('/'), self.connect_code)
    }

    fn register_endpoint(&self) -> String {
        let base = normalize_relay_url(&self.relay_url);
        format!("{}/api/register", base.trim_end_matches('/'))
    }
}

pub struct PublicTunnel {
    stop: Arc<AtomicBool>,
    unregistered: Arc<AtomicBool>,
    reregister_now: Arc<AtomicBool>,
    check_now: Arc<AtomicBool>,
    state: Arc<Mutex<TunnelState>>,
    relay: Arc<Mutex<RelayConfig>>,
    local_port: u16,
}

impl PublicTunnel {
    pub fn start(
        local_port: u16,
        relay_url: String,
        connect_code: String,
        bearer_token: String,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let unregistered = Arc::new(AtomicBool::new(false));
        let reregister_now = Arc::new(AtomicBool::new(false));
        let cfg = RelayConfig {
            relay_url: normalize_relay_url(&relay_url),
            connect_code,
            bearer_token,
        };
        let permanent_url = Some(cfg.permanent_url());
        let state = Arc::new(Mutex::new(TunnelState {
            running: true,
            connecting: true,
            public_url: None,
            error: None,
            permanent_url,
            relay_registered: false,
            relay_error: None,
            ..Default::default()
        }));
        let relay = Arc::new(Mutex::new(cfg));
        let check_now = Arc::new(AtomicBool::new(false));

        let stop_bg = stop.clone();
        let rereg_bg = reregister_now.clone();
        let check_bg = check_now.clone();
        let state_bg = state.clone();
        let relay_bg = relay.clone();
        thread::Builder::new()
            .name("mcp-public-tunnel".into())
            .spawn(move || run_tunnel(local_port, stop_bg, rereg_bg, check_bg, state_bg, relay_bg))
            .ok();

        Self {
            stop,
            unregistered,
            reregister_now,
            check_now,
            state,
            relay,
            local_port,
        }
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    /// Probe the tunnel and the relay right away (e.g. the app just came
    /// back on screen, where the network may have changed while it was away).
    pub fn check_now(&self) {
        self.check_now.store(true, Ordering::Relaxed);
        self.reregister_now.store(true, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> TunnelState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Updates relay configuration (e.g. after regenerating `connect_code`,
    /// editing `relay_url`, or rotating the bearer token) and triggers an
    /// immediate re-registration while keeping the active tunnel running.
    pub fn update_relay(&self, relay_url: String, connect_code: String, bearer_token: String) {
        let new_cfg = RelayConfig {
            relay_url: normalize_relay_url(&relay_url),
            connect_code,
            bearer_token,
        };
        let old_cfg = if let Ok(mut guard) = self.relay.lock() {
            let prev = guard.clone();
            *guard = new_cfg.clone();
            Some(prev)
        } else {
            None
        };

        let was_registered = if let Ok(mut g) = self.state.lock() {
            let prev_reg = g.relay_registered;
            g.permanent_url = Some(new_cfg.permanent_url());
            g.relay_registered = false;
            g.relay_error = None;
            prev_reg
        } else {
            false
        };

        // Best-effort cleanup of the old key if key or relay changed.
        if was_registered {
            if let Some(old) = old_cfg {
                if old.connect_code != new_cfg.connect_code || old.relay_url != new_cfg.relay_url {
                    spawn_unregister(old);
                }
            }
        }

        self.reregister_now.store(true, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let was_registered = if let Ok(mut g) = self.state.lock() {
            let prev = g.relay_registered;
            g.running = false;
            g.connecting = false;
            g.relay_registered = false;
            prev
        } else {
            false
        };
        if !self.unregistered.swap(true, Ordering::Relaxed) && was_registered {
            if let Ok(cfg) = self.relay.lock() {
                spawn_unregister(cfg.clone());
            }
        }
    }
}

impl Drop for PublicTunnel {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_state(state: &Mutex<TunnelState>, f: impl FnOnce(&mut TunnelState)) {
    if let Ok(mut g) = state.lock() {
        f(&mut g);
    }
}

/// Sleeps up to `d`, waking early when `stop` is set.
fn nap(d: Duration, stop: &AtomicBool) {
    let end = Instant::now() + d;
    while !stop.load(Ordering::Relaxed) && Instant::now() < end {
        thread::sleep(Duration::from_millis(200));
    }
}

/// Opens the public tunnel, bridges it to the local server, and keeps it
/// alive: every HEALTH_INTERVAL a request goes out through the public URL
/// and must come back from this app. When it doesn't (the provider dropped
/// our client, the network changed, the phone slept), the tunnel is torn
/// down, a new one is opened and the relay is pointed at it.
fn run_tunnel(
    local_port: u16,
    stop: Arc<AtomicBool>,
    reregister_now: Arc<AtomicBool>,
    check_now: Arc<AtomicBool>,
    state: Arc<Mutex<TunnelState>>,
    relay: Arc<Mutex<RelayConfig>>,
) {
    let current_url: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    // Relay keeper: registers whenever the tunnel URL changes, refreshes
    // every 30 minutes, and checks the relay's mapping every minute.
    let relay_handle = {
        let (stop, rereg, state, relay, url) =
            (stop.clone(), reregister_now.clone(), state.clone(), relay.clone(), current_url.clone());
        thread::Builder::new()
            .name("mcp-relay-keeper".into())
            .spawn(move || run_relay_keeper(&url, &stop, &rereg, &state, &relay))
            .ok()
    };

    let mut backoff = Duration::from_secs(2);
    let mut first = true;
    while !stop.load(Ordering::Relaxed) {
        set_state(&state, |g| {
            g.connecting = true;
            g.healthy = false;
        });
        let (host, remote_port, url, max_conn) = match register_tunnel() {
            Ok(v) => v,
            Err(e) => {
                set_state(&state, |g| {
                    g.connecting = false;
                    g.error = Some(format!("{e} — retrying in {}s", backoff.as_secs()));
                });
                nap(backoff, &stop);
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
        };
        backoff = Duration::from_secs(2);
        let mcp_url = format!("{}/mcp", url.trim_end_matches('/'));
        if let Ok(mut u) = current_url.lock() {
            *u = Some(mcp_url.clone());
        }
        let perm_url = relay.lock().ok().map(|c| c.permanent_url());
        set_state(&state, |g| {
            g.connecting = false;
            g.public_url = Some(mcp_url.clone());
            g.permanent_url = perm_url;
            g.error = None;
            if !first {
                g.reconnects += 1;
            }
        });
        first = false;
        // The relay must follow the new URL.
        reregister_now.store(true, Ordering::Relaxed);

        // This tunnel's workers; they end when `gen_stop` is set.
        let gen_stop = Arc::new(AtomicBool::new(false));
        for _ in 0..max_conn.clamp(1, 6) {
            let stop_w = gen_stop.clone();
            let host_w = host.clone();
            thread::spawn(move || {
                while !stop_w.load(Ordering::Relaxed) {
                    match TcpStream::connect((host_w.as_str(), remote_port)) {
                        Ok(remote) => {
                            let _ = remote.set_nodelay(true);
                            if bridge_once(remote, local_port, &stop_w).is_err() {
                                thread::sleep(Duration::from_millis(250));
                            }
                        }
                        Err(_) => thread::sleep(Duration::from_millis(600)),
                    }
                }
            });
        }

        // Supervise. The first probe waits for the workers to attach.
        let mut next = Instant::now() + Duration::from_secs(4);
        let mut fails = 0;
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(250));
            let forced = check_now.swap(false, Ordering::Relaxed);
            if !forced && Instant::now() < next {
                continue;
            }
            next = Instant::now() + HEALTH_INTERVAL;
            if probe_tunnel(&mcp_url) {
                fails = 0;
                set_state(&state, |g| {
                    g.healthy = true;
                    g.last_ok = Some(Instant::now());
                    g.error = None;
                });
            } else {
                fails += 1;
                set_state(&state, |g| g.healthy = false);
                if fails >= HEALTH_FAILS_TO_REBUILD {
                    set_state(&state, |g| {
                        g.error = Some("Tunnel stopped answering — opening a new one…".into())
                    });
                    break;
                }
                // Recheck soon rather than waiting a full interval.
                next = Instant::now() + Duration::from_secs(3);
            }
        }
        // Workers blocked mid-request finish that request and then stop.
        gen_stop.store(true, Ordering::Relaxed);
    }
    if let Some(h) = relay_handle {
        let _ = h.join();
    }
}

/// A request through the public URL that comes back from this app (our
/// server stamps ALIVE_HEADER on every response; the tunnel provider's own
/// "no client" pages don't have it).
fn probe_tunnel(mcp_url: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HEALTH_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    match agent.get(mcp_url).header("bypass-tunnel-reminder", "1").call() {
        Ok(resp) => resp.headers().contains_key(ALIVE_HEADER),
        Err(_) => false,
    }
}

/// Whether the relay's permanent URL still reaches a live tunnel. The relay
/// answers 404 / 502 / 503 / 504 when its mapping is missing or stale.
fn probe_relay(cfg: &RelayConfig) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HEALTH_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    match agent.get(&cfg.permanent_url()).call() {
        Ok(resp) => {
            if resp.headers().contains_key(ALIVE_HEADER) {
                return true;
            }
            !matches!(resp.status().as_u16(), 404 | 502 | 503 | 504)
        }
        Err(_) => false,
    }
}

fn run_relay_keeper(
    current_url: &Mutex<Option<String>>,
    stop: &AtomicBool,
    reregister_now: &AtomicBool,
    state: &Mutex<TunnelState>,
    relay: &Mutex<RelayConfig>,
) {
    let mut last_attempt: Option<Instant> = None;
    let mut last_check = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(250));
        let Some(mcp_url) = current_url.lock().ok().and_then(|u| u.clone()) else { continue };
        let cfg = match relay.lock() {
            Ok(g) => g.clone(),
            Err(_) => break,
        };
        let mut forced = reregister_now.swap(false, Ordering::Relaxed);
        // A registered relay is re-checked every minute; a stale mapping is
        // the "Relay Live but Bad Gateway" case.
        let registered = state.lock().map(|g| g.relay_registered && g.healthy).unwrap_or(false);
        if registered && last_check.elapsed() >= RELAY_CHECK_INTERVAL {
            last_check = Instant::now();
            if !probe_relay(&cfg) {
                forced = true;
            }
        }
        let due = last_attempt.map_or(true, |t| t.elapsed() >= RELAY_REREGISTER_INTERVAL);
        // Failed registrations retry every 20 s instead of every 30 minutes.
        let retry = last_attempt.is_some_and(|t| t.elapsed() >= Duration::from_secs(20))
            && state.lock().map(|g| !g.relay_registered).unwrap_or(false);
        if !(forced || due || retry) {
            continue;
        }
        let res = register_with_relay(&cfg, &mcp_url);
        last_attempt = Some(Instant::now());
        last_check = Instant::now();
        if !stop.load(Ordering::Relaxed) {
            set_state(state, |g| {
                g.permanent_url = Some(cfg.permanent_url());
                match res {
                    Ok(()) => {
                        g.relay_registered = true;
                        g.relay_error = None;
                    }
                    Err(e) => {
                        g.relay_registered = false;
                        g.relay_error = Some(e);
                    }
                }
            });
        }
    }
}

fn register_with_relay(cfg: &RelayConfig, mcp_url: &str) -> Result<(), String> {
    if cfg.connect_code.is_empty() {
        return Err("Connect code is empty".into());
    }
    let endpoint = cfg.register_endpoint();
    let payload = serde_json::json!({
        "key": cfg.connect_code,
        "tunnelUrl": mcp_url,
        "token": cfg.bearer_token,
    });
    let body = serde_json::to_string(&payload).map_err(|e| format!("JSON encode error: {e}"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(RELAY_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let resp = agent
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| format!("Relay unreachable ({endpoint}): {e}"))?;
    let status = resp.status().as_u16();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!("Relay returned HTTP {status} ({endpoint})"))
    }
}

fn spawn_unregister(cfg: RelayConfig) {
    if cfg.connect_code.is_empty() {
        return;
    }
    thread::Builder::new()
        .name("mcp-relay-unregister".into())
        .spawn(move || {
            let endpoint = format!("{}?key={}", cfg.register_endpoint(), cfg.connect_code);
            let body = serde_json::json!({ "key": cfg.connect_code }).to_string();
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(RELAY_DELETE_TIMEOUT))
                .http_status_as_error(false)
                .build()
                .into();
            if let Ok(req) = ureq::http::Request::builder()
                .method("DELETE")
                .uri(&endpoint)
                .header("Content-Type", "application/json")
                .body(body)
            {
                let _ = agent.run(req);
            }
        })
        .ok();
}

fn register_tunnel() -> Result<(String, u16, String, usize), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .into();
    let mut last_err = String::new();
    for (host, endpoint) in [
        ("localtunnel.me", "https://localtunnel.me/?new"),
        ("loca.lt", "https://loca.lt/?new"),
    ] {
        match agent.get(endpoint).call() {
            Ok(mut resp) => {
                let body: serde_json::Value = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| format!("Invalid tunnel response: {e}"))?;
                let url = body
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "Tunnel response missing url".to_string())?
                    .to_string();
                let port = body
                    .get("port")
                    .and_then(|v| v.as_u64())
                    .and_then(|p| u16::try_from(p).ok())
                    .ok_or_else(|| "Tunnel response missing port".to_string())?;
                let max_conn = body
                    .get("max_conn_count")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(4) as usize;
                return Ok((host.to_string(), port, url, max_conn));
            }
            Err(e) => {
                last_err = format!("{endpoint}: {e}");
            }
        }
    }
    Err(format!("Could not open public tunnel ({last_err})"))
}

fn bridge_once(mut remote: TcpStream, local_port: u16, stop: &AtomicBool) -> io::Result<()> {
    use std::io::{Read, Write};
    // Wait for the first bytes from the remote client before connecting to the local MCP server.
    // Connecting eagerly causes the local HTTP server to time out idle pool sockets and drop the tunnel (503).
    let _ = remote.set_read_timeout(Some(Duration::from_millis(500)));
    let mut first = [0u8; 4096];
    let first_n = loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        match remote.read(&mut first) {
            Ok(0) => return Ok(()),
            Ok(n) => break n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => continue,
            Err(e) => return Err(e),
        }
    };
    let _ = remote.set_read_timeout(None);
    let mut local = TcpStream::connect(("127.0.0.1", local_port))?;
    let _ = local.set_nodelay(true);
    local.write_all(&first[..first_n])?;
    let mut r_in = remote.try_clone()?;
    let mut l_out = local.try_clone()?;
    let mut l_in = local;
    let mut r_out = remote;
    let t = thread::spawn(move || {
        let _ = io::copy(&mut r_in, &mut l_out);
        let _ = l_out.shutdown(std::net::Shutdown::Write);
    });
    if !stop.load(Ordering::Relaxed) {
        let _ = io::copy(&mut l_in, &mut r_out);
        let _ = r_out.shutdown(std::net::Shutdown::Write);
    }
    let _ = t.join();
    Ok(())
}
