//! Wire protocol, guard tokens, selector matching, frame exposure, diffs, and assertions.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};

pub mod code {
    pub const BAD_REQUEST: &str = "bad_request";
    pub const STALE_REF: &str = "stale_ref";
    pub const FAILED: &str = "failed";
    pub const DISCONNECTED: &str = "disconnected";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotError {
    pub code: &'static str,
    pub message: String,
}

impl PilotError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            code: code::BAD_REQUEST,
            message: msg.into(),
        }
    }

    pub fn stale_ref(msg: impl Into<String>) -> Self {
        Self {
            code: code::STALE_REF,
            message: msg.into(),
        }
    }

    pub fn failed(msg: impl Into<String>) -> Self {
        Self {
            code: code::FAILED,
            message: msg.into(),
        }
    }

    pub fn disconnected(msg: impl Into<String>) -> Self {
        Self {
            code: code::DISCONNECTED,
            message: msg.into(),
        }
    }
}

impl fmt::Display for PilotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PilotError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionGuard {
    pub surface: u64,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    ListWindows {},
    Observe {
        #[serde(default)]
        capture: bool,
    },
    Press {
        key: String,
    },
    Type {
        text: String,
    },
    Hover {},
    Click {
        #[serde(default)]
        right: bool,
        #[serde(default)]
        double: bool,
    },
    Drag {
        dx: f32,
        dy: f32,
    },
    Scroll {
        dx: f32,
        dy: f32,
    },
    Resize {
        width: f32,
        height: f32,
    },
}

/// High-level semantic role of a host window for Native Shell automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowRole {
    Primary,
    Panel,
    Modal,
}

impl WindowRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Panel => "panel",
            Self::Modal => "modal",
        }
    }
}

/// Kind of non-GPUI region hosted inside or alongside a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellRegionKind {
    WebView,
    Terminal,
    NativeMenu,
    NativeDialog,
    Custom,
}

/// Axis-aligned logical bounds in window coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RegionBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RegionBounds {
    /// Returns true when `(x, y)` lies inside `[x, x + width) × [y, y + height)`.
    pub fn contains_point(&self, x: f64, y: f64) -> bool {
        if self.width <= 0.0 || self.height <= 0.0 {
            return false;
        }
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// Returns true when two non-empty half-open bounds overlap.
    pub fn intersects(&self, other: &RegionBounds) -> bool {
        if self.width <= 0.0 || self.height <= 0.0 || other.width <= 0.0 || other.height <= 0.0 {
            return false;
        }
        self.x < other.x + other.width
            && self.x + self.width > other.x
            && self.y < other.y + other.height
            && self.y + self.height > other.y
    }
}

/// Non-GPUI region exposed by a host window for exclusion and shell-aware checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellRegion {
    pub id: String,
    pub kind: ShellRegionKind,
    pub bounds: RegionBounds,
}

pub const ACTIONS: &[&str] = &[
    "hover", "click", "type", "press", "drag", "resize", "scroll",
];

pub const TYPEABLE_ROLES: &[&str] = &["TextInput", "MultilineTextInput", "SearchInput"];

pub fn is_typeable_role(role: &str) -> bool {
    TYPEABLE_ROLES.contains(&role)
}

/// Convert AccessKit physical-pixel bounds into logical viewport-clamped `[x, y, w, h]`.
pub fn scale_accesskit_bounds(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    scale_factor: f32,
    view_w: f32,
    view_h: f32,
) -> Option<[f32; 4]> {
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return None;
    }
    let scale = f64::from(scale_factor.max(1.0));
    let cx0 = ((x0 / scale) as f32).max(0.0);
    let cy0 = ((y0 / scale) as f32).max(0.0);
    let cx1 = ((x1 / scale) as f32).min(view_w.max(0.0));
    let cy1 = ((y1 / scale) as f32).min(view_h.max(0.0));
    let w = cx1 - cx0;
    let h = cy1 - cy0;
    (w > 0.0 && h > 0.0).then_some([cx0, cy0, w, h])
}

/// Whether layout gave a node no area at all.
///
/// Call this with unclipped AccessKit bounds. Clipped bounds are also empty for healthy
/// controls that are merely scrolled out of view.
pub fn is_zero_sized(x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    [x0, y0, x1, y1].iter().all(|v| v.is_finite()) && (x1 <= x0 || y1 <= y0)
}

pub const WAIT_STATES: &[&str] = &["visible", "hidden", "focused", "enabled", "disabled", "hit"];

pub const FILTERS: &[&str] = &[
    "id",
    "role",
    "name",
    "selected",
    "focused",
    "disabled",
    "expanded",
    "value",
    "toggled",
    "clickable",
    "hit",
    "within",
    "contains",
    "bounds",
];

/// Stable across identical repaints, invalidated by layout, identity, focus, or state changes.
pub fn token(value: &impl Hash) -> String {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

/// Strip backend guard tokens and internal keys, assigning revision-scoped snapshot refs.
pub fn expose(frame: &Value, revision: u64, session: &str) -> Value {
    let Some(obj) = frame.as_object() else {
        return frame.clone();
    };
    let raw_nodes = obj
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut refs: HashMap<&str, String> = HashMap::with_capacity(raw_nodes.len());
    for (i, n) in raw_nodes.iter().enumerate() {
        if let Some(key) = n.get("key").and_then(Value::as_str) {
            refs.insert(key, format!("u{session}{revision}.{i}"));
        }
    }

    let mut exposed_nodes = Vec::with_capacity(raw_nodes.len());
    for n in raw_nodes {
        let Some(nmap) = n.as_object() else {
            continue;
        };
        let mut item = Map::new();
        for (k, v) in nmap {
            if matches!(k.as_str(), "token" | "key" | "children" | "focus_key") {
                continue;
            }
            item.insert(k.clone(), v.clone());
        }
        if let Some(key) = nmap.get("key").and_then(Value::as_str) {
            if let Some(r) = refs.get(key) {
                item.insert("ref".to_string(), Value::String(r.clone()));
            }
        }
        if let Some(children) = nmap.get("children").and_then(Value::as_array) {
            let mapped: Vec<Value> = children
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|c| refs.get(c).cloned().map(Value::String))
                .collect();
            if !mapped.is_empty() {
                item.insert("children".to_string(), Value::Array(mapped));
            }
        }
        exposed_nodes.push(Value::Object(item));
    }

    let mut out = obj.clone();
    out.insert("nodes".to_string(), Value::Array(exposed_nodes));
    out.insert("revision".to_string(), json!(revision));
    Value::Object(out)
}

/// Returns true if the target is a snapshot ref string or nests one via `within`.
pub fn has_ref(target: &Value) -> bool {
    match target {
        Value::String(_) => true,
        Value::Object(map) => map.get("within").is_some_and(has_ref),
        _ => false,
    }
}

fn node_id(node: &Value) -> Option<&str> {
    node.get("ref")
        .or_else(|| node.get("key"))
        .and_then(Value::as_str)
}

// Validate even in an empty tree. A malformed negative assertion must never
// succeed simply because there are no candidates to evaluate the filter on.
fn validate_selector(target: &Value) -> Result<(), PilotError> {
    let Some(fields) = target.as_object().filter(|fields| !fields.is_empty()) else {
        return Err(PilotError::bad_request("Expected a nonempty selector"));
    };
    for (key, value) in fields {
        let valid = match key.as_str() {
            "within" => match value.as_str() {
                Some(s) => !s.is_empty(),
                None => {
                    validate_selector(value)?;
                    true
                }
            },
            "role" | "id" | "contains" => value.as_str().is_some_and(|s| !s.is_empty()),
            "name" | "value" | "toggled" => value.is_string(),
            "bounds" => value
                .as_array()
                .is_some_and(|a| a.len() == 4 && a.iter().all(Value::is_number)),
            "selected" | "focused" | "disabled" | "expanded" | "clickable" | "hit" => {
                value.is_boolean()
            }
            _ => false,
        };
        if !valid {
            return Err(PilotError::bad_request(format!(
                "Invalid selector field: {key}"
            )));
        }
    }
    Ok(())
}

// JSON callers commonly send integral coordinates without a decimal point.
// Never round large integer identities through f64.
fn equal_value(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal_value(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| equal_value(v, w)))
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() != b.is_f64() => {
            let integer = if a.is_f64() { b } else { a };
            integer
                .as_i64()
                .is_some_and(|i| i.unsigned_abs() < (1 << 53))
                && a.as_f64() == b.as_f64()
        }
        _ => actual == expected,
    }
}

/// Match nodes by snapshot ref string or semantic selector object.
pub fn find(nodes: &[Value], target: &Value) -> Result<Vec<Value>, PilotError> {
    if let Some(ref_str) = target.as_str() {
        let found: Vec<Value> = nodes
            .iter()
            .filter(|n| n.get("ref").and_then(Value::as_str) == Some(ref_str))
            .cloned()
            .collect();
        if found.is_empty() {
            return Err(PilotError::stale_ref("stale_ref: observe again"));
        }
        return Ok(found);
    }

    validate_selector(target)?;
    let selector = target.as_object().unwrap();
    let pool: Vec<Value> = if let Some(within) = selector.get("within") {
        let parents = find(nodes, within)?;
        if parents.is_empty() {
            return Ok(Vec::new());
        }
        if parents.len() != 1 {
            return Err(PilotError::bad_request("Expected one ancestor"));
        }
        let by_ref: HashMap<&str, &Value> = nodes
            .iter()
            .filter_map(|n| node_id(n).map(|r| (r, n)))
            .collect();
        let mut pending: Vec<String> = parents[0]
            .get("children")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(r) = pending.pop() {
            if seen.insert(r.clone()) {
                if let Some(child_node) = by_ref.get(r.as_str()) {
                    if let Some(grandchildren) =
                        child_node.get("children").and_then(Value::as_array)
                    {
                        for gc in grandchildren.iter().filter_map(Value::as_str) {
                            pending.push(gc.to_owned());
                        }
                    }
                }
            }
        }
        nodes
            .iter()
            .filter(|n| node_id(n).is_some_and(|r| seen.contains(r)))
            .cloned()
            .collect()
    } else {
        nodes.to_vec()
    };

    let matched = pool
        .into_iter()
        .filter(|n| {
            selector.iter().all(|(key, expected)| {
                if key == "within" {
                    return true;
                }
                if key == "contains" {
                    let Some(needle) = expected.as_str() else {
                        return false;
                    };
                    if needle.is_empty() {
                        return false;
                    }
                    return ["name", "value"].into_iter().any(|field| {
                        n.get(field)
                            .and_then(Value::as_str)
                            .is_some_and(|text| text.contains(needle))
                    });
                }
                if key == "disabled" {
                    let actual = n.get("disabled").cloned().unwrap_or(Value::Bool(false));
                    return actual == *expected;
                }
                n.get(key)
                    .is_some_and(|actual| equal_value(actual, expected))
            })
        })
        .collect();
    Ok(matched)
}

/// Diff two raw frames (keyed by `(surface, key)`), omitting internal volatile fields.
pub fn diff(before: &Value, after: &Value) -> Value {
    fn index(frame: &Value) -> BTreeMap<(u64, String), &Value> {
        let surface = frame.get("surface").and_then(Value::as_u64).unwrap_or(0);
        let mut map = BTreeMap::new();
        if let Some(nodes) = frame.get("nodes").and_then(Value::as_array) {
            for n in nodes {
                if let Some(k) = n.get("key").and_then(Value::as_str) {
                    map.insert((surface, k.to_owned()), n);
                }
            }
        }
        map
    }

    let old = index(before);
    let new = index(after);

    let mut details = Vec::new();
    let mut changed = Vec::new();
    for (key, b) in &new {
        if let Some(a) = old.get(key) {
            let (Some(ao), Some(bo)) = (a.as_object(), b.as_object()) else {
                continue;
            };
            let all_keys: BTreeSet<&str> = ao
                .keys()
                .chain(bo.keys())
                .map(String::as_str)
                .filter(|k| !matches!(*k, "children" | "token" | "focus_key"))
                .collect();
            let mut fields = Map::new();
            for k in all_keys {
                let av = ao.get(k).cloned().unwrap_or(Value::Null);
                let bv = bo.get(k).cloned().unwrap_or(Value::Null);
                if av != bv {
                    fields.insert(k.to_owned(), json!([av, bv]));
                }
            }
            if !fields.is_empty() || a.get("children") != b.get("children") {
                changed.push(b.get("id").cloned().unwrap_or(Value::Null));
            }
            if !fields.is_empty() {
                details.push(json!({
                    "id": b.get("id").cloned().unwrap_or(Value::Null),
                    "fields": Value::Object(fields),
                }));
            }
        }
    }

    let added: Vec<Value> = new
        .iter()
        .filter(|(k, _)| !old.contains_key(*k))
        .map(|(_, n)| n.get("id").cloned().unwrap_or(Value::Null))
        .collect();
    let removed: Vec<Value> = old
        .iter()
        .filter(|(k, _)| !new.contains_key(*k))
        .map(|(_, n)| n.get("id").cloned().unwrap_or(Value::Null))
        .collect();

    let mut state_diff = Map::new();
    if let (Some(bs), Some(as_)) = (
        before.get("state").and_then(Value::as_object),
        after.get("state").and_then(Value::as_object),
    ) {
        for k in bs.keys().chain(as_.keys()) {
            if bs.get(k) != as_.get(k) {
                state_diff.insert(k.clone(), json!([bs.get(k), as_.get(k)]));
            }
        }
    }

    let mut out = Map::new();
    out.insert("added".to_owned(), Value::Array(added));
    out.insert("removed".to_owned(), Value::Array(removed));
    out.insert("changed".to_owned(), Value::Array(changed));
    out.insert("changes".to_owned(), Value::Array(details));
    out.insert("state".to_owned(), Value::Object(state_diff));

    for k in ["layer", "focus", "window", "surface"] {
        let bv = before.get(k).cloned().unwrap_or(Value::Null);
        let av = after.get(k).cloned().unwrap_or(Value::Null);
        if bv != av {
            out.insert(k.to_owned(), json!([bv, av]));
        }
    }

    Value::Object(out)
}

/// Build an `expect` condition and effective selector for `wait_for(target, state)`.
pub fn wait_for_condition(target: &Value, state: &str) -> Result<(Value, Value), PilotError> {
    if has_ref(target) {
        return Err(PilotError::bad_request(
            "Use a selector for wait_for, not a snapshot ref",
        ));
    }
    validate_selector(target)?;
    let selector = target.as_object().unwrap();
    if !WAIT_STATES.contains(&state) {
        return Err(PilotError::bad_request(format!(
            "state must be one of: {}",
            WAIT_STATES.join(", ")
        )));
    }

    let mut effective = selector.clone();
    let condition = match state {
        "visible" => json!({ "target": Value::Object(effective.clone()) }),
        "hidden" => json!({ "target": Value::Object(effective.clone()), "count": 0 }),
        "focused" => {
            if let Some(existing) = effective.get("focused") {
                if existing != &Value::Bool(true) {
                    return Err(PilotError::bad_request(
                        "wait_for state \"focused\" conflicts with selector focused value",
                    ));
                }
            }
            effective.insert("focused".to_owned(), Value::Bool(true));
            json!({ "target": Value::Object(effective.clone()) })
        }
        "enabled" | "disabled" | "hit" => {
            let (field, expected) = match state {
                "enabled" => ("disabled", false),
                "disabled" => ("disabled", true),
                _ => ("hit", true),
            };
            if let Some(existing) = effective.get(field) {
                if existing != &Value::Bool(expected) {
                    return Err(PilotError::bad_request(format!(
                        "wait_for state \"{state}\" conflicts with selector {field} value"
                    )));
                }
            }
            effective.insert(field.to_owned(), Value::Bool(expected));
            json!({ "target": Value::Object(effective.clone()) })
        }
        _ => unreachable!(),
    };
    Ok((condition, Value::Object(effective)))
}

/// Validate the entire assertion before a side effect, without requiring
/// a future target to exist in the current tree.
pub fn validate_condition(condition: &Value) -> Result<(), PilotError> {
    let Some(cond) = condition.as_object() else {
        return Err(PilotError::bad_request(
            "Expected state, layer, focus or target",
        ));
    };
    const ALLOWED: &[&str] = &["state", "layer", "focus", "target", "count"];
    if cond.is_empty() || cond.keys().any(|k| !ALLOWED.contains(&k.as_str())) {
        return Err(PilotError::bad_request(
            "Expected state, layer, focus or target",
        ));
    }
    if cond.contains_key("count") && !cond.contains_key("target") {
        return Err(PilotError::bad_request("count needs a target"));
    }

    if cond.get("count").is_some_and(|value| !value.is_u64()) {
        return Err(PilotError::bad_request(
            "count must be a non-negative integer",
        ));
    }
    if let Some(target) = cond.get("target") {
        if has_ref(target) {
            return Err(PilotError::bad_request(
                "Use a selector for expect, not a snapshot ref",
            ));
        }
        validate_selector(target)?;
    }
    for key in ["layer", "focus"] {
        if cond.get(key).is_some_and(|v| !v.is_string()) {
            return Err(PilotError::bad_request(format!("{key} must be a string")));
        }
    }
    if cond
        .get("state")
        .is_some_and(|v| !v.as_object().is_some_and(|s| !s.is_empty()))
    {
        return Err(PilotError::bad_request("Expected nonempty state assertion"));
    }
    Ok(())
}

/// Evaluate an assertion against the current frame.
pub fn matches(frame: &Value, condition: &Value) -> Result<bool, PilotError> {
    validate_condition(condition)?;
    let cond = condition.as_object().unwrap();
    let frame_nodes = frame
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    for (key, expected) in cond {
        match key.as_str() {
            "state" => {
                let Some(exp_state) = expected.as_object() else {
                    return Err(PilotError::bad_request("Unknown or empty state assertion"));
                };
                let frame_state = frame
                    .get("state")
                    .and_then(Value::as_object)
                    .ok_or_else(|| PilotError::bad_request("Unknown or empty state assertion"))?;
                if exp_state.is_empty() || exp_state.keys().any(|k| !frame_state.contains_key(k)) {
                    return Err(PilotError::bad_request("Unknown or empty state assertion"));
                }
                if exp_state
                    .iter()
                    .any(|(k, v)| !equal_value(&frame_state[k], v))
                {
                    return Ok(false);
                }
            }
            "target" => {
                let found = find(frame_nodes, expected)?;
                if let Some(expected_count) = cond.get("count").and_then(Value::as_u64) {
                    if found.len() as u64 != expected_count {
                        return Ok(false);
                    }
                } else if found.is_empty() {
                    return Ok(false);
                }
            }
            "count" => {}
            other => {
                if frame.get(other) != Some(expected) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn nonempty_str<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    node.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn build_parent_map<'a>(
    nodes: &'a [Value],
) -> (HashMap<&'a str, &'a Value>, HashMap<&'a str, &'a str>) {
    let mut by_id: HashMap<&'a str, &'a Value> = HashMap::with_capacity(nodes.len());
    let mut parent_of: HashMap<&'a str, &'a str> = HashMap::new();
    for node in nodes {
        if let Some(id) = node_id(node) {
            by_id.insert(id, node);
            if let Some(children) = node.get("children").and_then(Value::as_array) {
                for child in children.iter().filter_map(Value::as_str) {
                    parent_of.entry(child).or_insert(id);
                }
            }
        }
    }
    (by_id, parent_of)
}

fn nearest_ancestor<'a>(
    node: &Value,
    by_id: &HashMap<&'a str, &'a Value>,
    parent_of: &HashMap<&'a str, &'a str>,
    require_id: bool,
) -> Option<&'a Value> {
    let mut cursor = node_id(node)?;
    let mut visited: HashSet<&str> = HashSet::new();
    visited.insert(cursor);
    while let Some(&parent_id) = parent_of.get(cursor) {
        if !visited.insert(parent_id) {
            break;
        }
        let parent = by_id.get(parent_id).copied()?;
        let has_id = nonempty_str(parent, "id").is_some();
        let has_name = nonempty_str(parent, "name").is_some();
        if (require_id && has_id) || (!require_id && (has_id || has_name)) {
            return Some(parent);
        }
        cursor = parent_id;
    }
    None
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn format_node_label(node: &Value, include_ref: bool) -> String {
    let mut out = String::new();
    if include_ref {
        if let Some(r) = nonempty_str(node, "ref") {
            out.push('[');
            out.push_str(r);
            out.push_str("] ");
        }
    }
    match (nonempty_str(node, "role"), nonempty_str(node, "id")) {
        (Some(role), Some(id)) => {
            out.push_str(role);
            out.push('#');
            out.push_str(id);
        }
        (Some(role), None) => out.push_str(role),
        (None, Some(id)) => {
            out.push('#');
            out.push_str(id);
        }
        (None, None) => out.push_str("Node"),
    }
    if let Some(name) = nonempty_str(node, "name") {
        out.push(' ');
        out.push_str(&serde_json::to_string(&truncate_label(name, 40)).unwrap_or_default());
    }
    out
}

fn push_unique(vec: &mut Vec<String>, item: String) {
    if !vec.contains(&item) {
        vec.push(item);
    }
}

fn format_within_example(container_id: &str, target: &Value) -> String {
    let cid =
        serde_json::to_string(container_id).unwrap_or_else(|_| format!(r#""{container_id}""#));
    let mut parts = vec![format!(r#""within":{{"id":{cid}}}"#)];
    if let Some(obj) = target.as_object() {
        for (k, v) in obj {
            if k != "within" {
                if let (Ok(kj), Ok(vj)) = (serde_json::to_string(k), serde_json::to_string(v)) {
                    parts.push(format!("{kj}:{vj}"));
                }
            }
        }
    } else {
        parts.push("...".to_owned());
    }
    format!("{{{}}}", parts.join(","))
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

fn is_substring_pair(a: &str, b: &str) -> bool {
    let shorter = a.chars().count().min(b.chars().count());
    shorter >= 2 && (a.contains(b) || b.contains(a))
}

fn is_close_typo(a: &str, b: &str) -> bool {
    let len_a = a.chars().count();
    let len_b = b.chars().count();
    len_a >= 3 && len_b >= 3 && len_a.abs_diff(len_b) <= 2 && edit_distance(a, b) <= 2
}

/// Format an actionable error message when a target matches 0 or multiple nodes.
pub fn format_target_error(nodes: &[Value], found: &[Value], target: &Value) -> String {
    let header = format!("Expected one visible target, found {}", found.len());
    if found.len() == 1 {
        return header;
    }

    let (by_id, parent_of) = build_parent_map(nodes);
    let mut lines = vec![header];

    if found.len() > 1 {
        lines.push("candidates:".to_owned());
        for node in found.iter().take(5) {
            let mut entry = format!("  - {}", format_node_label(node, true));
            if let Some(anc) = nearest_ancestor(node, &by_id, &parent_of, false) {
                entry.push_str(&format!(" (in {})", format_node_label(anc, false)));
            }
            lines.push(entry);
        }
        if found.len() > 5 {
            lines.push(format!("  - ... and {} more", found.len() - 5));
        }

        let mut distinct_container_ids = Vec::new();
        let mut distinct_names = Vec::new();
        for node in found {
            if let Some(anc) = nearest_ancestor(node, &by_id, &parent_of, true) {
                if let Some(id) = nonempty_str(anc, "id") {
                    push_unique(&mut distinct_container_ids, id.to_owned());
                }
            }
            if let Some(name) = nonempty_str(node, "name") {
                push_unique(&mut distinct_names, name.to_owned());
            }
        }

        if distinct_container_ids.len() >= 2 {
            let examples: Vec<String> = distinct_container_ids
                .iter()
                .take(3)
                .map(|id| format_within_example(id, target))
                .collect();
            lines.push(format!(
                "hint: disambiguate with within: {}",
                examples.join(" or ")
            ));
        }
        if distinct_names.len() >= 2 {
            let examples: Vec<String> = distinct_names
                .iter()
                .take(3)
                .map(|n| {
                    format!(
                        r#""name": {}"#,
                        serde_json::to_string(n).unwrap_or_else(|_| format!(r#""{n}""#))
                    )
                })
                .collect();
            lines.push(format!(
                "hint: disambiguate by adding {}",
                examples.join(" or ")
            ));
        }
        if let Some(first_ref) = found.iter().find_map(|n| nonempty_str(n, "ref")) {
            lines.push(format!(
                "hint: or target the latest snapshot ref directly (e.g. \"{first_ref}\")"
            ));
        }
        return lines.join("\n");
    }

    // found.is_empty(): surface up to 3 closest candidates and likely causes.
    let selector = target.as_object();
    let want_id = nonempty_str(target, "id").map(str::to_ascii_lowercase);
    let want_name = nonempty_str(target, "name").map(str::to_ascii_lowercase);
    let want_contains = nonempty_str(target, "contains").map(str::to_ascii_lowercase);
    let want_role = nonempty_str(target, "role");
    let want_disabled = selector.and_then(|s| s.get("disabled").and_then(Value::as_bool));
    let want_hit = selector.and_then(|s| s.get("hit").and_then(Value::as_bool));
    let want_focused = selector.and_then(|s| s.get("focused").and_then(Value::as_bool));
    let has_within = selector.is_some_and(|s| s.contains_key("within"));

    let mut ranked: Vec<(i32, usize, &Value, Vec<&'static str>)> = Vec::new();
    for (idx, node) in nodes.iter().enumerate() {
        let mut score = 0i32;
        let mut reasons: Vec<&'static str> = Vec::new();
        let mut exact_text_match = false;

        if target.is_null() {
            if nonempty_str(node, "role").is_some_and(is_typeable_role) {
                score += 30;
                if node.get("focused").and_then(Value::as_bool) == Some(true) {
                    score += 20;
                } else {
                    reasons.push("not focused");
                }
            }
        } else {
            if let (Some(want), Some(actual)) = (want_id.as_deref(), nonempty_str(node, "id")) {
                let actual_lower = actual.to_ascii_lowercase();
                if actual_lower == want {
                    score += 100;
                    exact_text_match = true;
                } else if is_substring_pair(&actual_lower, want) {
                    score += 60;
                    reasons.push("partial id");
                } else if is_close_typo(&actual_lower, want) {
                    score += 45;
                    reasons.push("similar id");
                }
            }

            if let Some(actual) = nonempty_str(node, "name") {
                let actual_lower = actual.to_ascii_lowercase();
                if let Some(want) = want_name.as_deref() {
                    if actual_lower == want {
                        score += 80;
                        exact_text_match = true;
                    } else if is_substring_pair(&actual_lower, want) {
                        score += 50;
                        reasons.push("partial name");
                    } else if is_close_typo(&actual_lower, want) {
                        score += 35;
                        reasons.push("similar name");
                    }
                }
                if let Some(needle) = want_contains.as_deref() {
                    if actual_lower.contains(needle) {
                        score += 50;
                        exact_text_match = true;
                    }
                }
            }

            if let Some(want) = want_role {
                if nonempty_str(node, "role") == Some(want) {
                    score += 20;
                    if score == 20 {
                        reasons.push("same role");
                    }
                }
            }
        }

        if score == 0 {
            continue;
        }

        let is_disabled = node.get("disabled").and_then(Value::as_bool) == Some(true);
        if is_disabled && want_disabled != Some(true) {
            reasons.push("disabled");
        } else if !is_disabled && want_disabled == Some(true) {
            reasons.push("enabled");
        }
        if node.get("hit").and_then(Value::as_bool) == Some(false) && want_hit != Some(false) {
            reasons.push("hit=false");
        }
        if want_focused == Some(true) && node.get("focused").and_then(Value::as_bool) != Some(true)
        {
            reasons.push("focused=false");
        }
        if has_within && exact_text_match {
            reasons.push("outside within");
        }

        ranked.push((score, idx, node, reasons));
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(3);

    if ranked.is_empty() {
        if nodes.is_empty() {
            lines.push("hint: UI tree is empty; call snapshot/observe again".to_owned());
        } else {
            lines.push(
                "hint: no similar controls found; call snapshot/observe to inspect the current UI tree"
                    .to_owned(),
            );
        }
        return lines.join("\n");
    }

    let mut saw_disabled = false;
    let mut saw_hit_false = false;
    let mut saw_unfocused = false;
    let mut saw_outside_within = false;
    lines.push("candidates:".to_owned());
    for (_, _, node, reasons) in &ranked {
        saw_disabled |= reasons.contains(&"disabled");
        saw_hit_false |= reasons.contains(&"hit=false");
        saw_unfocused |= reasons.contains(&"focused=false") || reasons.contains(&"not focused");
        saw_outside_within |= reasons.contains(&"outside within");
        let mut entry = format!("  - {}", format_node_label(node, true));
        if let Some(anc) = nearest_ancestor(node, &by_id, &parent_of, false) {
            entry.push_str(&format!(" (in {})", format_node_label(anc, false)));
        }
        if !reasons.is_empty() {
            entry.push_str(&format!(" [{}]", reasons.join(", ")));
        }
        lines.push(entry);
    }

    let mut hints = Vec::new();
    if saw_disabled {
        hints.push("hint: matching control is disabled; wait for it to become enabled or satisfy its precondition");
    }
    if saw_hit_false {
        hints.push("hint: matching control has hit=false (occluded, scrolled off-screen, or covered by an overlay)");
    }
    if saw_unfocused {
        hints.push("hint: matching control is not focused; focus it before retrying");
    }
    if saw_outside_within {
        hints.push("hint: matching control exists outside the specified within container");
    }
    if hints.is_empty() {
        hints.push("hint: check selector spelling/filters or re-observe to use a current ref");
    }
    for hint in hints.into_iter().take(2) {
        lines.push(hint.to_owned());
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_accepts_integral_coordinates_but_preserves_subpixels_and_large_ids() {
        let frame = json!({"nodes":[{"role":"Window","bounds":[0.0,0.0,800.0,560.0]}],
                           "state":{"offset":[0.0,12.5]}});
        assert!(matches(
            &frame,
            &json!({"target":{"bounds":[0,0,800,560]},"state":{"offset":[0,12.5]}})
        )
        .unwrap());
        assert!(!matches(&frame, &json!({"target":{"bounds":[0,0,800.5,560]}})).unwrap());
        assert!(!equal_value(
            &json!(9007199254740993u64),
            &json!(9007199254740992.0)
        ));
    }

    #[test]
    fn token_tracks_identity_geometry_and_focus_across_repaints() {
        let node = json!({"key":"53", "name":"Twin", "bounds":[12,8,75,20], "focused":false});
        let guard = token(&node);
        assert_eq!(guard, token(&node.clone()));
        for (key, replacement) in [
            ("key", json!("78")),
            ("name", json!("Renamed")),
            ("bounds", json!([12, 8, 74, 20])),
            ("focused", json!(true)),
        ] {
            let mut changed = node.clone();
            changed[key] = replacement;
            assert_ne!(guard, token(&changed), "{key}");
        }
    }

    #[test]
    fn operations_reject_raw_coordinates_and_unexpected_arguments() {
        for params in [
            json!({"op":"click", "x":1, "y":2}),
            json!({"op":"hover", "x":10}),
            json!({"op":"drag", "dx":1}),
            json!({"op":"type", "text":123}),
            json!({"op":"navigate", "url":"about:blank"}),
        ] {
            assert!(
                serde_json::from_value::<Operation>(params.clone()).is_err(),
                "expected error for {params}"
            );
        }
    }

    #[test]
    fn expose_strips_private_fields_and_remaps_children() {
        let frame = json!({
            "surface": 1,
            "nodes": [
                {"key": "1", "id": "root", "name": "", "token": "abc", "focus_key": [null], "children": ["2"]},
                {"key": "2", "id": "btn", "name": "OK", "token": "def", "children": []}
            ]
        });
        let exposed = expose(&frame, 3, "s1.");
        let nodes = exposed["nodes"].as_array().unwrap();
        assert_eq!(exposed["revision"], 3);
        assert_eq!(nodes[0]["ref"], "us1.3.0");
        assert_eq!(nodes[1]["ref"], "us1.3.1");
        assert_eq!(nodes[0]["children"], json!(["us1.3.1"]));
        assert!(nodes[0].get("token").is_none());
        assert!(nodes[0].get("key").is_none());
        assert!(nodes[0].get("focus_key").is_none());
        assert!(nodes[1].get("children").is_none());
    }

    #[test]
    fn find_supports_within_contains_and_disabled_default() {
        let nodes = vec![
            json!({"ref": "r0", "id": "panel", "role": "Group", "name": "Left", "children": ["r1"]}),
            json!({"ref": "r1", "id": "save", "role": "Button", "name": "Save draft"}),
            json!({"ref": "r2", "id": "other", "role": "Button", "name": "Save copy", "disabled": true}),
        ];
        let in_panel = find(
            &nodes,
            &json!({"within": {"id": "panel"}, "contains": "Save", "disabled": false}),
        )
        .unwrap();
        assert_eq!(in_panel.len(), 1);
        assert_eq!(in_panel[0]["id"], "save");

        assert!(find(&nodes, &json!({"within": {"role": "Button"}})).is_err());
        assert!(find(&nodes, &json!("missing")).is_err());
    }

    #[test]
    fn find_contains_matches_name_or_value_and_rejects_empty_or_non_string() {
        let nodes = vec![
            json!({"ref": "r0", "id": "input-state", "role": "TextInput", "name": "Note", "value": "hello gpui-component"}),
            json!({"ref": "r1", "id": "submitted", "role": "Label", "name": "Submitted: hello gpui-component"}),
            json!({"ref": "r2", "id": "other", "role": "Button", "name": "Cancel", "value": "dismiss"}),
            json!({"ref": "r3", "id": "numeric", "role": "Slider", "name": "Volume", "value": 42}),
        ];

        let by_name = find(&nodes, &json!({"contains": "Note"})).unwrap();
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0]["ref"], "r0");

        let by_value = find(&nodes, &json!({"contains": "gpui-component"})).unwrap();
        assert_eq!(by_value.len(), 2);
        assert_eq!(by_value[0]["ref"], "r0");
        assert_eq!(by_value[1]["ref"], "r1");

        let by_value_only = find(
            &nodes,
            &json!({"role": "TextInput", "contains": "hello gpui-component"}),
        )
        .unwrap();
        assert_eq!(by_value_only.len(), 1);
        assert_eq!(by_value_only[0]["ref"], "r0");

        assert!(find(&nodes, &json!({"contains": "not-present"}))
            .unwrap()
            .is_empty());
        assert_eq!(
            find(&nodes, &json!({"contains": ""})).unwrap_err().code,
            code::BAD_REQUEST
        );
        assert_eq!(
            find(&nodes, &json!({"contains": 42})).unwrap_err().code,
            code::BAD_REQUEST
        );
    }

    #[test]
    fn diff_ignores_volatile_fields_and_reports_state_and_layer_changes() {
        let before = json!({
            "surface": 1,
            "layer": "primary",
            "focus": "page",
            "state": {"tab_count": 1, "url": "a"},
            "nodes": [
                {"key": "1", "id": "tab-1", "name": "A", "token": "t1", "children": ["2"]},
                {"key": "2", "id": "old", "name": "Old", "token": "t2", "children": []}
            ]
        });
        let after = json!({
            "surface": 1,
            "layer": "overlay",
            "focus": "bar",
            "state": {"tab_count": 2, "url": "a"},
            "nodes": [
                {"key": "1", "id": "tab-1", "name": "A+", "token": "t9", "children": ["3"]},
                {"key": "3", "id": "new", "name": "New", "token": "t3", "children": []}
            ]
        });
        let d = diff(&before, &after);
        assert_eq!(d["added"], json!(["new"]));
        assert_eq!(d["removed"], json!(["old"]));
        assert_eq!(d["changed"], json!(["tab-1"]));
        assert_eq!(d["layer"], json!(["primary", "overlay"]));
        assert_eq!(d["focus"], json!(["page", "bar"]));
        assert_eq!(d["state"], json!({"tab_count": [1, 2]}));
        let fields = d["changes"][0]["fields"].as_object().unwrap();
        assert!(fields.contains_key("name"));
        assert!(!fields.contains_key("token"));
        assert!(!fields.contains_key("children"));
    }

    #[test]
    fn matches_validates_state_count_and_forbids_refs() {
        let frame = json!({
            "layer": "primary",
            "focus": "page",
            "state": {"tab_count": 2},
            "nodes": [
                {"key": "1", "ref": "r1", "id": "t1", "role": "Tab", "name": "One"},
                {"key": "2", "ref": "r2", "id": "t2", "role": "Tab", "name": "Two"}
            ]
        });
        assert!(matches(
            &frame,
            &json!({"state": {"tab_count": 2}, "target": {"role": "Tab"}, "count": 2})
        )
        .unwrap());
        assert!(!matches(&frame, &json!({"target": {"role": "Tab"}, "count": 1})).unwrap());
        assert!(matches(&frame, &json!({"count": 1})).is_err());
        assert!(matches(&frame, &json!({"state": {"unknown": 1}})).is_err());
        assert!(matches(&frame, &json!({"target": "r1"})).is_err());
    }

    #[test]
    fn wait_for_condition_covers_all_states_and_rejects_invalid_inputs() {
        let base = json!({"id": "save", "role": "Button"});

        let (cond, eff) = wait_for_condition(&base, "visible").unwrap();
        assert_eq!(eff, base);
        assert_eq!(cond, json!({"target": {"id": "save", "role": "Button"}}));

        let (cond, eff) = wait_for_condition(&base, "hidden").unwrap();
        assert_eq!(eff, base);
        assert_eq!(
            cond,
            json!({"target": {"id": "save", "role": "Button"}, "count": 0})
        );

        let (cond, eff) = wait_for_condition(&base, "focused").unwrap();
        assert_eq!(eff["focused"], true);
        assert_eq!(cond["target"]["focused"], true);

        let (cond, eff) = wait_for_condition(&base, "enabled").unwrap();
        assert_eq!(eff["disabled"], false);
        assert_eq!(cond["target"]["disabled"], false);

        let (cond, eff) = wait_for_condition(&base, "disabled").unwrap();
        assert_eq!(eff["disabled"], true);
        assert_eq!(cond["target"]["disabled"], true);

        let (cond, eff) = wait_for_condition(&base, "hit").unwrap();
        assert_eq!(eff["hit"], true);
        assert_eq!(cond["target"]["hit"], true);

        // Matching explicit values are allowed.
        assert!(wait_for_condition(&json!({"id": "x", "focused": true}), "focused").is_ok());
        assert!(wait_for_condition(&json!({"id": "x", "disabled": false}), "enabled").is_ok());
        assert!(wait_for_condition(&json!({"id": "x", "disabled": true}), "disabled").is_ok());
        assert!(wait_for_condition(&json!({"id": "x", "hit": true}), "hit").is_ok());

        // Ref rejection (direct and nested via within).
        assert_eq!(
            wait_for_condition(&json!("u1.0"), "visible")
                .unwrap_err()
                .code,
            code::BAD_REQUEST
        );
        assert_eq!(
            wait_for_condition(&json!({"within": "u1.0", "role": "Button"}), "visible")
                .unwrap_err()
                .code,
            code::BAD_REQUEST
        );

        // Unknown state, empty selector, non-object selector, and unknown filter key.
        assert!(wait_for_condition(&base, "clickable").is_err());
        assert!(wait_for_condition(&json!({}), "visible").is_err());
        assert!(wait_for_condition(&json!(123), "visible").is_err());
        assert!(wait_for_condition(&json!({"bogus": true}), "visible").is_err());

        // Conflicting selector keys.
        assert!(wait_for_condition(&json!({"id": "x", "focused": false}), "focused").is_err());
        assert!(wait_for_condition(&json!({"id": "x", "disabled": true}), "enabled").is_err());
        assert!(wait_for_condition(&json!({"id": "x", "disabled": false}), "disabled").is_err());
        assert!(wait_for_condition(&json!({"id": "x", "hit": false}), "hit").is_err());
    }

    #[test]
    fn list_windows_deserializes_and_disconnected_error_uses_code() {
        let op: Operation = serde_json::from_value(json!({ "op": "list_windows" })).unwrap();
        assert!(matches!(op, Operation::ListWindows {}));
        assert!(
            serde_json::from_value::<Operation>(json!({ "op": "list_windows", "extra": 1 }))
                .is_err()
        );

        let err = PilotError::disconnected("peer closed connection");
        assert_eq!(err.code, code::DISCONNECTED);
        assert_eq!(err.message, "peer closed connection");
        assert_eq!(err.to_string(), "disconnected: peer closed connection");
    }

    #[test]
    fn matches_within_works_on_raw_and_exposed_three_level_frames() {
        let raw_with_child = json!({
            "ready": true,
            "surface": 1,
            "frame": 1,
            "layer": "primary",
            "focus": "page",
            "state": {},
            "nodes": [
                { "key": "1", "id": "grandparent", "role": "Window", "name": "GP", "children": ["2"] },
                { "key": "2", "id": "parent", "role": "Group", "name": "P", "children": ["3"] },
                { "key": "3", "id": "child", "role": "Button", "name": "Go", "children": [] }
            ]
        });
        let raw_without_child = json!({
            "ready": true,
            "surface": 1,
            "frame": 2,
            "layer": "primary",
            "focus": "page",
            "state": {},
            "nodes": [
                { "key": "1", "id": "grandparent", "role": "Window", "name": "GP", "children": ["2"] },
                { "key": "2", "id": "parent", "role": "Group", "name": "P", "children": [] }
            ]
        });

        let nested_target = json!({
            "id": "child",
            "within": { "id": "parent", "within": { "id": "grandparent" } }
        });
        let count_one = json!({ "target": nested_target.clone(), "count": 1 });
        let count_zero = json!({ "target": nested_target.clone(), "count": 0 });

        let exposed_with_child = expose(&raw_with_child, 1, "s.");
        let exposed_without_child = expose(&raw_without_child, 2, "s.");

        for frame in [&raw_with_child, &exposed_with_child] {
            assert!(matches(frame, &count_one).unwrap());
            assert!(!matches(frame, &count_zero).unwrap());
        }
        for frame in [&raw_without_child, &exposed_without_child] {
            assert!(!matches(frame, &count_one).unwrap());
            assert!(matches(frame, &count_zero).unwrap());
        }
    }

    #[test]
    fn validate_selector_rejects_empty_within_string() {
        let err = validate_condition(&json!({
            "target": { "role": "Button", "within": "" }
        }))
        .unwrap_err();
        assert_eq!(err.code, code::BAD_REQUEST);

        let nested_err = validate_condition(&json!({
            "target": { "role": "Button", "within": { "within": "" } }
        }))
        .unwrap_err();
        assert_eq!(nested_err.code, code::BAD_REQUEST);
    }

    #[test]
    fn action_guard_accepts_optional_id_and_rejects_unknown_fields() {
        let minimal: ActionGuard = serde_json::from_value(json!({
            "surface": 7,
            "token": "abc"
        }))
        .unwrap();
        assert_eq!(minimal.id, None);
        assert!(serde_json::to_value(&minimal).unwrap().get("id").is_none());

        let with_id: ActionGuard = serde_json::from_value(json!({
            "surface": 7,
            "token": "abc",
            "id": "submit-btn"
        }))
        .unwrap();
        assert_eq!(with_id.id.as_deref(), Some("submit-btn"));

        for invalid in [
            json!({ "surface": 7, "token": "abc", "extra": true }),
            json!({ "surface": 7, "token": "abc", "state": {} }),
            json!({ "surface": 7 }),
            json!({ "token": "abc" }),
        ] {
            assert!(
                serde_json::from_value::<ActionGuard>(invalid.clone()).is_err(),
                "expected error for {invalid}"
            );
        }
    }

    #[test]
    fn native_shell_types_round_trip_serde() {
        for (role, expected) in [
            (WindowRole::Primary, "primary"),
            (WindowRole::Panel, "panel"),
            (WindowRole::Modal, "modal"),
        ] {
            assert_eq!(role.as_str(), expected);
            let encoded = serde_json::to_value(role).unwrap();
            assert_eq!(encoded, json!(expected));
            assert_eq!(serde_json::from_value::<WindowRole>(encoded).unwrap(), role);
        }

        for (kind, expected) in [
            (ShellRegionKind::WebView, "web_view"),
            (ShellRegionKind::Terminal, "terminal"),
            (ShellRegionKind::NativeMenu, "native_menu"),
            (ShellRegionKind::NativeDialog, "native_dialog"),
            (ShellRegionKind::Custom, "custom"),
        ] {
            let encoded = serde_json::to_value(kind).unwrap();
            assert_eq!(encoded, json!(expected));
            assert_eq!(
                serde_json::from_value::<ShellRegionKind>(encoded).unwrap(),
                kind
            );
        }

        let region = ShellRegion {
            id: "webview-main".to_owned(),
            kind: ShellRegionKind::WebView,
            bounds: RegionBounds {
                x: 10.0,
                y: 20.5,
                width: 800.0,
                height: 600.0,
            },
        };
        let encoded = serde_json::to_value(&region).unwrap();
        assert_eq!(
            encoded,
            json!({
                "id": "webview-main",
                "kind": "web_view",
                "bounds": { "x": 10.0, "y": 20.5, "width": 800.0, "height": 600.0 }
            })
        );
        assert_eq!(
            serde_json::from_value::<ShellRegion>(encoded).unwrap(),
            region
        );
    }

    #[test]
    fn region_bounds_geometry_handles_edges_and_non_positive_dims() {
        let rect = RegionBounds {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
        };
        assert!(rect.contains_point(10.0, 20.0));
        assert!(rect.contains_point(50.0, 40.0));
        assert!(rect.contains_point(109.999, 69.999));
        // Half-open upper bounds are excluded.
        assert!(!rect.contains_point(110.0, 40.0));
        assert!(!rect.contains_point(50.0, 70.0));
        assert!(!rect.contains_point(9.999, 40.0));
        assert!(!rect.contains_point(50.0, 19.999));

        let overlapping = RegionBounds {
            x: 100.0,
            y: 60.0,
            width: 20.0,
            height: 20.0,
        };
        assert!(rect.intersects(&overlapping));
        assert!(overlapping.intersects(&rect));

        let touching_right = RegionBounds {
            x: 110.0,
            y: 20.0,
            width: 20.0,
            height: 50.0,
        };
        assert!(!rect.intersects(&touching_right));
        assert!(!touching_right.intersects(&rect));

        let disjoint = RegionBounds {
            x: 200.0,
            y: 200.0,
            width: 10.0,
            height: 10.0,
        };
        assert!(!rect.intersects(&disjoint));

        for degenerate in [
            RegionBounds {
                x: 10.0,
                y: 20.0,
                width: 0.0,
                height: 50.0,
            },
            RegionBounds {
                x: 10.0,
                y: 20.0,
                width: 100.0,
                height: 0.0,
            },
            RegionBounds {
                x: 10.0,
                y: 20.0,
                width: -5.0,
                height: 50.0,
            },
            RegionBounds {
                x: 10.0,
                y: 20.0,
                width: 100.0,
                height: -1.0,
            },
        ] {
            assert!(!degenerate.contains_point(10.0, 20.0));
            assert!(!degenerate.contains_point(8.0, 20.0));
            assert!(!degenerate.intersects(&rect));
            assert!(!rect.intersects(&degenerate));
        }
    }

    #[test]
    fn zero_sized_ignores_offscreen_and_non_finite_bounds() {
        assert!(is_zero_sized(10.0, 10.0, 10.0, 30.0));
        assert!(is_zero_sized(10.0, 10.0, 90.0, 10.0));
        // Scrolled out of view, but laid out normally.
        assert!(!is_zero_sized(10.0, -500.0, 90.0, -470.0));
        assert!(!is_zero_sized(f64::NAN, 0.0, 0.0, 0.0));
    }

    #[test]
    fn scale_accesskit_bounds_scales_and_clamps_to_viewport() {
        // Retina 2x physical pixels inside 800x600 logical viewport.
        assert_eq!(
            scale_accesskit_bounds(100.0, 200.0, 500.0, 400.0, 2.0, 800.0, 600.0),
            Some([50.0, 100.0, 200.0, 100.0])
        );
        // Partially outside viewport is clamped/intersected.
        assert_eq!(
            scale_accesskit_bounds(-40.0, 20.0, 160.0, 1300.0, 2.0, 800.0, 600.0),
            Some([0.0, 10.0, 80.0, 590.0])
        );
        // scale_factor <= 0 or NaN clamps to 1.0 instead of dividing by zero/negative.
        for bad_scale in [0.0_f32, -2.0, f32::NAN] {
            assert_eq!(
                scale_accesskit_bounds(10.0, 20.0, 110.0, 70.0, bad_scale, 800.0, 600.0),
                Some([10.0, 20.0, 100.0, 50.0])
            );
        }
        // Outside viewport, inverted, empty, or non-finite rects return None.
        assert_eq!(
            scale_accesskit_bounds(1700.0, 0.0, 1800.0, 100.0, 2.0, 800.0, 600.0),
            None
        );
        assert_eq!(
            scale_accesskit_bounds(100.0, 20.0, 50.0, 80.0, 1.0, 800.0, 600.0),
            None
        );
        assert_eq!(
            scale_accesskit_bounds(10.0, 20.0, 10.0, 80.0, 1.0, 800.0, 600.0),
            None
        );
        assert_eq!(
            scale_accesskit_bounds(f64::NAN, 0.0, 100.0, 100.0, 2.0, 800.0, 600.0),
            None
        );
        assert_eq!(
            scale_accesskit_bounds(0.0, 0.0, f64::INFINITY, 100.0, 2.0, 800.0, 600.0),
            None
        );
    }
}
