mod common;

use common::{validate_ui_operation, TempDir};
use gpui_pilot::client::{Session, SocketClient};
use gpui_pilot::mcp::format_compact_snapshot;
use gpui_pilot::protocol::{Operation, PilotError};
use gpui_pilot::server::{ServerConfig, UnixRpcServer};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_gpui-pilot");
const NON_A11Y_HINT: &str =
    "hint: window focus rests on a GPUI FocusHandle without an accessibility role (not lost focus)";

fn spawn_host(socket_path: PathBuf, focus_state: Option<&'static str>) -> UnixRpcServer {
    UnixRpcServer::bind(ServerConfig::new(socket_path), move |params, respond| {
        let op = match validate_ui_operation(&params) {
            Ok(op) => op,
            Err(err) => {
                respond(Err(PilotError::bad_request(err)));
                return;
            }
        };
        match op {
            Operation::ListWindows {} => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true }
                    ]
                })));
            }
            Operation::Observe { .. } => {
                let mut res = json!({
                    "ready": true,
                    "window": 100,
                    "surface": 100,
                    "frame": 1,
                    "layer": "primary",
                    "focus": "control",
                    "state": {},
                    "nodes": [
                        {
                            "key": "win",
                            "id": "window-root",
                            "role": "Window",
                            "name": "Main",
                            "bounds": [0, 0, 800, 600],
                            "focused": false,
                            "token": "t-win",
                            "children": []
                        }
                    ]
                });
                if let Some(fs) = focus_state {
                    res["focus_state"] = Value::String(fs.to_owned());
                }
                respond(Ok(res));
            }
            _ => respond(Err(PilotError::bad_request("unexpected operation"))),
        }
    })
    .expect("bind mock host")
}

#[test]
fn session_snapshot_and_summary_forward_focus_state() {
    for state in ["none", "a11y_node", "non_a11y_handle"] {
        let dir = TempDir::new("focus-state-session");
        let socket = dir.path().join("host.sock");
        let _server = spawn_host(socket.clone(), Some(state));
        let client = SocketClient::connect(&socket, "dev_verify_ui").expect("connect");
        let mut session = Session::new(client, dir.path().join("out")).expect("session");

        let snap = session.snapshot().expect("snapshot");
        assert_eq!(snap.get("focus_state").and_then(Value::as_str), Some(state));

        let mut args = serde_json::Map::new();
        args.insert("focus".to_owned(), json!("control"));
        let expected = session.expect(args).expect("expect summary");
        assert_eq!(
            expected.get("focus_state").and_then(Value::as_str),
            Some(state)
        );
    }

    // Omitted focus_state remains accepted for backward compatibility.
    let dir = TempDir::new("focus-state-omitted");
    let socket = dir.path().join("host.sock");
    let _server = spawn_host(socket.clone(), None);
    let client = SocketClient::connect(&socket, "dev_verify_ui").expect("connect");
    let mut session = Session::new(client, dir.path().join("out")).expect("session");
    let snap = session.snapshot().expect("snapshot");
    assert!(snap.get("focus_state").is_none());
}

#[test]
fn format_compact_snapshot_appends_focus_state_when_present() {
    let base = json!({
        "window": 100,
        "layer": "primary",
        "focus": "control",
        "revision": 3,
        "nodes": [
            { "ref": "u1.0", "id": "window-root", "role": "Window", "name": "Main" }
        ]
    });

    let without = format_compact_snapshot(&base);
    let first_without = without.lines().next().unwrap_or("");
    assert!(
        !first_without.contains("focus_state="),
        "unexpected focus_state in header: {first_without}"
    );

    let mut with_handle = base;
    with_handle["focus_state"] = json!("non_a11y_handle");
    let with_text = format_compact_snapshot(&with_handle);
    let first_with = with_text.lines().next().unwrap_or("");
    assert!(
        first_with.contains("focus_state=non_a11y_handle"),
        "missing focus_state in header: {first_with}"
    );
}

#[test]
fn cli_snapshot_prints_hint_only_for_non_a11y_handle() {
    for (state, expect_hint) in [
        ("non_a11y_handle", true),
        ("a11y_node", false),
        ("none", false),
    ] {
        let dir = TempDir::new("focus-state-cli");
        let socket = dir.path().join("host.sock");
        let _server = spawn_host(socket.clone(), Some(state));

        let output = Command::new(BIN)
            .args([
                "--socket",
                socket.to_str().unwrap(),
                "--out",
                dir.path().join("out").to_str().unwrap(),
                "snapshot",
            ])
            .output()
            .expect("run gpui-pilot snapshot");
        assert!(
            output.status.success(),
            "state={state} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        if expect_hint {
            assert!(
                stderr.contains(NON_A11Y_HINT),
                "expected hint for state={state}, got stderr: {stderr:?}"
            );
        } else {
            assert!(
                !stderr.contains(NON_A11Y_HINT),
                "unexpected hint for state={state}, got stderr: {stderr:?}"
            );
        }
    }
}
