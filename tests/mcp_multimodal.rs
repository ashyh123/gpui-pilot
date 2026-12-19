mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::TempDir;
use gpui_pilot::client::LazySession;
use gpui_pilot::mcp::{
    format_compact_snapshot, handle_message_lazy, handle_message_with, tool_definitions,
};
use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;

fn tiny_png_bytes() -> Vec<u8> {
    let img = RgbaImage::from_pixel(2, 2, Rgba([12, 160, 220, 255]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .expect("encode png");
    cursor.into_inner()
}

fn mk_node(
    key: &str,
    id: &str,
    role: &str,
    name: &str,
    bounds: [f64; 4],
    clickable: bool,
    children: &[&str],
) -> Value {
    let tok = format!("tok{:0>2}", key);
    json!({
        "key": key,
        "id": id,
        "role": role,
        "name": name,
        "bounds": bounds,
        "focused": false,
        "clickable": clickable,
        "hit": true,
        "token": tok,
        "children": children,
    })
}

fn with_field(mut node: Value, field: &str, value: Value) -> Value {
    node[field] = value;
    node
}

fn realistic_25_node_frame() -> Value {
    let nodes = vec![
        mk_node(
            "1",
            "window",
            "Window",
            "Preferences",
            [0.0, 0.0, 1024.0, 720.0],
            false,
            &["2", "3", "4", "24"],
        ),
        mk_node(
            "2",
            "toolbar",
            "Toolbar",
            "Top Toolbar",
            [0.0, 0.0, 1024.0, 44.0],
            false,
            &["5", "6", "7"],
        ),
        mk_node(
            "3",
            "sidebar",
            "Group",
            "Navigation",
            [0.0, 44.0, 220.0, 636.0],
            false,
            &["8", "9", "10", "11", "12"],
        ),
        mk_node(
            "4",
            "content",
            "Group",
            "Account Form",
            [220.0, 44.0, 804.0, 636.0],
            false,
            &[
                "13", "14", "15", "16", "17", "18", "19", "20", "21", "22", "23",
            ],
        ),
        with_field(
            with_field(
                mk_node(
                    "5",
                    "search",
                    "SearchInput",
                    "Search settings",
                    [16.0, 8.0, 260.0, 28.0],
                    true,
                    &[],
                ),
                "value",
                json!("proxy"),
            ),
            "focused",
            json!(true),
        ),
        mk_node(
            "6",
            "refresh",
            "Button",
            "Refresh",
            [860.0, 8.0, 72.0, 28.0],
            true,
            &[],
        ),
        mk_node(
            "7",
            "help",
            "Button",
            "Help",
            [940.0, 8.0, 68.0, 28.0],
            true,
            &[],
        ),
        with_field(
            mk_node(
                "8",
                "item",
                "Tab",
                "General",
                [12.0, 56.0, 196.0, 32.0],
                true,
                &[],
            ),
            "selected",
            json!(true),
        ),
        with_field(
            mk_node(
                "9",
                "item",
                "Tab",
                "Appearance",
                [12.0, 92.0, 196.0, 32.0],
                true,
                &[],
            ),
            "selected",
            json!(false),
        ),
        with_field(
            mk_node(
                "10",
                "item",
                "Tab",
                "Shortcuts",
                [12.0, 128.0, 196.0, 32.0],
                true,
                &[],
            ),
            "selected",
            json!(false),
        ),
        with_field(
            mk_node(
                "11",
                "advanced",
                "TreeItem",
                "Advanced",
                [12.0, 172.0, 196.0, 28.0],
                true,
                &[],
            ),
            "expanded",
            json!(true),
        ),
        with_field(
            mk_node(
                "12",
                "experimental",
                "TreeItem",
                "Experimental",
                [12.0, 204.0, 196.0, 28.0],
                true,
                &[],
            ),
            "expanded",
            json!(false),
        ),
        mk_node(
            "13",
            "username-label",
            "Label",
            "Username",
            [244.0, 68.0, 140.0, 24.0],
            false,
            &[],
        ),
        with_field(
            mk_node(
                "14",
                "username",
                "TextInput",
                "Username",
                [392.0, 64.0, 320.0, 32.0],
                true,
                &[],
            ),
            "value",
            json!("alice"),
        ),
        with_field(
            mk_node(
                "15",
                "email",
                "TextInput",
                "Backup Email",
                [392.0, 108.0, 320.0, 32.0],
                true,
                &[],
            ),
            "value",
            json!(""),
        ),
        with_field(
            mk_node(
                "16",
                "bio",
                "MultilineTextInput",
                "Bio",
                [392.0, 152.0, 420.0, 96.0],
                true,
                &[],
            ),
            "value",
            json!("line 1\nline 2"),
        ),
        with_field(
            mk_node(
                "17",
                "dark-mode",
                "Switch",
                "Dark Mode",
                [392.0, 268.0, 56.0, 28.0],
                true,
                &[],
            ),
            "toggled",
            json!("True"),
        ),
        with_field(
            mk_node(
                "18",
                "telemetry",
                "CheckBox",
                "Share Diagnostics",
                [392.0, 308.0, 220.0, 24.0],
                true,
                &[],
            ),
            "toggled",
            json!("False"),
        ),
        with_field(
            mk_node(
                "19",
                "notifications",
                "CheckBox",
                "Notifications",
                [392.0, 344.0, 220.0, 24.0],
                true,
                &[],
            ),
            "toggled",
            json!("Indeterminate"),
        ),
        with_field(
            mk_node(
                "20",
                "save-occluded",
                "Button",
                "Save Changes",
                [392.0, 400.0, 140.0, 34.0],
                true,
                &[],
            ),
            "hit",
            json!(false),
        ),
        with_field(
            mk_node(
                "21",
                "delete",
                "Button",
                "Delete Profile",
                [548.0, 400.0, 140.0, 34.0],
                false,
                &[],
            ),
            "disabled",
            json!(true),
        ),
        mk_node(
            "22",
            "cancel",
            "Button",
            "Cancel",
            [704.0, 400.0, 108.0, 34.0],
            true,
            &[],
        ),
        mk_node(
            "23",
            "hint",
            "Label",
            "Changes apply immediately",
            [392.0, 448.0, 320.0, 20.0],
            false,
            &[],
        ),
        mk_node(
            "24",
            "statusbar",
            "Group",
            "Status Bar",
            [0.0, 680.0, 1024.0, 40.0],
            false,
            &["25"],
        ),
        mk_node(
            "25",
            "status-text",
            "Label",
            "Connected",
            [16.0, 690.0, 240.0, 20.0],
            false,
            &[],
        ),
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
    assert!(
        compact_text.contains("  ["),
        "expected indented child lines"
    );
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
        if let Some(name) = node
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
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
    for bad in [
        json!("xml"),
        json!(""),
        json!(123),
        json!(null),
        json!(true),
    ] {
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
