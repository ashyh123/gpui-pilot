//! Private per-user registry for local `gpui-pilot` instance discovery.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::protocol::PilotError;
use crate::transport;

const REGISTRY_DIR_ENV: &str = "GPUI_PILOT_REGISTRY_DIR";

/// Metadata persisted for a live `gpui-pilot` IPC server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceRecord {
    pub pid: u32,
    pub uid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub app: String,
    pub socket: PathBuf,
    pub method: String,
    pub started_at_ms: u64,
}

pub(crate) fn current_app_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "gpui-app".to_owned())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Return the per-user registry directory.
///
/// Uses non-empty `GPUI_PILOT_REGISTRY_DIR` when set, otherwise
/// `<temp_dir>/gpui-pilot-<user_key>`.
pub fn registry_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(REGISTRY_DIR_ENV) {
        if !dir.to_string_lossy().trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::temp_dir().join(format!("gpui-pilot-{}", transport::current_user_key()))
}

/// Removes the instance registration file when dropped.
pub struct RegistrationGuard {
    path: PathBuf,
}

impl RegistrationGuard {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RegistrationGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Register a bound RPC server in [`registry_dir()`] with private permissions.
pub fn register_instance(
    socket: &Path,
    method: &str,
    app_name: Option<&str>,
) -> Result<RegistrationGuard, PilotError> {
    let dir = registry_dir();
    transport::ensure_private_dir(&dir)?;

    let app = app_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(current_app_name);
    let pid = std::process::id();
    let uid = transport::current_user_id();
    let user_key = transport::current_user_key();
    let socket_path = transport::normalize_endpoint_path(socket);

    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let record = InstanceRecord {
        pid,
        uid,
        user: Some(user_key),
        app,
        socket: socket_path,
        method: method.to_owned(),
        started_at_ms: now_ms(),
    };
    let bytes = serde_json::to_vec(&record)
        .map_err(|e| PilotError::failed(format!("serialize instance record: {e}")))?;

    let final_path = dir.join(format!("{pid}-{seq}.json"));
    let tmp_path = dir.join(format!(".{pid}-{seq}.tmp"));

    if let Err(e) = transport::write_private_file_atomic(&tmp_path, &final_path, &bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(PilotError::failed(format!(
            "write instance record {}: {e}",
            final_path.display()
        )));
    }

    Ok(RegistrationGuard { path: final_path })
}

/// Scan [`registry_dir()`] for live instances owned by the current user.
///
/// Automatically deletes stale/dead-PID `.json` records owned by the current user
/// and returns live instances sorted by `started_at_ms` descending.
pub fn discover_instances() -> Vec<InstanceRecord> {
    let dir = registry_dir();
    if !transport::is_private_dir_owned_by_current_user(&dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let my_uid = transport::current_user_id();
    let my_user_key = transport::current_user_key();
    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if !transport::is_private_file_owned_by_current_user(&path) {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<InstanceRecord>(&bytes) else {
            let _ = fs::remove_file(&path);
            continue;
        };
        if record.uid != my_uid {
            continue;
        }
        if let Some(ref user) = record.user {
            if user != &my_user_key {
                continue;
            }
        }
        if !transport::process_alive(record.pid) || !transport::is_live_endpoint(&record.socket) {
            let _ = fs::remove_file(&path);
            continue;
        }
        live.push(record);
    }

    live.sort_by(|a, b| {
        b.started_at_ms
            .cmp(&a.started_at_ms)
            .then_with(|| b.pid.cmp(&a.pid))
    });
    live
}

/// Filter `records` by optional `app` (case-insensitive exact match first, falling back to
/// substring match) and optional `pid`.
pub fn filter_instances(
    records: Vec<InstanceRecord>,
    app_filter: Option<&str>,
    pid_filter: Option<u32>,
) -> Vec<InstanceRecord> {
    let by_pid: Vec<InstanceRecord> = match pid_filter {
        Some(pid) => records.into_iter().filter(|r| r.pid == pid).collect(),
        None => records,
    };
    let Some(app) = app_filter.map(str::trim).filter(|s| !s.is_empty()) else {
        return by_pid;
    };
    let needle = app.to_ascii_lowercase();
    let exact: Vec<InstanceRecord> = by_pid
        .iter()
        .filter(|r| r.app.to_ascii_lowercase() == needle)
        .cloned()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    by_pid
        .into_iter()
        .filter(|r| r.app.to_ascii_lowercase().contains(&needle))
        .collect()
}

/// Resolve a single live instance matching the optional `app` and `pid` filters.
pub fn resolve_instance(
    app_filter: Option<&str>,
    pid_filter: Option<u32>,
) -> Result<InstanceRecord, PilotError> {
    let all = discover_instances();
    let matches = filter_instances(all, app_filter, pid_filter);
    match matches.len() {
        1 => Ok(matches.into_iter().next().unwrap()),
        0 => {
            let filter_desc = match (
                app_filter.map(str::trim).filter(|s| !s.is_empty()),
                pid_filter,
            ) {
                (Some(app), Some(pid)) => format!(" matching --app '{app}' and --pid {pid}"),
                (Some(app), None) => format!(" matching --app '{app}'"),
                (None, Some(pid)) => format!(" matching --pid {pid}"),
                (None, None) => String::new(),
            };
            Err(PilotError::disconnected(format!(
                "no running gpui-pilot instance found{filter_desc}\n\
                 hint: start the target GPUI app in a debug build with `--features pilot` and set:\n  \
                 export GPUI_PILOT=1   # or export GPUI_PILOT_SOCKET=/path/to/app.sock\n\
                 Then check running apps with `gpui-pilot ps`, or pass `--socket <path>`."
            )))
        }
        _ => {
            let mut lines = vec![format!(
                "multiple gpui-pilot instances found ({}):",
                matches.len()
            )];
            for rec in &matches {
                lines.push(format!(
                    "  pid={}  app={}  socket={}",
                    rec.pid,
                    rec.app,
                    rec.socket.display()
                ));
            }
            lines.push(
                "hint: disambiguate with `--pid <pid>`, `--app <name>`, or `--socket <path>`."
                    .to_owned(),
            );
            Err(PilotError::failed(lines.join("\n")))
        }
    }
}

fn sanitize_app_name(app_name: &str) -> String {
    let mut out = String::with_capacity(app_name.len());
    let mut prev_dash = false;
    for ch in app_name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "gpui-app".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Ensure the private registry directory exists and return the default auto endpoint path.
pub fn default_auto_socket_path(app_name: &str) -> Result<PathBuf, PilotError> {
    let dir = registry_dir();
    transport::ensure_private_dir(&dir)?;

    let pid = std::process::id();
    let sanitized = sanitize_app_name(app_name);
    transport::default_auto_endpoint_path(&dir, &sanitized, pid)
}
