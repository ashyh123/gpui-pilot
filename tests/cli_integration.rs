mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::TempDir;
use gpui_pilot::mcp::MCP_PROTOCOL_VERSION;
use gpui_pilot::protocol::PilotError;
use gpui_pilot::server::{ServerConfig, UnixRpcServer};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

const BIN: &str = env!("CARGO_BIN_EXE_gpui-pilot");
const TINY_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde\x00\x00\x00\x0cIDATx\x9cc\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00IEND\xaeB`\x82";

struct MockHostState {
    frame: u64,
    value: String,
    ops: Vec<Value>,
    enforce_guard: bool,
}

fn spawn_mock_host(socket_path: PathBuf) -> (UnixRpcServer, Arc<Mutex<MockHostState>>) {
    let state = Arc::new(Mutex::new(MockHostState {
        frame: 1,
        value: "initial".to_owned(),
        ops: Vec::new(),
        enforce_guard: false,
    }));
    let state_bg = Arc::clone(&state);
    let server = UnixRpcServer::bind(ServerConfig::new(socket_path), move |params, respond| {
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
                        { "window": 200, "kind": "secondary", "title": "Inspector", "focused": false, "active": false }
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
                    "focus": "name-input",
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
                if st.enforce_guard {
                    if let Some(guard) = params.get("guard") {
                        let expected_token = format!("t-inp-{}", st.value);
                        if guard.get("id").and_then(Value::as_str) == Some("name-input")
                            && guard.get("token").and_then(Value::as_str)
                                != Some(expected_token.as_str())
                        {
                            respond(Err(PilotError::stale_ref(
                                "Window, focus or control changed. Observe again.",
                            )));
                            return;
                        }
                    }
                }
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
    .expect("bind mock host");
    (server, state)
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("run gpui-pilot")
}

fn stdout_str(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("utf8 stdout")
}

fn stderr_str(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).expect("utf8 stderr")
}

#[test]
fn cli_help_and_subcommand_help() {
    let main_help = run_cli(&["--help"]);
    assert!(main_help.status.success());
    let text = stdout_str(&main_help);
    for sub in [
        "doctor",
        "windows",
        "snapshot",
        "screenshot",
        "find",
        "click",
        "wait-for",
        "press",
        "mcp",
        "shell",
        "--follow",
    ] {
        assert!(text.contains(sub), "missing {sub} in --help:\n{text}");
    }

    let sub_help = run_cli(&["find", "--help"]);
    assert!(sub_help.status.success());
    assert!(stdout_str(&sub_help).contains("--within-id"));
}

#[test]
fn cli_doctor_windows_snapshot_find_click_wait_press_and_env_fallback() {
    let dir = TempDir::new("gp-cli");
    let sock = dir.endpoint("pilot.sock");
    let out_dir = dir.path().join("out");
    let sock_s = sock.to_str().unwrap();
    let out_s = out_dir.to_str().unwrap();
    let (_server, state) = spawn_mock_host(sock.clone());

    // doctor (unreachable socket fails with actionable hint)
    let missing_sock = dir.endpoint("nope.sock");
    let bad_doc = run_cli(&["doctor", "--socket", missing_sock.to_str().unwrap()]);
    assert!(!bad_doc.status.success());
    assert!(
        stderr_str(&bad_doc).contains("hint:"),
        "expected hint in stderr: {}",
        stderr_str(&bad_doc)
    );

    // doctor (healthy)
    let doc = run_cli(&["doctor", "--socket", sock_s]);
    assert!(doc.status.success(), "stderr: {}", stderr_str(&doc));
    let doc_text = stdout_str(&doc);
    assert!(doc_text.contains("ok: connected"), "got:\n{doc_text}");
    assert!(doc_text.contains("windows: 2"), "got:\n{doc_text}");

    // windows (table)
    let wins = run_cli(&["windows", "--socket", sock_s]);
    assert!(wins.status.success(), "stderr: {}", stderr_str(&wins));
    let wins_text = stdout_str(&wins);
    assert!(wins_text.contains("ID"), "got:\n{wins_text}");
    assert!(wins_text.contains("100"), "got:\n{wins_text}");
    assert!(wins_text.contains("Inspector"), "got:\n{wins_text}");

    // windows (--json)
    let wins_json = run_cli(&["windows", "--socket", sock_s, "--json"]);
    assert!(wins_json.status.success());
    let parsed_wins: Value = serde_json::from_str(&stdout_str(&wins_json)).unwrap();
    assert_eq!(parsed_wins["ok"], true);
    assert_eq!(parsed_wins["windows"].as_array().unwrap().len(), 2);

    // snapshot (human tree)
    let snap = run_cli(&["snapshot", "--socket", sock_s, "--out", out_s]);
    assert!(snap.status.success(), "stderr: {}", stderr_str(&snap));
    let tree = stdout_str(&snap);
    assert!(tree.contains("Window#window-root \"Main\""), "got:\n{tree}");
    assert!(
        tree.contains("  Group#panel") || tree.contains("Group#panel \"Panel\""),
        "got:\n{tree}"
    );
    assert!(
        tree.contains("    [") && tree.contains("Button#save \"Save draft\""),
        "got:\n{tree}"
    );
    assert!(tree.contains("[focused]"), "got:\n{tree}");

    // snapshot (--json)
    let snap_json = run_cli(&["snapshot", "--socket", sock_s, "--out", out_s, "--json"]);
    assert!(snap_json.status.success());
    let parsed_snap: Value = serde_json::from_str(&stdout_str(&snap_json)).unwrap();
    assert_eq!(parsed_snap["ok"], true);
    assert_eq!(parsed_snap["ready"], true);

    // find
    let found = run_cli(&[
        "find",
        "--socket",
        sock_s,
        "--out",
        out_s,
        "--role",
        "Button",
        "--within-id",
        "panel",
        "--json",
    ]);
    assert!(found.status.success(), "stderr: {}", stderr_str(&found));
    let parsed_found: Value = serde_json::from_str(&stdout_str(&found)).unwrap();
    assert_eq!(parsed_found["matches"].as_array().unwrap().len(), 1);
    assert_eq!(parsed_found["matches"][0]["id"], "save");

    // click
    let clicked = run_cli(&[
        "click", "--socket", sock_s, "--out", out_s, "--id", "save", "--json",
    ]);
    assert!(clicked.status.success(), "stderr: {}", stderr_str(&clicked));
    let parsed_click: Value = serde_json::from_str(&stdout_str(&clicked)).unwrap();
    assert_eq!(parsed_click["ok"], true);
    assert_eq!(parsed_click["dispatched"], "save");

    // wait-for
    let waited = run_cli(&[
        "wait-for",
        "--socket",
        sock_s,
        "--out",
        out_s,
        "--role",
        "Button",
        "--id",
        "save",
        "--state",
        "enabled",
        "--timeout",
        "2",
    ]);
    assert!(waited.status.success(), "stderr: {}", stderr_str(&waited));
    assert!(stdout_str(&waited).contains("matched 1 node(s)"));

    // press
    let pressed = run_cli(&[
        "press", "--socket", sock_s, "--out", out_s, "enter", "--json",
    ]);
    assert!(pressed.status.success(), "stderr: {}", stderr_str(&pressed));
    let parsed_press: Value = serde_json::from_str(&stdout_str(&pressed)).unwrap();
    assert_eq!(parsed_press["ok"], true);

    // Verify ops recorded on host
    let ops = state.lock().unwrap().ops.clone();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0]["op"], "click");
    assert_eq!(ops[1]["op"], "press");
    assert_eq!(ops[1]["key"], "enter");

    // GPUI_PILOT_SOCKET env fallback (no --socket flag)
    let env_out = Command::new(BIN)
        .args(["doctor", "--json"])
        .env("GPUI_PILOT_SOCKET", sock_s)
        .output()
        .expect("run doctor with env");
    assert!(env_out.status.success(), "stderr: {}", stderr_str(&env_out));
    let parsed_env: Value = serde_json::from_str(&stdout_str(&env_out)).unwrap();
    assert_eq!(parsed_env["ok"], true);
    assert_eq!(parsed_env["window_count"], 2);
}

#[test]
fn cli_mcp_initialize_and_tools_list() {
    let dir = TempDir::new("gp-cli-mcp");
    let sock = dir.endpoint("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, _state) = spawn_mock_host(sock.clone());

    let mut child = Command::new(BIN)
        .arg("--mcp")
        .arg("--socket")
        .arg(&sock)
        .arg("--out")
        .arg(&out_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gpui-pilot --mcp");

    {
        let mut stdin = child.stdin.take().expect("stdin");
        let reqs = [
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_PROTOCOL_VERSION }
            }),
            json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list"
            }),
        ];
        for r in reqs {
            writeln!(stdin, "{r}").expect("write mcp req");
        }
        stdin.flush().expect("flush");
    }

    let output = child.wait_with_output().expect("wait mcp");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 2);
    assert_eq!(
        replies[0]["result"]["protocolVersion"],
        MCP_PROTOCOL_VERSION
    );
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "gpui-pilot");
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);
}

#[test]
fn cli_follow_rejects_batch_and_subcommands() {
    let batch_out = run_cli(&["--follow", "--batch"]);
    assert!(!batch_out.status.success());
    let batch_err = stderr_str(&batch_out);
    assert!(
        batch_err.contains("--follow") && batch_err.contains("--batch"),
        "expected clear --follow/--batch mutual-exclusion error, got:\n{batch_err}"
    );

    let sub_out = run_cli(&["--follow", "snapshot"]);
    assert!(!sub_out.status.success());
    let sub_err = stderr_str(&sub_out);
    assert!(
        sub_err.contains("--follow") && sub_err.contains("subcommand"),
        "expected clear --follow/subcommand mutual-exclusion error, got:\n{sub_err}"
    );
}

#[test]
fn version_does_not_require_a_host() {
    for flag in ["--version", "-V"] {
        let output = run_cli(&[flag]);
        assert!(output.status.success());
        assert_eq!(
            stdout_str(&output).trim(),
            concat!("gpui-pilot ", env!("CARGO_PKG_VERSION"))
        );
    }
}

fn spawn_mock_host_with_nodes(socket_path: PathBuf, nodes: Value) -> UnixRpcServer {
    UnixRpcServer::bind(ServerConfig::new(socket_path), move |params, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        let op = params.get("op").and_then(Value::as_str).unwrap_or("");
        match op {
            "list_windows" => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true }
                    ]
                })));
            }
            "observe" => {
                let win_id = params.get("window").and_then(Value::as_u64).unwrap_or(100);
                respond(Ok(json!({
                    "ready": true,
                    "window": win_id,
                    "surface": win_id,
                    "frame": 1,
                    "layer": "primary",
                    "focus": "",
                    "state": { "window": win_id },
                    "nodes": nodes
                })));
            }
            other => {
                respond(Err(PilotError::bad_request(format!("unknown op: {other}"))));
            }
        }
    })
    .expect("bind mock host with custom nodes")
}

#[test]
fn cli_socket_diagnostics_missing_non_socket_stale_and_follow() {
    let dir = TempDir::new("gp-cli-sock-diag");

    // 1. Missing --socket and GPUI_PILOT_SOCKET (with isolated empty registry)
    let no_sock = Command::new(BIN)
        .args(["doctor"])
        .env("GPUI_PILOT_REGISTRY_DIR", dir.path().join("empty-reg"))
        .env_remove("GPUI_PILOT_SOCKET")
        .output()
        .expect("run doctor without socket");
    assert!(!no_sock.status.success());
    let no_sock_err = stderr_str(&no_sock);
    assert!(
        no_sock_err.contains("export GPUI_PILOT_SOCKET=")
            && no_sock_err.contains("--features pilot"),
        "expected setup instructions, got:\n{no_sock_err}"
    );

    // 2. Missing socket file
    let missing_sock = dir.endpoint("missing.sock");
    let missing_out = run_cli(&["doctor", "--socket", missing_sock.to_str().unwrap()]);
    assert!(!missing_out.status.success());
    let missing_err = stderr_str(&missing_out);
    assert!(
        missing_err.contains("socket file does not exist")
            && missing_err.contains("--features pilot")
            && missing_err.contains("PilotServerHandle"),
        "expected NotFound diagnostic, got:\n{missing_err}"
    );

    // 3. Non-socket file
    let file_sock = dir.path().join("not-a-socket.txt");
    fs::write(&file_sock, b"hello").expect("write regular file");
    let file_out = run_cli(&["doctor", "--socket", file_sock.to_str().unwrap()]);
    assert!(!file_out.status.success());
    let file_err = stderr_str(&file_out);
    assert!(
        file_err.contains("non-socket"),
        "expected non-socket diagnostic, got:\n{file_err}"
    );

    // 4. Stale socket (socket file exists, listener closed)
    #[cfg(unix)]
    {
        let stale_sock = dir.endpoint("stale.sock");
        {
            let _listener = std::os::unix::net::UnixListener::bind(&stale_sock)
                .expect("bind temporary unix listener");
        }
        let stale_out = run_cli(&["doctor", "--socket", stale_sock.to_str().unwrap()]);
        assert!(!stale_out.status.success());
        let stale_err = stderr_str(&stale_out);
        assert!(
            stale_err.contains("stale socket"),
            "expected stale socket diagnostic, got:\n{stale_err}"
        );
    }

    // 5. --follow on missing socket uses connect_diagnostic
    let follow_out = run_cli(&["--follow", "--socket", missing_sock.to_str().unwrap()]);
    assert!(!follow_out.status.success());
    let follow_err = stderr_str(&follow_out);
    assert!(
        follow_err.contains("socket file does not exist") && follow_err.contains("hint:"),
        "expected --follow connect_diagnostic, got:\n{follow_err}"
    );
}

#[test]
fn cli_unstable_id_diagnostics_in_doctor_snapshot_and_find() {
    let dir = TempDir::new("gp-cli-id-diag");
    let bad_sock = dir.endpoint("unstable.sock");
    let good_sock = dir.endpoint("stable.sock");
    let out_dir = dir.path().join("out");

    let unstable_nodes = json!([
        {
            "key": "win",
            "id": "window-root",
            "role": "Window",
            "name": "Main",
            "bounds": [0, 0, 800, 600],
            "token": "t-win",
            "children": ["btn_empty", "btn_num"]
        },
        {
            "key": "btn_empty",
            "id": "",
            "role": "Button",
            "name": "Submit",
            "bounds": [10, 10, 80, 30],
            "clickable": true,
            "hit": true,
            "token": "t-empty",
            "children": []
        },
        {
            "key": "btn_num",
            "id": "42",
            "role": "Button",
            "name": "Delete",
            "bounds": [10, 50, 80, 30],
            "clickable": true,
            "hit": true,
            "token": "t-num",
            "children": []
        }
    ]);
    let _bad_server = spawn_mock_host_with_nodes(bad_sock.clone(), unstable_nodes);
    let (_good_server, _state) = spawn_mock_host(good_sock.clone());

    let bad_s = bad_sock.to_str().unwrap();
    let good_s = good_sock.to_str().unwrap();
    let out_s = out_dir.to_str().unwrap();

    // doctor (text) warns on empty "" and numeric "42" IDs
    let doc_bad = run_cli(&["doctor", "--socket", bad_s]);
    assert!(doc_bad.status.success(), "stderr: {}", stderr_str(&doc_bad));
    let doc_bad_out = stdout_str(&doc_bad);
    assert!(
        doc_bad_out.contains("warning: 2 interactive control(s) lack a stable ID")
            && doc_bad_out.contains("hint: add .id(\"my-control\").role(Role::Button)"),
        "expected unstable ID warning in doctor, got:\n{doc_bad_out}"
    );

    // doctor (--json) includes warnings array
    let doc_bad_json = run_cli(&["doctor", "--socket", bad_s, "--json"]);
    assert!(doc_bad_json.status.success());
    let parsed_bad: Value = serde_json::from_str(&stdout_str(&doc_bad_json)).unwrap();
    assert_eq!(parsed_bad["ok"], true);
    assert!(
        parsed_bad["warnings"]
            .as_array()
            .is_some_and(|w| !w.is_empty()),
        "expected warnings in doctor --json, got:\n{parsed_bad}"
    );

    // snapshot (text) keeps stdout tree intact and emits hint to stderr
    let snap_bad = run_cli(&["snapshot", "--socket", bad_s, "--out", out_s]);
    assert!(snap_bad.status.success());
    let snap_bad_stdout = stdout_str(&snap_bad);
    let snap_bad_stderr = stderr_str(&snap_bad);
    assert!(snap_bad_stdout.contains("Button \"Submit\""));
    assert!(snap_bad_stdout.contains("Button#42 \"Delete\""));
    assert!(
        snap_bad_stderr.contains("hint: 2 interactive control(s) lack a stable ID")
            && snap_bad_stderr.contains(".id(\"...\")"),
        "expected snapshot stderr hint, got:\n{snap_bad_stderr}"
    );

    // Clean host: doctor and snapshot emit no unstable-ID warnings
    let doc_good = run_cli(&["doctor", "--socket", good_s]);
    assert!(doc_good.status.success());
    assert!(
        !stdout_str(&doc_good).contains("lack a stable ID"),
        "unexpected warning on clean host:\n{}",
        stdout_str(&doc_good)
    );

    let doc_good_json = run_cli(&["doctor", "--socket", good_s, "--json"]);
    assert!(doc_good_json.status.success());
    let parsed_good: Value = serde_json::from_str(&stdout_str(&doc_good_json)).unwrap();
    assert!(parsed_good.get("warnings").is_none());

    let snap_good = run_cli(&["snapshot", "--socket", good_s, "--out", out_s]);
    assert!(snap_good.status.success());
    assert!(
        stderr_str(&snap_good).is_empty(),
        "unexpected stderr on clean snapshot:\n{}",
        stderr_str(&snap_good)
    );

    // find with no matches and click on missing target emit actionable hints
    let find_empty = run_cli(&[
        "find",
        "--socket",
        good_s,
        "--out",
        out_s,
        "--id",
        "does-not-exist",
    ]);
    assert!(find_empty.status.success());
    let find_out = stdout_str(&find_empty);
    assert!(
        find_out.contains("No matching nodes.") && find_out.contains("gpui-pilot snapshot"),
        "expected find hint, got:\n{find_out}"
    );

    let click_missing = run_cli(&[
        "click",
        "--socket",
        good_s,
        "--out",
        out_s,
        "--id",
        "does-not-exist",
    ]);
    assert!(!click_missing.status.success());
    let click_err = stderr_str(&click_missing);
    assert!(
        click_err.contains("gpui-pilot snapshot") && click_err.contains(".id(\"...\")"),
        "expected click not-found hint, got:\n{click_err}"
    );
}

#[test]
fn cli_source_location_and_duplicate_id_diagnostics() {
    let dir = TempDir::new("gp-dup-id");
    let sock = dir.endpoint("diag.sock");
    let out_dir = dir.path().join("out");

    let nodes = json!([
        {
            "key": "win",
            "id": "window-root",
            "role": "Window",
            "name": "Main",
            "bounds": [0, 0, 800, 600],
            "token": "t-win",
            "children": ["btn_src", "input_a", "input_b"]
        },
        {
            "key": "btn_src",
            "id": "src/views/sidebar.rs:495:29",
            "role": "Button",
            "name": "Toggle Sidebar",
            "bounds": [10, 10, 100, 30],
            "clickable": true,
            "hit": true,
            "token": "t-src",
            "children": []
        },
        {
            "key": "input_a",
            "id": "input-state",
            "role": "TextInput",
            "name": "First",
            "bounds": [10, 50, 120, 30],
            "clickable": true,
            "hit": true,
            "token": "t-a",
            "children": []
        },
        {
            "key": "input_b",
            "id": "input-state",
            "role": "TextInput",
            "name": "Second",
            "bounds": [10, 90, 120, 30],
            "clickable": true,
            "hit": true,
            "token": "t-b",
            "children": []
        }
    ]);
    let _server = spawn_mock_host_with_nodes(sock.clone(), nodes);

    let sock_s = sock.to_str().unwrap();
    let out_s = out_dir.to_str().unwrap();

    // doctor (text) warns on both source-location ID and duplicate interactive ID
    let doc = run_cli(&["doctor", "--socket", sock_s]);
    assert!(doc.status.success(), "stderr: {}", stderr_str(&doc));
    let doc_out = stdout_str(&doc);
    assert!(
        doc_out.contains("warning: 1 interactive control(s) lack a stable ID")
            && doc_out.contains("src/views/sidebar.rs:495:29"),
        "expected source-location ID warning in doctor, got:\n{doc_out}"
    );
    assert!(
        doc_out.contains("warning: 1 duplicate interactive ID(s) (#input-state (2x))"),
        "expected duplicate ID warning in doctor, got:\n{doc_out}"
    );

    // doctor (--json) includes both warnings
    let doc_json = run_cli(&["doctor", "--socket", sock_s, "--json"]);
    assert!(doc_json.status.success());
    let parsed: Value = serde_json::from_str(&stdout_str(&doc_json)).unwrap();
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 2, "expected 2 warnings, got: {parsed}");
    assert!(warnings[0]
        .as_str()
        .is_some_and(|w| w.contains("src/views/sidebar.rs:495:29")));
    assert!(warnings[1]
        .as_str()
        .is_some_and(|w| w.contains("#input-state (2x)")));

    // snapshot (text) emits hints for both to stderr
    let snap = run_cli(&["snapshot", "--socket", sock_s, "--out", out_s]);
    assert!(snap.status.success());
    let snap_stderr = stderr_str(&snap);
    assert!(
        snap_stderr.contains("hint: 1 interactive control(s) lack a stable ID")
            && snap_stderr.contains("src/views/sidebar.rs:495:29"),
        "expected source-location hint on snapshot stderr, got:\n{snap_stderr}"
    );
    assert!(
        snap_stderr.contains("hint: 1 duplicate interactive ID(s) (#input-state (2x))"),
        "expected duplicate ID hint on snapshot stderr, got:\n{snap_stderr}"
    );

    // wait-for --state gone suggests 'hidden'
    let wait_gone = run_cli(&[
        "wait-for",
        "--socket",
        sock_s,
        "--out",
        out_s,
        "--id",
        "input-state",
        "--state",
        "gone",
    ]);
    assert!(!wait_gone.status.success());
    let wait_err = stderr_str(&wait_gone);
    assert!(
        wait_err.contains("did you mean 'hidden'?")
            && wait_err.contains("visible, hidden, focused, enabled, disabled, or hit"),
        "expected wait-for suggestion, got:\n{wait_err}"
    );
}

#[test]
fn doctor_forwards_window_and_passes_strict_operation_decoding() {
    let dir = TempDir::new("gp-cli-doc-win");
    let sock = dir.endpoint("doc-win.sock");
    let seen_observe_params = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen_bg = Arc::clone(&seen_observe_params);

    let _server = UnixRpcServer::bind(ServerConfig::new(sock.clone()), move |params, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        match params.get("op").and_then(Value::as_str).unwrap_or("") {
            "list_windows" => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 1, "kind": "primary", "title": "Main", "focused": true, "active": true },
                        { "window": 2, "kind": "secondary", "title": "Inspector", "focused": false, "active": false }
                    ]
                })));
            }
            "observe" => {
                seen_bg.lock().unwrap().push(params.clone());
                let win_id = params.get("window").and_then(Value::as_u64).unwrap_or(1);
                respond(Ok(json!({
                    "ready": true,
                    "window": win_id,
                    "surface": win_id,
                    "frame": 1,
                    "layer": "primary",
                    "focus": "",
                    "state": { "window": win_id },
                    "nodes": [
                        {
                            "key": "win",
                            "id": "window-root",
                            "role": "Window",
                            "name": "Inspector",
                            "bounds": [0, 0, 800, 600],
                            "token": "t-win",
                            "children": ["dup1", "dup2", "anon"]
                        },
                        {
                            "key": "dup1",
                            "id": "dup-btn",
                            "role": "Button",
                            "name": "First",
                            "bounds": [10, 10, 80, 30],
                            "clickable": true,
                            "hit": true,
                            "token": "t-1",
                            "children": []
                        },
                        {
                            "key": "dup2",
                            "id": "dup-btn",
                            "role": "Button",
                            "name": "Second",
                            "bounds": [10, 50, 80, 30],
                            "clickable": true,
                            "hit": true,
                            "token": "t-2",
                            "children": []
                        },
                        {
                            "key": "anon",
                            "id": "",
                            "role": "Button",
                            "name": "Unnamed",
                            "bounds": [10, 90, 80, 30],
                            "clickable": true,
                            "hit": true,
                            "token": "t-3",
                            "children": []
                        }
                    ]
                })));
            }
            other => respond(Err(PilotError::bad_request(format!("unknown op: {other}")))),
        }
    })
    .expect("bind doctor window mock");

    let sock_s = sock.to_str().unwrap();
    let out = run_cli(&["doctor", "--socket", sock_s, "--window", "2", "--json"]);
    assert!(out.status.success(), "stderr: {}", stderr_str(&out));

    let parsed: Value = serde_json::from_str(&stdout_str(&out)).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["diagnostics_checked"], true);
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 2, "expected 2 warnings, got: {parsed}");
    assert!(warnings[0]
        .as_str()
        .is_some_and(|w| w.contains("lack a stable ID")));
    assert!(warnings[1]
        .as_str()
        .is_some_and(|w| w.contains("#dup-btn (2x)")));

    let observed = seen_observe_params.lock().unwrap();
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0]["window"], 2);
    assert_eq!(observed[0]["capture"], false);
    assert!(observed[0].get("settled").is_none());
}

#[test]
fn doctor_reports_observe_failure_explicitly_without_swallowing_errors() {
    let dir = TempDir::new("gp-cli-doc-err");
    let sock = dir.endpoint("doc-err.sock");

    let _server = UnixRpcServer::bind(ServerConfig::new(sock.clone()), move |params, respond| {
        if let Err(err) = common::validate_ui_operation(&params) {
            respond(Err(PilotError::bad_request(err)));
            return;
        }
        match params.get("op").and_then(Value::as_str).unwrap_or("") {
            "list_windows" => {
                respond(Ok(json!({
                    "windows": [
                        { "window": 100, "kind": "primary", "title": "Main", "focused": true, "active": true }
                    ]
                })));
            }
            "observe" => {
                respond(Err(PilotError::bad_request("observe rejected by host")));
            }
            other => respond(Err(PilotError::bad_request(format!("unknown op: {other}")))),
        }
    })
    .expect("bind doctor observe-failure mock");

    let sock_s = sock.to_str().unwrap();

    // JSON mode must report diagnostics_checked: false, observation_error, and a warning
    let json_out = run_cli(&["doctor", "--socket", sock_s, "--json"]);
    assert!(
        json_out.status.success(),
        "stderr: {}",
        stderr_str(&json_out)
    );
    let parsed: Value = serde_json::from_str(&stdout_str(&json_out)).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["window_count"], 1);
    assert_eq!(parsed["diagnostics_checked"], false);
    let obs_err = parsed["observation_error"]
        .as_str()
        .expect("observation_error string");
    assert!(
        obs_err.contains("observe rejected by host"),
        "unexpected observation_error: {obs_err}"
    );
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    assert!(
        warnings.iter().filter_map(Value::as_str).any(|w| w
            .contains("control diagnostics skipped (observe failed:")
            && w.contains("observe rejected by host")),
        "expected observe failure warning in JSON, got: {parsed}"
    );

    // Text mode must print an explicit warning line instead of pretending to pass
    let text_out = run_cli(&["doctor", "--socket", sock_s]);
    assert!(
        text_out.status.success(),
        "stderr: {}",
        stderr_str(&text_out)
    );
    let text = stdout_str(&text_out);
    assert!(
        text.contains("warning: control diagnostics skipped (observe failed:")
            && text.contains("observe rejected by host"),
        "expected observe failure warning in text output, got:\n{text}"
    );
}

#[test]
fn doctor_warns_on_empty_ui_tree() {
    let dir = TempDir::new("gp-cli-doc-empty");
    let sock = dir.endpoint("doc-empty.sock");
    let _server = spawn_mock_host_with_nodes(sock.clone(), json!([]));
    let sock_s = sock.to_str().unwrap();

    // JSON mode must report diagnostics_checked: true, node_count: 0, and a warning
    let json_out = run_cli(&["doctor", "--socket", sock_s, "--json"]);
    assert!(
        json_out.status.success(),
        "stderr: {}",
        stderr_str(&json_out)
    );
    let parsed: Value = serde_json::from_str(&stdout_str(&json_out)).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["window_count"], 1);
    assert_eq!(parsed["diagnostics_checked"], true);
    assert_eq!(parsed["node_count"], 0);
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    assert!(
        warnings
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("observe returned 0 nodes")),
        "expected empty UI tree warning in JSON, got: {parsed}"
    );

    // Text mode must print an explicit warning and hint
    let text_out = run_cli(&["doctor", "--socket", sock_s]);
    assert!(
        text_out.status.success(),
        "stderr: {}",
        stderr_str(&text_out)
    );
    let text = stdout_str(&text_out);
    assert!(
        text.contains("warning: observe returned 0 nodes (empty UI tree)"),
        "expected empty UI tree warning in text output, got:\n{text}"
    );
    assert!(
        text.contains("hint: check that the window has non-zero viewport size and has rendered accessibility nodes"),
        "expected empty UI tree hint in text output, got:\n{text}"
    );
}

#[test]
fn doctor_warns_on_root_only_ui_tree() {
    let dir = TempDir::new("gp-cli-doc-root-only");
    let sock = dir.endpoint("doc-root-only.sock");
    let _server = spawn_mock_host_with_nodes(
        sock.clone(),
        json!([{
            "key": "1",
            "id": "window",
            "role": "Window",
            "name": "Files",
            "bounds": [0, 0, 980, 621],
            "focused": true,
            "clickable": false,
            "hit": false,
            "token": "tok-win",
            "children": []
        }]),
    );
    let sock_s = sock.to_str().unwrap();

    let json_out = run_cli(&["doctor", "--socket", sock_s, "--json"]);
    assert!(
        json_out.status.success(),
        "stderr: {}",
        stderr_str(&json_out)
    );
    let parsed: Value = serde_json::from_str(&stdout_str(&json_out)).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["window_count"], 1);
    assert_eq!(parsed["diagnostics_checked"], true);
    assert_eq!(parsed["node_count"], 1);
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    assert!(
        warnings
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("only the root Window node")),
        "expected root-only warning in JSON, got: {parsed}"
    );

    let text_out = run_cli(&["doctor", "--socket", sock_s]);
    assert!(
        text_out.status.success(),
        "stderr: {}",
        stderr_str(&text_out)
    );
    let text = stdout_str(&text_out);
    assert!(
        text.contains("warning: observe returned only the root Window node (0 child controls)"),
        "expected root-only warning in text output, got:\n{text}"
    );
}

fn run_batch(sock: &std::path::Path, out_dir: &std::path::Path, lines: &[&str]) -> Output {
    let mut child = Command::new(BIN)
        .args([
            "--socket",
            sock.to_str().unwrap(),
            "--out",
            out_dir.to_str().unwrap(),
            "--batch",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gpui-pilot --batch");
    if let Some(mut stdin) = child.stdin.take() {
        let payload = if lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", lines.join("\n"))
        };
        stdin
            .write_all(payload.as_bytes())
            .expect("write batch stdin");
    }
    child.wait_with_output().expect("wait gpui-pilot --batch")
}

#[test]
fn cli_batch_reports_pass_and_failure_reasons_consistently() {
    let dir = TempDir::new("gp-batch-report");
    let sock = dir.endpoint("pilot.sock");
    let (_server, _state) = spawn_mock_host(sock.clone());

    // (a) expect passes
    let out_pass = dir.path().join("out-pass");
    let res_pass = run_batch(
        &sock,
        &out_pass,
        &[
            r#"{"op":"snapshot"}"#,
            r#"{"op":"expect","state":{"value":"initial"}}"#,
        ],
    );
    assert!(
        res_pass.status.success(),
        "expected batch pass, stdout: {}, stderr: {}",
        stdout_str(&res_pass),
        stderr_str(&res_pass)
    );
    let report_pass = fs::read_to_string(out_pass.join("report.md")).expect("read pass report.md");
    assert!(
        report_pass.contains("Result: PASSED"),
        "expected Result: PASSED in report.md, got:\n{report_pass}"
    );
    assert!(
        report_pass.contains("assertions passed 1/1, failed requests 0."),
        "expected 1/1 assertions in report.md, got:\n{report_pass}"
    );
    assert!(
        report_pass.contains("[window 100]"),
        "expected [window 100] annotation in report.md, got:\n{report_pass}"
    );

    // (b) expect fails -> report.md has failure reason & post_error screenshot timing
    let out_fail = dir.path().join("out-fail");
    let res_fail = run_batch(
        &sock,
        &out_fail,
        &[
            r#"{"op":"snapshot"}"#,
            r#"{"op":"expect","state":{"value":"wrong"}}"#,
        ],
    );
    assert!(!res_fail.status.success());
    let report_fail = fs::read_to_string(out_fail.join("report.md")).expect("read fail report.md");
    let steps_fail: Value =
        serde_json::from_str(&fs::read_to_string(out_fail.join("steps.json")).unwrap()).unwrap();
    assert!(
        report_fail.contains("Result: FAILED ("),
        "expected Result: FAILED in report.md, got:\n{report_fail}"
    );
    assert!(
        report_fail.contains("captured after failure on window 100"),
        "expected post_error screenshot caption in report.md, got:\n{report_fail}"
    );
    let step2 = &steps_fail.as_array().unwrap()[1];
    assert_eq!(step2["ok"], false);
    assert_eq!(step2["screenshot_timing"], "post_error");
    assert_eq!(step2["evidence_window"], 100);

    // (c) missing final assertion -> both report.md and steps.json record the error
    let out_missing = dir.path().join("out-missing");
    let res_missing = run_batch(&sock, &out_missing, &[r#"{"op":"snapshot"}"#]);
    assert!(!res_missing.status.success());
    let report_missing =
        fs::read_to_string(out_missing.join("report.md")).expect("read missing report.md");
    let steps_missing: Value =
        serde_json::from_str(&fs::read_to_string(out_missing.join("steps.json")).unwrap()).unwrap();
    assert!(
        report_missing
            .contains("Result: FAILED (Batch requires an assertion after the last input)"),
        "expected missing assertion Result: FAILED in report.md, got:\n{report_missing}"
    );
    assert!(
        report_missing.contains("failed requests 1."),
        "expected failed requests >= 1 in report.md, got:\n{report_missing}"
    );
    let batch_err_entry = steps_missing
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["op"] == "batch" && s["ok"] == false)
        .expect("expected batch error entry in steps.json");
    assert_eq!(
        batch_err_entry["error"],
        "Batch requires an assertion after the last input"
    );

    // (d) invalid JSONL line -> both report.md and steps.json record parse failure
    let out_parse = dir.path().join("out-parse");
    let res_parse = run_batch(
        &sock,
        &out_parse,
        &[r#"{"op":"snapshot"}"#, "{not valid json"],
    );
    assert!(!res_parse.status.success());
    let report_parse =
        fs::read_to_string(out_parse.join("report.md")).expect("read parse report.md");
    let steps_parse: Value =
        serde_json::from_str(&fs::read_to_string(out_parse.join("steps.json")).unwrap()).unwrap();
    assert!(
        report_parse.contains("Result: FAILED ("),
        "expected Result: FAILED in report.md, got:\n{report_parse}"
    );
    assert!(
        report_parse.contains("failed requests 1."),
        "expected failed requests >= 1 in report.md, got:\n{report_parse}"
    );
    let parse_err_entry = steps_parse
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["op"] == "batch" && s["ok"] == false)
        .expect("expected batch parse error entry in steps.json");
    assert_eq!(parse_err_entry["code"], "bad_request");
    assert!(parse_err_entry["error"]
        .as_str()
        .is_some_and(|e| !e.is_empty()));
}

struct ShellClient {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl ShellClient {
    fn spawn(sock: &std::path::Path, out_dir: &std::path::Path) -> Self {
        let mut child = Command::new(BIN)
            .args([
                "--socket",
                sock.to_str().unwrap(),
                "--out",
                out_dir.to_str().unwrap(),
                "shell",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn gpui-pilot shell");
        let stdin = child.stdin.take().expect("shell stdin");
        let stdout = BufReader::new(child.stdout.take().expect("shell stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, cmd: Value) -> Value {
        let line = serde_json::to_string(&cmd).expect("serialize command");
        writeln!(self.stdin, "{line}").expect("write shell stdin");
        self.stdin.flush().expect("flush shell stdin");
        let mut reply = String::new();
        let n = self
            .stdout
            .read_line(&mut reply)
            .expect("read shell stdout");
        assert!(n > 0, "shell exited unexpectedly before replying to {cmd}");
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("invalid JSON reply {reply:?}: {e}"))
    }

    fn quit(mut self) {
        let _ = writeln!(self.stdin, r#"{{"op":"quit"}}"#);
        let _ = self.stdin.flush();
        drop(self.stdin);
        let out = self.child.wait_with_output().expect("wait shell");
        assert!(
            out.status.success(),
            "shell failed: stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn ref_for_id(snap: &Value, id: &str) -> String {
    snap["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .find(|n| n.get("id").and_then(Value::as_str) == Some(id))
        .and_then(|n| n.get("ref").and_then(Value::as_str))
        .unwrap_or_else(|| panic!("missing ref for id={id} in {snap}"))
        .to_owned()
}

#[test]
fn cli_shell_report_distinguishes_recovered_incomplete_and_failed_stale_ref() {
    let dir = TempDir::new("gp-shell-stale-report");
    let sock = dir.endpoint("pilot.sock");
    let (_server, state) = spawn_mock_host(sock.clone());
    state.lock().unwrap().enforce_guard = true;

    // 1. Refuse (stale_ref) -> re-observe -> click with expect succeeds -> PASSED (recovered)
    let out_recovered = dir.path().join("out-recovered");
    let mut sh = ShellClient::spawn(&sock, &out_recovered);
    let snap1 = sh.send(json!({ "op": "snapshot" }));
    assert_eq!(snap1["ok"], true);
    let stale_ref = ref_for_id(&snap1, "name-input");
    state.lock().unwrap().value = "changed".to_owned();
    let rejected = sh.send(json!({ "op": "click", "target": stale_ref }));
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "stale_ref");
    assert_eq!(rejected["outcome"], "rejected");
    let snap2 = sh.send(json!({ "op": "snapshot" }));
    assert_eq!(snap2["ok"], true);
    let recovered = sh.send(json!({
        "op": "click",
        "target": { "id": "save" },
        "expect": { "state": { "value": "changed" } },
    }));
    assert_eq!(recovered["ok"], true, "recovered click failed: {recovered}");
    sh.quit();

    let report_recovered =
        fs::read_to_string(out_recovered.join("report.md")).expect("read recovered report.md");
    assert!(
        report_recovered.contains("Result: PASSED (1 stale action(s) refused and recovered)"),
        "unexpected report:\n{report_recovered}"
    );
    assert!(
        report_recovered.contains(
            "Dispatched 1 actions, refused 1 stale action(s), assertions passed 1/1, failed requests 0."
        ),
        "unexpected summary:\n{report_recovered}"
    );
    assert!(
        report_recovered.contains("captured after refused action (stale_ref) on window"),
        "expected refused stale_ref screenshot caption in report.md, got:\n{report_recovered}"
    );
    assert!(
        !report_recovered.contains("captured after failure"),
        "stale_ref refused screenshot should not be labeled as failure:\n{report_recovered}"
    );
    let steps_recovered: Value =
        serde_json::from_str(&fs::read_to_string(out_recovered.join("steps.json")).unwrap())
            .unwrap();
    let step2 = &steps_recovered.as_array().unwrap()[1];
    assert_eq!(step2["ok"], false);
    assert_eq!(step2["code"], "stale_ref");
    assert_eq!(step2["outcome"], "rejected");
    assert_eq!(step2["screenshot_timing"], "post_error");

    // 2. Refuse then exit without verified retry -> INCOMPLETE
    let out_incomplete = dir.path().join("out-incomplete");
    state.lock().unwrap().value = "initial".to_owned();
    let mut sh = ShellClient::spawn(&sock, &out_incomplete);
    let snap = sh.send(json!({ "op": "snapshot" }));
    let stale_ref = ref_for_id(&snap, "name-input");
    state.lock().unwrap().value = "mutated".to_owned();
    let rejected = sh.send(json!({ "op": "click", "target": stale_ref }));
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "stale_ref");
    sh.quit();

    let report_incomplete =
        fs::read_to_string(out_incomplete.join("report.md")).expect("read incomplete report.md");
    assert!(
        report_incomplete.contains("Result: INCOMPLETE (stale action refused; no verified retry)"),
        "unexpected report:\n{report_incomplete}"
    );
    assert!(
        report_incomplete.contains(
            "Dispatched 0 actions, refused 1 stale action(s), assertions passed 0/0, failed requests 0."
        ),
        "unexpected summary:\n{report_incomplete}"
    );

    // 3. Refuse then assertion fails -> FAILED (without counting the stale refusal as failed request)
    let out_failed = dir.path().join("out-failed");
    state.lock().unwrap().value = "initial".to_owned();
    let mut sh = ShellClient::spawn(&sock, &out_failed);
    let snap = sh.send(json!({ "op": "snapshot" }));
    let stale_ref = ref_for_id(&snap, "name-input");
    state.lock().unwrap().value = "mutated".to_owned();
    let rejected = sh.send(json!({ "op": "click", "target": stale_ref }));
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "stale_ref");
    let bad_expect = sh.send(json!({ "op": "expect", "state": { "value": "wrong" } }));
    assert_eq!(bad_expect["ok"], false);
    sh.quit();

    let report_failed =
        fs::read_to_string(out_failed.join("report.md")).expect("read failed report.md");
    let result_line = report_failed
        .lines()
        .find(|l| l.starts_with("Result: "))
        .expect("Result line");
    assert!(
        result_line.starts_with("Result: FAILED ("),
        "unexpected Result line:\n{report_failed}"
    );
    assert!(
        !result_line.contains("Window, focus or control changed"),
        "stale refusal should not appear in FAILED reason:\n{result_line}"
    );
    assert!(
        report_failed.contains(
            "Dispatched 0 actions, refused 1 stale action(s), assertions passed 0/1, failed requests 1."
        ),
        "unexpected summary:\n{report_failed}"
    );
}

#[test]
fn cli_batch_stale_ref_reports_failed() {
    let dir = TempDir::new("gp-batch-stale-report");
    let sock = dir.endpoint("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, state) = spawn_mock_host(sock.clone());
    state.lock().unwrap().enforce_guard = true;

    let mut child = Command::new(BIN)
        .args([
            "--socket",
            sock.to_str().unwrap(),
            "--out",
            out_dir.to_str().unwrap(),
            "--batch",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gpui-pilot --batch");
    let mut stdin = child.stdin.take().expect("batch stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("batch stdout"));

    let mut send = |cmd: Value| -> Value {
        let line = serde_json::to_string(&cmd).expect("serialize batch command");
        writeln!(stdin, "{line}").expect("write batch stdin");
        stdin.flush().expect("flush batch stdin");
        let mut reply = String::new();
        let n = stdout.read_line(&mut reply).expect("read batch stdout");
        assert!(n > 0, "batch exited unexpectedly before replying to {cmd}");
        serde_json::from_str(&reply).unwrap_or_else(|e| panic!("invalid JSON reply {reply:?}: {e}"))
    };

    let snap = send(json!({ "op": "snapshot" }));
    assert_eq!(snap["ok"], true);
    let stale_ref = ref_for_id(&snap, "name-input");
    state.lock().unwrap().value = "changed".to_owned();

    let rejected = send(json!({ "op": "click", "target": stale_ref }));
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["code"], "stale_ref");
    assert_eq!(rejected["outcome"], "rejected");
    drop(stdin);

    let output = child.wait_with_output().expect("wait gpui-pilot --batch");
    assert!(
        !output.status.success(),
        "expected --batch to exit non-zero on stale_ref"
    );

    let report = fs::read_to_string(out_dir.join("report.md")).expect("read batch report.md");
    assert!(
        report.contains("Result: FAILED (stale_ref: Window, focus or control changed"),
        "expected Result: FAILED with stale_ref reason in report.md, got:\n{report}"
    );
    assert!(
        report.contains("failed requests 1."),
        "expected failed requests 1. in report.md, got:\n{report}"
    );

    let steps: Value =
        serde_json::from_str(&fs::read_to_string(out_dir.join("steps.json")).unwrap()).unwrap();
    let step2 = &steps.as_array().unwrap()[1];
    assert_eq!(step2["ok"], false);
    assert_eq!(step2["code"], "stale_ref");
    assert_eq!(step2["outcome"], "rejected");
}

#[test]
fn cli_screenshot_auto_increments_across_separate_invocations() {
    let dir = TempDir::new("gp-cli-shots-inc");
    let sock = dir.endpoint("pilot.sock");
    let out_dir = dir.path().join("out");
    let (_server, _state) = spawn_mock_host(sock.clone());

    let sock_s = sock.to_str().unwrap();
    let out_s = out_dir.to_str().unwrap();

    let shot1 = run_cli(&["screenshot", "--socket", sock_s, "--out", out_s, "--json"]);
    assert!(shot1.status.success(), "stderr: {}", stderr_str(&shot1));
    let parsed1: Value = serde_json::from_str(&stdout_str(&shot1)).expect("valid json shot1");
    assert_eq!(parsed1["screenshot"], "001.png");

    let shot2 = run_cli(&["screenshot", "--socket", sock_s, "--out", out_s, "--json"]);
    assert!(shot2.status.success(), "stderr: {}", stderr_str(&shot2));
    let parsed2: Value = serde_json::from_str(&stdout_str(&shot2)).expect("valid json shot2");
    assert_eq!(parsed2["screenshot"], "002.png");

    assert!(out_dir.join("001.png").exists(), "expected 001.png on disk");
    assert!(out_dir.join("002.png").exists(), "expected 002.png on disk");
}
