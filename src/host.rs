//! Host adapter trait for exposing a GPUI application's primary window and optional overlay.

use serde_json::Value;

use crate::protocol::PilotError;

pub struct OverlaySurface {
    pub layer: &'static str,
    pub window: crate::gpui::AnyWindowHandle,
}

pub struct HostSurface {
    pub primary: crate::gpui::AnyWindowHandle,
    pub overlay: Option<OverlaySurface>,
    pub state: Value,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct WindowInfo {
    pub window: u64,
    pub kind: String,
    pub title: String,
    pub focused: bool,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_role: Option<String>,
}

pub trait UiReviewHost: Send + Sync + 'static {
    fn surface(&self, cx: &crate::gpui::App) -> Result<HostSurface, PilotError>;

    /// Name reported for the main surface when no overlay receives input.
    fn primary_layer(&self) -> &'static str {
        "primary"
    }

    /// State identifying the view receiving an action. Hosts with frequently
    /// changing telemetry should return only the stable identity fields.
    fn guard_context(&self, state: &Value) -> Value {
        state.clone()
    }

    /// Explicitly opt in non-sensitive business state for persistent timelines.
    /// Omit URLs, titles, user-entered text, paths and private identifiers.
    fn timeline_state(&self, _state: &Value) -> Value {
        serde_json::json!({})
    }

    /// Non-GPUI regions (e.g. embedded WebViews, terminal canvases, OS native menus)
    /// that automated actions and bug-capture detectors should exclude.
    fn shell_regions(&self, _cx: &crate::gpui::App) -> Vec<crate::protocol::ShellRegion> {
        Vec::new()
    }

    fn list_windows(&self, cx: &crate::gpui::App) -> Vec<WindowInfo> {
        let Ok(surface) = self.surface(cx) else {
            return Vec::new();
        };
        let window = surface.primary.window_id().as_u64();
        let focused = cx.active_window().is_some_and(|a| a == surface.primary);
        vec![WindowInfo {
            window,
            kind: "primary".to_owned(),
            title: String::new(),
            focused,
            active: true,
            window_role: None,
        }]
    }

    fn surface_for_window(
        &self,
        window_id: Option<u64>,
        cx: &crate::gpui::App,
    ) -> Result<HostSurface, PilotError> {
        let surface = self.surface(cx)?;
        if let Some(id) = window_id {
            if surface.primary.window_id().as_u64() != id {
                return Err(PilotError::stale_ref(
                    "Requested window is no longer available. List windows again.",
                ));
            }
        }
        Ok(surface)
    }

    fn focus_kind(
        &self,
        view: &crate::gpui::AnyView,
        window: &crate::gpui::Window,
        cx: &crate::gpui::App,
    ) -> &'static str;
}

/// Filter `window_stack()` to handles still alive in `cx.windows()`, preserving front-to-back order.
/// On macOS, `MacWindow::drop()` defers `[NSWindow close]` onto the foreground executor, so
/// `orderedWindows` can still contain a window after GPUI has removed it from `cx.windows()`.
fn order_live_window_ids<T: Copy, K: Copy + Eq + std::hash::Hash>(
    open: Vec<T>,
    stack: Option<Vec<T>>,
    id_of: impl Fn(&T) -> K,
) -> Vec<T> {
    let Some(stack) = stack else {
        return open;
    };
    let live: std::collections::HashSet<K> = open.iter().map(&id_of).collect();
    let mut ordered: Vec<T> = stack
        .into_iter()
        .filter(|h| live.contains(&id_of(h)))
        .collect();
    let mut seen: std::collections::HashSet<K> = ordered.iter().map(&id_of).collect();
    for handle in open {
        let id = id_of(&handle);
        if seen.insert(id) {
            ordered.push(handle);
        }
    }
    ordered
}

fn live_windows(cx: &crate::gpui::App) -> Vec<crate::gpui::AnyWindowHandle> {
    order_live_window_ids(cx.windows(), cx.window_stack(), |h| h.window_id())
}

/// Zero-boilerplate [`UiReviewHost`] enumerating open GPUI windows via `window_stack()`,
/// intersected with `cx.windows()` to exclude windows already removed by GPUI.
#[derive(Debug, Default, Clone, Copy)]
pub struct SimpleHost;

impl UiReviewHost for SimpleHost {
    fn surface(&self, cx: &crate::gpui::App) -> Result<HostSurface, PilotError> {
        let primary = live_windows(cx)
            .into_iter()
            .next()
            .ok_or_else(|| PilotError::failed("No open GPUI windows"))?;
        Ok(HostSurface {
            primary,
            overlay: None,
            state: serde_json::json!({}),
        })
    }

    fn list_windows(&self, cx: &crate::gpui::App) -> Vec<WindowInfo> {
        let active = cx.active_window();
        live_windows(cx)
            .into_iter()
            .enumerate()
            .map(|(ix, handle)| WindowInfo {
                window: handle.window_id().as_u64(),
                kind: if ix == 0 {
                    "primary".to_owned()
                } else {
                    "secondary".to_owned()
                },
                title: String::new(),
                focused: active.is_some_and(|a| a == handle),
                active: ix == 0,
                window_role: None,
            })
            .collect()
    }

    fn surface_for_window(
        &self,
        window_id: Option<u64>,
        cx: &crate::gpui::App,
    ) -> Result<HostSurface, PilotError> {
        let Some(id) = window_id else {
            return self.surface(cx);
        };
        let handle = live_windows(cx)
            .into_iter()
            .find(|h| h.window_id().as_u64() == id)
            .ok_or_else(|| {
                PilotError::stale_ref(
                    "Requested window is no longer available. List windows again.",
                )
            })?;
        Ok(HostSurface {
            primary: handle,
            overlay: None,
            state: serde_json::json!({}),
        })
    }

    fn focus_kind(
        &self,
        _view: &crate::gpui::AnyView,
        _window: &crate::gpui::Window,
        _cx: &crate::gpui::App,
    ) -> &'static str {
        "control"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_live_window_ids_drops_zombies_and_preserves_order() {
        // Closed window 2 is still in platform stack; live windows preserve stack order.
        let ordered = order_live_window_ids(vec![1u64, 3], Some(vec![2, 3, 1, 2]), |id| *id);
        assert_eq!(ordered, vec![3, 1]);

        // Live window missing from platform stack is appended after ordered live windows.
        let ordered = order_live_window_ids(vec![1u64, 3, 4], Some(vec![3, 2, 1]), |id| *id);
        assert_eq!(ordered, vec![3, 1, 4]);

        // Missing platform stack falls back to open windows.
        let ordered = order_live_window_ids(vec![1u64, 2], None, |id| *id);
        assert_eq!(ordered, vec![1, 2]);
    }
}
