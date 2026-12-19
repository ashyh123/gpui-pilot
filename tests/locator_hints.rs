mod common;

use gpui_pilot::client::{Session, SocketClient};
use gpui_pilot::protocol::{code, format_target_error, Operation, PilotError};
use gpui_pilot::server::{ServerConfig, UnixRpcServer};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from("/tmp").join(format!("{prefix}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn spawn_static_host(
    socket_path: PathBuf,
    nodes: Vec<Value>,
) -> (UnixRpcServer, Arc<Mutex<Vec<Value>>>) {
    let dispatched = Arc::new(Mutex::new(Vec::new()));
    let dispatched_bg = Arc::clone(&dispatched);
    let frame = Arc::new(AtomicUsize::new(1));
    let server = UnixRpcServer::bind(ServerConfig::new(socket_path), move |params, respond| {
        let op = match common::validate_ui_operation(&params) {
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
                        { "window": 1, "kind": "primary", "title": "Main", "focused": true, "active": true }
                    ]
                })));
            }
            Operation::Observe { .. } => {
                let current_frame = frame.load(Ordering::Relaxed);
                respond(Ok(json!({
                    "ready": true,
                    "surface": 1,
                    "frame": current_frame,
                    "layer": "primary",
                    "focus": "page",
                    "state": {},
                    "nodes": nodes.clone()
                })));
            }
            _ => {
                dispatched_bg.lock().unwrap().push(params);
                let ack_frame = frame.fetch_add(1, Ordering::Relaxed);
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
        }
    })
    .expect("bind mock host");
    (server, dispatched)
}

fn spawn_session(
    prefix: &str,
    nodes: Vec<Value>,
) -> (TempDir, UnixRpcServer, Arc<Mutex<Vec<Value>>>, Session) {
    let dir = TempDir::new(prefix);
    let socket = dir.path().join("host.sock");
    let out_dir = dir.path().join("out");
    let (server, dispatched) = spawn_static_host(socket.clone(), nodes);
    let client = SocketClient::connect(&socket, "pilot").expect("connect");
    let mut session = Session::new(client, out_dir).expect("create session");
    session.snapshot().expect("initial snapshot");
    (dir, server, dispatched, session)
}

fn action_args(target: Value) -> Map<String, Value> {
    let mut args = Map::new();
    args.insert("target".to_owned(), target);
    args
}

#[test]
fn duplicate_id_in_distinct_containers_suggests_within_and_allows_retry() {
    let nodes = vec![
        json!({
            "key": "root", "id": "window", "role": "Window", "name": "Editor",
            "token": "t-root", "children": ["find", "replace"]
        }),
        json!({
            "key": "find", "id": "find-bar", "role": "Group", "name": "",
            "token": "t-find", "children": ["find-input"]
        }),
        json!({
            "key": "find-input", "id": "input-state", "role": "TextInput", "name": "",
            "token": "t-find-in", "children": []
        }),
        json!({
            "key": "replace", "id": "replace-bar", "role": "Group", "name": "",
            "token": "t-replace", "children": ["replace-input"]
        }),
        json!({
            "key": "replace-input", "id": "input-state", "role": "TextInput", "name": "",
            "token": "t-replace-in", "children": []
        }),
    ];
    let (_dir, _server, dispatched, mut session) =
        spawn_session("lh-w", nodes);

    let err = session
        .action("click", action_args(json!({ "id": "input-state" })))
        .expect_err("ambiguous target should fail");
    assert_eq!(err.code, code::BAD_REQUEST);
    assert!(
        err.message.starts_with("Expected one visible target, found 2"),
        "unexpected prefix: {}",
        err.message
    );
    assert!(
        err.message.contains("TextInput#input-state"),
        "missing candidate role/id: {}",
        err.message
    );
    assert!(
        err.message.contains("Group#find-bar") && err.message.contains("Group#replace-bar"),
        "missing container labels: {}",
        err.message
    );
    assert!(
        err.message.contains(r#"{"within":{"id":"find-bar"},"id":"input-state"}"#)
            && err.message.contains(r#"{"within":{"id":"replace-bar"},"id":"input-state"}"#),
        "missing within disambiguation hint: {}",
        err.message
    );
    assert!(
        err.message.contains("ref"),
        "missing ref fallback hint: {}",
        err.message
    );
    assert!(dispatched.lock().unwrap().is_empty());

    // Following the suggested within selector succeeds on the next call.
    session
        .action(
            "click",
            action_args(json!({ "within": { "id": "find-bar" }, "id": "input-state" })),
        )
        .expect("within retry should succeed");
    assert_eq!(dispatched.lock().unwrap().len(), 1);
    assert_eq!(dispatched.lock().unwrap()[0]["guard"]["token"], "t-find-in");
}

#[test]
fn duplicate_tabs_with_distinct_names_suggest_name_filter() {
    let nodes = vec![
        json!({
            "key": "tabs", "id": "settings-tabs", "role": "TabList", "name": "Settings",
            "token": "t-tabs", "children": ["tab-gen", "tab-app"]
        }),
        json!({
            "key": "tab-gen", "id": "0", "role": "Tab", "name": "General",
            "token": "t-gen", "children": []
        }),
        json!({
            "key": "tab-app", "id": "0", "role": "Tab", "name": "Appearance",
            "token": "t-app", "children": []
        }),
    ];
    let (_dir, _server, _dispatched, mut session) =
        spawn_session("lh-n", nodes);

    let err = session
        .action("click", action_args(json!({ "role": "Tab", "id": "0" })))
        .expect_err("ambiguous tabs should fail");
    assert!(
        err.message.starts_with("Expected one visible target, found 2"),
        "unexpected prefix: {}",
        err.message
    );
    assert!(
        err.message.contains(r#"Tab#0 "General""#)
            && err.message.contains(r#"Tab#0 "Appearance""#),
        "missing tab candidates: {}",
        err.message
    );
    assert!(
        err.message.contains(r#""name": "General""#)
            && err.message.contains(r#""name": "Appearance""#),
        "missing name disambiguation hint: {}",
        err.message
    );
    assert!(
        err.message.contains("ref"),
        "missing ref fallback hint: {}",
        err.message
    );
}

#[test]
fn zero_matches_report_disabled_occluded_and_similar_candidates() {
    let nodes = vec![
        json!({
            "key": "win", "id": "main", "role": "Window", "name": "App",
            "token": "t-win", "children": ["save", "overlay", "search"]
        }),
        json!({
            "key": "save", "id": "save-btn", "role": "Button", "name": "Save",
            "disabled": true, "token": "t-save", "children": []
        }),
        json!({
            "key": "overlay", "id": "apply-btn", "role": "Button", "name": "Apply",
            "hit": false, "token": "t-apply", "children": []
        }),
        json!({
            "key": "search", "id": "search-input", "role": "TextInput", "name": "Find",
            "token": "t-search", "children": []
        }),
    ];
    let (_dir, _server, _dispatched, mut session) =
        spawn_session("lh-z", nodes);

    // Disabled exact match.
    let disabled_err = session
        .action(
            "click",
            action_args(json!({ "id": "save-btn", "disabled": false })),
        )
        .expect_err("disabled target should fail");
    assert!(disabled_err
        .message
        .starts_with("Expected one visible target, found 0"));
    assert!(
        disabled_err.message.contains("candidates:")
            && disabled_err.message.contains("Button#save-btn")
            && disabled_err.message.contains("disabled"),
        "missing disabled candidate/reason: {}",
        disabled_err.message
    );
    assert!(
        disabled_err.message.contains("hint:"),
        "missing hint line: {}",
        disabled_err.message
    );

    // Occluded / hit=false exact match.
    let hit_err = session
        .action(
            "click",
            action_args(json!({ "id": "apply-btn", "hit": true })),
        )
        .expect_err("occluded target should fail");
    assert!(hit_err
        .message
        .starts_with("Expected one visible target, found 0"));
    assert!(
        hit_err.message.contains("Button#apply-btn") && hit_err.message.contains("hit=false"),
        "missing hit=false candidate/reason: {}",
        hit_err.message
    );
    assert!(
        hit_err.message.contains("hint:"),
        "missing hint line: {}",
        hit_err.message
    );

    // Typo / similar id.
    let typo_err = session
        .action("click", action_args(json!({ "id": "search-inpt" })))
        .expect_err("typo target should fail");
    assert!(typo_err
        .message
        .starts_with("Expected one visible target, found 0"));
    assert!(
        typo_err.message.contains("candidates:")
            && typo_err.message.contains("TextInput#search-input")
            && typo_err.message.contains("hint:"),
        "missing typo suggestion: {}",
        typo_err.message
    );
}

#[test]
fn format_target_error_caps_lists_and_handles_cycles_and_null_target() {
    let many_matches: Vec<Value> = (0..7)
        .map(|i| json!({ "ref": format!("u1.{i}"), "id": "item", "role": "Button", "name": format!("Item {i}") }))
        .collect();
    let msg = format_target_error(&many_matches, &many_matches, &json!({ "id": "item" }));
    assert!(msg.starts_with("Expected one visible target, found 7"));
    assert!(msg.contains("u1.0") && msg.contains("u1.4"));
    assert!(!msg.contains("u1.5"));
    assert!(msg.contains("... and 2 more"));

    // Zero-match list is capped at 3 candidates.
    let many_similar: Vec<Value> = (0..5)
        .map(|i| json!({ "ref": format!("u2.{i}"), "id": format!("save-{i}"), "role": "Button", "name": "Save" }))
        .collect();
    let zero_msg = format_target_error(&many_similar, &[], &json!({ "id": "save" }));
    assert!(zero_msg.starts_with("Expected one visible target, found 0"));
    assert_eq!(zero_msg.matches("  - ").count(), 3);

    // Cyclic children graph must terminate cleanly.
    let cyclic = vec![
        json!({ "ref": "a", "id": "box-a", "role": "Group", "children": ["b"] }),
        json!({ "ref": "b", "id": "box-b", "role": "Group", "children": ["a", "x1", "x2"] }),
        json!({ "ref": "x1", "id": "dup", "role": "Button" }),
        json!({ "ref": "x2", "id": "dup", "role": "Button" }),
    ];
    let cycle_msg = format_target_error(&cyclic, &cyclic[2..], &json!({ "id": "dup" }));
    assert!(cycle_msg.starts_with("Expected one visible target, found 2"));
    assert!(cycle_msg.contains("Group#box-b"));

    // Null target (unfocused type) surfaces typeable candidates.
    let inputs = vec![
        json!({ "ref": "i0", "id": "query", "role": "SearchInput", "name": "Search" }),
    ];
    let null_msg = format_target_error(&inputs, &[], &Value::Null);
    assert!(null_msg.starts_with("Expected one visible target, found 0"));
    assert!(null_msg.contains("SearchInput#query"));
    assert!(null_msg.contains("not focused"));
}
