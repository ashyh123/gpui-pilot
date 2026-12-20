mod common;

use common::TempDir;
use gpui_pilot::client::{Session, SocketClient};
use gpui_pilot::protocol::{is_typeable_role, Operation, PilotError, TYPEABLE_ROLES};
use gpui_pilot::server::{ServerConfig, UnixRpcServer};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

const BIN: &str = env!("CARGO_BIN_EXE_gpui-pilot");

struct MockHostState {
    frame: u64,
    focused_key: String,
    multiline_value: String,
    search_value: String,
    duplicate_multiline_ids: bool,
    dispatched_ops: Vec<Value>,
}

fn validate_ui_operation(params: &Value) -> Result<Operation, PilotError> {
    let mut obj = params
        .as_object()
        .cloned()
        .ok_or_else(|| PilotError::bad_request("Expected object params"))?;
    obj.remove("window");
    obj.remove("guard");
    obj.remove("settled");
    serde_json::from_value::<Operation>(Value::Object(obj))
        .map_err(|e| PilotError::bad_request(format!("Invalid Operation: {e}")))
}

fn spawn_mock_host(
    socket_path: PathBuf,
    focused_key: &str,
    duplicate_multiline_ids: bool,
) -> (UnixRpcServer, Arc<Mutex<MockHostState>>) {
    let state = Arc::new(Mutex::new(MockHostState {
        frame: 1,
        focused_key: focused_key.to_owned(),
        multiline_value: String::new(),
        search_value: String::new(),
        duplicate_multiline_ids,
        dispatched_ops: Vec::new(),
    }));
    let state_bg = Arc::clone(&state);
    let server = UnixRpcServer::bind(ServerConfig::new(socket_path), move |params, respond| {
        let op = match validate_ui_operation(&params) {
            Ok(op) => op,
            Err(err) => {
                respond(Err(err));
                return;
            }
        };
        let mut st = state_bg.lock().unwrap();
        match op {
            Operation::ListWindows {} => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true }
                    ]
                })));
            }
            Operation::Observe { .. } => {
                let win_id = params.get("window").and_then(Value::as_u64).unwrap_or(100);
                let second_multiline_id = if st.duplicate_multiline_ids {
                    "multiline-box"
                } else {
                    "search-box"
                };
                let second_multiline_role = if st.duplicate_multiline_ids {
                    "MultilineTextInput"
                } else {
                    "SearchInput"
                };
                respond(Ok(json!({
                    "ready": true,
                    "window": win_id,
                    "surface": win_id,
                    "frame": st.frame,
                    "layer": "primary",
                    "focus": st.focused_key,
                    "state": {
                        "multiline": st.multiline_value,
                        "search": st.search_value,
                    },
                    "nodes": [
                        {
                            "key": "win",
                            "id": "window-root",
                            "role": "Window",
                            "name": "Main",
                            "bounds": [0, 0, 800, 600],
                            "token": "t-win",
                            "children": ["panel"]
                        },
                        {
                            "key": "panel",
                            "id": "panel",
                            "role": "Group",
                            "name": "Panel",
                            "bounds": [0, 0, 800, 600],
                            "token": "t-panel",
                            "children": ["multiline", "search", "password"]
                        },
                        {
                            "key": "multiline",
                            "id": "multiline-box",
                            "role": "MultilineTextInput",
                            "name": "Notes",
                            "value": st.multiline_value,
                            "focused": st.focused_key == "multiline",
                            "disabled": false,
                            "bounds": [20, 20, 300, 120],
                            "token": format!("t-multiline-{}", st.multiline_value),
                            "children": []
                        },
                        {
                            "key": "search",
                            "id": second_multiline_id,
                            "role": second_multiline_role,
                            "name": "Search",
                            "value": st.search_value,
                            "focused": st.focused_key == "search",
                            "disabled": false,
                            "bounds": [20, 160, 300, 32],
                            "token": format!("t-search-{}", st.search_value),
                            "children": []
                        },
                        {
                            "key": "password",
                            "id": "password-box",
                            "role": "PasswordInput",
                            "name": "Password",
                            "focused": st.focused_key == "password",
                            "disabled": false,
                            "bounds": [20, 210, 300, 32],
                            "token": "t-password",
                            "children": []
                        }
                    ]
                })));
            }
            Operation::Type { text } => {
                st.dispatched_ops.push(params.clone());
                let token = params
                    .get("guard")
                    .and_then(|g| g.get("token"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if token.starts_with("t-multiline-") {
                    st.multiline_value = text;
                } else if token.starts_with("t-search-") {
                    st.search_value = text;
                }
                let ack_frame = st.frame;
                st.frame += 1;
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
            _ => {
                st.dispatched_ops.push(params.clone());
                let ack_frame = st.frame;
                st.frame += 1;
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
        }
    })
    .expect("bind mock host");
    (server, state)
}

#[test]
fn protocol_typeable_roles_include_multiline_and_search_but_not_password() {
    assert_eq!(
        TYPEABLE_ROLES,
        &["TextInput", "MultilineTextInput", "SearchInput"]
    );
    assert!(is_typeable_role("TextInput"));
    assert!(is_typeable_role("MultilineTextInput"));
    assert!(is_typeable_role("SearchInput"));
    assert!(!is_typeable_role("PasswordInput"));
    assert!(!is_typeable_role("Button"));
}

#[test]
fn type_allows_multiline_and_search_inputs_implicitly_and_explicitly() {
    let dir = TempDir::new("gp-input-allow");
    let socket = dir.path().join("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, state) = spawn_mock_host(socket.clone(), "multiline", false);

    let client = SocketClient::connect(&socket, "pilot").expect("connect");
    let mut session = Session::new(client, out_dir).expect("connect session");
    session.snapshot().expect("initial snapshot");

    // Implicit type on focused MultilineTextInput
    let mut args = Map::new();
    args.insert("text".to_owned(), json!("line1\nline2"));
    session
        .action("type", args)
        .expect("implicit type on MultilineTextInput");
    assert_eq!(state.lock().unwrap().multiline_value, "line1\nline2");

    // Explicit locator type on MultilineTextInput
    let mut args = Map::new();
    args.insert("target".to_owned(), json!({ "id": "multiline-box" }));
    args.insert("text".to_owned(), json!("updated notes"));
    session
        .action("type", args)
        .expect("explicit type on MultilineTextInput");
    assert_eq!(state.lock().unwrap().multiline_value, "updated notes");

    // Switch focus to SearchInput and test implicit + explicit type
    {
        let mut st = state.lock().unwrap();
        st.focused_key = "search".to_owned();
        st.frame += 1;
    }
    session.snapshot().expect("snapshot after focus move");

    let mut args = Map::new();
    args.insert("text".to_owned(), json!("query one"));
    session
        .action("type", args)
        .expect("implicit type on SearchInput");
    assert_eq!(state.lock().unwrap().search_value, "query one");

    let mut args = Map::new();
    args.insert("target".to_owned(), json!({ "id": "search-box" }));
    args.insert("text".to_owned(), json!("query two"));
    session
        .action("type", args)
        .expect("explicit type on SearchInput");
    assert_eq!(state.lock().unwrap().search_value, "query two");
    assert_eq!(state.lock().unwrap().dispatched_ops.len(), 4);
}

#[test]
fn type_blocks_password_input_implicitly_and_explicitly_without_dispatching() {
    let dir = TempDir::new("gp-input-block");
    let socket = dir.path().join("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, state) = spawn_mock_host(socket.clone(), "password", false);

    let client = SocketClient::connect(&socket, "pilot").expect("connect");
    let mut session = Session::new(client, out_dir).expect("connect session");
    session.snapshot().expect("initial snapshot");

    // Implicit type while PasswordInput is focused must be rejected before dispatch
    let mut args = Map::new();
    args.insert("text".to_owned(), json!("hunter2"));
    let err = session
        .action("type", args)
        .expect_err("implicit type on PasswordInput should fail");
    assert_eq!(err.code, "bad_request");
    assert!(
        err.message
            .contains("PasswordInput text entry is blocked until secret redaction is enabled"),
        "unexpected error message: {}",
        err.message
    );
    assert!(
        state.lock().unwrap().dispatched_ops.is_empty(),
        "PasswordInput type must never dispatch to host"
    );

    // Explicit target pointing to PasswordInput must also be rejected before dispatch
    let mut args = Map::new();
    args.insert("target".to_owned(), json!({ "id": "password-box" }));
    args.insert("text".to_owned(), json!("hunter2"));
    let err = session
        .action("type", args)
        .expect_err("explicit type on PasswordInput should fail");
    assert_eq!(err.code, "bad_request");
    assert!(
        err.message
            .contains("PasswordInput text entry is blocked until secret redaction is enabled"),
        "unexpected error message: {}",
        err.message
    );
    assert!(
        state.lock().unwrap().dispatched_ops.is_empty(),
        "PasswordInput type must never dispatch to host"
    );
}

#[test]
fn cli_doctor_treats_multiline_text_input_as_interactive_control() {
    let dir = TempDir::new("gp-doc");
    let socket = dir.path().join("pilot.sock");
    let (_server, _state) = spawn_mock_host(socket.clone(), "multiline", true);

    let output = Command::new(BIN)
        .args([
            "doctor",
            "--socket",
            socket.to_str().unwrap(),
            "--method",
            "pilot",
            "--json",
        ])
        .output()
        .expect("run gpui-pilot doctor");
    assert!(
        output.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("valid doctor json");
    let warnings = parsed["warnings"]
        .as_array()
        .unwrap_or_else(|| panic!("warnings array in doctor --json, got: {parsed}"));
    assert!(
        warnings.iter().any(|w| {
            w.as_str()
                .is_some_and(|s| s.contains("#multiline-box (2x)"))
        }),
        "expected duplicate interactive ID warning for MultilineTextInput, got: {parsed}"
    );
}

#[test]
fn type_without_selector_reports_non_a11y_handle_actionably() {
    let dir = TempDir::new("gp-non-a11y-type");
    let socket = dir.path().join("pilot.sock");
    let out_dir = dir.path().join("out");
    let dispatched = Arc::new(Mutex::new(Vec::<Value>::new()));
    let dispatched_bg = Arc::clone(&dispatched);

    let _server = UnixRpcServer::bind(ServerConfig::new(socket.clone()), move |params, respond| {
        let op = match validate_ui_operation(&params) {
            Ok(op) => op,
            Err(err) => {
                respond(Err(err));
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
                let win_id = params.get("window").and_then(Value::as_u64).unwrap_or(100);
                respond(Ok(json!({
                    "ready": true,
                    "window": win_id,
                    "surface": win_id,
                    "frame": 1,
                    "layer": "primary",
                    "focus": "non-a11y",
                    "focus_state": "non_a11y_handle",
                    "state": {},
                    "nodes": [
                        {
                            "key": "window",
                            "id": "window",
                            "role": "Window",
                            "name": "Main",
                            "bounds": [0, 0, 800, 600],
                            "token": "t-win",
                            "children": []
                        }
                    ]
                })));
            }
            _ => {
                dispatched_bg.lock().unwrap().push(params);
                respond(Ok(json!({ "dispatched": true, "frame": 1 })));
            }
        }
    })
    .expect("bind non_a11y_handle mock host");

    let client = SocketClient::connect(&socket, "pilot").expect("connect");
    let mut session = Session::new(client, out_dir).expect("connect session");
    session.snapshot().expect("initial snapshot");

    let mut args = Map::new();
    args.insert("text".to_owned(), json!("hello"));
    let err = session
        .action("type", args)
        .expect_err("selectorless type on non_a11y_handle should fail");
    assert_eq!(err.code, "bad_request");
    assert!(
        err.message.contains("non_a11y_handle") && err.message.contains("press"),
        "unexpected error message: {}",
        err.message
    );
    assert!(
        dispatched.lock().unwrap().is_empty(),
        "rejected non_a11y_handle type must not dispatch to host"
    );
}
