//! Offline bug-bundle writer (`summary.json`, `timeline.html`, `final.png`, `repro-draft.jsonl`).

use crate::detector::Finding;
use crate::redaction::{
    is_password_target, redact_event, redact_message, EventKind, ShellEvent,
    REDACTED_PASSWORD_TARGET,
};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const REDACTED_INPUT: &str = "<REDACTED_INPUT>";
static BUNDLE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Writes self-contained offline bug-capture bundles.
pub struct BundleWriter;

impl BundleWriter {
    /// Writes a new bundle directory under `out_root` containing:
    /// - `summary.json`
    /// - `timeline.html`
    /// - `final.png` (only when `last_png` is `Some`; otherwise `capture_skipped: true`)
    /// - `repro-draft.jsonl`
    pub fn write(
        out_root: &Path,
        finding: &Finding,
        history: &[ShellEvent],
        last_png: Option<&[u8]>,
    ) -> io::Result<PathBuf> {
        fs::create_dir_all(out_root)?;
        let dir = create_unique_bundle_dir(out_root, &finding.rule_id)?;

        let redacted_history: Vec<ShellEvent> = history.iter().cloned().map(redact_event).collect();
        let safe_title = redact_message(&finding.title);
        let safe_detail = redact_message(&finding.detail);
        let safe_repro_hint = finding.repro_hint.as_deref().map(redact_message);
        let safe_control_id = finding.control_id.as_deref().map(|id| {
            if id.to_ascii_lowercase().contains("password") {
                REDACTED_PASSWORD_TARGET.to_string()
            } else {
                id.to_string()
            }
        });
        let capture_skipped = last_png.is_none();

        let summary = json!({
            "rule_id": finding.rule_id,
            "severity": finding.severity,
            "title": safe_title,
            "detail": safe_detail,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "window": finding.window,
            "window_role": finding.window_role,
            "capture_skipped": capture_skipped,
            "evidence_seqs": finding.evidence_seqs,
            "control_id": safe_control_id,
            "repro_hint": safe_repro_hint,
        });
        let summary_bytes = serde_json::to_vec_pretty(&summary)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        fs::write(dir.join("summary.json"), summary_bytes)?;

        if let Some(png) = last_png {
            fs::write(dir.join("final.png"), png)?;
        }

        let html = render_timeline_html(
            finding,
            &safe_title,
            &safe_detail,
            safe_control_id.as_deref(),
            safe_repro_hint.as_deref(),
            capture_skipped,
            &redacted_history,
        );
        fs::write(dir.join("timeline.html"), html)?;

        let repro_jsonl = render_repro_draft_jsonl(&redacted_history)?;
        fs::write(dir.join("repro-draft.jsonl"), repro_jsonl)?;

        Ok(dir)
    }
}

fn create_unique_bundle_dir(out_root: &Path, rule_id: &str) -> io::Result<PathBuf> {
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let slug = sanitize_rule_id(rule_id);

    let first = out_root.join(format!("bug-bundle-{epoch_ms}-{slug}"));
    match fs::create_dir(&first) {
        Ok(()) => return Ok(first),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }

    loop {
        let suffix = BUNDLE_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = out_root.join(format!("bug-bundle-{epoch_ms}-{slug}-{suffix}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
}

fn sanitize_rule_id(rule_id: &str) -> String {
    let mut out = String::with_capacity(rule_id.len().min(64));
    for ch in rule_id.chars() {
        if out.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "finding".to_string()
    } else {
        trimmed.to_string()
    }
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_timeline_html(
    finding: &Finding,
    title: &str,
    detail: &str,
    control_id: Option<&str>,
    repro_hint: Option<&str>,
    capture_skipped: bool,
    history: &[ShellEvent],
) -> String {
    let mut html = String::new();
    let role_str = finding
        .window_role
        .map(|r| r.as_str())
        .unwrap_or("unspecified");
    let evidence_str = finding
        .evidence_seqs
        .iter()
        .map(|seq| seq.to_string())
        .collect::<Vec<_>>()
        .join(", ");

    let _ = write!(
        html,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{title_esc}</title>\n<style>\nbody {{ font-family: -apple-system, BlinkMacSystemFont, sans-serif; margin: 24px; color: #1f2328; background: #fff; }}\nh1 {{ margin: 0 0 8px; font-size: 20px; }}\n.meta {{ margin: 0 0 16px; color: #57606a; font-size: 13px; }}\ntable {{ width: 100%; border-collapse: collapse; font-size: 13px; }}\nth, td {{ border: 1px solid #d0d7de; padding: 6px 8px; text-align: left; vertical-align: top; }}\nth {{ background: #f6f8fa; }}\nimg {{ max-width: 100%; border: 1px solid #d0d7de; margin: 12px 0; }}\npre {{ background: #f6f8fa; padding: 10px; overflow-x: auto; }}\n</style>\n</head>\n<body>\n<h1>{title_esc}</h1>\n<p class=\"meta\">Rule: <code>{rule_esc}</code> | Severity: <strong>{sev_esc}</strong> | Window: {window} ({role_esc}) | Platform: {os}/{arch} | Capture skipped: {capture_skipped}</p>\n<pre>{detail_esc}</pre>\n<p class=\"meta\">Evidence seqs: {evidence_esc} | Control: {control_esc}</p>\n",
        title_esc = html_escape(title),
        rule_esc = html_escape(&finding.rule_id),
        sev_esc = html_escape(finding.severity.as_str()),
        window = finding.window,
        role_esc = html_escape(role_str),
        os = html_escape(std::env::consts::OS),
        arch = html_escape(std::env::consts::ARCH),
        capture_skipped = capture_skipped,
        detail_esc = html_escape(detail),
        evidence_esc = html_escape(&evidence_str),
        control_esc = html_escape(control_id.unwrap_or("-")),
    );

    if let Some(hint) = repro_hint {
        let _ = writeln!(html, "<p class=\"meta\">Hint: {}</p>", html_escape(hint));
    }

    if !capture_skipped {
        html.push_str("<img src=\"final.png\" alt=\"Final captured frame\">\n");
    }

    html.push_str(
        "<h2>Timeline</h2>\n<table>\n<thead><tr><th>Seq</th><th>t_us</th><th>Win</th><th>Kind</th><th>Source</th><th>Action</th><th>Target</th><th>Focus</th><th>Diff Empty</th><th>Message</th></tr></thead>\n<tbody>\n",
    );

    for ev in history {
        let kind = match ev.kind {
            EventKind::Input => "input",
            EventKind::Frame => "frame",
            EventKind::WindowChange => "window_change",
            EventKind::Error => "error",
            EventKind::Panic => "panic",
        };
        let _ = writeln!(
            html,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            ev.seq,
            ev.t_us,
            ev.window,
            kind,
            html_escape(&ev.source),
            html_escape(ev.action.as_deref().unwrap_or("")),
            html_escape(ev.target_id.as_deref().unwrap_or("")),
            html_escape(ev.focus_state.as_deref().unwrap_or("")),
            ev.diff_empty,
            html_escape(ev.message.as_deref().unwrap_or("")),
        );
    }

    html.push_str("</tbody>\n</table>\n</body>\n</html>\n");
    html
}

fn render_repro_draft_jsonl(history: &[ShellEvent]) -> io::Result<String> {
    let mut lines = Vec::new();

    for ev in history {
        if ev.kind != EventKind::Input {
            continue;
        }
        if is_password_target(ev.target_role.as_deref(), ev.target_id.as_deref()) {
            continue;
        }
        let Some(action) = ev.action.as_deref() else {
            continue;
        };
        let op = action.to_ascii_lowercase();

        let step: Value = match op.as_str() {
            "type" => match ev.target_id.as_deref() {
                Some(id) => json!({
                    "op": "type",
                    "target": { "id": id },
                    "text": REDACTED_INPUT,
                }),
                None => json!({
                    "op": "type",
                    "text": REDACTED_INPUT,
                }),
            },
            "click" | "press" | "hover" => match ev.target_id.as_deref() {
                Some(id) => json!({
                    "op": op,
                    "target": { "id": id },
                }),
                None => json!({ "op": op }),
            },
            _ => continue,
        };

        let line = serde_json::to_string(&step)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        lines.push(line);
    }

    if lines.is_empty() {
        Ok(String::new())
    } else {
        let mut out = lines.join("\n");
        out.push('\n');
        Ok(out)
    }
}
