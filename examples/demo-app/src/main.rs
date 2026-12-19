use gpui::{
    div, px, rgba, size, App, AppContext as _, Bounds, Context, Element, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, GlobalElementId,
    InteractiveElement, IntoElement, KeyDownEvent, LayoutId, MouseButton, ParentElement, Pixels,
    Point, PromptLevel, Render, Role, StatefulInteractiveElement, Styled, Subscription, TaskExt,
    UTF16Selection, Window, WindowBounds, WindowOptions,
};
use gpui_pilot::{PilotServerBuilder, PilotServerHandle, SimpleHost};
use std::io::Write as _;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Smoke,
    Race,
}

struct CliArgs {
    socket: PathBuf,
    background: bool,
    scenario: Scenario,
}

fn parse_args() -> CliArgs {
    let mut socket = std::env::var_os("GPUI_PILOT_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("gpui-pilot-{}.sock", std::process::id()))
        });
    let mut background = std::env::var("GPUI_PILOT_BACKGROUND")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut scenario = Scenario::Smoke;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                if let Some(val) = args.next() {
                    socket = PathBuf::from(val);
                }
            }
            "--scenario" => match args.next().as_deref() {
                Some("smoke") => scenario = Scenario::Smoke,
                Some("race") => scenario = Scenario::Race,
                _ => {
                    eprintln!("error: expected --scenario <smoke|race>");
                    std::process::exit(2);
                }
            },
            "--background" => background = true,
            _ => {}
        }
    }
    CliArgs {
        socket,
        background,
        scenario,
    }
}

struct TaskItem {
    id: u64,
    title: String,
}

enum TaskInputEvent {
    Submit(String),
}

struct InputBridge {
    input: Entity<TaskInput>,
}

impl Element for InputBridge {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
    }
}

struct TaskInput {
    content: String,
    focus: FocusHandle,
}

impl TaskInput {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            content: String::new(),
            focus: cx.focus_handle(),
        }
    }

    fn utf16_to_utf8(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        for (byte_ix, ch) in self.content.char_indices() {
            if utf16 >= offset {
                return byte_ix;
            }
            utf16 += ch.len_utf16();
        }
        self.content.len()
    }

    fn utf8_to_utf16(&self, byte_ix: usize) -> usize {
        self.content[..byte_ix.min(self.content.len())]
            .encode_utf16()
            .count()
    }
}

impl EventEmitter<TaskInputEvent> for TaskInput {}

impl Focusable for TaskInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TaskInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let start = self.utf16_to_utf8(range_utf16.start);
        let end = self.utf16_to_utf8(range_utf16.end).max(start);
        adjusted_range.replace(self.utf8_to_utf16(start)..self.utf8_to_utf16(end));
        Some(self.content[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.content.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = match range_utf16 {
            Some(r) => self.utf16_to_utf8(r.start)..self.utf16_to_utf8(r.end),
            None => self.content.len()..self.content.len(),
        };
        let start = range.start.min(self.content.len());
        let end = range.end.max(start).min(self.content.len());
        self.content.replace_range(start..end, text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }
}

impl Render for TaskInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let is_empty = self.content.is_empty();
        let display = if is_empty {
            "Add a task and press Enter...".to_owned()
        } else {
            self.content.clone()
        };
        let border_color = if focused {
            rgba(0x2563ebff)
        } else {
            rgba(0xd1d5dbff)
        };
        let text_color = if is_empty {
            rgba(0x9ca3afff)
        } else {
            rgba(0x111827ff)
        };

        div()
            .id("new-task-input")
            .role(Role::TextInput)
            .aria_label("New task")
            .aria_value(self.content.clone())
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .h(px(38.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(8.0))
            .bg(rgba(0xffffffff))
            .border_1()
            .border_color(border_color)
            .text_size(px(14.0))
            .text_color(text_color)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => {
                        let trimmed = this.content.trim().to_owned();
                        if !trimmed.is_empty() {
                            this.content.clear();
                            cx.emit(TaskInputEvent::Submit(trimmed));
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }
                    "backspace" => {
                        this.content.pop();
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.content.clear();
                        window.blur(cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(div().w_full().child(display))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(InputBridge { input: cx.entity() }),
            )
    }
}

struct InspectorView {
    focus: FocusHandle,
}

impl Focusable for InspectorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for InspectorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("inspector-window")
            .role(Role::Group)
            .aria_label("Inspector Window")
            .track_focus(&self.focus)
            .size_full()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .bg(rgba(0xf9fafbff))
            .text_color(rgba(0x111827ff))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.platform && event.keystroke.key == "w" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Inspector Window"),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgba(0x4b5563ff))
                    .child("Secondary GPUI window for multi-window pilot testing. Press Cmd+W or click Close to dismiss."),
            )
            .child(
                div()
                    .id("close-inspector-btn")
                    .role(Role::Button)
                    .aria_label("Close Inspector")
                    .tab_index(0)
                    .px(px(14.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(rgba(0x111827ff))
                    .text_color(rgba(0xffffffff))
                    .text_size(px(13.0))
                    .cursor_pointer()
                    .w(px(140.0))
                    .flex()
                    .justify_center()
                    .on_click(|_, window, _| window.remove_window())
                    .child("Close Inspector"),
            )
    }
}

struct DemoApp {
    count: usize,
    next_task_id: u64,
    tasks: Vec<TaskItem>,
    input: Entity<TaskInput>,
    _input_sub: Subscription,
    _pilot: PilotServerHandle,
}

impl DemoApp {
    fn new(pilot: PilotServerHandle, cx: &mut Context<Self>) -> Self {
        let input = cx.new(TaskInput::new);
        let input_sub = cx.subscribe(&input, |this, _, event: &TaskInputEvent, cx| {
            let TaskInputEvent::Submit(title) = event;
            let id = this.next_task_id;
            this.next_task_id += 1;
            this.tasks.push(TaskItem {
                id,
                title: title.clone(),
            });
            cx.notify();
        });
        Self {
            count: 0,
            next_task_id: 3,
            tasks: vec![
                TaskItem {
                    id: 1,
                    title: "Audit accessibility".to_owned(),
                },
                TaskItem {
                    id: 2,
                    title: "Verify multi-window".to_owned(),
                },
            ],
            input,
            _input_sub: input_sub,
            _pilot: pilot,
        }
    }

    fn confirm_delete(
        &mut self,
        id: u64,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = format!("Remove \"{title}\" from the task list?");
        let answer = window.prompt(
            PromptLevel::Warning,
            "Delete item?",
            Some(&detail),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                let _ = this.update(cx, |this, cx| {
                    this.tasks.retain(|item| item.id != id);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn open_inspector(&self, cx: &mut Context<Self>) {
        let bounds = Bounds::centered(None, size(px(380.0), px(220.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| InspectorView {
                    focus: cx.focus_handle(),
                });
                let focus = view.read(cx).focus.clone();
                window.focus(&focus, cx);
                view
            },
        )
        .detach_and_log_err(cx);
    }
}

impl Render for DemoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.count;
        let task_cards = self
            .tasks
            .iter()
            .map(|task| {
                let id = task.id;
                let title = task.title.clone();
                let group = format!("task-group-{id}");
                let card_id = format!("task-card-{id}");
                let del_id = format!("delete-task-{id}");
                let del_label = format!("Delete {title}");

                div()
                    .id(gpui::ElementId::Name(card_id.into()))
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .group(group.clone())
                    .w_full()
                    .px(px(14.0))
                    .py(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.0))
                    .bg(rgba(0xffffffff))
                    .border_1()
                    .border_color(rgba(0xe5e7ebff))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(rgba(0x111827ff))
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .id(gpui::ElementId::Name(del_id.into()))
                            .role(Role::Button)
                            .aria_label(del_label)
                            .tab_index(0)
                            .opacity(0.0)
                            .group_hover(group, |s| s.opacity(1.0))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xfee2e2ff))
                            .text_color(rgba(0xb91c1cff))
                            .text_size(px(12.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_delete(id, title.clone(), window, cx);
                            }))
                            .child("Delete"),
                    )
            })
            .collect::<Vec<_>>();

        // Exercise the same semantic selector and postcondition with both renderers.
        #[cfg(feature = "kit")]
        let increment = gpui_kit::component::button::Button::new("inc-btn")
            .label("Increment")
            .on_click(cx.listener(|this, _, _, cx| {
                this.count += 1;
                cx.notify();
            }));
        #[cfg(not(feature = "kit"))]
        let increment = div()
            .id("inc-btn")
            .role(Role::Button)
            .aria_label("Increment")
            .tab_index(0)
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(rgba(0x2563ebff))
            .text_color(rgba(0xffffffff))
            .text_size(px(14.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.count += 1;
                cx.notify();
            }))
            .child("Increment");

        let dec_btn = div()
            .id("dec-btn")
            .role(Role::Button)
            .aria_label("Decrement")
            .tab_index(0)
            .px(px(14.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgba(0xd1d5dbff))
            .bg(if count == 0 {
                rgba(0xf3f4f6ff)
            } else {
                rgba(0xffffffff)
            })
            .text_color(if count == 0 {
                rgba(0x9ca3afff)
            } else {
                rgba(0x111827ff)
            })
            .text_size(px(14.0))
            .child("Decrement");
        let dec_btn = if count > 0 {
            dec_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.count = this.count.saturating_sub(1);
                    cx.notify();
                }))
        } else {
            dec_btn
        };

        div()
            .size_full()
            .p(px(28.0))
            .flex()
            .flex_col()
            .gap(px(20.0))
            .bg(rgba(0xf3f4f6ff))
            .text_color(rgba(0x111827ff))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("gpui-pilot Demo"),
                    )
                    .child(
                        div()
                            .id("open-inspector-btn")
                            .role(Role::Button)
                            .aria_label("Open Inspector Window")
                            .tab_index(0)
                            .px(px(12.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(rgba(0x111827ff))
                            .text_color(rgba(0xffffffff))
                            .text_size(px(13.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_inspector(cx);
                            }))
                            .child("Open Inspector Window"),
                    ),
            )
            .child(
                div()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .rounded(px(10.0))
                    .bg(rgba(0xffffffff))
                    .border_1()
                    .border_color(rgba(0xe5e7ebff))
                    .child(
                        div()
                            .id("count-label")
                            .role(Role::Label)
                            .aria_label(format!("Count: {count}"))
                            .text_size(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Count: {count}")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .child(increment)
                            .child(dec_btn)
                            .child(
                                div()
                                    .id("reset-btn")
                                    .role(Role::Button)
                                    .aria_label("Reset")
                                    .tab_index(0)
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(rgba(0xf3f4f6ff))
                                    .border_1()
                                    .border_color(rgba(0xd1d5dbff))
                                    .text_color(rgba(0x111827ff))
                                    .text_size(px(14.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.count = 0;
                                        cx.notify();
                                    }))
                                    .child("Reset"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Tasks"),
                    )
                    .child(self.input.clone())
                    .child(div().flex().flex_col().gap(px(8.0)).children(task_cards)),
            )
    }
}

const RACE_ROW_H: f32 = 36.0;
const RACE_ROW_GAP: f32 = 8.0;
const RACE_SYNC_DELAY_MS: u64 = 1200;

fn race_row(
    id: &'static str,
    role: Role,
    label: &'static str,
    bg: u32,
    border: u32,
    text: u32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(role)
        .aria_label(label)
        .h(px(RACE_ROW_H))
        .flex_none()
        .px(px(14.0))
        .flex()
        .items_center()
        .rounded(px(8.0))
        .bg(rgba(bg))
        .border_1()
        .border_color(rgba(border))
        .text_color(rgba(text))
        .text_size(px(14.0))
        .child(label)
}

struct RaceApp {
    tasks: usize,
    archived: usize,
    banner_visible: bool,
    sync_gen: u64,
    last_origin: Option<(f32, f32)>,
    _pilot: PilotServerHandle,
}

impl RaceApp {
    fn new(pilot: PilotServerHandle) -> Self {
        println!("RACE_ROW_GEOMETRY: h={RACE_ROW_H} gap={RACE_ROW_GAP}");
        let _ = std::io::stdout().flush();
        Self {
            tasks: 12,
            archived: 0,
            banner_visible: false,
            sync_gen: 0,
            last_origin: None,
            _pilot: pilot,
        }
    }

    fn trigger_sync(&mut self, cx: &mut Context<Self>) {
        self.sync_gen += 1;
        let gen = self.sync_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(RACE_SYNC_DELAY_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.sync_gen == gen {
                    this.banner_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.sync_gen += 1;
        self.tasks = 12;
        self.archived = 0;
        self.banner_visible = false;
        cx.notify();
    }
}

impl Render for RaceApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let b = window.bounds();
        let vp = window.viewport_size();
        // On macOS, `window.bounds()` returns the outer NSWindow frame (including the title bar),
        // while element bounds are relative to the content view.
        let titlebar_h = (f32::from(b.size.height) - f32::from(vp.height)).max(0.0);
        let origin = (f32::from(b.origin.x), f32::from(b.origin.y) + titlebar_h);
        if self.last_origin != Some(origin) {
            self.last_origin = Some(origin);
            println!("RACE_WINDOW_ORIGIN: {},{}", origin.0, origin.1);
            let _ = std::io::stdout().flush();
        }

        let status = format!("Tasks: {} · Archived: {}", self.tasks, self.archived);
        let mut rows = div().flex().flex_col().gap(px(RACE_ROW_GAP));
        // Exact same height and gap as one button row so inserting the banner shifts
        // `delete-all-btn` onto `archive-btn`'s exact previous center point.
        if self.banner_visible {
            rows = rows.child(
                race_row(
                    "sync-banner",
                    Role::Label,
                    "Sync finished · 3 new tasks",
                    0xdbeafeff,
                    0x93c5fdff,
                    0x1e3a8aff,
                )
                .w_full(),
            );
        }
        rows = rows
            .child(
                race_row(
                    "delete-all-btn",
                    Role::Button,
                    "Delete all tasks",
                    0xdc2626ff,
                    0xb91c1cff,
                    0xffffffff,
                )
                .w_full()
                .tab_index(0)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tasks = 0;
                    cx.notify();
                })),
            )
            .child(
                race_row(
                    "archive-btn",
                    Role::Button,
                    "Archive completed",
                    0xffffffff,
                    0xd1d5dbff,
                    0x111827ff,
                )
                .w_full()
                .tab_index(0)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.archived = 3;
                    cx.notify();
                })),
            );

        div()
            .size_full()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .bg(rgba(0xf3f4f6ff))
            .text_color(rgba(0x111827ff))
            .child(
                div()
                    .text_size(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("gpui-pilot Race Demo"),
            )
            .child(
                div()
                    .id("status-label")
                    .role(Role::Label)
                    .aria_label(status.clone())
                    .text_size(px(18.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(status),
            )
            .child(
                div()
                    .flex()
                    .gap(px(10.0))
                    .child(
                        race_row(
                            "sync-btn",
                            Role::Button,
                            "Sync",
                            0x2563ebff,
                            0x1d4ed8ff,
                            0xffffffff,
                        )
                        .tab_index(0)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_sync(cx);
                        })),
                    )
                    .child(
                        race_row(
                            "reset-btn",
                            Role::Button,
                            "Reset",
                            0xf3f4f6ff,
                            0xd1d5dbff,
                            0x111827ff,
                        )
                        .tab_index(0)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reset(cx);
                        })),
                    ),
            )
            .child(rows)
    }
}

fn start_pilot(socket: &PathBuf, cx: &mut App) -> PilotServerHandle {
    let pilot = PilotServerBuilder::new(socket)
        .install_prompt_builder(true)
        .start(SimpleHost, cx)
        .expect("bind Pilot socket");
    eprintln!("Pilot socket: {}", socket.display());
    pilot
}

fn open_root<V: Render + 'static>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    #[cfg(feature = "kit")]
    gpui_kit::open_window(options, cx, build).detach_and_log_err(cx);
    #[cfg(not(feature = "kit"))]
    cx.open_window(options, build).detach_and_log_err(cx);
}

fn main() {
    let args = parse_args();
    #[cfg(feature = "kit")]
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    #[cfg(not(feature = "kit"))]
    let app = gpui_platform::application();

    app.run(move |cx: &mut App| {
        #[cfg(feature = "kit")]
        gpui_kit::init(cx);
        if args.background {
            cx.begin_background_ui_review();
        }
        let win_size = match args.scenario {
            Scenario::Smoke => size(px(620.0), px(580.0)),
            Scenario::Race => size(px(560.0), px(340.0)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, win_size, cx))),
            ..Default::default()
        };
        let socket = args.socket;
        match args.scenario {
            Scenario::Smoke => open_root(options, cx, move |_, cx| {
                let pilot = start_pilot(&socket, cx);
                cx.new(|cx| DemoApp::new(pilot, cx))
            }),
            Scenario::Race => open_root(options, cx, move |_, cx| {
                let pilot = start_pilot(&socket, cx);
                cx.new(|_| RaceApp::new(pilot))
            }),
        }
        if !args.background {
            cx.activate(true);
        }
    });
}
