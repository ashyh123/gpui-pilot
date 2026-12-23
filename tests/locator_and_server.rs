mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::TempDir;
use gpui_pilot::client::{LazySession, Session, SocketClient};
use gpui_pilot::locator::{Expectation, Locator, WaitState};
use gpui_pilot::protocol::{code, PilotError};
use gpui_pilot::server::{env_server_config, ServerConfig, UnixRpcServer};
use serde_json::{json, Value};
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const TINY_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00IEND\xaeB`\x82";

#[derive(Default)]
struct FakeUiState {
    frame: u64,
    value: String,
    ops: Vec<Value>,
}

fn spawn_fake_ui_server(
    socket_path: PathBuf,
    config: Option<ServerConfig>,
) -> (UnixRpcServer, Arc<Mutex<FakeUiState>>) {
    let state = Arc::new(Mutex::new(FakeUiState {
        frame: 1,
        value: "initial".to_owned(),
        ops: Vec::new(),
    }));
    let state_bg = Arc::clone(&state);
    let cfg = config.unwrap_or_else(|| ServerConfig::new(socket_path));
    let server = UnixRpcServer::bind(cfg, move |params, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        let op = params.get("op").and_then(Value::as_str).unwrap_or("");
        let mut st = state_bg.lock().unwrap();
        match op {
            "list_windows" => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true },
                        { "window": 200, "kind": "secondary", "title": "Aux", "focused": false, "active": false }
                    ]
                })));
            }
            "observe" => {
                let capture = params
                    .get("capture")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let win_id = params.get("window").and_then(Value::as_u64).unwrap_or(100);
                let mut res = json!({
                    "ready": true,
                    "window": win_id,
                    "surface": win_id,
                    "frame": st.frame,
                    "layer": "primary",
                    "focus": "input",
                    "state": { "value": st.value, "window": win_id },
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
                            "bounds": [0, 0, 400, 300],
                            "token": "t-panel",
                            "children": ["btn", "inp"]
                        },
                        {
                            "key": "btn",
                            "id": "save",
                            "role": "Button",
                            "name": "Save draft",
                            "bounds": [10, 10, 80, 30],
                            "clickable": true,
                            "hit": true,
                            "disabled": false,
                            "token": "t-btn",
                            "children": []
                        },
                        {
                            "key": "inp",
                            "id": "name-input",
                            "role": "TextInput",
                            "name": "Name",
                            "value": st.value,
                            "focused": true,
                            "disabled": false,
                            "bounds": [10, 50, 200, 30],
                            "token": format!("t-inp-{}", st.value),
                            "children": []
                        }
                    ]
                });
                if capture {
                    res["png"] = Value::String(STANDARD.encode(TINY_PNG));
                }
                respond(Ok(res));
            }
            "click" | "hover" | "drag" | "scroll" | "type" | "press" | "resize" => {
                st.ops.push(params.clone());
                let ack_frame = st.frame;
                if op == "type" {
                    if let Some(text) = params.get("text").and_then(Value::as_str) {
                        st.value = text.to_owned();
                    }
                }
                st.frame += 1;
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
            other => {
                respond(Err(PilotError::bad_request(format!("unknown op: {other}"))));
            }
        }
    })
    .expect("bind fake ui server");
    (server, state)
}

#[test]
fn locator_builders_within_and_error_cases() {
    let loc = Locator::id("save")
        .with_role("Button")
        .with_name("Save")
        .with_contains("Sav")
        .selected(false)
        .focused(true)
        .disabled(false)
        .expanded(true)
        .clickable(true)
        .hit(true)
        .value("hello")
        .toggled("on")
        .bounds([1.0, 2.0, 3.0, 4.0])
        .within(Locator::id("panel").with_role("Group"));

    assert!(!loc.is_ref());
    let val = loc.to_value().expect("locator to_value");
    assert_eq!(val["id"], "save");
    assert_eq!(val["role"], "Button");
    assert_eq!(val["name"], "Save");
    assert_eq!(val["contains"], "Sav");
    assert_eq!(val["selected"], false);
    assert_eq!(val["focused"], true);
    assert_eq!(val["disabled"], false);
    assert_eq!(val["expanded"], true);
    assert_eq!(val["clickable"], true);
    assert_eq!(val["hit"], true);
    assert_eq!(val["value"], "hello");
    assert_eq!(val["toggled"], "on");
    assert_eq!(val["bounds"], json!([1.0, 2.0, 3.0, 4.0]));
    assert_eq!(val["within"], json!({ "id": "panel", "role": "Group" }));

    let from_owned = Value::try_from(loc.clone()).expect("TryFrom<Locator>");
    let from_ref = Value::try_from(&loc).expect("TryFrom<&Locator>");
    assert_eq!(from_owned, from_ref);

    let r = Locator::ref_id("u1.0");
    assert!(r.is_ref());
    assert_eq!(r.to_value().unwrap(), json!("u1.0"));

    let nested_ref = Locator::role("Button").within(Locator::ref_id("u1.0"));
    assert!(nested_ref.is_ref());

    // Error cases
    assert_eq!(
        Locator::new().to_value().unwrap_err().code,
        code::BAD_REQUEST
    );
    assert_eq!(
        Locator::ref_id("").to_value().unwrap_err().code,
        code::BAD_REQUEST
    );
    assert_eq!(
        Locator::ref_id("u1.0")
            .with_role("Button")
            .to_value()
            .unwrap_err()
            .code,
        code::BAD_REQUEST
    );
}

#[test]
fn wait_state_and_expectation_builders() {
    for (s, expected) in [
        ("visible", WaitState::Visible),
        ("hidden", WaitState::Hidden),
        ("focused", WaitState::Focused),
        ("enabled", WaitState::Enabled),
        ("disabled", WaitState::Disabled),
        ("hit", WaitState::Hit),
    ] {
        assert_eq!(WaitState::from_str(s).unwrap(), expected);
        assert_eq!(expected.as_str(), s);
    }
    assert!(WaitState::from_str("bogus").is_err());
    for alias in ["gone", "detached", "invisible"] {
        let err = WaitState::from_str(alias).unwrap_err();
        assert!(
            err.message.contains("did you mean 'hidden'?")
                && err
                    .message
                    .contains("visible, hidden, focused, enabled, disabled, or hit"),
            "unexpected WaitState::from_str({alias}) error: {}",
            err.message
        );
    }

    let args = Expectation::new()
        .layer("primary")
        .focus("input")
        .state_eq("value", "done")
        .target(Locator::id("save"))
        .count(1)
        .timeout(Duration::from_secs(2))
        .to_args()
        .expect("expectation args");
    assert_eq!(args["layer"], "primary");
    assert_eq!(args["focus"], "input");
    assert_eq!(args["state"], json!({ "value": "done" }));
    assert_eq!(args["target"], json!({ "id": "save" }));
    assert_eq!(args["count"], 1);
    assert_eq!(args["timeout"], 2.0);

    // Invalid expectations
    assert!(Expectation::new().to_args().is_err());
    assert!(Expectation::new().count(1).to_args().is_err());
    assert!(Expectation::new()
        .target(Locator::ref_id("u1.0"))
        .to_args()
        .is_err());
}

#[test]
fn typed_session_methods_work_against_unix_rpc_server() {
    let dir = TempDir::new("gp-typed");
    let sock = dir.endpoint("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, state) = spawn_fake_ui_server(sock.clone(), None);

    let client = SocketClient::connect(&sock, "pilot").expect("connect");
    let mut session = Session::new(client, out_dir).expect("session");

    let act_before_obs = session.click_locator(&Locator::id("inc")).unwrap_err();
    assert!(act_before_obs.message.contains(
        "Observe before acting (start with {\"op\":\"snapshot\"} before sending actions)"
    ));

    let snap = session.snapshot().expect("snapshot");
    assert_eq!(snap["ready"], true);

    let shot = session.screenshot().expect("screenshot");
    assert!(shot.get("screenshot").and_then(Value::as_str).is_some());

    let wins = session.list_windows().expect("list_windows");
    assert_eq!(wins["windows"].as_array().unwrap().len(), 2);

    let sel = session
        .select_window_id(Some(200))
        .expect("select_window_id");
    assert_eq!(sel["selected_window"], 200);
    let sel_back = session.select_window_id(None).expect("reset window");
    assert_eq!(sel_back["selected_window"], Value::Null);

    let save_loc = Locator::id("save")
        .with_role("Button")
        .within(Locator::id("panel"));
    let found = session.find_locator(&save_loc).expect("find_locator");
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);

    session.click_locator(&save_loc).expect("click_locator");
    session
        .right_click_locator(&save_loc)
        .expect("right_click_locator");
    session
        .double_click_locator(&save_loc)
        .expect("double_click_locator");
    session.hover_locator(&save_loc).expect("hover_locator");
    session
        .drag_locator(&save_loc, 10.0, 20.0)
        .expect("drag_locator");
    session
        .scroll_locator(&save_loc, 0.0, -40.0)
        .expect("scroll_locator");

    session.type_text("hello").expect("type_text");
    let inp_loc = Locator::id("name-input");
    session.type_into(&inp_loc, "world").expect("type_into");
    session.press_key("enter").expect("press_key");
    session.resize_window(1024.0, 768.0).expect("resize_window");

    let waited = session
        .wait_for_locator(
            &Locator::id("save").with_role("Button"),
            WaitState::Enabled,
            Duration::from_secs(2),
        )
        .expect("wait_for_locator");
    assert_eq!(waited["matches"].as_array().unwrap().len(), 1);

    let expected = Expectation::new()
        .layer("primary")
        .state_eq("value", "world")
        .target(inp_loc)
        .count(1)
        .timeout(Duration::from_secs(2));
    session
        .expect_condition(&expected)
        .expect("expect_condition");

    let ops = state.lock().unwrap().ops.clone();
    assert_eq!(ops.len(), 10);
    assert_eq!(ops[1]["right"], true);
    assert_eq!(ops[2]["double"], true);
    assert_eq!(ops[4]["dx"], 10.0);
    assert_eq!(ops[5]["dy"], -40.0);
    assert_eq!(ops[7]["text"], "world");
    assert_eq!(ops[8]["key"], "enter");
    assert_eq!(ops[9]["width"], 1024.0);
}

#[test]
fn unix_rpc_server_protocol_permissions_concurrency_reconnect_and_cleanup() {
    let dir = TempDir::new("gp-srv");
    let sock = dir.endpoint("nested/pilot.sock");
    let hits = Arc::new(AtomicU64::new(0));
    let hits_bg = Arc::clone(&hits);

    let mut server = UnixRpcServer::bind(
        ServerConfig::new(sock.clone()).method("custom_pilot"),
        move |params, respond| {
            let n = hits_bg.fetch_add(1, Ordering::SeqCst) + 1;
            respond(Ok(json!({ "seq": n, "echo": params })));
        },
    )
    .expect("bind server");

    // Parent dir 0700 and socket 0600
    #[cfg(unix)]
    {
        let dir_mode = fs::metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let sock_mode = fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(sock_mode, 0o600);
    }

    // hello, custom method, legacy dev_verify_ui alias, unknown method error
    let mut client = SocketClient::connect(&sock, "custom_pilot").expect("connect");
    let hello = client.hello().expect("hello");
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["server"], "gpui-pilot");
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));

    let r1 = client
        .call("custom_pilot", json!({ "a": 1 }))
        .expect("custom method");
    assert_eq!(r1["echo"], json!({ "a": 1 }));

    let r2 = client
        .call("dev_verify_ui", json!({ "legacy": true }))
        .expect("legacy alias");
    assert_eq!(r2["echo"], json!({ "legacy": true }));

    let err = client.call("unknown_method", json!({})).unwrap_err();
    assert_eq!(err.code, code::BAD_REQUEST);

    // Concurrent clients
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let p = sock.clone();
            thread::spawn(move || {
                let mut c = SocketClient::connect(&p, "custom_pilot").expect("thread connect");
                let resp = c
                    .call("custom_pilot", json!({ "worker": i }))
                    .expect("thread call");
                assert_eq!(resp["echo"]["worker"], i);
            })
        })
        .collect();
    for h in handles {
        h.join().expect("join thread");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 6);

    // Cleanup on stop (drop client so Windows releases the named-pipe instance before rebind)
    drop(client);
    server.stop();
    assert!(!sock.exists(), "socket should be removed on stop");

    // Rebind after stop + LazySession reconnect
    let out_dir = dir.path().join("lazy-out");
    let (mut ui_server_1, _) = spawn_fake_ui_server(sock.clone(), None);
    let mut lazy = LazySession::new(sock.clone(), "pilot", out_dir);
    let first = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(first["ok"], true);

    ui_server_1.stop();
    thread::sleep(Duration::from_millis(80));
    let broken = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(broken["ok"], false);

    let (ui_server_2, _) = spawn_fake_ui_server(sock.clone(), None);
    let reconnected = lazy.request(json!({ "op": "snapshot" }));
    assert_eq!(reconnected["ok"], true);
    drop(ui_server_2);
    assert!(!sock.exists(), "socket should be removed on drop");
}

#[cfg(unix)]
#[test]
fn binding_and_cleanup_preserve_files_links_and_replacement_servers() {
    let dir = TempDir::new("gp-guard");
    let path = dir.path().join("ui.sock");
    let bind = || UnixRpcServer::bind(ServerConfig::new(&path), |_, _| {});
    fs::write(&path, "keep").unwrap();
    assert!(bind().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");

    let other = dir.path().join("data");
    fs::rename(&path, &other).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    assert!(bind().is_err());
    assert!(path.is_symlink());
    fs::remove_file(&path).unwrap();

    // A previous crash can leave a socket without a listener.
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let mut first = bind().unwrap();
    assert!(bind().is_err());
    first.stop();
    let replacement = bind().unwrap();
    drop(first);
    assert!(SocketClient::connect(&path, "pilot")
        .unwrap()
        .hello()
        .is_ok());
    fs::remove_file(&path).unwrap();
    fs::write(&path, "unrelated").unwrap();
    drop(replacement);
    assert_eq!(fs::read_to_string(&path).unwrap(), "unrelated");
}

#[test]
fn env_server_config_parses_socket_method_and_background() {
    use std::ffi::OsString;

    // Unset, empty, or whitespace-only socket disables the server.
    assert!(env_server_config(None, None, None).is_none());
    assert!(env_server_config(Some(OsString::from("")), None, None).is_none());
    assert!(env_server_config(Some(OsString::from("   \t\n ")), None, None).is_none());

    // Socket set -> defaults: method = "pilot", background = false.
    let (cfg, bg) = env_server_config(Some(OsString::from("/tmp/app.sock")), None, None)
        .expect("socket should yield config");
    assert_eq!(cfg.socket_path, PathBuf::from("/tmp/app.sock"));
    assert_eq!(cfg.method, "pilot");
    assert!(cfg.accept_legacy_method);
    assert!(!bg);

    // Background mode accepts "1" or ASCII case-insensitive "true".
    for val in ["1", "true", "TRUE", "True"] {
        let (_, bg) = env_server_config(
            Some(OsString::from("/tmp/app.sock")),
            None,
            Some(val.to_owned()),
        )
        .expect("socket should yield config");
        assert!(bg, "expected background=true for {val:?}");
    }
    for val in ["0", "false", "FALSE", "", "yes"] {
        let (_, bg) = env_server_config(
            Some(OsString::from("/tmp/app.sock")),
            None,
            Some(val.to_owned()),
        )
        .expect("socket should yield config");
        assert!(!bg, "expected background=false for {val:?}");
    }

    // Custom method overrides default only when non-empty.
    let (cfg, _) = env_server_config(
        Some(OsString::from("/tmp/app.sock")),
        Some("custom_ui".to_owned()),
        None,
    )
    .expect("socket should yield config");
    assert_eq!(cfg.method, "custom_ui");

    let (cfg, _) = env_server_config(
        Some(OsString::from("/tmp/app.sock")),
        Some(String::new()),
        None,
    )
    .expect("socket should yield config");
    assert_eq!(cfg.method, "pilot");
}

#[test]
fn type_into_autofocuses_unfocused_input_and_rejects_password_without_click() {
    use std::sync::{Arc, Mutex};

    struct State {
        frame: u64,
        focused_input: bool,
        value: String,
        ops: Vec<String>,
    }

    let dir = TempDir::new("gp-type-autofocus");
    let sock = dir.endpoint("autofocus.sock");
    let state = Arc::new(Mutex::new(State {
        frame: 1,
        focused_input: false,
        value: String::new(),
        ops: Vec::new(),
    }));
    let state_srv = Arc::clone(&state);

    let _server = UnixRpcServer::bind(ServerConfig::new(sock.clone()), move |params, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        let mut st = state_srv.lock().unwrap();
        let op = params.get("op").and_then(Value::as_str).unwrap_or("");
        match op {
            "list_windows" => respond(Ok(json!({
                "windows": [{ "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true }]
            }))),
            "observe" => {
                let inp_tok = format!("tok-inp-{}", st.focused_input);
                respond(Ok(json!({
                    "ready": true,
                    "window": 100,
                    "surface": 100,
                    "layer": "primary",
                    "frame": st.frame,
                    "focus": "control",
                    "focus_state": "a11y_node",
                    "state": { "value": st.value },
                    "nodes": [
                        {
                            "key": "1", "id": "window", "name": "Main", "role": "Window",
                            "bounds": [0, 0, 800, 600], "focused": false, "clickable": false,
                            "hit": false, "token": "tok-win", "children": ["2", "3"]
                        },
                        {
                            "key": "2", "id": "search", "name": "Search", "role": "TextInput",
                            "value": st.value, "bounds": [20, 20, 200, 32],
                            "focused": st.focused_input, "clickable": true,
                            "hit": true, "token": inp_tok, "children": []
                        },
                        {
                            "key": "3", "id": "pwd", "name": "Password", "role": "PasswordInput",
                            "bounds": [20, 70, 200, 32], "focused": false,
                            "clickable": true, "hit": true, "token": "tok-pwd", "children": []
                        }
                    ]
                })));
            }
            "click" => {
                let ack_frame = st.frame;
                st.ops.push("click".to_owned());
                st.focused_input = true;
                st.frame += 1;
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
            "type" => {
                if !st.focused_input {
                    respond(Err(PilotError::bad_request("Focus a plain text input first")));
                    return;
                }
                let ack_frame = st.frame;
                st.ops.push("type".to_owned());
                st.value = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                st.frame += 1;
                respond(Ok(json!({ "dispatched": true, "frame": ack_frame })));
            }
            other => respond(Err(PilotError::bad_request(format!("unexpected op: {other}")))),
        }
    })
    .expect("bind autofocus mock");

    let client = SocketClient::connect(&sock, "pilot").expect("connect");
    let mut session = Session::new(client, dir.path().join("out")).expect("session");
    session.snapshot().expect("initial snapshot");

    // 1. PasswordInput must be rejected without clicking.
    let err = session
        .type_into(&Locator::id("pwd"), "secret")
        .unwrap_err();
    assert!(
        err.message.contains("PasswordInput"),
        "unexpected password error: {err}"
    );
    assert!(
        state.lock().unwrap().ops.is_empty(),
        "PasswordInput must not dispatch click or type"
    );

    // 2. Unfocused TextInput auto-clicks to focus, refreshes, and types in one call.
    session
        .type_into(&Locator::id("search"), "hello")
        .expect("type_into unfocused input");
    let st = state.lock().unwrap();
    assert_eq!(st.ops, vec!["click", "type"]);
    assert_eq!(st.value, "hello");
}
