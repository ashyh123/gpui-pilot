//! Strongly-typed locator, wait-state, and expectation builders for `gpui-pilot`.

use serde_json::{json, Map, Value};
use std::str::FromStr;
use std::time::Duration;

use crate::protocol::PilotError;

/// Semantic target locator or snapshot ref wrapper matching the `gpui-pilot` wire protocol.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Locator {
    ref_id: Option<String>,
    id: Option<String>,
    role: Option<String>,
    name: Option<String>,
    contains: Option<String>,
    selected: Option<bool>,
    focused: Option<bool>,
    disabled: Option<bool>,
    expanded: Option<bool>,
    clickable: Option<bool>,
    hit: Option<bool>,
    value: Option<String>,
    toggled: Option<String>,
    bounds: Option<[f32; 4]>,
    within: Option<Box<Locator>>,
}

impl Locator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn id(id: impl Into<String>) -> Self {
        Self::new().with_id(id)
    }

    pub fn role(role: impl Into<String>) -> Self {
        Self::new().with_role(role)
    }

    pub fn name(name: impl Into<String>) -> Self {
        Self::new().with_name(name)
    }

    pub fn contains(text: impl Into<String>) -> Self {
        Self::new().with_contains(text)
    }

    pub fn ref_id(ref_id: impl Into<String>) -> Self {
        Self {
            ref_id: Some(ref_id.into()),
            ..Self::default()
        }
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        self.role = Some(role.into());
        self
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_contains(mut self, text: impl Into<String>) -> Self {
        self.contains = Some(text.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = Some(focused);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = Some(disabled);
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn clickable(mut self, clickable: bool) -> Self {
        self.clickable = Some(clickable);
        self
    }

    pub fn hit(mut self, hit: bool) -> Self {
        self.hit = Some(hit);
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn toggled(mut self, toggled: impl Into<String>) -> Self {
        self.toggled = Some(toggled.into());
        self
    }

    pub fn bounds(mut self, bounds: [f32; 4]) -> Self {
        self.bounds = Some(bounds);
        self
    }

    pub fn within(mut self, ancestor: Locator) -> Self {
        self.within = Some(Box::new(ancestor));
        self
    }

    /// Returns true if this locator is a snapshot ref or nests one via `within`.
    pub fn is_ref(&self) -> bool {
        self.ref_id.is_some() || self.within.as_deref().is_some_and(Locator::is_ref)
    }

    fn has_filters(&self) -> bool {
        self.id.is_some()
            || self.role.is_some()
            || self.name.is_some()
            || self.contains.is_some()
            || self.selected.is_some()
            || self.focused.is_some()
            || self.disabled.is_some()
            || self.expanded.is_some()
            || self.clickable.is_some()
            || self.hit.is_some()
            || self.value.is_some()
            || self.toggled.is_some()
            || self.bounds.is_some()
            || self.within.is_some()
    }

    /// Convert this locator into the JSON value accepted by `Session` and the wire protocol.
    pub fn to_value(&self) -> Result<Value, PilotError> {
        if let Some(ref_str) = &self.ref_id {
            if self.has_filters() {
                return Err(PilotError::bad_request(
                    "Locator cannot mix ref_id with selector filters",
                ));
            }
            if ref_str.is_empty() {
                return Err(PilotError::bad_request("Locator ref_id must not be empty"));
            }
            return Ok(Value::String(ref_str.clone()));
        }

        let mut map = Map::new();
        if let Some(v) = &self.id {
            map.insert("id".to_owned(), Value::String(v.clone()));
        }
        if let Some(v) = &self.role {
            map.insert("role".to_owned(), Value::String(v.clone()));
        }
        if let Some(v) = &self.name {
            map.insert("name".to_owned(), Value::String(v.clone()));
        }
        if let Some(v) = &self.contains {
            map.insert("contains".to_owned(), Value::String(v.clone()));
        }
        if let Some(v) = self.selected {
            map.insert("selected".to_owned(), Value::Bool(v));
        }
        if let Some(v) = self.focused {
            map.insert("focused".to_owned(), Value::Bool(v));
        }
        if let Some(v) = self.disabled {
            map.insert("disabled".to_owned(), Value::Bool(v));
        }
        if let Some(v) = self.expanded {
            map.insert("expanded".to_owned(), Value::Bool(v));
        }
        if let Some(v) = self.clickable {
            map.insert("clickable".to_owned(), Value::Bool(v));
        }
        if let Some(v) = self.hit {
            map.insert("hit".to_owned(), Value::Bool(v));
        }
        if let Some(v) = &self.value {
            map.insert("value".to_owned(), Value::String(v.clone()));
        }
        if let Some(v) = &self.toggled {
            map.insert("toggled".to_owned(), Value::String(v.clone()));
        }
        if let Some(b) = self.bounds {
            map.insert("bounds".to_owned(), json!(b));
        }
        if let Some(ancestor) = &self.within {
            map.insert("within".to_owned(), ancestor.to_value()?);
        }

        if map.is_empty() {
            return Err(PilotError::bad_request(
                "Locator must specify a ref_id or at least one filter",
            ));
        }
        Ok(Value::Object(map))
    }
}

impl TryFrom<Locator> for Value {
    type Error = PilotError;

    fn try_from(locator: Locator) -> Result<Self, Self::Error> {
        locator.to_value()
    }
}

impl TryFrom<&Locator> for Value {
    type Error = PilotError;

    fn try_from(locator: &Locator) -> Result<Self, Self::Error> {
        locator.to_value()
    }
}

/// Target states supported by `wait_for`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitState {
    Visible,
    Hidden,
    Focused,
    Enabled,
    Disabled,
    Hit,
}

impl WaitState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::Focused => "focused",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
            Self::Hit => "hit",
        }
    }
}

impl FromStr for WaitState {
    type Err = PilotError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "visible" => Ok(Self::Visible),
            "hidden" => Ok(Self::Hidden),
            "focused" => Ok(Self::Focused),
            "enabled" => Ok(Self::Enabled),
            "disabled" => Ok(Self::Disabled),
            "hit" => Ok(Self::Hit),
            other => {
                let suggestion = if matches!(other, "gone" | "detached" | "invisible") {
                    "; did you mean 'hidden'?"
                } else {
                    ""
                };
                Err(PilotError::bad_request(format!(
                    "Unknown wait state: {other} (expected visible, hidden, focused, enabled, disabled, or hit){suggestion}"
                )))
            }
        }
    }
}

/// Typed builder for `Session::expect_condition`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Expectation {
    layer: Option<String>,
    focus: Option<String>,
    state: Map<String, Value>,
    target: Option<Locator>,
    count: Option<u64>,
    timeout: Option<Duration>,
}

impl Expectation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn layer(mut self, layer: impl Into<String>) -> Self {
        self.layer = Some(layer.into());
        self
    }

    pub fn focus(mut self, focus: impl Into<String>) -> Self {
        self.focus = Some(focus.into());
        self
    }

    pub fn state_eq(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.state.insert(key.into(), value.into());
        self
    }

    pub fn target(mut self, target: Locator) -> Self {
        self.target = Some(target);
        self
    }

    pub fn count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Build the argument map accepted by [`crate::client::Session::expect`].
    pub fn to_args(&self) -> Result<Map<String, Value>, PilotError> {
        let mut args = Map::new();
        if let Some(layer) = &self.layer {
            args.insert("layer".to_owned(), Value::String(layer.clone()));
        }
        if let Some(focus) = &self.focus {
            args.insert("focus".to_owned(), Value::String(focus.clone()));
        }
        if !self.state.is_empty() {
            args.insert("state".to_owned(), Value::Object(self.state.clone()));
        }
        if let Some(target) = &self.target {
            if target.is_ref() {
                return Err(PilotError::bad_request(
                    "Use a selector for expect, not a snapshot ref",
                ));
            }
            args.insert("target".to_owned(), target.to_value()?);
        }
        if let Some(count) = self.count {
            if self.target.is_none() {
                return Err(PilotError::bad_request("count needs a target"));
            }
            args.insert("count".to_owned(), json!(count));
        }
        if args.is_empty() {
            return Err(PilotError::bad_request(
                "Expectation must specify state, layer, focus, or target",
            ));
        }
        if let Some(timeout) = self.timeout {
            args.insert("timeout".to_owned(), json!(timeout.as_secs_f64()));
        }
        Ok(args)
    }
}
