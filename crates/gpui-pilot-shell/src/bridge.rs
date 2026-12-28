//! Zero-copy RPC observer bridge wiring `gpui-pilot` server traffic into [`BugCollector`].

use crate::collector::{install_panic_hook, BugCollector};
use crate::redaction::{redact_message, ControlSample, EventKind, ShellEvent};
use crate::shell::ShellHostConfig;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use gpui_pilot::protocol::RegionBounds;
use gpui_pilot::server::RpcObserver;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

const ACTION_OPS: &[&str] = &["click", "type", "press", "drag", "scroll", "resize"];

#[derive(Default)]
struct BridgeState {
    seq: u64,
    last_state_hash: HashMap<u64, u64>,
    /// Input surface to window, learned from frames.
    surface_windows: HashMap<u64, u64>,
}

impl BridgeState {
    /// Actions omit `window` unless the client pinned one, but always carry `guard.surface`.
    /// Resolve it to the window its frames were recorded under so detectors can pair them.
    fn action_window(&self, params: &Value) -> u64 {
        if let Some(window) = params.get("window").and_then(Value::as_u64) {
            return window;
        }
        let surface = params.pointer("/guard/surface").and_then(Value::as_u64);
        surface.map_or(0, |surface| {
            self.surface_windows
                .get(&surface)
                .copied()
                .unwrap_or(surface)
        })
    }
}

struct Fnv1a64(u64);

impl Fnv1a64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    const fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    fn update_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn update_str(&mut self, s: &str) {
        self.update_bytes(&(s.len() as u64).to_le_bytes());
        self.update_bytes(s.as_bytes());
    }

    fn update_f64(&mut self, value: f64) {
        self.update_bytes(&value.to_bits().to_le_bytes());
    }

    fn update_bool(&mut self, value: bool) {
        self.update_bytes(&[u8::from(value)]);
    }

    const fn finish(self) -> u64 {
        self.0
    }
}

fn epoch_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

fn parse_bounds(value: Option<&Value>) -> RegionBounds {
    let Some(arr) = value.and_then(Value::as_array) else {
        return RegionBounds {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
    };
    let get = |idx: usize| arr.get(idx).and_then(Value::as_f64).unwrap_or(0.0);
    RegionBounds {
        x: get(0),
        y: get(1),
        width: get(2),
        height: get(3),
    }
}

fn parse_nodes(raw_nodes: Option<&Vec<Value>>) -> (Vec<ControlSample>, Option<String>) {
    let Some(raw_nodes) = raw_nodes else {
        return (Vec::new(), None);
    };
    let mut nodes = Vec::with_capacity(raw_nodes.len());
    let mut focused_id = None;

    for raw in raw_nodes {
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let role = raw
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let bounds = parse_bounds(raw.get("bounds"));
        let clickable = raw
            .get("clickable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let hit = raw.get("hit").and_then(Value::as_bool).unwrap_or(false);
        let disabled = raw
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let hidden = raw.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        if focused_id.is_none() && raw.get("focused").and_then(Value::as_bool) == Some(true) {
            focused_id = Some(id.clone());
        }
        nodes.push(ControlSample {
            id,
            role,
            clickable,
            disabled,
            hit,
            bounds,
            hidden,
        });
    }

    (nodes, focused_id)
}

/// Controls the engine left out of `nodes` because layout gave them no area.
fn parse_zero_sized(val: &Value) -> impl Iterator<Item = ControlSample> + '_ {
    let text = |raw: &Value, key: &str| {
        raw.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    val.pointer("/ext/zero_sized_controls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(move |raw| ControlSample {
            id: text(raw, "id"),
            role: text(raw, "role"),
            clickable: true,
            disabled: false,
            hit: false,
            bounds: parse_bounds(raw.get("bounds")),
            hidden: false,
        })
}

fn compute_state_hash(
    val: &Value,
    focus_state: Option<&str>,
    focused_id: Option<&str>,
    raw_nodes: Option<&Vec<Value>>,
    parsed_nodes: &[ControlSample],
) -> u64 {
    let mut hasher = Fnv1a64::new();
    let state_json = val.get("state").map(Value::to_string).unwrap_or_default();
    hasher.update_str(&state_json);
    hasher.update_str(focus_state.unwrap_or_default());
    hasher.update_str(focused_id.unwrap_or_default());
    hasher.update_bytes(&(parsed_nodes.len() as u64).to_le_bytes());

    for (idx, sample) in parsed_nodes.iter().enumerate() {
        hasher.update_str(&sample.id);
        hasher.update_str(&sample.role);
        hasher.update_f64(sample.bounds.x);
        hasher.update_f64(sample.bounds.y);
        hasher.update_f64(sample.bounds.width);
        hasher.update_f64(sample.bounds.height);
        hasher.update_bool(sample.clickable);
        hasher.update_bool(sample.hit);
        hasher.update_bool(sample.disabled);
        hasher.update_bool(sample.hidden);
        if let Some(raw) = raw_nodes.and_then(|arr| arr.get(idx)) {
            hasher.update_bool(raw.get("focused").and_then(Value::as_bool).unwrap_or(false));
            let value_str = raw.get("value").map(Value::to_string).unwrap_or_default();
            hasher.update_str(&value_str);
        }
    }

    hasher.finish()
}

/// Manages a shared [`BugCollector`] and exports bundles when observed RPC traffic triggers findings.
pub struct ShellBugMonitor {
    collector: Arc<Mutex<BugCollector>>,
    out_root: Option<PathBuf>,
}

impl ShellBugMonitor {
    /// Creates a new monitor wrapping a [`BugCollector`] configured with `config`.
    pub fn new(config: ShellHostConfig, out_root: Option<PathBuf>) -> Self {
        Self {
            collector: Arc::new(Mutex::new(BugCollector::new(config))),
            out_root,
        }
    }

    /// Installs the global panic hook if an `out_root` directory was configured.
    pub fn with_panic_hook(self) -> Self {
        if let Some(dir) = &self.out_root {
            install_panic_hook(Arc::clone(&self.collector), dir.clone());
        }
        self
    }

    /// Returns a cloned handle to the underlying [`BugCollector`].
    pub fn collector(&self) -> Arc<Mutex<BugCollector>> {
        Arc::clone(&self.collector)
    }

    /// Returns the configured bundle output root directory, if any.
    pub fn out_root(&self) -> Option<&Path> {
        self.out_root.as_deref()
    }

    /// Builds an [`RpcObserver`] that records `observe` frames and action outcomes into the collector.
    pub fn rpc_observer(&self) -> RpcObserver {
        let collector = Arc::clone(&self.collector);
        let out_root = self.out_root.clone();
        let state = Mutex::new(BridgeState::default());

        Arc::new(move |params, reply| {
            let op = params.get("op").and_then(Value::as_str).unwrap_or("");

            if op == "observe" {
                let Ok(val) = reply else {
                    return;
                };
                if val.get("ready").and_then(Value::as_bool) != Some(true) {
                    return;
                }

                let window = val.get("window").and_then(Value::as_u64).unwrap_or(0);
                let focus_state = val
                    .get("focus_state")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let raw_nodes = val.get("nodes").and_then(Value::as_array);
                let (mut nodes, focused_id) = parse_nodes(raw_nodes);
                nodes.extend(parse_zero_sized(val));
                let state_hash = compute_state_hash(
                    val,
                    focus_state.as_deref(),
                    focused_id.as_deref(),
                    raw_nodes,
                    &nodes,
                );
                let png_bytes = val
                    .get("png")
                    .and_then(Value::as_str)
                    .and_then(|encoded| STANDARD.decode(encoded).ok());

                let (seq, diff_empty) = {
                    let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
                    st.seq = st.seq.saturating_add(1);
                    if let Some(surface) = val.get("surface").and_then(Value::as_u64) {
                        st.surface_windows.insert(surface, window);
                    }
                    let prev = st.last_state_hash.insert(window, state_hash);
                    (st.seq, prev == Some(state_hash))
                };

                let event = ShellEvent {
                    seq,
                    t_us: epoch_us(),
                    window,
                    window_role: None,
                    kind: EventKind::Frame,
                    source: "pilot_rpc".to_owned(),
                    action: None,
                    target_id: None,
                    target_role: None,
                    focus_state,
                    focused_id,
                    nodes,
                    state_hash: Some(state_hash),
                    diff_empty,
                    message: None,
                };

                let mut guard = collector.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(bytes) = png_bytes {
                    guard.set_last_png(Some(bytes));
                }
                let emitted = guard.record_event(event);
                if let Some(dir) = out_root.as_deref() {
                    for finding in &emitted {
                        let _ = guard.export_bundle(dir, finding);
                    }
                }
                return;
            }

            if ACTION_OPS.contains(&op) {
                let target_id = params
                    .pointer("/guard/id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let (seq, window) = {
                    let mut st = state.lock().unwrap_or_else(PoisonError::into_inner);
                    st.seq = st.seq.saturating_add(1);
                    (st.seq, st.action_window(params))
                };

                let (kind, message) = match reply {
                    Ok(_) => (EventKind::Input, None),
                    Err(err) => (EventKind::Error, Some(redact_message(&err.message))),
                };

                let event = ShellEvent {
                    seq,
                    t_us: epoch_us(),
                    window,
                    window_role: None,
                    kind,
                    source: "pilot_rpc".to_owned(),
                    action: Some(op.to_owned()),
                    target_id,
                    target_role: None,
                    focus_state: None,
                    focused_id: None,
                    nodes: Vec::new(),
                    state_hash: None,
                    diff_empty: false,
                    message,
                };

                let mut guard = collector.lock().unwrap_or_else(PoisonError::into_inner);
                let emitted = guard.record_event(event);
                if let Some(dir) = out_root.as_deref() {
                    for finding in &emitted {
                        let _ = guard.export_bundle(dir, finding);
                    }
                }
            }
        })
    }
}

/// Release builds never open the control socket, matching `PilotServer::start_from_env`.
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
fn debug_builder_from_env() -> Option<gpui_pilot::PilotServerBuilder> {
    if cfg!(debug_assertions) {
        gpui_pilot::PilotServerBuilder::from_env()
    } else {
        None
    }
}

/// Starts a `gpui-pilot` server from environment variables with automatic [`ShellBugMonitor`] wiring.
///
/// Returns `Ok(None)` in release builds, without installing the panic hook.
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub fn attach_from_env(
    config: ShellHostConfig,
    out_root: Option<PathBuf>,
    cx: &mut crate::gpui::App,
) -> Result<
    Option<(gpui_pilot::PilotServerHandle, ShellBugMonitor)>,
    gpui_pilot::protocol::PilotError,
> {
    let Some(builder) = debug_builder_from_env() else {
        return Ok(None);
    };
    let monitor = ShellBugMonitor::new(config, out_root).with_panic_hook();
    let handle = builder
        .with_observer(monitor.rpc_observer())
        .start(gpui_pilot::SimpleHost, cx)?;
    Ok(Some((handle, monitor)))
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
mod tests {
    use super::debug_builder_from_env;

    /// Run with `--release` as well: the environment alone must not open the socket there.
    #[test]
    fn env_builder_is_available_only_in_debug_builds() {
        std::env::set_var("GPUI_PILOT_SOCKET", "gpui-pilot-release-gate-test.sock");
        let enabled = debug_builder_from_env().is_some();
        std::env::remove_var("GPUI_PILOT_SOCKET");
        assert_eq!(enabled, cfg!(debug_assertions));
    }
}
