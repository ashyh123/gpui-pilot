//! Deterministic automated bug detectors over redacted [`ShellEvent`] streams.

use crate::redaction::{ControlSample, EventKind, ShellEvent};
use crate::shell::ShellHostConfig;
use gpui_pilot::protocol::WindowRole;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const RULE_PANIC_OR_ERROR: &str = "shell.panic_or_error";
pub const RULE_FOCUS_TRAP: &str = "shell.focus_trap_or_escape";
pub const RULE_OCCLUDED_OR_ZERO_BOUNDS: &str = "shell.occluded_or_zero_bounds";
pub const RULE_DEAD_CLICK: &str = "shell.dead_click";

/// Severity assigned to a detected bug finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
    Critical,
}

impl Severity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

/// Actionable bug finding emitted by a [`BugDetector`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub window: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_role: Option<WindowRole>,
    #[serde(default)]
    pub evidence_seqs: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repro_hint: Option<String>,
}

/// Stateful detector that inspects redacted [`ShellEvent`] items as they arrive.
pub trait BugDetector: Send {
    fn id(&self) -> &'static str;
    fn observe(
        &mut self,
        event: &ShellEvent,
        history: &[ShellEvent],
        config: &ShellHostConfig,
    ) -> Vec<Finding>;
}

/// Returns the default set of deterministic Native Shell bug detectors.
pub fn default_detectors() -> Vec<Box<dyn BugDetector>> {
    vec![
        Box::new(PanicErrorDetector),
        Box::new(FocusTrapDetector::default()),
        Box::new(OcclusionZeroBoundsDetector::default()),
        Box::new(DeadClickDetector::default()),
    ]
}

fn frame_threshold(config: &ShellHostConfig) -> usize {
    config.consecutive_frames_threshold.max(1)
}

fn resolve_window_role(event: &ShellEvent, config: &ShellHostConfig) -> Option<WindowRole> {
    event
        .window_role
        .or_else(|| config.window_role(event.window))
}

fn recent_seqs(history: &[ShellEvent], current_seq: u64, limit: usize) -> Vec<u64> {
    let mut seqs: Vec<u64> = history.iter().map(|e| e.seq).collect();
    if seqs.last().copied() != Some(current_seq) {
        seqs.push(current_seq);
    }
    if seqs.len() > limit {
        seqs.drain(0..seqs.len() - limit);
    }
    seqs
}

fn is_clickable_role(role: &str) -> bool {
    matches!(
        role.to_ascii_lowercase().as_str(),
        "button"
            | "link"
            | "checkbox"
            | "radio"
            | "tab"
            | "menuitem"
            | "menu_item"
            | "switch"
            | "toggle"
    )
}

/// Fires on `EventKind::Panic` (`Critical`) and `EventKind::Error` (`Error`).
#[derive(Debug, Default)]
pub struct PanicErrorDetector;

impl BugDetector for PanicErrorDetector {
    fn id(&self) -> &'static str {
        RULE_PANIC_OR_ERROR
    }

    fn observe(
        &mut self,
        event: &ShellEvent,
        history: &[ShellEvent],
        config: &ShellHostConfig,
    ) -> Vec<Finding> {
        let (severity, title) = match event.kind {
            EventKind::Panic => (Severity::Critical, "Shell panic captured"),
            EventKind::Error => (Severity::Error, "Shell error captured"),
            _ => return Vec::new(),
        };

        let detail = event
            .message
            .clone()
            .unwrap_or_else(|| "no message provided".to_string());

        vec![Finding {
            rule_id: RULE_PANIC_OR_ERROR.to_string(),
            severity,
            title: title.to_string(),
            detail,
            window: event.window,
            window_role: resolve_window_role(event, config),
            evidence_seqs: recent_seqs(history, event.seq, 10),
            control_id: event.target_id.clone(),
            repro_hint: Some(
                "Inspect summary.json, timeline.html, and repro-draft.jsonl.".to_string(),
            ),
        }]
    }
}

/// Detects focus escaping an active modal window and focus left as `none`
/// after closing a modal or panel window.
#[derive(Debug, Default)]
pub struct FocusTrapDetector {
    open_modals: HashSet<u64>,
    modal_escape_streaks: HashMap<u64, usize>,
    reported_modal_traps: HashSet<u64>,
    known_control_window: HashMap<String, u64>,
    pending_close: Option<(u64, WindowRole, u64)>,
}

impl BugDetector for FocusTrapDetector {
    fn id(&self) -> &'static str {
        RULE_FOCUS_TRAP
    }

    fn observe(
        &mut self,
        event: &ShellEvent,
        history: &[ShellEvent],
        config: &ShellHostConfig,
    ) -> Vec<Finding> {
        let mut findings = Vec::new();
        let role = resolve_window_role(event, config);

        match event.kind {
            EventKind::WindowChange => match event.action.as_deref() {
                Some("open") | Some("show") => {
                    if role == Some(WindowRole::Modal) {
                        self.open_modals.insert(event.window);
                        self.modal_escape_streaks.remove(&event.window);
                        self.reported_modal_traps.remove(&event.window);
                    }
                }
                Some("close") | Some("hide") => {
                    self.open_modals.remove(&event.window);
                    self.modal_escape_streaks.remove(&event.window);
                    self.reported_modal_traps.remove(&event.window);
                    let exempted = event
                        .target_id
                        .as_deref()
                        .is_some_and(|id| config.non_modal_overlay_ids.contains(id));
                    if !exempted {
                        if let Some(closing_role @ (WindowRole::Modal | WindowRole::Panel)) = role {
                            self.pending_close = Some((event.window, closing_role, event.seq));
                        }
                    }
                }
                _ => {}
            },
            EventKind::Frame => {
                for node in &event.nodes {
                    self.known_control_window
                        .insert(node.id.clone(), event.window);
                }

                if role == Some(WindowRole::Modal) {
                    self.open_modals.insert(event.window);
                }

                let thresh = frame_threshold(config);
                let mut modal_ids: Vec<u64> = self.open_modals.iter().copied().collect();
                modal_ids.sort_unstable();

                for modal_id in modal_ids {
                    if event.focus_state.is_none() {
                        continue;
                    }
                    let focus_is_none = event.focus_state.as_deref() == Some("none");
                    let wrong_window = event.window != modal_id;
                    let focused_other_window = event.focused_id.as_deref().is_some_and(|fid| {
                        let in_current_nodes = event.nodes.iter().any(|n| n.id == fid);
                        !in_current_nodes
                            && self
                                .known_control_window
                                .get(fid)
                                .is_some_and(|&owner| owner != modal_id)
                    });

                    let escaped = focus_is_none || wrong_window || focused_other_window;
                    if escaped {
                        let streak = self.modal_escape_streaks.entry(modal_id).or_insert(0);
                        *streak += 1;
                        if *streak >= thresh && self.reported_modal_traps.insert(modal_id) {
                            let state = event.focus_state.as_deref().unwrap_or("unknown");
                            let focused = event.focused_id.as_deref().unwrap_or("none");
                            findings.push(Finding {
                                rule_id: RULE_FOCUS_TRAP.to_string(),
                                severity: Severity::Error,
                                title: "Focus escaped active modal window".to_string(),
                                detail: format!(
                                    "Modal window {modal_id} remained open for {streak} consecutive frame(s) while frame window was {} (focus_state={state}, focused_id={focused}).",
                                    event.window
                                ),
                                window: modal_id,
                                window_role: Some(WindowRole::Modal),
                                evidence_seqs: recent_seqs(history, event.seq, 10),
                                control_id: event.focused_id.clone(),
                                repro_hint: Some(format!(
                                    "Keep keyboard focus inside modal window {modal_id} until dismissed."
                                )),
                            });
                        }
                    } else {
                        self.modal_escape_streaks.remove(&modal_id);
                        self.reported_modal_traps.remove(&modal_id);
                    }
                }

                if let Some((closed_win, closed_role, close_seq)) = self.pending_close {
                    if self.open_modals.is_empty() && event.focus_state.as_deref() == Some("none") {
                        let exempted = event
                            .focused_id
                            .as_deref()
                            .is_some_and(|id| config.non_modal_overlay_ids.contains(id))
                            || event
                                .target_id
                                .as_deref()
                                .is_some_and(|id| config.non_modal_overlay_ids.contains(id));
                        if !exempted {
                            let mut evidence = recent_seqs(history, event.seq, 10);
                            if !evidence.contains(&close_seq) {
                                evidence.insert(0, close_seq);
                            }
                            findings.push(Finding {
                                rule_id: RULE_FOCUS_TRAP.to_string(),
                                severity: Severity::Warning,
                                title: "Focus lost after closing overlay window".to_string(),
                                detail: format!(
                                    "After closing {} window {closed_win}, window {} reported focus_state=none with no active modal.",
                                    closed_role.as_str(),
                                    event.window
                                ),
                                window: event.window,
                                window_role: role,
                                evidence_seqs: evidence,
                                control_id: None,
                                repro_hint: Some(format!(
                                    "Restore focus to the invoking control or primary window when closing {} window {closed_win}.",
                                    closed_role.as_str()
                                )),
                            });
                        }
                    }
                    self.pending_close = None;
                }
            }
            _ => {}
        }

        findings
    }
}

/// Detects clickable, enabled, visible controls outside excluded shell regions
/// that remain occluded (`!hit`) or have zero/negative bounds for consecutive frames.
#[derive(Debug, Default)]
pub struct OcclusionZeroBoundsDetector {
    streaks: HashMap<(u64, String), usize>,
    reported: HashSet<(u64, String)>,
}

impl BugDetector for OcclusionZeroBoundsDetector {
    fn id(&self) -> &'static str {
        RULE_OCCLUDED_OR_ZERO_BOUNDS
    }

    fn observe(
        &mut self,
        event: &ShellEvent,
        history: &[ShellEvent],
        config: &ShellHostConfig,
    ) -> Vec<Finding> {
        if event.kind != EventKind::Frame {
            return Vec::new();
        }

        let thresh = frame_threshold(config);
        let role = resolve_window_role(event, config);
        let mut findings = Vec::new();
        let mut active_bad: HashSet<(u64, String)> = HashSet::new();

        for node in &event.nodes {
            if !node.clickable || node.disabled || node.hidden {
                continue;
            }
            if config.occlusion_allowlist.contains(&node.id) {
                continue;
            }
            if config.is_in_shell_region(&node.bounds) {
                continue;
            }

            let zero_bounds = node.bounds.width <= 0.0 || node.bounds.height <= 0.0;
            let occluded = !node.hit;
            if !(occluded || zero_bounds) {
                continue;
            }

            let key = (event.window, node.id.clone());
            active_bad.insert(key.clone());
            let streak = self.streaks.entry(key.clone()).or_insert(0);
            *streak += 1;

            if *streak >= thresh && self.reported.insert(key) {
                let title = if zero_bounds {
                    "Clickable control has zero bounds"
                } else {
                    "Clickable control is occluded"
                };
                findings.push(Finding {
                    rule_id: RULE_OCCLUDED_OR_ZERO_BOUNDS.to_string(),
                    severity: Severity::Warning,
                    title: title.to_string(),
                    detail: format!(
                        "Control '{}' (role={}) on window {} remained {} for {streak} consecutive frame(s) (hit={}, bounds={}x{} at {},{}).",
                        node.id,
                        node.role,
                        event.window,
                        if zero_bounds { "zero-sized" } else { "occluded" },
                        node.hit,
                        node.bounds.width,
                        node.bounds.height,
                        node.bounds.x,
                        node.bounds.y
                    ),
                    window: event.window,
                    window_role: role,
                    evidence_seqs: recent_seqs(history, event.seq, 10),
                    control_id: Some(node.id.clone()),
                    repro_hint: Some(format!(
                        "Check layout bounds and hit-test layering for '#{}'.",
                        node.id
                    )),
                });
            }
        }

        let stale: Vec<(u64, String)> = self
            .streaks
            .keys()
            .filter(|key| key.0 == event.window && !active_bad.contains(*key))
            .cloned()
            .collect();
        for key in stale {
            self.streaks.remove(&key);
            self.reported.remove(&key);
        }

        findings
    }
}

#[derive(Debug, Clone)]
struct PendingClick {
    input_seq: u64,
    control_id: String,
    empty_diff_frames: usize,
}

/// Detects clicks on clickable, enabled controls outside shell regions and
/// `dead_click_allowlist` followed by consecutive frames with `diff_empty == true`.
#[derive(Debug, Default)]
pub struct DeadClickDetector {
    last_nodes: HashMap<u64, HashMap<String, ControlSample>>,
    pending_clicks: HashMap<u64, PendingClick>,
}

impl BugDetector for DeadClickDetector {
    fn id(&self) -> &'static str {
        RULE_DEAD_CLICK
    }

    fn observe(
        &mut self,
        event: &ShellEvent,
        history: &[ShellEvent],
        config: &ShellHostConfig,
    ) -> Vec<Finding> {
        let mut findings = Vec::new();

        match event.kind {
            EventKind::Frame => {
                if !event.nodes.is_empty() {
                    let map = event
                        .nodes
                        .iter()
                        .map(|n| (n.id.clone(), n.clone()))
                        .collect();
                    self.last_nodes.insert(event.window, map);
                }

                let thresh = frame_threshold(config);
                let trigger = if let Some(pending) = self.pending_clicks.get_mut(&event.window) {
                    if event.diff_empty {
                        pending.empty_diff_frames += 1;
                        if pending.empty_diff_frames >= thresh {
                            Some(true)
                        } else {
                            None
                        }
                    } else {
                        Some(false)
                    }
                } else {
                    None
                };

                match trigger {
                    Some(true) => {
                        if let Some(pending) = self.pending_clicks.remove(&event.window) {
                            let mut evidence = recent_seqs(history, event.seq, 10);
                            if !evidence.contains(&pending.input_seq) {
                                evidence.insert(0, pending.input_seq);
                            }
                            findings.push(Finding {
                                rule_id: RULE_DEAD_CLICK.to_string(),
                                severity: Severity::Warning,
                                title: "Click produced no UI change".to_string(),
                                detail: format!(
                                    "Click on '{}' (window {}) was followed by {} consecutive frame(s) with an empty diff.",
                                    pending.control_id,
                                    event.window,
                                    pending.empty_diff_frames
                                ),
                                window: event.window,
                                window_role: resolve_window_role(event, config),
                                evidence_seqs: evidence,
                                control_id: Some(pending.control_id.clone()),
                                repro_hint: Some(format!(
                                    "Verify the click handler and state mutation for '#{}'.",
                                    pending.control_id
                                )),
                            });
                        }
                    }
                    Some(false) => {
                        self.pending_clicks.remove(&event.window);
                    }
                    None => {}
                }
            }
            EventKind::Input => {
                self.pending_clicks.remove(&event.window);

                if event.action.as_deref() != Some("click") {
                    return findings;
                }
                let Some(ref target_id) = event.target_id else {
                    return findings;
                };
                if config.dead_click_allowlist.contains(target_id) {
                    return findings;
                }

                let track = match self
                    .last_nodes
                    .get(&event.window)
                    .and_then(|nodes| nodes.get(target_id))
                {
                    Some(node) => {
                        node.clickable && !node.disabled && !config.is_in_shell_region(&node.bounds)
                    }
                    None => event.target_role.as_deref().is_some_and(is_clickable_role),
                };

                if track {
                    self.pending_clicks.insert(
                        event.window,
                        PendingClick {
                            input_seq: event.seq,
                            control_id: target_id.clone(),
                            empty_diff_frames: 0,
                        },
                    );
                }
            }
            _ => {}
        }

        findings
    }
}
