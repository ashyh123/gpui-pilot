//! Structured shell events and privacy/secret redaction helpers.

use gpui_pilot::protocol::{RegionBounds, WindowRole};
use serde::{Deserialize, Serialize};

/// Placeholder substituted for redacted secret values in messages.
pub const REDACTED_VALUE: &str = "[REDACTED]";

/// Placeholder substituted for password control identifiers.
pub const REDACTED_PASSWORD_TARGET: &str = "[password-redacted]";

/// Category of an event captured in the shell ring buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Input,
    Frame,
    WindowChange,
    Error,
    Panic,
}

/// Lightweight snapshot of a single control observed in a frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlSample {
    pub id: String,
    pub role: String,
    pub clickable: bool,
    pub disabled: bool,
    pub hit: bool,
    pub bounds: RegionBounds,
    pub hidden: bool,
}

/// Redactable event captured from a Native Shell host.
///
/// By construction this struct carries no plaintext text-input payload field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellEvent {
    pub seq: u64,
    pub t_us: u64,
    pub window: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_role: Option<WindowRole>,
    pub kind: EventKind,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<ControlSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_hash: Option<u64>,
    #[serde(default)]
    pub diff_empty: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Returns true if a control represents a password input based on role or id.
pub(crate) fn is_password_target(target_role: Option<&str>, target_id: Option<&str>) -> bool {
    target_role.is_some_and(|role| role.eq_ignore_ascii_case("PasswordInput"))
        || target_id.is_some_and(|id| id.to_ascii_lowercase().contains("password"))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "token"
            | "password"
            | "passwd"
            | "secret"
            | "api_key"
            | "apikey"
            | "authorization"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "x-api-key"
    ) || lower.ends_with("_token")
        || lower.ends_with("_password")
        || lower.ends_with("_secret")
        || lower.ends_with("_api_key")
        || lower.ends_with("-token")
        || lower.ends_with("-secret")
        || lower.ends_with("-api-key")
}

fn is_value_end(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'&' | b';' | b',' | b'"' | b'\'' | b')' | b']' | b'}' | b'#'
        )
}

fn skip_auth_scheme(msg: &str, start: usize) -> usize {
    let rest = &msg.as_bytes()[start..];
    for scheme in [b"bearer ".as_slice(), b"basic ".as_slice()] {
        if rest.len() > scheme.len()
            && rest[..scheme.len()].eq_ignore_ascii_case(scheme)
            && !is_value_end(rest[scheme.len()])
        {
            let mut idx = start + scheme.len();
            let bytes = msg.as_bytes();
            while idx < bytes.len() && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
                idx += 1;
            }
            return idx;
        }
    }
    start
}

/// Redacts secret-like key/value pairs and query parameters (case-insensitive)
/// such as `token=...`, `password=...`, `secret=...`, `api_key=...`, and
/// `authorization=...` while preserving surrounding non-sensitive context.
pub fn redact_message(msg: &str) -> String {
    let bytes = msg.as_bytes();
    let mut out = String::with_capacity(msg.len());
    let mut i = 0;

    while i < bytes.len() {
        if is_ident_byte(bytes[i]) {
            let mut key_end = i;
            while key_end < bytes.len() && is_ident_byte(bytes[key_end]) {
                key_end += 1;
            }
            let key = &msg[i..key_end];
            let mut sep = key_end;
            while sep < bytes.len() && (bytes[sep] == b' ' || bytes[sep] == b'\t') {
                sep += 1;
            }

            let is_kv_sep = sep < bytes.len()
                && (bytes[sep] == b'='
                    || (bytes[sep] == b':' && (sep + 1 >= bytes.len() || bytes[sep + 1] != b':')));

            if is_secret_key(key) && is_kv_sep {
                out.push_str(&msg[i..=sep]);
                let mut val_start = sep + 1;
                while val_start < bytes.len()
                    && (bytes[val_start] == b' ' || bytes[val_start] == b'\t')
                {
                    out.push(bytes[val_start] as char);
                    val_start += 1;
                }

                if val_start < bytes.len() && matches!(bytes[val_start], b'"' | b'\'') {
                    let quote = bytes[val_start];
                    out.push(quote as char);
                    let mut v = val_start + 1;
                    while v < bytes.len() {
                        if bytes[v] == b'\\' && v + 1 < bytes.len() {
                            v += 2;
                            continue;
                        }
                        if bytes[v] == quote {
                            break;
                        }
                        v += 1;
                    }
                    if v > val_start + 1 {
                        out.push_str(REDACTED_VALUE);
                    }
                    if v < bytes.len() && bytes[v] == quote {
                        out.push(quote as char);
                        i = v + 1;
                    } else {
                        i = v;
                    }
                } else {
                    let scan_start = if key.eq_ignore_ascii_case("authorization") {
                        skip_auth_scheme(msg, val_start)
                    } else {
                        val_start
                    };
                    let mut v = scan_start;
                    while v < bytes.len() && !is_value_end(bytes[v]) {
                        v += 1;
                    }
                    if v > val_start {
                        out.push_str(REDACTED_VALUE);
                    }
                    i = v;
                }
            } else {
                out.push_str(key);
                i = key_end;
            }
        } else {
            let ch = msg[i..].chars().next().expect("i < bytes.len()");
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

fn sanitize_action(action: String) -> String {
    let trimmed = action.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() > 4
        && bytes[..4].eq_ignore_ascii_case(b"type")
        && matches!(bytes[4], b':' | b'=' | b' ' | b'\t')
    {
        return "type".to_string();
    }
    action
}

/// Applies privacy and secret redaction to a [`ShellEvent`] before storage,
/// detection, or bundle serialization.
pub fn redact_event(mut event: ShellEvent) -> ShellEvent {
    event.action = event.action.map(sanitize_action);
    if is_password_target(event.target_role.as_deref(), event.target_id.as_deref()) {
        event.target_id = Some(REDACTED_PASSWORD_TARGET.to_string());
        event.message = None;
    } else {
        event.message = event.message.as_deref().map(redact_message);
    }
    event
}
