use base64::{engine::general_purpose::STANDARD, Engine as _};
use gpui_pilot::client::SocketClient;
use gpui_pilot::protocol::PilotError;
use gpui_pilot::server::{ServerConfig, UnixRpcServer};
use gpui_pilot::transport::{default_auto_endpoint_path, ensure_private_dir};
use gpui_pilot_shell::detector::{
    RULE_DEAD_CLICK, RULE_OCCLUDED_OR_ZERO_BOUNDS, RULE_PANIC_OR_ERROR,
};
use gpui_pilot_shell::{ShellBugMonitor, ShellHostConfig};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::PoisonError;

// Minimal valid 1x1 transparent RGBA PNG.
const ONE_BY_ONE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ensure_private_dir(&dir).expect("create private temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bundle_dirs(out_root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(out_root)
        .expect("read out_root")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn find_bundle_for_rule(out_root: &Path, rule_id: &str) -> PathBuf {
    bundle_dirs(out_root)
        .into_iter()
        .find(|dir| {
            let summary_path = dir.join("summary.json");
            let Ok(bytes) = fs::read(summary_path) else {
                return false;
            };
            serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.get("rule_id").and_then(Value::as_str).map(str::to_owned))
                .as_deref()
                == Some(rule_id)
        })
        .unwrap_or_else(|| panic!("expected bundle for rule {rule_id}"))
}

#[test]
fn rpc_observer_auto_wires_occlusion_dead_click_and_redacted_errors() {
    let temp = TempDir::new("gp-aw");
    let socket_path =
        default_auto_endpoint_path(temp.path(), "aw", std::process::id()).expect("endpoint path");
    let out_root = temp.path().join("bundles");
    let fake_secret = "sk-test-secret-12345";
    let png_b64 = STANDARD.encode(ONE_BY_ONE_PNG);

    let monitor = ShellBugMonitor::new(ShellHostConfig::default(), Some(out_root.clone()));
    let frame_counter = std::sync::Arc::new(AtomicU64::new(0));
    let frame_counter_srv = std::sync::Arc::clone(&frame_counter);
    let png_b64_srv = png_b64.clone();

    let mut server = UnixRpcServer::bind_with_observer(
        ServerConfig::new(&socket_path),
        Some(monitor.rpc_observer()),
        move |params, respond| {
            let op = params.get("op").and_then(Value::as_str).unwrap_or("");
            match op {
                "observe" => {
                    let frame = frame_counter_srv.fetch_add(1, Ordering::Relaxed) + 1;
                    let capture = params.get("capture").and_then(Value::as_bool) == Some(true);
                    let mut reply = json!({
                        "ready": true,
                        "window": 1,
                        "surface": 1,
                        "layer": "primary",
                        "frame": frame,
                        "focus": "control",
                        "focus_state": "a11y_node",
                        "state": { "screen": "main" },
                        "nodes": [
                            {
                                "key": "1",
                                "id": "occluded_btn",
                                "role": "Button",
                                "bounds": [10.0, 10.0, 0.0, 0.0],
                                "focused": false,
                                "clickable": true,
                                "hit": false,
                                "token": "tok-occluded"
                            },
                            {
                                "key": "2",
                                "id": "submit_btn",
                                "role": "Button",
                                "bounds": [20.0, 40.0, 120.0, 32.0],
                                "focused": true,
                                "clickable": true,
                                "hit": true,
                                "token": "tok-submit"
                            }
                        ]
                    });
                    if capture {
                        reply["png"] = Value::String(png_b64_srv.clone());
                    }
                    respond(Ok(reply));
                }
                "click" => {
                    let target = params.pointer("/guard/id").and_then(Value::as_str);
                    if target == Some("failing_btn") {
                        respond(Err(PilotError::failed(format!(
                            "upstream failed with Authorization: Bearer {fake_secret}"
                        ))));
                    } else {
                        respond(Ok(json!({
                            "dispatched": true,
                            "frame": frame_counter_srv.load(Ordering::Relaxed)
                        })));
                    }
                }
                _ => respond(Err(PilotError::bad_request("unsupported op"))),
            }
        },
    )
    .expect("bind rpc server");

    let mut client = SocketClient::connect(&socket_path, "pilot").expect("connect client");
    client.hello().expect("hello");

    // 1. Two observe frames with a 1x1 PNG and an occluded/zero-bounds button.
    client
        .call(
            "pilot",
            json!({ "op": "observe", "window": 1, "capture": true }),
        )
        .expect("observe 1");
    client
        .call(
            "pilot",
            json!({ "op": "observe", "window": 1, "capture": true }),
        )
        .expect("observe 2");

    let occlusion_bundle = find_bundle_for_rule(&out_root, RULE_OCCLUDED_OR_ZERO_BOUNDS);
    assert!(occlusion_bundle.join("summary.json").is_file());
    assert!(occlusion_bundle.join("timeline.html").is_file());
    assert!(occlusion_bundle.join("repro-draft.jsonl").is_file());
    assert_eq!(
        fs::read(occlusion_bundle.join("final.png")).expect("read final.png"),
        ONE_BY_ONE_PNG
    );

    // 2. Click followed by two unchanged observe frames triggers DeadClickDetector.
    client
        .call(
            "pilot",
            json!({
                "op": "click",
                "window": 1,
                "guard": { "surface": 1, "token": "tok-submit", "id": "submit_btn" }
            }),
        )
        .expect("click submit_btn");
    client
        .call(
            "pilot",
            json!({ "op": "observe", "window": 1, "capture": false }),
        )
        .expect("observe 3");
    client
        .call(
            "pilot",
            json!({ "op": "observe", "window": 1, "capture": false }),
        )
        .expect("observe 4");

    let dead_click_bundle = find_bundle_for_rule(&out_root, RULE_DEAD_CLICK);
    assert!(dead_click_bundle.join("summary.json").is_file());
    assert!(dead_click_bundle.join("timeline.html").is_file());
    assert!(dead_click_bundle.join("repro-draft.jsonl").is_file());
    assert_eq!(
        fs::read(dead_click_bundle.join("final.png")).expect("read dead-click final.png"),
        ONE_BY_ONE_PNG
    );

    // 3. RPC error containing a secret triggers PanicErrorDetector with redacted bundle output.
    let err = client
        .call(
            "pilot",
            json!({
                "op": "click",
                "window": 1,
                "guard": { "surface": 1, "token": "tok-fail", "id": "failing_btn" }
            }),
        )
        .expect_err("failing_btn should error");
    assert!(err.message.contains(fake_secret));

    let error_bundle = find_bundle_for_rule(&out_root, RULE_PANIC_OR_ERROR);
    let error_summary =
        fs::read_to_string(error_bundle.join("summary.json")).expect("read error summary");
    assert!(error_summary.contains("[REDACTED]"));

    for dir in bundle_dirs(&out_root) {
        for entry in fs::read_dir(&dir).expect("read bundle dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().and_then(|s| s.to_str()) == Some("png") {
                continue;
            }
            let contents = fs::read_to_string(&path).expect("read bundle text file");
            assert!(
                !contents.contains(fake_secret),
                "secret leaked in {}",
                path.display()
            );
        }
    }

    let findings = monitor
        .collector()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .findings()
        .to_vec();
    assert!(findings
        .iter()
        .any(|f| f.rule_id == RULE_OCCLUDED_OR_ZERO_BOUNDS));
    assert!(findings.iter().any(|f| f.rule_id == RULE_DEAD_CLICK));
    assert!(findings.iter().any(|f| f.rule_id == RULE_PANIC_OR_ERROR));

    server.stop();
}

fn rules_after(frame: Value, click: Option<Value>) -> Vec<(String, u64)> {
    let monitor = ShellBugMonitor::new(ShellHostConfig::default(), None);
    let observe = monitor.rpc_observer();
    let params = json!({ "op": "observe" });
    let frame = Ok(frame);
    observe(&params, &frame);
    if let Some(click) = click {
        observe(&click, &Ok(json!({ "dispatched": true, "frame": 1 })));
    }
    for _ in 0..3 {
        observe(&params, &frame);
    }
    let collector = monitor.collector();
    let guard = collector.lock().unwrap_or_else(PoisonError::into_inner);
    guard
        .findings()
        .iter()
        .map(|f| (f.rule_id.clone(), f.window))
        .collect()
}

#[test]
fn dead_click_is_detected_without_a_pinned_window() {
    // The overlay (surface 9) receives input while frames belong to primary window 7.
    for surface in [7, 9] {
        let frame = json!({
            "ready": true, "window": 7, "surface": surface, "frame": 1, "state": {},
            "nodes": [{
                "key": "1", "id": "save", "role": "Button", "token": "t",
                "bounds": [0, 0, 80, 30], "clickable": true, "hit": true
            }]
        });
        let click = json!({
            "op": "click", "guard": { "surface": surface, "token": "t", "id": "save" }
        });
        assert_eq!(
            rules_after(frame, Some(click)),
            [(RULE_DEAD_CLICK.to_owned(), 7)],
            "surface {surface}"
        );
    }
}

#[test]
fn zero_sized_controls_omitted_from_nodes_are_reported() {
    let frame = json!({
        "ready": true, "window": 7, "surface": 7, "frame": 1, "state": {}, "nodes": [],
        "ext": { "zero_sized_controls": [
            { "id": "collapsed", "role": "Button", "bounds": [10, 10, 0, 30] }
        ] }
    });
    assert_eq!(
        rules_after(frame, None),
        [(RULE_OCCLUDED_OR_ZERO_BOUNDS.to_owned(), 7)]
    );
}
