#![cfg(unix)]

mod common;

use gpui_pilot::client::LazySession;
use gpui_pilot::discovery::{
    default_auto_socket_path, discover_instances, register_instance, registry_dir,
    resolve_instance, InstanceRecord,
};
use gpui_pilot::protocol::PilotError;
use gpui_pilot::server::{env_server_config, ServerConfig, UnixRpcServer};
use gpui_pilot::transport;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_gpui-pilot");

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct RegistryGuard {
    _lock: MutexGuard<'static, ()>,
    prev: Option<OsString>,
}

impl RegistryGuard {
    fn set(dir: &Path) -> Self {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var_os("GPUI_PILOT_REGISTRY_DIR");
        std::env::set_var("GPUI_PILOT_REGISTRY_DIR", dir);
        Self { _lock: lock, prev }
    }
}

impl Drop for RegistryGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var("GPUI_PILOT_REGISTRY_DIR", v),
            None => std::env::remove_var("GPUI_PILOT_REGISTRY_DIR"),
        }
    }
}

fn spawn_mock_ui_server(socket: PathBuf, label: &'static str, window_id: u64) -> UnixRpcServer {
    let calls = Arc::new(AtomicU64::new(0));
    let calls_bg = Arc::clone(&calls);
    let config = ServerConfig::new(socket).method("pilot");
    UnixRpcServer::bind(config, move |params: Value, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        let op = params["op"].as_str().unwrap_or("");
        match op {
            "list_windows" => {
                respond(Ok(json!({
                    "windows": [{
                        "window": window_id,
                        "kind": "primary",
                        "title": label,
                        "focused": true,
                        "active": true
                    }]
                })));
            }
            "observe" => {
                let frame = calls_bg.fetch_add(1, Ordering::Relaxed) + 1;
                respond(Ok(json!({
                    "ready": true,
                    "window": window_id,
                    "surface": window_id * 10,
                    "frame": frame,
                    "layer": "window",
                    "focus": "root",
                    "nodes": [
                        {
                            "key": "root",
                            "token": format!("{label}-tok"),
                            "id": "main-win",
                            "role": "Window",
                            "name": label,
                            "children": ["btn"]
                        },
                        {
                            "key": "btn",
                            "token": format!("{label}-btn"),
                            "id": "save-btn",
                            "role": "Button",
                            "name": label,
                            "clickable": true,
                            "hit": true,
                            "bounds": [10.0, 10.0, 100.0, 32.0]
                        }
                    ]
                })));
            }
            _ => respond(Err(PilotError::bad_request(format!("unexpected op: {op}")))),
        }
    })
    .expect("bind mock ui server")
}

#[test]
fn server_auto_registers_with_private_permissions_and_cleans_up_on_drop() {
    let dir = TempDir::new("gp-disc-reg");
    let reg = dir.path().join("registry");
    let _env = RegistryGuard::set(&reg);

    let sock = dir.path().join("app.sock");
    let server = spawn_mock_ui_server(sock.clone(), "alpha", 1);

    let reg_meta = fs::symlink_metadata(&reg).expect("registry dir metadata");
    assert_eq!(reg_meta.permissions().mode() & 0o777, 0o700);

    let json_files: Vec<PathBuf> = fs::read_dir(&reg)
        .expect("read registry dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    assert_eq!(json_files.len(), 1, "expected 1 registration file");
    let file_meta = fs::symlink_metadata(&json_files[0]).expect("record metadata");
    assert_eq!(file_meta.permissions().mode() & 0o777, 0o600);

    let discovered = discover_instances();
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].pid, std::process::id());
    assert_eq!(
        discovered[0].user.as_deref(),
        Some(transport::current_user_key().as_str())
    );
    assert_eq!(discovered[0].socket, sock);
    assert_eq!(discovered[0].method, "pilot");

    drop(server);
    assert!(!sock.exists(), "socket removed on drop");
    assert!(
        discover_instances().is_empty(),
        "no live instances after drop"
    );
    let remaining_json: Vec<PathBuf> = fs::read_dir(&reg)
        .expect("read registry dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    assert!(
        remaining_json.is_empty(),
        "registration json removed on drop"
    );
}

#[test]
fn dead_pid_and_stale_socket_records_are_pruned_automatically() {
    let dir = TempDir::new("gp-disc-prune");
    let reg = dir.path().join("registry");
    fs::create_dir_all(&reg).unwrap();
    let _env = RegistryGuard::set(&reg);

    // Dead PID with nonexistent socket (omits optional `user` field for legacy compatibility).
    let dead_rec = InstanceRecord {
        pid: 999_999,
        uid: transport::current_user_id(),
        user: None,
        app: "dead-app".to_owned(),
        socket: dir.path().join("dead.sock"),
        method: "pilot".to_owned(),
        started_at_ms: 1,
    };
    let dead_path = reg.join("999999-1.json");
    fs::write(&dead_path, serde_json::to_vec(&dead_rec).unwrap()).unwrap();

    // Live PID (self) but socket path is missing / not a socket.
    let stale_rec = InstanceRecord {
        pid: std::process::id(),
        uid: transport::current_user_id(),
        user: None,
        app: "stale-app".to_owned(),
        socket: dir.path().join("missing.sock"),
        method: "pilot".to_owned(),
        started_at_ms: 2,
    };
    let stale_path = reg.join("self-stale.json");
    fs::write(&stale_path, serde_json::to_vec(&stale_rec).unwrap()).unwrap();

    // Corrupt JSON file.
    let corrupt_path = reg.join("corrupt.json");
    fs::write(&corrupt_path, b"{not json").unwrap();

    // One live server.
    let live_sock = dir.path().join("live.sock");
    let server = spawn_mock_ui_server(live_sock.clone(), "live", 1);

    // Record pointing at the live server with matching uid but a different user key.
    let other_user_rec = InstanceRecord {
        pid: std::process::id(),
        uid: transport::current_user_id(),
        user: Some("other-user".to_owned()),
        app: "other-user-app".to_owned(),
        socket: live_sock.clone(),
        method: "pilot".to_owned(),
        started_at_ms: 3,
    };
    let other_user_path = reg.join("other-user.json");
    fs::write(&other_user_path, serde_json::to_vec(&other_user_rec).unwrap()).unwrap();

    let live = discover_instances();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].socket, live_sock);
    assert_ne!(live[0].app, "other-user-app");

    assert!(!dead_path.exists(), "dead PID record should be removed");
    assert!(
        !stale_path.exists(),
        "missing socket record should be removed"
    );
    assert!(!corrupt_path.exists(), "corrupt record should be removed");
    assert!(
        other_user_path.exists(),
        "other user's record should be skipped, not deleted"
    );

    drop(server);
}

#[test]
fn cli_ps_lists_live_instances_and_doctor_connects_without_socket_flag() {
    let dir = TempDir::new("gp-disc-cli");
    let reg = dir.path().join("registry");
    let _env = RegistryGuard::set(&reg);

    let sock = dir.path().join("single.sock");
    let server = spawn_mock_ui_server(sock.clone(), "SoloApp", 42);

    // `gpui-pilot ps --json` lists the live server.
    let ps_out = Command::new(BIN)
        .args(["ps", "--json"])
        .env("GPUI_PILOT_REGISTRY_DIR", &reg)
        .env_remove("GPUI_PILOT_SOCKET")
        .output()
        .expect("run gpui-pilot ps --json");
    assert!(
        ps_out.status.success(),
        "ps failed: {}",
        String::from_utf8_lossy(&ps_out.stderr)
    );
    let ps_json: Value = serde_json::from_slice(&ps_out.stdout).expect("parse ps json");
    assert_eq!(ps_json["ok"], true);
    let instances = ps_json["instances"].as_array().expect("instances array");
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0]["pid"], std::process::id());
    assert_eq!(instances[0]["socket"], sock.display().to_string());
    assert_eq!(instances[0]["method"], "pilot");

    // `gpui-pilot doctor --json` connects automatically without --socket or --method.
    let doc_out = Command::new(BIN)
        .args(["doctor", "--json"])
        .env("GPUI_PILOT_REGISTRY_DIR", &reg)
        .env_remove("GPUI_PILOT_SOCKET")
        .env_remove("GPUI_PILOT_METHOD")
        .output()
        .expect("run gpui-pilot doctor --json");
    assert!(
        doc_out.status.success(),
        "doctor failed: stdout={} stderr={}",
        String::from_utf8_lossy(&doc_out.stdout),
        String::from_utf8_lossy(&doc_out.stderr)
    );
    let doc_json: Value = serde_json::from_slice(&doc_out.stdout).expect("parse doctor json");
    assert_eq!(doc_json["ok"], true);
    assert_eq!(doc_json["socket"], sock.display().to_string());
    assert_eq!(doc_json["method"], "pilot");
    assert_eq!(doc_json["window_count"], 1);
    assert_eq!(doc_json["diagnostics_checked"], true);

    // Text `gpui-pilot doctor` without --method reports the discovered method.
    let doc_text_out = Command::new(BIN)
        .args(["doctor"])
        .env("GPUI_PILOT_REGISTRY_DIR", &reg)
        .env_remove("GPUI_PILOT_SOCKET")
        .env_remove("GPUI_PILOT_METHOD")
        .output()
        .expect("run gpui-pilot doctor");
    assert!(
        doc_text_out.status.success(),
        "doctor text failed: stdout={} stderr={}",
        String::from_utf8_lossy(&doc_text_out.stdout),
        String::from_utf8_lossy(&doc_text_out.stderr)
    );
    let doc_text = String::from_utf8_lossy(&doc_text_out.stdout);
    assert!(
        doc_text.contains("method: pilot"),
        "expected 'method: pilot' in doctor output, got:\n{doc_text}"
    );

    // Adding a second instance makes socketless doctor report candidates clearly.
    let sock2 = dir.path().join("second.sock");
    let server2 = spawn_mock_ui_server(sock2.clone(), "SecondApp", 43);
    let ambig_out = Command::new(BIN)
        .args(["doctor"])
        .env("GPUI_PILOT_REGISTRY_DIR", &reg)
        .env_remove("GPUI_PILOT_SOCKET")
        .output()
        .expect("run ambiguous doctor");
    assert!(!ambig_out.status.success());
    let ambig_err = String::from_utf8_lossy(&ambig_out.stderr);
    assert!(
        ambig_err.contains("multiple gpui-pilot instances")
            && ambig_err.contains(&sock.display().to_string())
            && ambig_err.contains(&sock2.display().to_string())
            && ambig_err.contains("--pid")
            && ambig_err.contains("--app"),
        "expected ambiguity diagnostics, got:\n{ambig_err}"
    );

    drop(server2);
    drop(server);
}

#[test]
fn lazy_session_auto_reconnects_to_new_server_socket_and_preserves_step_numbers() {
    let dir = TempDir::new("gdr");
    let reg = dir.path().join("r");
    let out_dir = dir.path().join("out");
    let _env = RegistryGuard::set(&reg);

    let sock_a = dir.path().join("a.sock");
    let mut server_a = spawn_mock_ui_server(sock_a.clone(), "ServerA", 10);

    let mut lazy = LazySession::new_auto(None, None, "pilot", out_dir);
    let snap_a = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(snap_a["ok"], true, "initial snapshot failed: {snap_a}");
    assert_eq!(snap_a["step"], 1);
    assert_eq!(snap_a["window"], 10);

    // Simulate app rebuild/restart: Server A stops and a new Server B binds a brand-new socket.
    server_a.stop();
    thread::sleep(Duration::from_millis(80));

    let failed = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(failed["ok"], false, "expected error while Server A is down");
    assert_eq!(failed["step"], 2);

    let sock_b = dir.path().join("b.sock");
    let server_b = spawn_mock_ui_server(sock_b.clone(), "ServerB", 20);

    let snap_b = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(
        snap_b["ok"], true,
        "auto reconnect to Server B failed: {snap_b}"
    );
    assert_eq!(snap_b["step"], 3, "step numbering must be preserved");
    assert_eq!(snap_b["window"], 20, "must have connected to Server B");

    drop(server_b);
}

#[test]
fn auto_socket_path_and_env_server_config_auto_and_symlink_rejection() {
    let dir = TempDir::new("gda");
    let reg = dir.path().join("r");
    let _env = RegistryGuard::set(&reg);

    assert_eq!(registry_dir(), reg);
    assert!(env_server_config(None, None, None).is_none());

    let (cfg, bg) = env_server_config(Some(OsString::from("auto")), None, Some("1".to_owned()))
        .expect("auto socket config");
    assert!(bg);
    assert!(cfg.socket_path.starts_with(&reg));
    let expected = default_auto_socket_path("My App!!").expect("default_auto_socket_path");
    assert!(expected.to_string_lossy().contains("my-app-"));
    assert!(expected.to_string_lossy().ends_with(".sock"));

    // Register with explicit app name and verify app filter matching.
    let sock = dir.path().join("named.sock");
    let server = UnixRpcServer::bind(ServerConfig::new(&sock), |_, respond| {
        respond(Ok(json!({})));
    })
    .unwrap();
    let _extra = register_instance(&sock, "pilot", Some("NotesApp")).unwrap();
    let matched = resolve_instance(Some("notes"), None).expect("match substring");
    assert_eq!(matched.app, "NotesApp");
    assert_eq!(matched.socket, sock);
    drop(_extra);
    drop(server);

    // Symlink registry directory must be rejected.
    let real = dir.path().join("real");
    fs::create_dir_all(&real).unwrap();
    let link = dir.path().join("link-reg");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    std::env::set_var("GPUI_PILOT_REGISTRY_DIR", &link);
    assert!(default_auto_socket_path("app").is_err());
    assert!(discover_instances().is_empty());
}
