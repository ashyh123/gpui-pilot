//! GPUI inspection, hit-testing, guarded event dispatch, and layered frame capture.

use crate::gpui::{
    accesskit::{Action, Node, NodeId},
    point, px, size, App, Bounds, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Role, ScrollDelta, ScrollEvent,
    Window,
};
use serde_json::{json, Value};

use crate::compositor::{encode, CapturedLayer};
use crate::host::{HostSurface, UiReviewHost};
use crate::protocol::{token, ActionGuard, Operation, PilotError};

type Result<T> = std::result::Result<T, PilotError>;
type Position = Point<Pixels>;

fn op_name(op: &Operation) -> &'static str {
    match op {
        Operation::ListWindows {} => "list_windows",
        Operation::Observe { .. } => "observe",
        Operation::Press { .. } => "press",
        Operation::Type { .. } => "type",
        Operation::Hover {} => "hover",
        Operation::Click { right: true, .. } => "right_click",
        Operation::Click { double: true, .. } => "double_click",
        Operation::Click { .. } => "click",
        Operation::Drag { .. } => "drag",
        Operation::Scroll { .. } => "scroll",
        Operation::Resize { .. } => "resize",
    }
}

fn stale() -> PilotError {
    PilotError::stale_ref("Window, focus or control changed. Observe again.")
}

/// Build a fresh scene for each request without presenting it or activating the system AX adapter.
pub fn inspect<T>(
    window: &mut Window,
    cx: &mut App,
    read: impl FnOnce(&mut Window, &mut App) -> T,
) -> T {
    window.set_ui_review(true);
    window.draw(cx).clear(cx);
    let result = read(window, cx);
    window.set_ui_review(false);
    result
}

/// Find a hit-testable logical point using a 2D fallback grid across the control bounds.
fn sample_hit_point(
    window: &Window,
    id: NodeId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Option<Position> {
    let primary_row = [0.5_f32, 0.25, 0.75, 0.1, 0.9]
        .into_iter()
        .map(|kx| point(px(x + w * kx), px(y + h * 0.5)));
    let secondary_rows = [0.25_f32, 0.75].into_iter().flat_map(|ky| {
        [0.5_f32, 0.2, 0.8]
            .into_iter()
            .map(move |kx| point(px(x + w * kx), px(y + h * ky)))
    });
    primary_row
        .chain(secondary_rows)
        .find(|p| window.ui_review_hit(id, *p))
}

pub fn control(
    window: &Window,
    id: NodeId,
    n: &Node,
    focus: Option<NodeId>,
    context: &Value,
) -> Option<(Value, Option<Position>)> {
    let root = n.role() == Role::Window;
    let view = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
    let painted = window.ui_review_control(id);
    // Synthetic AccessKit nodes have no painted div of their own. A real element without
    // one is invisible (e.g. a hover-revealed button) and must not become a target.
    if !root && window.ui_review_unpainted(id) {
        return None;
    }
    let bounds = if root {
        view
    } else if let Some(c) = painted {
        c.bounds.intersect(&view)
    } else {
        let r = n.bounds()?;
        let [x, y, w, h] = crate::protocol::scale_accesskit_bounds(
            r.x0,
            r.y0,
            r.x1,
            r.y1,
            window.scale_factor(),
            f32::from(view.size.width),
            f32::from(view.size.height),
        )?;
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    };
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0. || h <= 0. || n.is_hidden() {
        return None;
    }
    let x = f32::from(bounds.origin.x);
    let y = f32::from(bounds.origin.y);
    let position = if root {
        None
    } else {
        sample_hit_point(window, id, x, y, w, h)
    };
    let handles_pointer = painted.is_some_and(|c| {
        c.handles_pointer || position.is_some_and(|p| window.ui_review_handles_pointer(id, p))
    });
    let clickable = (n.supports_action(Action::Click) || handles_pointer) && !n.is_disabled();
    let control_id = if let Some(c) = painted {
        c.id.as_str()
    } else if root {
        "window"
    } else {
        n.author_id().unwrap_or_default()
    };
    let mut value = json!({
        "key": id.0.to_string(),
        "id": control_id,
        "name": n.label().unwrap_or_default(),
        "role": format!("{:?}", n.role()),
        "bounds": [x, y, w, h],
        "focused": focus == Some(id),
        "clickable": clickable,
        "hit": position.is_some(),
    });
    if let Some(selected) = n.is_selected() {
        value["selected"] = json!(selected);
    }
    if let Some(expanded) = n.is_expanded() {
        value["expanded"] = json!(expanded);
    }
    if let Some(toggled) = n.toggled() {
        value["toggled"] = json!(format!("{toggled:?}"));
    }
    if let Some(text) = n.value().filter(|_| n.role() != Role::PasswordInput) {
        value["value"] = json!(text);
    }
    if n.is_disabled() || (matches!(n.role(), Role::Button | Role::MenuItem) && !clickable) {
        value["disabled"] = json!(true);
    }
    compute_guard_token(&mut value, root, focus, context);
    value["children"] = json!(n
        .children()
        .iter()
        .map(|c| c.0.to_string())
        .collect::<Vec<_>>());
    Some((value, position))
}

/// Describe an enabled interactive control that layout collapsed to nothing.
///
/// [`control`] omits these because they cannot be targeted, so they are reported separately
/// for diagnostics instead of appearing as actionable nodes.
fn zero_sized_control(window: &Window, id: NodeId, n: &Node) -> Option<Value> {
    let r = n.bounds()?;
    if n.role() == Role::Window
        || n.is_hidden()
        || n.is_disabled()
        || window.ui_review_unpainted(id)
        || !crate::protocol::is_zero_sized(r.x0, r.y0, r.x1, r.y1)
    {
        return None;
    }
    let painted = window.ui_review_control(id);
    if !n.supports_action(Action::Click) && !painted.is_some_and(|c| c.handles_pointer) {
        return None;
    }
    let scale = f64::from(window.scale_factor().max(1.0));
    Some(json!({
        "id": painted.map_or_else(|| n.author_id().unwrap_or_default(), |c| c.id.as_str()),
        "role": format!("{:?}", n.role()),
        "bounds": [
            r.x0 / scale,
            r.y0 / scale,
            (r.x1 - r.x0).max(0.0) / scale,
            (r.y1 - r.y0).max(0.0) / scale,
        ],
    }))
}

fn compute_guard_token(value: &mut Value, root: bool, focus: Option<NodeId>, context: &Value) {
    if root {
        value["focus_key"] = json!(focus.map(|f| f.0.to_string()));
    }
    let tok = token(&(&*value, context));
    value["token"] = json!(tok);
}

fn mouse_move(w: &mut Window, cx: &mut App, position: Position, held: bool) {
    w.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: held.then_some(MouseButton::Left),
            modifiers: Default::default(),
        }),
        cx,
    );
}

fn mouse_up(
    w: &mut Window,
    cx: &mut App,
    position: Position,
    button: MouseButton,
    click_count: usize,
) {
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            click_count,
            modifiers: Default::default(),
        }),
        cx,
    );
}

pub fn act(
    w: &mut Window,
    cx: &mut App,
    op: Operation,
    guard: &ActionGuard,
    context: &Value,
) -> Result<Value> {
    let action = op_name(&op);
    let reject = |w: &mut Window, cx: &mut App| {
        crate::timeline::pilot_rejected(w, cx, action, guard.id.as_deref(), "stale_ref");
        stale()
    };
    let Some((tree, focus, frame)) = w.ui_review_frame() else {
        return Err(reject(w, cx));
    };
    let Some((node, position)) = tree.nodes.iter().find_map(|(key, n)| {
        let (val, pos) = control(w, *key, n, focus, context)?;
        (val["token"] == guard.token.as_str()).then_some((val, pos))
    }) else {
        return Err(reject(w, cx));
    };
    let position =
        || position.ok_or_else(|| PilotError::bad_request("Control has no exposed hit target"));
    match op {
        Operation::ListWindows {} | Operation::Observe { .. } => unreachable!(),
        Operation::Press { key } => {
            if node["role"] != "Window" && node["focused"] != true {
                return Err(PilotError::bad_request("Keyboard target is not focused"));
            }
            let key = Keystroke::parse_with_os(&key, cx.platform_info().os)
                .map_err(|_| PilotError::bad_request("Invalid GPUI keystroke"))?;
            crate::timeline::pilot(w, cx, &node, "press", Some(&key));
            w.dispatch_keystroke(key.clone(), cx);
            w.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        }
        Operation::Type { text } => {
            let role = node["role"].as_str().unwrap_or("");
            if role == "PasswordInput" {
                return Err(PilotError::bad_request(
                    "PasswordInput text entry is blocked until secret redaction is enabled",
                ));
            }
            if !crate::protocol::is_typeable_role(role)
                || node["focused"] != true
                || text.is_empty()
                || text.len() > 8192
            {
                return Err(PilotError::bad_request(
                    "Focus a plain text input first (1..8192 bytes)",
                ));
            }
            if !w.ui_review_input(&text, cx) {
                return Err(PilotError::bad_request("No input handler"));
            }
            crate::timeline::pilot(w, cx, &node, "type", None);
        }
        Operation::Resize { width, height } => {
            if node["role"] != "Window"
                || !(320.0..=4096.).contains(&width)
                || !(240.0..=3072.).contains(&height)
            {
                return Err(PilotError::bad_request(
                    "Expected a window and size within 320x240..4096x3072",
                ));
            }
            crate::timeline::pilot(w, cx, &node, "resize", None);
            w.resize(size(px(width), px(height)));
        }
        Operation::Hover {} => {
            let p = position()?;
            crate::timeline::pilot(w, cx, &node, "hover", None);
            mouse_move(w, cx, p, false);
        }
        Operation::Scroll { dx, dy } => {
            let p = position()?;
            crate::timeline::pilot(w, cx, &node, "scroll", None);
            mouse_move(w, cx, p, false);
            w.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: p,
                    delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                    touch_phase: crate::gpui::TouchPhase::Moved,
                    ..Default::default()
                }),
                cx,
            );
        }
        Operation::Click { .. } | Operation::Drag { .. } => {
            if node["disabled"] == true {
                return Err(PilotError::bad_request("Disabled control"));
            }
            let p = position()?;
            let button = if matches!(op, Operation::Click { right: true, .. }) {
                MouseButton::Right
            } else {
                MouseButton::Left
            };
            let count = if matches!(op, Operation::Click { double: true, .. }) {
                2
            } else {
                1
            };
            let end = if let Operation::Drag { dx, dy } = op {
                let end = p + point(px(dx), px(dy));
                if !Bounds::new(point(px(0.), px(0.)), w.viewport_size()).contains(&end) {
                    return Err(PilotError::bad_request("Drag would leave the test window"));
                }
                Some(end)
            } else {
                None
            };
            crate::timeline::pilot(w, cx, &node, action, None);
            mouse_move(w, cx, p, false);
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: p,
                    button,
                    click_count: count,
                    first_mouse: false,
                    modifiers: Default::default(),
                }),
                cx,
            );
            if let Some(to) = end {
                let steps = (((to - p).magnitude() / 8.).ceil() as usize).clamp(8, 64);
                for step in 1..=steps {
                    mouse_move(w, cx, p + (to - p) * (step as f32 / steps as f32), true);
                    w.draw(cx).clear(cx);
                }
                mouse_up(w, cx, to, button, count);
            } else {
                mouse_up(w, cx, p, button, count);
            }
        }
    }
    w.refresh();
    Ok(json!({ "dispatched": true, "frame": frame }))
}

struct CapturedFrame {
    value: Value,
    base: Option<image::RgbaImage>,
    overlay: Option<CapturedLayer>,
}

fn observe_surface<H: UiReviewHost>(
    host: &H,
    surface: &HostSurface,
    cx: &mut App,
    capture: bool,
) -> Result<CapturedFrame> {
    if capture && !crate::supports_capture() {
        return Err(PilotError::failed(
            "Offscreen capture is not supported on this platform backend (capabilities.capture = false)",
        ));
    }
    let (layer, input) = match &surface.overlay {
        Some(ov) => (ov.layer, ov.window),
        None => (host.primary_layer(), surface.primary),
    };

    let context = host.guard_context(&surface.state);
    let mut base_origin: Option<(f32, f32, f32)> = None;
    let mut base_image = None;
    let mut overlay_layer = None;
    let mut nodes = Vec::new();
    let mut zero_sized = Vec::new();
    let mut focus = "control";
    let mut focus_state = "none";
    let mut frames = Vec::new();

    for handle in
        std::iter::once(surface.primary).chain((input != surface.primary).then_some(input))
    {
        let is_primary = handle == surface.primary;
        let is_input = handle == input;
        let ready = handle
            .update(cx, |view, window, cx| -> Result<bool> {
                inspect(window, cx, |window, cx| {
                    let Some((tree, focused, frame)) = window.ui_review_frame() else {
                        return Ok(false);
                    };
                    frames.push(frame);
                    let win_bounds = window.bounds();
                    if is_primary {
                        base_origin = Some((
                            f32::from(win_bounds.origin.x),
                            f32::from(win_bounds.origin.y),
                            window.scale_factor(),
                        ));
                    }
                    if is_input {
                        focus = host.focus_kind(&view, window, cx);
                        focus_state = if focused.is_some() {
                            "a11y_node"
                        } else if window.focused(cx).is_some() {
                            "non_a11y_handle"
                        } else {
                            "none"
                        };
                        for (id, node) in &tree.nodes {
                            if let Some((value, _)) = control(window, *id, node, focused, &context)
                            {
                                nodes.push(value);
                            } else if let Some(value) = zero_sized_control(window, *id, node) {
                                zero_sized.push(value);
                            }
                        }
                    }
                    if capture {
                        let image = window
                            .render_to_image()
                            .map_err(|e| PilotError::failed(e.to_string()))?;
                        if is_primary {
                            base_image = Some(image);
                        } else if let Some((bx, by, scale)) = base_origin {
                            let offset_x =
                                ((f32::from(win_bounds.origin.x) - bx) * scale).round() as i32;
                            let offset_y =
                                ((f32::from(win_bounds.origin.y) - by) * scale).round() as i32;
                            overlay_layer = Some(CapturedLayer {
                                image,
                                offset_x,
                                offset_y,
                            });
                        }
                    }
                    Ok(true)
                })
            })
            .map_err(|_| stale())??;
        if !ready {
            return Ok(CapturedFrame {
                value: json!({ "ready": false }),
                base: None,
                overlay: None,
            });
        }
    }

    let mut value = json!({
        "ready": true,
        "window": surface.primary.window_id().as_u64(),
        "surface": input.window_id().as_u64(),
        "layer": layer,
        "frame": frames.last(),
        "focus": focus,
        "focus_state": focus_state,
        "nodes": nodes,
        "state": surface.state,
    });
    if !zero_sized.is_empty() {
        value["ext"] = json!({ "zero_sized_controls": zero_sized });
    }
    let shell_regions = host.shell_regions(cx);
    if !shell_regions.is_empty() {
        value["shell_regions"] = serde_json::to_value(shell_regions)
            .map_err(|e| PilotError::failed(format!("Failed to serialize shell_regions: {e}")))?;
    }

    Ok(CapturedFrame {
        value,
        base: base_image,
        overlay: overlay_layer,
    })
}

/// Handle a single UI review protocol request against `host`.
pub fn handle_request<H, F>(host: &H, mut params: Value, cx: &mut App, respond: F)
where
    H: UiReviewHost,
    F: FnOnce(Result<Value>) + Send + 'static,
{
    let guard_raw = params.as_object_mut().and_then(|map| map.remove("guard"));
    let target_window = match params.as_object_mut().and_then(|map| map.remove("window")) {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(id) => Some(id),
            None => {
                respond(Err(PilotError::bad_request(
                    "window must be an unsigned integer",
                )));
                return;
            }
        },
    };
    let op: Operation = match serde_json::from_value(params) {
        Ok(op) => op,
        Err(e) => {
            respond(Err(PilotError::bad_request(e.to_string())));
            return;
        }
    };
    if matches!(op, Operation::ListWindows {}) {
        let mut windows = host.list_windows(cx);
        for info in &mut windows {
            if info.title.is_empty() {
                if let Some(handle) = cx
                    .windows()
                    .into_iter()
                    .find(|h| h.window_id().as_u64() == info.window)
                {
                    if let Ok(title) = handle.update(cx, |_, window, _| window.window_title()) {
                        info.title = title;
                    }
                }
            }
        }
        respond(Ok(json!({ "windows": windows })));
        return;
    }
    let surface = match host.surface_for_window(target_window, cx) {
        Ok(s) => s,
        Err(e) => {
            respond(Err(e));
            return;
        }
    };
    if let Operation::Observe { capture } = op {
        match observe_surface(host, &surface, cx, capture) {
            Ok(captured) => {
                let mut value = captured.value;
                let Some(base) = captured.base else {
                    respond(Ok(value));
                    return;
                };
                let overlay = captured.overlay;
                cx.background_executor()
                    .spawn(async move {
                        let reply = match encode(base, overlay) {
                            Ok(data) => {
                                value["png"] = Value::String(data);
                                Ok(value)
                            }
                            Err(err) => Err(err),
                        };
                        respond(reply);
                    })
                    .detach();
            }
            Err(e) => respond(Err(e)),
        }
        return;
    }

    let guard: ActionGuard = match guard_raw {
        Some(value) => match serde_json::from_value(value) {
            Ok(guard) => guard,
            Err(e) => {
                respond(Err(PilotError::bad_request(format!("Invalid guard: {e}"))));
                return;
            }
        },
        None => {
            respond(Err(PilotError::bad_request("Missing guard")));
            return;
        }
    };
    let input = surface
        .overlay
        .as_ref()
        .map_or(surface.primary, |ov| ov.window);
    if guard.surface != input.window_id().as_u64()
        || (matches!(op, Operation::Resize { .. }) && surface.primary != input)
    {
        let _ = input.update(cx, |_, w, cx| {
            crate::timeline::pilot_rejected(w, cx, op_name(&op), guard.id.as_deref(), "stale_ref");
        });
        respond(Err(stale()));
        return;
    }
    let context = host.guard_context(&surface.state);
    let reply = input
        .update(cx, |_, w, cx| {
            inspect(w, cx, |w, cx| act(w, cx, op, &guard, &context))
        })
        .map_err(|_| stale())
        .and_then(|r| r);
    respond(reply);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_token_tracks_focus_key_on_window_and_guard_context() {
        let base = json!({
            "key": "1",
            "id": "window",
            "role": "Window",
            "bounds": [0.0, 0.0, 800.0, 600.0],
            "focused": false,
        });
        let ctx_a = json!({ "tab_id": 1, "layer": "browser" });
        let ctx_b = json!({ "tab_id": 2, "layer": "browser" });

        let mut win_a = base.clone();
        compute_guard_token(&mut win_a, true, Some(NodeId(10)), &ctx_a);
        assert_eq!(win_a["focus_key"], json!("10"));

        let mut win_a_repeat = base.clone();
        compute_guard_token(&mut win_a_repeat, true, Some(NodeId(10)), &ctx_a);
        assert_eq!(win_a["token"], win_a_repeat["token"]);

        let mut win_focus_changed = base.clone();
        compute_guard_token(&mut win_focus_changed, true, Some(NodeId(20)), &ctx_a);
        assert_eq!(win_focus_changed["focus_key"], json!("20"));
        assert_ne!(win_a["token"], win_focus_changed["token"]);

        let mut win_unfocused = base.clone();
        compute_guard_token(&mut win_unfocused, true, None, &ctx_a);
        assert_eq!(win_unfocused["focus_key"], Value::Null);
        assert_ne!(win_a["token"], win_unfocused["token"]);

        let mut win_ctx_changed = base.clone();
        compute_guard_token(&mut win_ctx_changed, true, Some(NodeId(10)), &ctx_b);
        assert_ne!(win_a["token"], win_ctx_changed["token"]);

        // Non-root controls omit focus_key and are unaffected by focus changes on other nodes,
        // while still being invalidated by guard_context changes.
        let mut child_a = base.clone();
        compute_guard_token(&mut child_a, false, Some(NodeId(10)), &ctx_a);
        assert!(child_a.get("focus_key").is_none());

        let mut child_other_focus = base.clone();
        compute_guard_token(&mut child_other_focus, false, Some(NodeId(20)), &ctx_a);
        assert_eq!(child_a["token"], child_other_focus["token"]);

        let mut child_ctx_changed = base;
        compute_guard_token(&mut child_ctx_changed, false, Some(NodeId(10)), &ctx_b);
        assert_ne!(child_a["token"], child_ctx_changed["token"]);
    }

    /// What is drawn over, or around, the synthetic button.
    #[derive(Clone, Copy, Debug)]
    enum Cover {
        Nothing,
        /// Drawn on top, but lets the pointer through.
        Decoration,
        Occluding,
        Clickable,
        LeftHalf,
        ScrolledOut,
    }

    struct SyntheticView(Cover);

    impl crate::gpui::Render for SyntheticView {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut crate::gpui::Context<Self>,
        ) -> impl crate::gpui::IntoElement {
            use crate::gpui::{div, prelude::*};
            let owner = div()
                .id("owner")
                .role(Role::Group)
                .w(px(200.))
                .h(px(40.))
                .a11y_synthetic_children(|builder| {
                    let bounds = builder.parent_node().bounds().expect("owner bounds");
                    let id = builder.synthetic_node_id("button");
                    let mut node = Node::new(Role::Button);
                    node.set_author_id("synthetic");
                    node.set_bounds(bounds);
                    node.add_action(Action::Click);
                    builder.push_child(id, node);
                });
            let cover = || div().id("cover").absolute().top_0().left_0().h(px(40.));
            let base = div().relative().size_full();
            match self.0 {
                Cover::Nothing => base.child(owner),
                Cover::Decoration => base.child(owner).child(cover().w(px(200.))),
                Cover::Occluding => base.child(owner).child(cover().w(px(200.)).occlude()),
                Cover::Clickable => base
                    .child(owner)
                    .child(cover().w(px(200.)).on_click(|_, _, _| {})),
                Cover::LeftHalf => base.child(owner).child(cover().w(px(110.)).occlude()),
                Cover::ScrolledOut => base.child(
                    div()
                        .w(px(200.))
                        .h(px(40.))
                        .overflow_hidden()
                        .child(div().h(px(60.)).flex_none())
                        .child(owner),
                ),
            }
        }
    }

    #[test]
    fn synthetic_controls_are_hit_only_where_nothing_blocks_them() {
        for (cover, expected) in [
            (Cover::Nothing, Some(100.)),
            (Cover::Decoration, Some(100.)),
            (Cover::Occluding, None),
            (Cover::Clickable, None),
            (Cover::LeftHalf, Some(150.)),
            (Cover::ScrolledOut, None),
        ] {
            let mut cx = crate::gpui::TestAppContext::single();
            let handle = cx.add_window(|_, _| SyntheticView(cover));
            let (value, position) = handle
                .update(&mut cx, |_, window, cx| {
                    // Drawing needs the view released, as in `handle_request`.
                    let handle = window.window_handle();
                    let (tx, rx) = std::sync::mpsc::channel();
                    cx.defer(move |cx| {
                        let found = handle.update(cx, |_, window, cx| {
                            inspect(window, cx, |window, _| {
                                let (tree, focus, _) = window.ui_review_frame().unwrap();
                                tree.nodes.iter().find_map(|(id, node)| {
                                    (node.author_id() == Some("synthetic")).then(|| {
                                        control(window, *id, node, focus, &Value::Null).unwrap()
                                    })
                                })
                            })
                        });
                        tx.send(found.unwrap().unwrap()).unwrap();
                    });
                    rx
                })
                .unwrap()
                .recv()
                .unwrap();
            assert_eq!(position.map(|p| f32::from(p.x)), expected, "{cover:?}");
            assert_eq!(value["hit"], expected.is_some(), "{cover:?}");
        }
    }
}
