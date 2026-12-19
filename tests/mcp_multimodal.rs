mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use gpui_pilot::client::LazySession;
use gpui_pilot::mcp::{
    format_compact_snapshot, handle_message_lazy, handle_message_with, tool_definitions,
};
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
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

fn tiny_png_bytes() -> Vec<u8> {
    let img = RgbaImage::from_pixel(2, 2, Rgba([12, 160, 220, 255]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .expect("encode png");
    cursor.into_inner()
}

fn realistic_25_node_frame() -> Value {
    let nodes = vec![
        json!({
            "key": "1", "id": "window", "role": "Window", "name": "Preferences",
            "bounds": [0.0, 0.0, 1024.0, 720.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok01", "children": ["2", "3", "4", "24"]
        }),
        json!({
            "key": "2", "id": "toolbar", "role": "Toolbar", "name": "Top Toolbar",
            "bounds": [0.0, 0.0, 1024.0, 44.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok02", "children": ["5", "6", "7"]
        }),
        json!({
            "key": "3", "id": "sidebar", "role": "Group", "name": "Navigation",
            "bounds": [0.0, 44.0, 220.0, 636.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok03", "children": ["8", "9", "10", "11", "12"]
        }),
        json!({
            "key": "4", "id": "content", "role": "Group", "name": "Account Form",
            "bounds": [220.0, 44.0, 804.0, 636.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok04", "children": ["13", "14", "15", "16", "17", "18", "19", "20", "21", "22", "23"]
        }),
        json!({
            "key": "5", "id": "search", "role": "SearchInput", "name": "Search settings",
            "value": "proxy", "bounds": [16.0, 8.0, 260.0, 28.0], "focused": true, "clickable": true, "hit": true,
            "token": "tok05", "children": []
        }),
        json!({
            "key": "6", "id": "refresh", "role": "Button", "name": "Refresh",
            "bounds": [860.0, 8.0, 72.0, 28.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok06", "children": []
        }),
        json!({
            "key": "7", "id": "help", "role": "Button", "name": "Help",
            "bounds": [940.0, 8.0, 68.0, 28.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok07", "children": []
        }),
        json!({
            "key": "8", "id": "item", "role": "Tab", "name": "General",
            "bounds": [12.0, 56.0, 196.0, 32.0], "focused": false, "selected": true, "clickable": true, "hit": true,
            "token": "tok08", "children": []
        }),
        json!({
            "key": "9", "id": "item", "role": "Tab", "name": "Appearance",
            "bounds": [12.0, 92.0, 196.0, 32.0], "focused": false, "selected": false, "clickable": true, "hit": true,
            "token": "tok09", "children": []
        }),
        json!({
            "key": "10", "id": "item", "role": "Tab", "name": "Shortcuts",
            "bounds": [12.0, 128.0, 196.0, 32.0], "focused": false, "selected": false, "clickable": true, "hit": true,
            "token": "tok10", "children": []
        }),
        json!({
            "key": "11", "id": "advanced", "role": "TreeItem", "name": "Advanced",
            "bounds": [12.0, 172.0, 196.0, 28.0], "focused": false, "expanded": true, "clickable": true, "hit": true,
            "token": "tok11", "children": []
        }),
        json!({
            "key": "12", "id": "experimental", "role": "TreeItem", "name": "Experimental",
            "bounds": [12.0, 204.0, 196.0, 28.0], "focused": false, "expanded": false, "clickable": true, "hit": true,
            "token": "tok12", "children": []
        }),
        json!({
            "key": "13", "id": "username-label", "role": "Label", "name": "Username",
            "bounds": [244.0, 68.0, 140.0, 24.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok13", "children": []
        }),
        json!({
            "key": "14", "id": "username", "role": "TextInput", "name": "Username",
            "value": "alice", "bounds": [392.0, 64.0, 320.0, 32.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok14", "children": []
        }),
        json!({
            "key": "15", "id": "email", "role": "TextInput", "name": "Backup Email",
            "value": "", "bounds": [392.0, 108.0, 320.0, 32.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok15", "children": []
        }),
        json!({
            "key": "16", "id": "bio", "role": "MultilineTextInput", "name": "Bio",
            "value": "line 1\nline 2", "bounds": [392.0, 152.0, 420.0, 96.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok16", "children": []
        }),
        json!({
            "key": "17", "id": "dark-mode", "role": "Switch", "name": "Dark Mode",
            "toggled": "True", "bounds": [392.0, 268.0, 56.0, 28.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok17", "children": []
        }),
        json!({
            "key": "18", "id": "telemetry", "role": "CheckBox", "name": "Share Diagnostics",
            "toggled": "False", "bounds": [392.0, 308.0, 220.0, 24.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok18", "children": []
        }),
        json!({
            "key": "19", "id": "notifications", "role": "CheckBox", "name": "Notifications",
            "toggled": "Indeterminate", "bounds": [392.0, 344.0, 220.0, 24.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok19", "children": []
        }),
        json!({
            "key": "20", "id": "save-occluded", "role": "Button", "name": "Save Changes",
            "bounds": [392.0, 400.0, 140.0, 34.0], "focused": false, "clickable": true, "hit": false,
            "token": "tok20", "children": []
        }),
        json!({
            "key": "21", "id": "delete", "role": "Button", "name": "Delete Profile",
            "bounds": [548.0, 400.0, 140.0, 34.0], "focused": false, "disabled": true, "clickable": false, "hit": true,
            "token": "tok21", "children": []
        }),
        json!({
            "key": "22", "id": "cancel", "role": "Button", "name": "Cancel",
            "bounds": [704.0, 400.0, 108.0, 34.0], "focused": false, "clickable": true, "hit": true,
            "token": "tok22", "children": []
        }),
        json!({
            "key": "23", "id": "hint", "role": "Label", "name": "Changes apply immediately",
            "bounds": [392.0, 448.0, 320.0, 20.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok23", "children": []
        }),
        json!({
            "key": "24", "id": "statusbar", "role": "Group", "name": "Status Bar",
            "bounds": [0.0, 680.0, 1024.0, 40.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok24", "children": ["25"]
        }),
        json!({
            "key": "25", "id": "status-text", "role": "Label", "name": "Connected",
            "bounds": [16.0, 690.0, 240.0, 20.0], "focused": false, "clickable": false, "hit": true,
            "token": "tok25", "children": []
        }),
    ];
    assert_eq!(nodes.len(), 25);
    json!({
        "ready": true,
        "window": 7,
        "surface": 1,
        "frame": 42,
        "layer": "primary",
        "focus": "search",
        "state": { "route": "settings", "dirty": true },
        "nodes": nodes
    })
}

fn spawn_mock_server(socket: PathBuf, png_b64: String, frame: Value) -> thread::JoinHandle<()> {
    let listener = UnixListener::bind(&socket).expect("bind unix socket");
    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept client");
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut writer = stream;
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).expect("read request");
            if n == 0 {
                break;
            }
            let req: Value = serde_json::from_str(line.trim()).expect("parse request");
            let id = req["id"].clone();
            let method = req["method"].as_str().unwrap_or("");
            let reply = if method == "hello" {
                json!({ "id": id, "result": { "protocol": 1 } })
            } else if method == "dev_verify_ui" {
                if let Err(err) = common::validate_ui_operation(&req["params"]) {
                    json!({ "id": id, "error": { "code": "bad_request", "message": err } })
                } else {
                    let mut result = frame.clone();
                    if req["params"]["capture"].as_bool() == Some(true) {
                        result["png"] = Value::String(png_b64.clone());
                    }
                    json!({ "id": id, "result": result })
                }
            } else {
                panic!("unexpected method: {method}");
            };
            writeln!(writer, "{reply}").expect("write reply");
            writer.flush().expect("flush reply");
        }
    })
}

#[test]
fn ui_screenshot_returns_text_and_native_png_image_block() {
    let dir = TempDir::new("gp-mcp-shot");
    let socket = dir.path().join("pilot.sock");
    let out_dir = dir.path().join("out");
    let png_bytes = tiny_png_bytes();
    let png_b64 = STANDARD.encode(&png_bytes);
    let server = spawn_mock_server(socket.clone(), png_b64, realistic_25_node_frame());

    let mut lazy = LazySession::new(socket, "dev_verify_ui", out_dir.clone());
    let resp = handle_message_lazy(
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "ui_screenshot", "arguments": {} }
        }),
        &mut lazy,
    )
    .expect("rpc response");

    assert_eq!(resp["result"]["isError"], false);
    let content = resp["result"]["content"].as_array().expect("content array");
    assert_eq!(content.len(), 2, "expected text + image content blocks");

    assert_eq!(content[0]["type"], "text");
    let text_json: Value =
        serde_json::from_str(content[0]["text"].as_str().expect("text string")).expect("json text");
    assert_eq!(text_json["ok"], true);
    let shot_name = text_json["screenshot"].as_str().expect("screenshot name");
    let shot_path = text_json["screenshot_path"]
        .as_str()
        .expect("screenshot_path populated");
    let expected_path = out_dir.join(shot_name);
    assert_eq!(shot_path, expected_path.display().to_string());
    assert!(expected_path.exists(), "screenshot file must exist on disk");

    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    let b64 = content[1]["data"].as_str().expect("base64 image data");
    let decoded = STANDARD.decode(b64.as_bytes()).expect("valid base64");
    assert!(
        decoded.starts_with(b"\x89PNG\r\n\x1a\n"),
        "decoded image must have valid PNG header"
    );
    assert_eq!(decoded, png_bytes);

    drop(lazy);
    server.join().expect("server thread");
}

#[test]
fn ui_snapshot_compact_preserves_all_state_and_shrinks_size() {
    let tools = tool_definitions();
    let snap_tool = tools
        .iter()
        .find(|t| t["name"] == "ui_snapshot")
        .expect("ui_snapshot tool");
    assert_eq!(
        snap_tool["inputSchema"]["properties"]["format"]["enum"],
        json!(["compact", "json"])
    );

    let dir = TempDir::new("gp-mcp-compact");
    let socket = dir.path().join("pilot.sock");
    let out_dir = dir.path().join("out");
    let png_b64 = STANDARD.encode(tiny_png_bytes());
    let server = spawn_mock_server(socket.clone(), png_b64, realistic_25_node_frame());

    let mut lazy = LazySession::new(socket, "dev_verify_ui", out_dir);

    let json_resp = handle_message_lazy(
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "ui_snapshot", "arguments": { "format": "json" } }
        }),
        &mut lazy,
    )
    .expect("json snapshot response");
    assert_eq!(json_resp["result"]["isError"], false);
    let json_text = json_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("json text");
    let parsed_json: Value = serde_json::from_str(json_text).expect("valid snapshot json");
    let nodes = parsed_json["nodes"].as_array().expect("nodes array");
    assert_eq!(nodes.len(), 25);

    let compact_resp = handle_message_lazy(
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "ui_snapshot", "arguments": { "format": "compact" } }
        }),
        &mut lazy,
    )
    .expect("compact snapshot response");
    assert_eq!(compact_resp["result"]["isError"], false);
    let compact_text = compact_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("compact text");

    // Header fidelity.
    let first_line = compact_text.lines().next().expect("header line");
    assert!(first_line.contains("window=7"), "header: {first_line}");
    assert!(first_line.contains("layer=primary"), "header: {first_line}");
    assert!(first_line.contains("focus=search"), "header: {first_line}");
    assert!(first_line.contains("rev="), "header: {first_line}");
    assert!(
        first_line.contains("state=") && first_line.contains("\"route\":\"settings\""),
        "header: {first_line}"
    );

    // Zero control/state loss across all 25 nodes.
    let compact_lines: Vec<&str> = compact_text.lines().collect();
    assert_eq!(
        compact_lines.len(),
        26,
        "expected 1 header + 25 node lines, got:\n{compact_text}"
    );
    assert!(compact_text.contains("  ["), "expected indented child lines");
    assert_eq!(
        compact_text.matches("Tab#item").count(),
        3,
        "duplicate ids must all be preserved"
    );

    for node in nodes {
        let role = node["role"].as_str().expect("role");
        let id = node["id"].as_str().expect("id");
        let label = format!("{role}#{id}");
        assert!(
            compact_text.contains(&label),
            "missing {label} in compact output:\n{compact_text}"
        );
        if let Some(name) = node.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            let quoted = format!("{name:?}");
            assert!(
                compact_text.contains(&quoted),
                "missing name {quoted} in compact output:\n{compact_text}"
            );
        }
        if let Some(val) = node.get("value").and_then(Value::as_str) {
            let expected = format!("val={val:?}");
            assert!(
                compact_text.contains(&expected),
                "missing value {expected} in compact output:\n{compact_text}"
            );
        }
        if node.get("hit").and_then(Value::as_bool) == Some(false) {
            assert!(
                compact_text.contains("hit=false"),
                "missing hit=false for occluded control:\n{compact_text}"
            );
        }
        if let Some(toggled) = node.get("toggled").and_then(Value::as_str) {
            let expected = format!("toggled={toggled}");
            assert!(
                compact_text.contains(&expected),
                "missing {expected} in compact output:\n{compact_text}"
            );
        }
    }

    // Specific critical state tokens.
    for token in [
        "focused",
        "selected",
        "disabled",
        "expanded",
        "expanded=false",
        "toggled=True",
        "toggled=False",
        "toggled=Indeterminate",
        "clickable",
        "hit=false",
        "val=\"proxy\"",
        "val=\"alice\"",
        "val=\"\"",
        "val=\"line 1\\nline 2\"",
    ] {
        assert!(
            compact_text.contains(token),
            "missing state token {token} in compact output:\n{compact_text}"
        );
    }

    eprintln!(
        "compact vs json benchmark: compact={} bytes, json={} bytes ({:.1}% of json, {:.1}% reduction)",
        compact_text.len(),
        json_text.len(),
        (compact_text.len() as f64 / json_text.len() as f64) * 100.0,
        (1.0 - compact_text.len() as f64 / json_text.len() as f64) * 100.0,
    );
    assert!(
        compact_text.len() < json_text.len() * 60 / 100,
        "compact ({} bytes) must be < 60% of json ({} bytes)",
        compact_text.len(),
        json_text.len()
    );

    drop(lazy);
    server.join().expect("server thread");
}

#[test]
fn ui_snapshot_rejects_invalid_format() {
    for bad in [json!("xml"), json!(""), json!(123), json!(null), json!(true)] {
        let resp = handle_message_with(
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": { "name": "ui_snapshot", "arguments": { "format": bad } }
            }),
            |_| unreachable!("invalid format must be rejected before executing command"),
        )
        .expect("rpc response");
        assert_eq!(resp["result"]["isError"], true);
        let text = resp["result"]["content"][0]["text"].as_str().expect("text");
        let parsed: Value = serde_json::from_str(text).expect("error json");
        assert_eq!(parsed["ok"], false);
    }
}

#[test]
fn format_compact_snapshot_handles_changed_cycles_and_orphans() {
    let val = json!({
        "window": 1,
        "layer": "modal",
        "focus": "btn",
        "revision": 9,
        "changed": true,
        "nodes": [
            { "ref": "a", "role": "Group", "id": "cyc-a", "children": ["b"] },
            { "ref": "b", "role": "Button", "id": "cyc-b", "clickable": true, "hit": false, "children": ["a"] },
            { "ref": "c", "role": "Label", "id": "orphan", "name": "Floating", "children": ["missing"] }
        ]
    });
    let text = format_compact_snapshot(&val);
    assert!(text.lines().next().unwrap().contains("changed=true"));
    assert!(text.contains("[a] Group#cyc-a"));
    assert!(text.contains("[b] Button#cyc-b [clickable, hit=false]"));
    assert!(text.contains("[c] Label#orphan \"Floating\""));
}
