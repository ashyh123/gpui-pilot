//! Private per-user registry for local `gpui-pilot` instance discovery.

use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::protocol::PilotError;

const REGISTRY_DIR_ENV: &str = "GPUI_PILOT_REGISTRY_DIR";
const MAX_UNIX_SOCKET_PATH_BYTES: usize = 100;

/// Metadata persisted for a live `gpui-pilot` Unix socket server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceRecord {
    pub pid: u32,
    pub uid: u32,
    pub app: String,
    pub socket: PathBuf,
    pub method: String,
    pub started_at_ms: u64,
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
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
/// `<temp_dir>/gpui-pilot-<euid>`.
pub fn registry_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(REGISTRY_DIR_ENV) {
        if !dir.to_string_lossy().trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    std::env::temp_dir().join(format!("gpui-pilot-{}", current_uid()))
}

/// Ensure `dir` exists as a real directory (not a symlink) owned by the current effective UID.
/// Creates it with mode `0o700` when absent.
fn ensure_private_registry_dir(dir: &Path) -> Result<(), PilotError> {
    let my_uid = current_uid();
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                return Err(PilotError::failed(format!(
                    "registry path {} is not a real directory (refusing symlink or non-directory)",
                    dir.display()
                )));
            }
            if meta.uid() != my_uid {
                return Err(PilotError::failed(format!(
                    "registry directory {} is not owned by uid {my_uid}",
                    dir.display()
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|err| {
                PilotError::failed(format!("create registry dir {}: {err}", dir.display()))
            })?;
            let meta = fs::symlink_metadata(dir).map_err(|err| {
                PilotError::failed(format!("inspect registry dir {}: {err}", dir.display()))
            })?;
            if !meta.file_type().is_dir() || meta.uid() != my_uid {
                return Err(PilotError::failed(format!(
                    "registry directory {} failed ownership check",
                    dir.display()
                )));
            }
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
                PilotError::failed(format!("chmod registry dir {}: {err}", dir.display()))
            })?;
            Ok(())
        }
        Err(e) => Err(PilotError::failed(format!(
            "inspect registry dir {}: {e}",
            dir.display()
        ))),
    }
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

/// Register a bound Unix RPC server in [`registry_dir()`] with mode `0o600`.
pub fn register_instance(
    socket: &Path,
    method: &str,
    app_name: Option<&str>,
) -> Result<RegistrationGuard, PilotError> {
    let dir = registry_dir();
    ensure_private_registry_dir(&dir)?;

    let app = app_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(current_app_name);
    let pid = std::process::id();
    let uid = current_uid();
    let socket_path = if socket.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(socket))
            .unwrap_or_else(|_| socket.to_path_buf())
    } else {
        socket.to_path_buf()
    };

    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let record = InstanceRecord {
        pid,
        uid,
        app,
        socket: socket_path,
        method: method.to_owned(),
        started_at_ms: now_ms(),
    };
    let bytes = serde_json::to_vec(&record)
        .map_err(|e| PilotError::failed(format!("serialize instance record: {e}")))?;

    let final_path = dir.join(format!("{pid}-{seq}.json"));
    let tmp_path = dir.join(format!(".{pid}-{seq}.tmp"));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)?;
        file.write_all(&bytes)?;
        file.flush()?;
        drop(file);
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
        fs::rename(&tmp_path, &final_path)?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(PilotError::failed(format!(
            "write instance record {}: {e}",
            final_path.display()
        )));
    }

    Ok(RegistrationGuard { path: final_path })
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn is_unix_socket(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

/// Scan [`registry_dir()`] for live instances owned by the current effective UID.
///
/// Automatically deletes stale/dead-PID `.json` records owned by the current user
/// and returns live instances sorted by `started_at_ms` descending.
pub fn discover_instances() -> Vec<InstanceRecord> {
    let dir = registry_dir();
    let my_uid = current_uid();
    let Ok(dir_meta) = fs::symlink_metadata(&dir) else {
        return Vec::new();
    };
    if !dir_meta.file_type().is_dir() || dir_meta.uid() != my_uid {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() || meta.uid() != my_uid {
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
        if !process_alive(record.pid) || !is_unix_socket(&record.socket) {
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

/// Ensure the private registry directory exists and return `<registry_dir>/<sanitized-app>-<pid>.sock`.
pub fn default_auto_socket_path(app_name: &str) -> Result<PathBuf, PilotError> {
    let dir = registry_dir();
    ensure_private_registry_dir(&dir)?;

    let pid = std::process::id();
    let suffix = format!("-{pid}.sock");
    let dir_bytes = dir.as_os_str().len() + 1; // + '/'
    let remaining = MAX_UNIX_SOCKET_PATH_BYTES.saturating_sub(dir_bytes + suffix.len());
    if remaining < 4 {
        return Err(PilotError::failed(format!(
            "registry directory path {} is too long for a Unix socket",
            dir.display()
        )));
    }
    let max_app_bytes = remaining.min(32);

    let mut sanitized = sanitize_app_name(app_name);
    if sanitized.len() > max_app_bytes {
        sanitized.truncate(max_app_bytes);
        let trimmed = sanitized.trim_end_matches('-');
        sanitized = if trimmed.is_empty() {
            "app".to_owned()
        } else {
            trimmed.to_owned()
        };
    }

    Ok(dir.join(format!("{sanitized}{suffix}")))
}
