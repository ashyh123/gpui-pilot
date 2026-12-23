use gpui_pilot_shell::{
    is_capture_enabled, redact_event, redact_message, BugCollector, BundleWriter, ControlSample,
    EventKind, Finding, RegionBounds, Severity, ShellEvent, ShellHostConfig, ShellRegion,
    ShellRegionKind, WindowRole,
};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "gpui-pilot-shell-test-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bounds(x: f64, y: f64, width: f64, height: f64) -> RegionBounds {
    RegionBounds {
        x,
        y,
        width,
        height,
    }
}

fn control(id: &str, role: &str, hit: bool, b: RegionBounds) -> ControlSample {
    ControlSample {
        id: id.to_string(),
        role: role.to_string(),
        clickable: true,
        disabled: false,
        hit,
        bounds: b,
        hidden: false,
    }
}

fn base_event(seq: u64, window: u64, kind: EventKind) -> ShellEvent {
    ShellEvent {
        seq,
        t_us: seq * 1_000,
        window,
        window_role: None,
        kind,
        source: "test".to_string(),
        action: None,
        target_id: None,
        target_role: None,
        focus_state: None,
        focused_id: None,
        nodes: Vec::new(),
        state_hash: None,
        diff_empty: false,
        message: None,
    }
}

fn frame_event(
    seq: u64,
    window: u64,
    nodes: Vec<ControlSample>,
    diff_empty: bool,
    focus_state: Option<&str>,
    focused_id: Option<&str>,
) -> ShellEvent {
    let mut ev = base_event(seq, window, EventKind::Frame);
    ev.nodes = nodes;
    ev.diff_empty = diff_empty;
    ev.focus_state = focus_state.map(str::to_string);
    ev.focused_id = focused_id.map(str::to_string);
    ev
}

#[test]
fn capture_enabled_matches_build_config() {
    assert_eq!(
        is_capture_enabled(),
        cfg!(any(debug_assertions, feature = "pilot-bug-capture"))
    );
}

#[test]
fn shell_host_config_helpers_and_defaults() {
    let mut cfg = ShellHostConfig::default();
    assert_eq!(cfg.consecutive_frames_threshold, 2);
    assert_eq!(cfg.ring_capacity, 32);
    cfg.window_roles.insert(1, WindowRole::Primary);
    cfg.window_roles.insert(2, WindowRole::Modal);
    cfg.shell_regions.push(ShellRegion {
        id: "webview-main".to_string(),
        kind: ShellRegionKind::WebView,
        bounds: bounds(100.0, 50.0, 300.0, 200.0),
    });

    assert_eq!(cfg.window_role(1), Some(WindowRole::Primary));
    assert_eq!(cfg.window_role(2), Some(WindowRole::Modal));
    assert_eq!(cfg.window_role(9), None);
    assert!(cfg.point_in_shell_region(150.0, 100.0));
    assert!(!cfg.point_in_shell_region(10.0, 10.0));
    assert!(cfg.is_in_shell_region(&bounds(250.0, 100.0, 80.0, 40.0)));
    assert!(!cfg.is_in_shell_region(&bounds(0.0, 0.0, 50.0, 40.0)));
}

#[test]
fn panic_and_error_detector_emits_and_caps_evidence() {
    let mut collector = BugCollector::new(ShellHostConfig::default());
    for seq in 1..=15 {
        let ev = frame_event(seq, 1, Vec::new(), false, Some("active"), Some("btn"));
        assert!(collector.record_event(ev).is_empty());
    }

    let err_findings = collector.record_shell_error(1, "failed with token=abc123&mode=strict");
    assert_eq!(err_findings.len(), 1);
    assert_eq!(err_findings[0].rule_id, "shell.panic_or_error");
    assert_eq!(err_findings[0].severity, Severity::Error);
    assert_eq!(err_findings[0].evidence_seqs.len(), 10);
    assert!(!err_findings[0].detail.contains("abc123"));
    assert!(err_findings[0].detail.contains("[REDACTED]"));

    let mut panic_ev = base_event(100, 1, EventKind::Panic);
    panic_ev.message = Some("boom password=hunter2".to_string());
    let panic_findings = collector.record_event(panic_ev);
    assert_eq!(panic_findings.len(), 1);
    assert_eq!(panic_findings[0].severity, Severity::Critical);
    assert!(!panic_findings[0].detail.contains("hunter2"));
    assert_eq!(panic_findings[0].evidence_seqs.len(), 10);
    assert_eq!(panic_findings[0].evidence_seqs.last().copied(), Some(100));
}

#[test]
fn focus_trap_detector_reports_modal_escape_and_close_loss() {
    let mut cfg = ShellHostConfig::default();
    cfg.window_roles.insert(1, WindowRole::Primary);
    cfg.window_roles.insert(2, WindowRole::Modal);
    cfg.window_roles.insert(3, WindowRole::Panel);
    cfg.non_modal_overlay_ids.insert("toast-1".to_string());

    let mut collector = BugCollector::new(cfg);

    let mut open = base_event(1, 2, EventKind::WindowChange);
    open.action = Some("open".to_string());
    assert!(collector.record_event(open).is_empty());

    // Healthy frame inside modal should not trigger.
    assert!(collector
        .record_event(frame_event(
            2,
            2,
            vec![control(
                "modal-ok",
                "Button",
                true,
                bounds(10.0, 10.0, 80.0, 30.0)
            )],
            false,
            Some("active"),
            Some("modal-ok"),
        ))
        .is_empty());

    // Two consecutive frames on primary window while modal is open -> Error (deduplicated).
    assert!(collector
        .record_event(frame_event(
            3,
            1,
            Vec::new(),
            false,
            Some("active"),
            Some("bg-btn"),
        ))
        .is_empty());
    let escaped = collector.record_event(frame_event(
        4,
        1,
        Vec::new(),
        false,
        Some("active"),
        Some("bg-btn"),
    ));
    assert_eq!(escaped.len(), 1);
    assert_eq!(escaped[0].rule_id, "shell.focus_trap_or_escape");
    assert_eq!(escaped[0].severity, Severity::Error);
    assert!(collector
        .record_event(frame_event(
            5,
            1,
            Vec::new(),
            false,
            Some("active"),
            Some("bg-btn"),
        ))
        .is_empty());

    // Closing modal followed by focus_state=none -> Warning.
    let mut close_modal = base_event(6, 2, EventKind::WindowChange);
    close_modal.action = Some("close".to_string());
    assert!(collector.record_event(close_modal).is_empty());
    let lost = collector.record_event(frame_event(7, 1, Vec::new(), false, Some("none"), None));
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].severity, Severity::Warning);

    // Exempt non-modal overlay close should not warn.
    let mut close_toast = base_event(8, 3, EventKind::WindowChange);
    close_toast.action = Some("close".to_string());
    close_toast.target_id = Some("toast-1".to_string());
    assert!(collector.record_event(close_toast).is_empty());
    assert!(collector
        .record_event(frame_event(9, 1, Vec::new(), false, Some("none"), None))
        .is_empty());
}

#[test]
fn occlusion_and_zero_bounds_detector_respects_allowlist_and_shell_regions() {
    let mut cfg = ShellHostConfig::default();
    cfg.occlusion_allowlist.insert("allowed-btn".to_string());
    cfg.shell_regions.push(ShellRegion {
        id: "terminal".to_string(),
        kind: ShellRegionKind::Terminal,
        bounds: bounds(200.0, 200.0, 300.0, 200.0),
    });

    let mut collector = BugCollector::new(cfg);

    let make_nodes = |occluded_hit: bool, zero_w: f64| {
        vec![
            control(
                "occluded-btn",
                "Button",
                occluded_hit,
                bounds(10.0, 10.0, 80.0, 30.0),
            ),
            control("zero-btn", "Button", true, bounds(10.0, 50.0, zero_w, 30.0)),
            control(
                "allowed-btn",
                "Button",
                false,
                bounds(10.0, 90.0, 80.0, 30.0),
            ),
            control(
                "term-overlay",
                "Button",
                false,
                bounds(220.0, 220.0, 80.0, 30.0),
            ),
            ControlSample {
                id: "hidden-btn".to_string(),
                role: "Button".to_string(),
                clickable: true,
                disabled: false,
                hit: false,
                bounds: bounds(10.0, 130.0, 80.0, 30.0),
                hidden: true,
            },
        ]
    };

    // First bad frame is below threshold (2).
    assert!(collector
        .record_event(frame_event(
            1,
            1,
            make_nodes(false, 0.0),
            false,
            Some("active"),
            None
        ))
        .is_empty());

    // Second bad frame reports occluded-btn and zero-btn, skipping allowlist/shell/hidden.
    let found = collector.record_event(frame_event(
        2,
        1,
        make_nodes(false, 0.0),
        false,
        Some("active"),
        None,
    ));
    let ids: Vec<&str> = found
        .iter()
        .filter_map(|f| f.control_id.as_deref())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"occluded-btn"));
    assert!(ids.contains(&"zero-btn"));
    assert!(found
        .iter()
        .all(|f| f.rule_id == "shell.occluded_or_zero_bounds" && f.severity == Severity::Warning));

    // Third continuous bad frame stays deduplicated.
    assert!(collector
        .record_event(frame_event(
            3,
            1,
            make_nodes(false, 0.0),
            false,
            Some("active"),
            None
        ))
        .is_empty());

    // Recovery resets streaks so a later regression reports again.
    assert!(collector
        .record_event(frame_event(
            4,
            1,
            make_nodes(true, 80.0),
            false,
            Some("active"),
            None
        ))
        .is_empty());
    assert!(collector
        .record_event(frame_event(
            5,
            1,
            make_nodes(false, 80.0),
            false,
            Some("active"),
            None
        ))
        .is_empty());
    let regressed = collector.record_event(frame_event(
        6,
        1,
        make_nodes(false, 80.0),
        false,
        Some("active"),
        None,
    ));
    assert_eq!(regressed.len(), 1);
    assert_eq!(regressed[0].control_id.as_deref(), Some("occluded-btn"));
}

#[test]
fn dead_click_detector_positive_and_negative_cases() {
    let mut cfg = ShellHostConfig::default();
    cfg.dead_click_allowlist.insert("noop-btn".to_string());
    cfg.shell_regions.push(ShellRegion {
        id: "native-menu".to_string(),
        kind: ShellRegionKind::NativeMenu,
        bounds: bounds(500.0, 0.0, 100.0, 30.0),
    });

    let mut collector = BugCollector::new(cfg);

    // Seed node metadata.
    let nodes = vec![
        control("save-btn", "Button", true, bounds(10.0, 10.0, 80.0, 30.0)),
        control("noop-btn", "Button", true, bounds(10.0, 50.0, 80.0, 30.0)),
        control("menu-btn", "Button", true, bounds(510.0, 5.0, 80.0, 20.0)),
        ControlSample {
            id: "disabled-btn".to_string(),
            role: "Button".to_string(),
            clickable: true,
            disabled: true,
            hit: true,
            bounds: bounds(10.0, 90.0, 80.0, 30.0),
            hidden: false,
        },
    ];
    assert!(collector
        .record_event(frame_event(1, 1, nodes, false, Some("active"), None))
        .is_empty());

    // Positive: click on save-btn followed by 2 empty-diff frames.
    let mut click = base_event(2, 1, EventKind::Input);
    click.action = Some("click".to_string());
    click.target_id = Some("save-btn".to_string());
    assert!(collector.record_event(click).is_empty());
    assert!(collector
        .record_event(frame_event(3, 1, Vec::new(), true, Some("active"), None))
        .is_empty());
    let dead = collector.record_event(frame_event(4, 1, Vec::new(), true, Some("active"), None));
    assert_eq!(dead.len(), 1);
    assert_eq!(dead[0].rule_id, "shell.dead_click");
    assert_eq!(dead[0].severity, Severity::Warning);
    assert_eq!(dead[0].control_id.as_deref(), Some("save-btn"));

    // Negative: non-empty diff clears pending click.
    let mut click_ok = base_event(5, 1, EventKind::Input);
    click_ok.action = Some("click".to_string());
    click_ok.target_id = Some("save-btn".to_string());
    assert!(collector.record_event(click_ok).is_empty());
    assert!(collector
        .record_event(frame_event(6, 1, Vec::new(), true, Some("active"), None))
        .is_empty());
    assert!(collector
        .record_event(frame_event(7, 1, Vec::new(), false, Some("active"), None))
        .is_empty());
    assert!(collector
        .record_event(frame_event(8, 1, Vec::new(), true, Some("active"), None))
        .is_empty());

    // Negative: allowlist, shell region, and disabled control are ignored.
    for (seq, id) in [(9, "noop-btn"), (12, "menu-btn"), (15, "disabled-btn")] {
        let mut c = base_event(seq, 1, EventKind::Input);
        c.action = Some("click".to_string());
        c.target_id = Some(id.to_string());
        assert!(collector.record_event(c).is_empty());
        assert!(collector
            .record_event(frame_event(
                seq + 1,
                1,
                Vec::new(),
                true,
                Some("active"),
                None
            ))
            .is_empty());
        assert!(collector
            .record_event(frame_event(
                seq + 2,
                1,
                Vec::new(),
                true,
                Some("active"),
                None
            ))
            .is_empty());
    }
}

#[test]
fn redaction_strips_secrets_and_password_fields() {
    let redacted = redact_message(
        "GET /login?token=secret123&page=2 password=my-pass api_key=\"sk-live\" Authorization: Bearer eyJ.abc.def, tokenizer=fast café=ok",
    );
    assert!(!redacted.contains("secret123"));
    assert!(!redacted.contains("my-pass"));
    assert!(!redacted.contains("sk-live"));
    assert!(!redacted.contains("eyJ.abc.def"));
    assert!(redacted.contains("page=2"));
    assert!(redacted.contains("tokenizer=fast"));
    assert!(redacted.contains("café=ok"));

    let mut pw_ev = base_event(1, 1, EventKind::Input);
    pw_ev.action = Some("type:supersecret".to_string());
    pw_ev.target_id = Some("login-password".to_string());
    pw_ev.target_role = Some("PasswordInput".to_string());
    pw_ev.message = Some("typed secret".to_string());
    let cleaned = redact_event(pw_ev);
    assert_eq!(cleaned.action.as_deref(), Some("type"));
    assert_eq!(cleaned.target_id.as_deref(), Some("[password-redacted]"));
    assert_eq!(cleaned.message, None);

    // Multi-byte UTF-8 values at scheme/action prefixes must not panic.
    let utf8_auth = redact_message("Authorization: éfoo");
    assert!(!utf8_auth.contains("éfoo"));
    let mut utf8_action = base_event(2, 1, EventKind::Input);
    utf8_action.action = Some("中文输入abc".to_string());
    assert_eq!(
        redact_event(utf8_action).action.as_deref(),
        Some("中文输入abc")
    );
}

#[test]
fn ring_buffer_enforces_capacity() {
    let cfg = ShellHostConfig {
        ring_capacity: 3,
        ..Default::default()
    };
    let mut collector = BugCollector::new(cfg);

    for seq in 1..=6 {
        collector.record_event(frame_event(seq, 1, Vec::new(), false, None, None));
    }

    let seqs: Vec<u64> = collector.history().into_iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![4, 5, 6]);
}

#[test]
fn bundle_writer_redacts_escapes_and_handles_optional_png() {
    let tmp = TempDir::new("bundle");

    let mut click = base_event(1, 1, EventKind::Input);
    click.action = Some("click".to_string());
    click.target_id = Some("submit-btn".to_string());

    let mut typed = base_event(2, 1, EventKind::Input);
    typed.action = Some("type".to_string());
    typed.target_id = Some("username-input".to_string());
    typed.message = Some("payload token=topsecret <script>alert(\"x\")</script>".to_string());

    let mut password_ev = base_event(3, 1, EventKind::Input);
    password_ev.action = Some("type".to_string());
    password_ev.target_id = Some("user-password".to_string());
    password_ev.target_role = Some("PasswordInput".to_string());
    password_ev.message = Some("pw=dontleak".to_string());

    let mut press = base_event(4, 1, EventKind::Input);
    press.action = Some("press".to_string());
    press.target_id = Some("submit-btn".to_string());

    let history = vec![click, typed, password_ev, press];
    let finding = Finding {
        rule_id: "shell.panic_or_error".to_string(),
        severity: Severity::Error,
        title: "Err <img src=x> & \"quote\" 'single'".to_string(),
        detail: "secret=s3cr3t!".to_string(),
        window: 1,
        window_role: Some(WindowRole::Primary),
        evidence_seqs: vec![1, 2, 3, 4],
        control_id: Some("submit-btn".to_string()),
        repro_hint: Some("retry api_key=abcxyz".to_string()),
    };

    // Without PNG: capture_skipped = true, no final.png.
    let dir_no_png = BundleWriter::write(tmp.path(), &finding, &history, None)
        .expect("write bundle without png");
    assert!(!dir_no_png.join("final.png").exists());

    let summary_text = fs::read_to_string(dir_no_png.join("summary.json")).expect("summary");
    assert!(!summary_text.contains("s3cr3t!"));
    assert!(!summary_text.contains("abcxyz"));
    let summary: Value = serde_json::from_str(&summary_text).expect("valid summary json");
    assert_eq!(summary["capture_skipped"], true);
    assert_eq!(summary["rule_id"], "shell.panic_or_error");
    assert_eq!(summary["window_role"], "primary");

    let html = fs::read_to_string(dir_no_png.join("timeline.html")).expect("timeline html");
    assert!(!html.contains("topsecret"));
    assert!(!html.contains("dontleak"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("&lt;img src=x&gt; &amp; &quot;quote&quot; &#39;single&#39;"));
    assert!(!html.contains("final.png"));

    let repro = fs::read_to_string(dir_no_png.join("repro-draft.jsonl")).expect("repro draft");
    assert!(!repro.contains("password"));
    assert!(!repro.contains("dontleak"));
    assert!(repro.contains("\"<REDACTED_INPUT>\""));
    let steps: Vec<Value> = repro
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid jsonl step"))
        .collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0]["op"], "click");
    assert_eq!(steps[0]["target"]["id"], "submit-btn");
    assert_eq!(steps[1]["op"], "type");
    assert_eq!(steps[1]["text"], "<REDACTED_INPUT>");
    assert_eq!(steps[2]["op"], "press");

    // With PNG: unique dir, final.png written, capture_skipped = false.
    let fake_png = b"\x89PNG\r\n\x1a\n";
    let dir_png = BundleWriter::write(tmp.path(), &finding, &history, Some(fake_png))
        .expect("write bundle with png");
    assert_ne!(dir_no_png, dir_png);
    assert_eq!(
        fs::read(dir_png.join("final.png")).expect("read png"),
        fake_png
    );
    let summary_png: Value =
        serde_json::from_slice(&fs::read(dir_png.join("summary.json")).expect("summary"))
            .expect("valid json");
    assert_eq!(summary_png["capture_skipped"], false);
    let html_png = fs::read_to_string(dir_png.join("timeline.html")).expect("timeline html");
    assert!(html_png.contains("src=\"final.png\""));
}
