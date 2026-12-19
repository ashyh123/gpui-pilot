//! Dedicated read-only JSONL follower. Never share its stream with action RPCs.
use super::SocketClient;
use crate::PilotError;
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

fn invalid() -> PilotError {
    PilotError::disconnected("Invalid timeline reply or sequence")
}

/// A connection is bound to its original window. On EOF or loss, explicitly
/// start a fresh timeline. Reconnecting silently could follow another window.
pub struct TimelineReader {
    client: SocketClient,
    window: Option<u64>,
    cursor: Option<u64>,
    last_time: u64,
    closed: bool,
}

impl TimelineReader {
    /// Pass a connected client after hello.
    pub fn new(client: SocketClient, window: Option<u64>) -> Self {
        Self {
            client,
            window,
            cursor: None,
            last_time: 0,
            closed: false,
        }
    }

    /// Block until input, a changed draw, window closure or a heartbeat.
    pub fn read(&mut self) -> Result<Vec<Value>, PilotError> {
        if self.closed {
            return Err(PilotError::disconnected("Timeline ended"));
        }
        self.closed = true;
        let reply = self
            .client
            .call_ui(json!({"op":"timeline","window":self.window,"after":self.cursor}))?;
        let mut seq = self.cursor.unwrap_or(0);
        let dropped = reply["dropped"].as_u64().ok_or_else(invalid)?;
        seq = seq.checked_add(dropped).ok_or_else(invalid)?;
        let mut events = reply["events"].as_array().ok_or_else(invalid)?.clone();
        if events.len() > 128 || (events.is_empty() && (dropped != 0 || self.cursor.is_none())) {
            return Err(invalid());
        }
        let mut ended = false;
        for event in &mut events {
            let window = event["window"].as_u64().ok_or_else(invalid)?;
            let time = event["t_us"].as_u64().ok_or_else(invalid)?;
            seq = seq.checked_add(1).ok_or_else(invalid)?;
            let kind = event["kind"].as_str().ok_or_else(invalid)?;
            if self.window.is_some_and(|id| id != window)
                || event["seq"] != seq
                || time < self.last_time
                || !event["data"].is_object()
                || !event["surface"].is_u64()
                || ended
                || (seq == 1) != (kind == "start")
                || !matches!(
                    (kind, event["source"].as_str()),
                    ("input", Some("platform" | "pilot"))
                        | ("start" | "change" | "closed", Some("gpui"))
                )
            {
                return Err(invalid());
            }
            ended = kind == "closed";
            self.window = Some(window);
            self.last_time = time;
        }
        if reply["cursor"] != seq {
            return Err(invalid());
        }
        if dropped > 0 {
            events[0]["dropped_before"] = json!(dropped);
        }
        self.cursor = Some(seq);
        self.closed = ended;
        Ok(events)
    }
}

const TIMELINE_LEGEND: &str =
    "+ added · − removed · ~ changed · after #N = happened after input event N (ordering only, not causation)";
const TIMELINE_HTML: &str = include_str!("timeline.html");

fn write_headers(md: &mut impl Write, html: &mut impl Write) -> io::Result<()> {
    html.write_all(TIMELINE_HTML.as_bytes())?;
    writeln!(
        md,
        "# GPUI Pilot timeline\n\nTimes are relative to subscription. Input references indicate order only. See [events](timeline.jsonl) for field changes.\n\n{TIMELINE_LEGEND}\n\n| # | ms | Source | Event | Details | After input |\n|---:|---:|---|---|---|---:|"
    )
}

fn log_error(e: io::Error) -> PilotError {
    PilotError::failed(format!(
        "Timeline output (use a fresh --out directory): {e}"
    ))
}

/// Persist each event before emitting it. An interrupted run remains readable.
pub fn follow(
    socket: &Path,
    method: String,
    window: Option<u64>,
    out: &Path,
) -> Result<(), PilotError> {
    let mut client = SocketClient::connect(socket, method)?;
    client.hello()?;
    let mut reader = TimelineReader::new(client, window);
    let first = reader.read()?;
    fs::create_dir_all(out).map_err(log_error)?;
    let create = |name: &str| {
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(out.join(name))
            .map_err(log_error)
    };
    let mut journal = create("timeline.jsonl")?;
    let mut md = create("timeline.md")?;
    let mut html = create("timeline.html")?;
    write_headers(&mut md, &mut html).map_err(log_error)?;
    let mut stdout = io::stdout().lock();
    let mut events = first;
    loop {
        for row in events {
            let line = row.to_string();
            writeln!(journal, "{line}").map_err(log_error)?;
            render_row(&mut md, &mut html, &row).map_err(log_error)?;
            writeln!(stdout, "{line}")
                .and_then(|_| stdout.flush())
                .map_err(log_error)?;
            if row["kind"] == "closed" {
                return Ok(());
            }
        }
        events = reader.read()?;
    }
}

fn summary(row: &Value) -> String {
    let data = &row["data"];
    if data["truncated"] == true {
        return "Oversized event · take a new snapshot".into();
    }
    let mut parts = Vec::new();
    for key in ["action", "button", "key", "target", "layer"] {
        if let Some(s) = data[key].as_str().filter(|s| !s.is_empty()) {
            parts.push(s.to_owned());
        }
    }
    if data["rejected"] == true {
        let reason = data["reason"].as_str().unwrap_or("unknown");
        parts.push(format!("REJECTED ({reason})"));
    }
    if let Some(f) = data["focused"].as_str() {
        parts.push(format!("focus {f}"));
    }
    let diff = &data["diff"];
    for (field, symbol) in [("added", "+"), ("removed", "−"), ("changed", "~")] {
        if let Some(ids) = diff[field].as_array().filter(|ids| !ids.is_empty()) {
            let names = ids
                .iter()
                .take(4)
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let extra = if ids.len() > 4 {
                format!(" … ({} total)", ids.len())
            } else {
                String::new()
            };
            parts.push(format!("{symbol} {names}{extra}"));
        }
    }
    if let Some(state) = diff["state"]
        .as_object()
        .filter(|_| row["kind"] == "change")
    {
        for (field, delta) in state {
            parts.push(format!("{field} {} → {}", delta[0], delta[1]));
        }
    }
    if parts.is_empty() {
        parts.push(row["kind"].as_str().unwrap().to_owned());
    }
    parts.join(" · ")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

// Write complete records individually so interrupted runs need no finalizer.
fn render_row(md: &mut impl Write, html: &mut impl Write, row: &Value) -> io::Result<()> {
    if let Some(n) = row.get("dropped_before") {
        writeln!(md, "| | | | Gap of {n} events | | |")?;
        writeln!(
            html,
            "<aside>Gap of {n} events. Take a new snapshot.</aside>"
        )?;
    }
    let seq = &row["seq"];
    let source = row["source"].as_str().unwrap();
    let kind = row["kind"].as_str().unwrap();
    let ms = row["t_us"].as_u64().unwrap() as f64 / 1000.;
    let text = escape(&summary(row));
    let after = row["after_input"]
        .as_u64()
        .map(|n| n.to_string())
        .unwrap_or_default();
    writeln!(
        md,
        "| {seq} | {ms:.1} | {source} | {kind} | {} | {after} |",
        text.replace('|', "&#124;").replace(['\r', '\n'], " ")
    )?;
    let link = if after.is_empty() {
        String::new()
    } else {
        format!(" <small>after #{after}</small>")
    };
    let class = if row["data"]["rejected"] == true {
        format!("{source} rejected")
    } else {
        source.to_owned()
    };
    let raw = escape(&serde_json::to_string_pretty(row)?);
    writeln!(
        html,
        r#"<details id="e{seq}" class="{class}"><summary><small>#{seq}</small><time>{ms:.1} ms</time><strong>{source}</strong><span>{text}{link}</span></summary><pre>{raw}</pre></details>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_row_marks_rejected_pilot_event_in_markdown_and_html() {
        let row = json!({
            "seq": 3,
            "t_us": 42_500,
            "window": 1,
            "surface": 1,
            "kind": "input",
            "source": "pilot",
            "data": {
                "action": "click",
                "target": "submit-btn",
                "rejected": true,
                "reason": "stale_ref"
            }
        });
        let mut md = Vec::new();
        let mut html = Vec::new();
        render_row(&mut md, &mut html, &row).unwrap();
        let md = String::from_utf8(md).unwrap();
        let html = String::from_utf8(html).unwrap();

        assert!(md.contains("REJECTED (stale_ref)"), "md={md}");
        assert!(md.contains("| 3 | 42.5 | pilot | input |"), "md={md}");
        assert!(md.contains("submit-btn"), "md={md}");
        assert!(html.contains(r#"class="pilot rejected""#), "html={html}");
        assert!(html.contains("REJECTED (stale_ref)"), "html={html}");
    }

    #[test]
    fn write_headers_includes_legend_in_markdown_and_html() {
        let mut md = Vec::new();
        let mut html = Vec::new();
        write_headers(&mut md, &mut html).unwrap();
        let md = String::from_utf8(md).unwrap();
        let html = String::from_utf8(html).unwrap();

        let legend_pos = md
            .find(TIMELINE_LEGEND)
            .expect("timeline.md missing legend");
        let table_pos = md
            .find("| # | ms | Source | Event | Details | After input |")
            .expect("timeline.md missing table header");
        assert!(
            legend_pos < table_pos,
            "legend must appear before markdown table:\n{md}"
        );
        assert!(
            html.contains(TIMELINE_LEGEND),
            "timeline.html missing legend:\n{html}"
        );
    }
}
