//! Stdio MCP JSON-RPC 2.0 protocol framing and tool definitions for `gpui-pilot --mcp`.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};

#[cfg(any(unix, windows))]
use crate::client::{LazySession, Session};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn tool_definitions() -> Vec<Value> {
    let expectation = json!({
        "type": "object", "additionalProperties": false, "minProperties": 1,
        "properties": {
            "state": { "type": "object", "minProperties": 1 },
            "layer": { "type": "string" }, "focus": { "type": "string" },
            "target": { "type": "object", "minProperties": 1 },
            "count": { "type": "integer", "minimum": 0 },
            "timeout": { "type": "number", "exclusiveMinimum": 0, "maximum": 60 }
        }
    });
    let mut tools = vec![
        json!({
            "name": "ui_windows",
            "description": "List open inspectable application windows front-to-back.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "ui_select_window",
            "description": "Select a target window id for subsequent UI observations and actions, or pass null to follow the frontmost default window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "window": { "type": ["integer", "null"], "description": "Window id from ui_windows, or null for default" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_snapshot",
            "description": "Observe the UI tree. Pass the latest revision as since to wait for a change. Check changed and reuse the new revision.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "since": {"type": "integer", "minimum": 1},
                    "timeout": {"type":"number", "exclusiveMinimum": 0, "maximum": 60},
                    "format": {
                        "type": "string",
                        "enum": ["compact", "json"],
                        "description": "Output format: 'json' (default) or 'compact' high-signal tree preserving value, hit, clickable, toggled, focused, disabled, expanded."
                    }
                }
            }
        }),
        json!({
            "name": "ui_screenshot",
            "description": "Settle layout, capture a composited PNG screenshot, and return the current UI tree.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "ui_find",
            "description": "Find UI nodes matching a snapshot ref or semantic selector.",
            "inputSchema": {
                "type": "object",
                "properties": { "target": { "description": "Snapshot ref string or selector object" } },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_click",
            "description": "Click a single target control via GPUI pointer dispatch.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "right": { "type": "boolean" },
                    "double": { "type": "boolean" }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_hover",
            "description": "Hover over a single target control.",
            "inputSchema": {
                "type": "object",
                "properties": { "target": {} },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_drag",
            "description": "Drag from a single target control by logical pixel delta (dx, dy).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "dx": { "type": "number" },
                    "dy": { "type": "number" }
                },
                "required": ["target", "dx", "dy"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_scroll",
            "description": "Scroll at a single target control by logical pixel delta (dx, dy).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "dx": { "type": "number" },
                    "dy": { "type": "number" }
                },
                "required": ["target", "dx", "dy"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_type",
            "description": "Type text into the focused plain text input.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "text": { "type": "string" }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_press",
            "description": "Send a GPUI keystroke to the focused control or window.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "key": { "type": "string" }
                },
                "required": ["key"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_resize",
            "description": "Resize the primary window within 320x240..4096x3072.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {},
                    "width": { "type": "number" },
                    "height": { "type": "number" }
                },
                "required": ["width", "height"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_diff",
            "description": "Return the diff produced by the most recent action.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }),
        json!({
            "name": "ui_expect",
            "description": "Poll until state, layer, focus, or selector target assertions hold.",
            "inputSchema": expectation
        }),
        json!({
            "name": "ui_wait_for",
            "description": "Poll until a selector target reaches a given UI state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "object", "minProperties": 1 },
                    "state": {
                        "type": "string",
                        "enum": ["visible", "hidden", "focused", "enabled", "disabled", "hit"]
                    },
                    "timeout": { "type": "number", "exclusiveMinimum": 0, "maximum": 60 }
                },
                "required": ["target"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "ui_note",
            "description": "Record a review note into the session report.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["defect", "friction", "unverified", "task"] },
                    "text": { "type": "string" },
                    "priority": { "type": "string", "enum": ["P0", "P1", "P2", "P3"] }
                },
                "required": ["kind", "text"],
                "additionalProperties": false
            }
        }),
    ];
    for tool in &mut tools {
        if tool["name"]
            .as_str()
            .and_then(|s| s.strip_prefix("ui_"))
            .is_some_and(|op| crate::protocol::ACTIONS.contains(&op))
        {
            tool["inputSchema"]["properties"]["expect"] = expectation.clone();
            tool["inputSchema"]["properties"]["expect"]["description"] = json!(
                "Optional postcondition. Input is dispatched once, then only observations are retried. Check outcome before taking any further action."
            );
        }
    }
    tools
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}

fn format_header_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".to_owned(),
        other => other.to_string(),
    }
}

fn node_ref_key(node: &Value) -> Option<&str> {
    node.get("ref")
        .or_else(|| node.get("key"))
        .and_then(Value::as_str)
}

fn format_compact_node(node: &Value) -> String {
    let ref_str = node_ref_key(node).unwrap_or("-");
    let role = node.get("role").and_then(Value::as_str).unwrap_or("Node");
    let mut line = format!("[{ref_str}] {role}");
    if let Some(id) = node
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        line.push('#');
        line.push_str(id);
    }
    if let Some(name) = node
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        line.push_str(&format!(" {name:?}"));
    }
    if let Some(value) = node.get("value") {
        match value {
            Value::Null => {}
            Value::String(s) => line.push_str(&format!(" val={s:?}")),
            other => line.push_str(&format!(" val={other}")),
        }
    }
    let mut flags: Vec<String> = Vec::new();
    for flag in ["focused", "selected", "disabled"] {
        if node.get(flag).and_then(Value::as_bool) == Some(true) {
            flags.push(flag.to_owned());
        }
    }
    if let Some(expanded) = node.get("expanded").and_then(Value::as_bool) {
        if expanded {
            flags.push("expanded".to_owned());
        } else {
            flags.push("expanded=false".to_owned());
        }
    }
    if let Some(toggled) = node.get("toggled") {
        match toggled {
            Value::Null => {}
            Value::String(s) if !s.is_empty() => flags.push(format!("toggled={s}")),
            Value::String(_) => {}
            Value::Bool(b) => flags.push(format!("toggled={b}")),
            other => flags.push(format!("toggled={other}")),
        }
    }
    if node.get("clickable").and_then(Value::as_bool) == Some(true) {
        flags.push("clickable".to_owned());
    }
    if let Some(hit) = node.get("hit").and_then(Value::as_bool) {
        if !hit {
            flags.push("hit=false".to_owned());
        }
    }
    if !flags.is_empty() {
        line.push_str(&format!(" [{}]", flags.join(", ")));
    }
    line
}

fn append_compact_subtree(
    id: &str,
    depth: usize,
    by_ref: &HashMap<&str, &Value>,
    visited: &mut HashSet<String>,
    lines: &mut Vec<String>,
) {
    if !visited.insert(id.to_owned()) {
        return;
    }
    let Some(node) = by_ref.get(id) else {
        return;
    };
    lines.push(format!(
        "{}{}",
        "  ".repeat(depth),
        format_compact_node(node)
    ));
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            if let Some(child_id) = child.as_str() {
                append_compact_subtree(child_id, depth + 1, by_ref, visited, lines);
            }
        }
    }
}

/// Format a UI snapshot response as a compact, high-signal indented tree preserving
/// all interaction-critical state (`value`, `hit`, `clickable`, `toggled`, `focused`,
/// `selected`, `disabled`, `expanded`).
pub fn format_compact_snapshot(val: &Value) -> String {
    let mut header = vec![
        format!(
            "window={}",
            val.get("window")
                .map(format_header_value)
                .unwrap_or_else(|| "-".to_owned())
        ),
        format!(
            "layer={}",
            val.get("layer")
                .map(format_header_value)
                .unwrap_or_else(|| "-".to_owned())
        ),
        format!(
            "focus={}",
            val.get("focus")
                .map(format_header_value)
                .unwrap_or_else(|| "-".to_owned())
        ),
        format!(
            "rev={}",
            val.get("revision")
                .map(format_header_value)
                .unwrap_or_else(|| "-".to_owned())
        ),
    ];
    if let Some(changed) = val.get("changed").and_then(Value::as_bool) {
        header.push(format!("changed={changed}"));
    }
    if let Some(focus_state) = val.get("focus_state").and_then(Value::as_str) {
        header.push(format!("focus_state={focus_state}"));
    }
    if let Some(state) = val
        .get("state")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    {
        if let Ok(state_json) = serde_json::to_string(state) {
            header.push(format!("state={state_json}"));
        }
    }

    let mut lines = vec![header.join(" ")];
    let nodes = val
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut by_ref: HashMap<&str, &Value> = HashMap::with_capacity(nodes.len());
    let mut referenced: HashSet<&str> = HashSet::new();
    for node in nodes {
        if let Some(id) = node_ref_key(node) {
            by_ref.entry(id).or_insert(node);
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children.iter().filter_map(Value::as_str) {
                referenced.insert(child);
            }
        }
    }

    let mut visited: HashSet<String> = HashSet::with_capacity(nodes.len());
    for node in nodes {
        if let Some(id) = node_ref_key(node) {
            if !referenced.contains(id) {
                append_compact_subtree(id, 0, &by_ref, &mut visited, &mut lines);
            }
        } else {
            lines.push(format_compact_node(node));
        }
    }
    // Preserve any unvisited nodes (e.g. cycles or orphan refs) in original order.
    for node in nodes {
        if let Some(id) = node_ref_key(node) {
            if !visited.contains(id) {
                append_compact_subtree(id, 0, &by_ref, &mut visited, &mut lines);
            }
        }
    }

    lines.join("\n")
}

/// Handle a single MCP JSON-RPC 2.0 request using a caller-supplied command executor.
/// Returns `None` for notifications.
pub fn handle_message_with<F>(msg: Value, exec: F) -> Option<Value>
where
    F: FnMut(Value) -> Value,
{
    handle_message_with_out_dir(msg, None, exec)
}

fn handle_message_with_out_dir<F>(msg: Value, out_dir: Option<&Path>, mut exec: F) -> Option<Value>
where
    F: FnMut(Value) -> Value,
{
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let id = msg.get("id").cloned();

    // Notifications carry no `id` and expect no reply.
    if method == "notifications/initialized" || id.is_none() {
        return None;
    }
    let id = id.unwrap();

    match method {
        "initialize" => Some(rpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "gpui-pilot",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )),
        "ping" => Some(rpc_ok(id, json!({}))),
        "tools/list" => Some(rpc_ok(id, json!({ "tools": tool_definitions() }))),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let Some(op) = name.strip_prefix("ui_") else {
                return Some(rpc_err(id, -32602, format!("Unknown tool: {name}")));
            };
            if params
                .get("arguments")
                .is_some_and(|args| !args.is_object())
            {
                return Some(rpc_err(id, -32602, "Expected an arguments object"));
            }
            let mut cmd = params
                .get("arguments")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut snapshot_format = "json";
            if let Some(fmt_val) = cmd.remove("format") {
                if op == "snapshot" {
                    match fmt_val.as_str() {
                        Some("compact") => snapshot_format = "compact",
                        Some("json") => snapshot_format = "json",
                        _ => {
                            let err = json!({
                                "ok": false,
                                "code": "bad_request",
                                "error": "format must be 'compact' or 'json'"
                            });
                            return Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{ "type": "text", "text": err.to_string() }],
                                    "isError": true,
                                }),
                            ));
                        }
                    }
                } else {
                    cmd.insert("format".to_owned(), fmt_val);
                }
            }
            cmd.insert("op".to_owned(), Value::String(op.to_owned()));
            let mut out = exec(Value::Object(cmd));
            let is_error = out.get("ok").and_then(Value::as_bool) != Some(true);

            let mut image_block = None;
            if op == "screenshot" && !is_error {
                if let (Some(dir), Some(filename)) =
                    (out_dir, out.get("screenshot").and_then(Value::as_str))
                {
                    if !filename.is_empty()
                        && Path::new(filename)
                            .components()
                            .all(|c| matches!(c, Component::Normal(_)))
                    {
                        let full_path = dir.join(filename);
                        if let Ok(bytes) = std::fs::read(&full_path) {
                            if let Some(obj) = out.as_object_mut() {
                                obj.entry("screenshot_path".to_owned()).or_insert_with(|| {
                                    Value::String(full_path.display().to_string())
                                });
                            }
                            let b64 = STANDARD.encode(&bytes);
                            image_block = Some(json!({
                                "type": "image",
                                "data": b64,
                                "mimeType": "image/png",
                            }));
                        }
                    }
                }
            }

            let text = if op == "snapshot" && !is_error && snapshot_format == "compact" {
                format_compact_snapshot(&out)
            } else {
                serde_json::to_string(&out).unwrap_or_else(|_| "{}".to_owned())
            };
            let mut content = vec![json!({ "type": "text", "text": text })];
            if let Some(img) = image_block {
                content.push(img);
            }
            Some(rpc_ok(
                id,
                json!({
                    "content": content,
                    "isError": is_error,
                }),
            ))
        }
        other => Some(rpc_err(id, -32601, format!("Method not found: {other}"))),
    }
}

/// Handle a single MCP JSON-RPC 2.0 request. Returns `None` for notifications.
#[cfg(any(unix, windows))]
pub fn handle_message(msg: Value, mut session: Option<&mut Session>) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    if method == "tools/call" && session.is_none() {
        if let Some(id) = msg.get("id").cloned() {
            return Some(rpc_err(id, -32603, "No active UI review session"));
        }
        return None;
    }
    let out_dir = session.as_ref().map(|s| s.out_dir().to_path_buf());
    handle_message_with_out_dir(msg, out_dir.as_deref(), |cmd| {
        session
            .as_mut()
            .expect("session checked for tools/call")
            .request(cmd)
    })
}

/// Handle a single MCP JSON-RPC 2.0 request backed by a lazily connecting session.
/// Connection failures are reported in `tools/call` with `isError: true` so the server stays alive.
#[cfg(any(unix, windows))]
pub fn handle_message_lazy(msg: Value, lazy: &mut LazySession) -> Option<Value> {
    let out_dir = lazy.out_dir().to_path_buf();
    handle_message_with_out_dir(msg, Some(out_dir.as_path()), |cmd| lazy.request(cmd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_tools_list_framing() {
        let init = handle_message_with(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_PROTOCOL_VERSION }
            }),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(init["jsonrpc"], "2.0");
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], "gpui-pilot");

        assert!(handle_message_with(
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            |_| unreachable!(),
        )
        .is_none());

        let list = handle_message_with(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            |_| unreachable!(),
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        for expected in [
            "ui_windows",
            "ui_select_window",
            "ui_snapshot",
            "ui_find",
            "ui_click",
            "ui_hover",
            "ui_drag",
            "ui_scroll",
            "ui_type",
            "ui_press",
            "ui_resize",
            "ui_diff",
            "ui_expect",
            "ui_wait_for",
            "ui_screenshot",
            "ui_note",
        ] {
            assert!(names.contains(&expected), "missing MCP tool {expected}");
        }
        assert_eq!(names.len(), 16);
        for tool in tools {
            let op = tool["name"].as_str().unwrap().strip_prefix("ui_").unwrap();
            let fields = &tool["inputSchema"]["properties"];
            assert_eq!(
                fields.get("expect").is_some(),
                crate::protocol::ACTIONS.contains(&op)
            );
            assert_eq!(fields.get("since").is_some(), op == "snapshot");
        }
    }

    #[test]
    fn ui_wait_for_schema_enforces_nonempty_target_and_bounded_timeout() {
        let tools = tool_definitions();
        let wait_for = tools
            .iter()
            .find(|t| t["name"] == "ui_wait_for")
            .expect("ui_wait_for tool missing");
        let props = &wait_for["inputSchema"]["properties"];
        assert_eq!(
            props["target"],
            json!({ "type": "object", "minProperties": 1 })
        );
        assert_eq!(
            props["timeout"],
            json!({ "type": "number", "exclusiveMinimum": 0, "maximum": 60 })
        );
        assert_eq!(wait_for["inputSchema"]["required"], json!(["target"]));
        assert_eq!(
            wait_for["inputSchema"]["additionalProperties"],
            json!(false)
        );
    }

    #[test]
    fn mcp_forwards_inner_expect_only_on_valid_arguments() {
        let mut request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"ui_press","arguments":{"key":"enter","expect":{"focus":"page"}}}});
        let result = handle_message_with(request.clone(), |cmd| {
            assert_eq!(
                cmd,
                json!({"op":"press","key":"enter","expect":{"focus":"page"}})
            );
            json!({"ok":false,"outcome":"dispatched"})
        })
        .unwrap();
        assert_eq!(result["result"]["isError"], true);
        request["params"]["arguments"] = json!([]);
        let error = handle_message_with(request, |_| unreachable!()).unwrap();
        assert_eq!(error["error"]["code"], -32602);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn mcp_ping_and_lazy_missing_socket() {
        let ping =
            handle_message(json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }), None).unwrap();
        assert_eq!(ping["jsonrpc"], "2.0");
        assert_eq!(ping["id"], 9);
        assert_eq!(ping["result"], json!({}));

        let missing =
            std::env::temp_dir().join(format!("gpui-pilot-missing-{}.sock", std::process::id()));
        let out_dir = std::env::temp_dir().join(format!("gpui-pilot-out-{}", std::process::id()));
        let mut lazy = LazySession::new(missing, "dev_verify_ui", out_dir);

        let init = handle_message_lazy(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": MCP_PROTOCOL_VERSION }
            }),
            &mut lazy,
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        let ping = handle_message_lazy(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
            &mut lazy,
        )
        .unwrap();
        assert_eq!(ping["result"], json!({}));

        let list = handle_message_lazy(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
            &mut lazy,
        )
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 16);

        let call = handle_message_lazy(
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "ui_snapshot", "arguments": {} }
            }),
            &mut lazy,
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
        let text = call["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed["ok"], false);
    }
}
