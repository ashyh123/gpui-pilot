//! Fixed-capacity event ring buffer, detector runner, and panic-hook integration.

use crate::bundle::BundleWriter;
use crate::detector::{default_detectors, BugDetector, Finding};
use crate::redaction::{redact_event, redact_message, EventKind, ShellEvent};
use crate::shell::ShellHostConfig;
use std::collections::VecDeque;
use std::io;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Collects redacted [`ShellEvent`] items in a bounded ring buffer, evaluates
/// registered [`BugDetector`]s, and exports offline bug bundles on demand.
pub struct BugCollector {
    config: ShellHostConfig,
    ring: VecDeque<ShellEvent>,
    detectors: Vec<Box<dyn BugDetector>>,
    findings: Vec<Finding>,
    last_png: Option<Vec<u8>>,
    next_seq: u64,
}

impl BugCollector {
    /// Creates a collector using [`default_detectors`].
    pub fn new(config: ShellHostConfig) -> Self {
        Self::with_detectors(config, default_detectors())
    }

    /// Creates a collector with a custom list of detectors.
    pub fn with_detectors(config: ShellHostConfig, detectors: Vec<Box<dyn BugDetector>>) -> Self {
        let cap = config.ring_capacity.max(1);
        Self {
            config,
            ring: VecDeque::with_capacity(cap),
            detectors,
            findings: Vec::new(),
            last_png: None,
            next_seq: 1,
        }
    }

    /// Redacts, records, and analyzes an incoming event, returning any new findings.
    pub fn record_event(&mut self, event: ShellEvent) -> Vec<Finding> {
        let mut event = redact_event(event);
        if event.window_role.is_none() {
            event.window_role = self.config.window_role(event.window);
        }
        self.next_seq = self.next_seq.max(event.seq.saturating_add(1));

        let cap = self.config.ring_capacity.max(1);
        while self.ring.len() >= cap {
            self.ring.pop_front();
        }
        self.ring.push_back(event.clone());

        let history: Vec<ShellEvent> = self.ring.iter().cloned().collect();
        let mut emitted = Vec::new();
        for detector in &mut self.detectors {
            emitted.extend(detector.observe(&event, &history, &self.config));
        }
        self.findings.extend(emitted.iter().cloned());
        emitted
    }

    /// Records a host-reported shell error event with a redacted message.
    pub fn record_shell_error(&mut self, window: u64, message: &str) -> Vec<Finding> {
        let event = ShellEvent {
            seq: self.next_seq,
            t_us: epoch_us(),
            window,
            window_role: self.config.window_role(window),
            kind: EventKind::Error,
            source: "shell".to_string(),
            action: None,
            target_id: None,
            target_role: None,
            focus_state: None,
            focused_id: None,
            nodes: Vec::new(),
            state_hash: None,
            diff_empty: false,
            message: Some(message.to_string()),
        };
        self.record_event(event)
    }

    /// Updates the most recently captured PNG frame bytes included in exported bundles.
    pub fn set_last_png(&mut self, png: Option<Vec<u8>>) {
        self.last_png = png;
    }

    /// Returns a cloned snapshot of the current ring-buffer history (oldest first).
    pub fn history(&self) -> Vec<ShellEvent> {
        self.ring.iter().cloned().collect()
    }

    /// Returns all accumulated findings that have not been drained.
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// Removes and returns all accumulated findings.
    pub fn drain_findings(&mut self) -> Vec<Finding> {
        std::mem::take(&mut self.findings)
    }

    /// Exports a self-contained bug bundle for `finding` under `out_root`.
    pub fn export_bundle(&self, out_root: &Path, finding: &Finding) -> io::Result<PathBuf> {
        let history = self.history();
        BundleWriter::write(out_root, finding, &history, self.last_png.as_deref())
    }
}

fn epoch_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

fn format_panic_info(info: &PanicHookInfo<'_>) -> String {
    let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    };

    match info.location() {
        Some(loc) => format!(
            "{payload} at {}:{}:{}",
            loc.file(),
            loc.line(),
            loc.column()
        ),
        None => payload,
    }
}

/// Installs a panic hook that best-effort records a redacted `Panic` event and
/// exports a bug bundle using `try_lock()` (never deadlocking or double-panicking
/// during unwinding), then invokes the previously installed hook.
pub fn install_panic_hook(collector: Arc<Mutex<BugCollector>>, out_root: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let message = redact_message(&format_panic_info(info));
            if let Ok(mut guard) = collector.try_lock() {
                let event = ShellEvent {
                    seq: guard.next_seq,
                    t_us: epoch_us(),
                    window: 0,
                    window_role: None,
                    kind: EventKind::Panic,
                    source: "panic_hook".to_string(),
                    action: None,
                    target_id: None,
                    target_role: None,
                    focus_state: None,
                    focused_id: None,
                    nodes: Vec::new(),
                    state_hash: None,
                    diff_empty: false,
                    message: Some(message),
                };
                let emitted = guard.record_event(event);
                if let Some(finding) = emitted.first() {
                    let _ = guard.export_bundle(&out_root, finding);
                }
            }
        }));
        previous(info);
    }));
}
