use gpui::{
    div, px, size, App, AppContext as _, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, TaskExt, Window, WindowBounds,
    WindowOptions,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    input::{Input, InputState},
    ActiveTheme as _, Root, WindowExt as _,
};
use gpui_pilot::{PilotServerBuilder, PilotServerHandle, SimpleHost};
use std::path::PathBuf;

struct CliArgs {
    socket: PathBuf,
    background: bool,
}

fn parse_args() -> CliArgs {
    let mut socket = std::env::var_os("GPUI_PILOT_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("gpui-pilot-component-{}.sock", std::process::id()))
        });
    let mut background = std::env::var("GPUI_PILOT_BACKGROUND")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                if let Some(val) = args.next() {
                    socket = PathBuf::from(val);
                }
            }
            "--background" => background = true,
            _ => {}
        }
    }
    CliArgs { socket, background }
}

struct ComponentCheckView {
    last_submitted: String,
    input: Entity<InputState>,
    _pilot: PilotServerHandle,
}

impl ComponentCheckView {
    fn new(pilot: PilotServerHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Enter a note..."));
        Self {
            last_submitted: String::from("(none)"),
            input,
            _pilot: pilot,
        }
    }

    fn open_note_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.clone();
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let input_for_field = input.clone();
            let input_for_confirm = input.clone();
            let view_for_confirm = view.clone();
            dialog
                .title("Edit Note")
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("dialog-body-label")
                                .role(Role::Label)
                                .aria_label("Note input")
                                .child("Note"),
                        )
                        .child(
                            Input::new(&input_for_field)
                                .id("note-input")
                                .accessibility_id("note-input")
                                .aria_label("Note"),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("dialog-cancel").label("Cancel").on_click(
                            |_, window, cx| {
                                window.close_dialog(cx);
                            },
                        ))
                        .child(
                            Button::new("dialog-confirm")
                                .label("Confirm")
                                .primary()
                                .on_click(move |_, window, cx| {
                                    let value = input_for_confirm.read(cx).value().to_string();
                                    let _ = view_for_confirm.update(cx, |this, cx| {
                                        this.last_submitted = if value.is_empty() {
                                            String::from("(empty)")
                                        } else {
                                            value
                                        };
                                        cx.notify();
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }
}

impl Render for ComponentCheckView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let submitted_text = format!("Submitted: {}", self.last_submitted);
        div()
            .id("component-check-root")
            .role(Role::Region)
            .aria_label("Component Check")
            .size_full()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id("submitted-label")
                    .role(Role::Label)
                    .aria_label(submitted_text.clone())
                    .child(submitted_text),
            )
            .child(
                div().flex().child(
                    Button::new("open-dialog-btn")
                        .label("Open Dialog")
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_note_dialog(window, cx);
                        })),
                ),
            )
    }
}

fn main() {
    let args = parse_args();
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        if args.background {
            cx.begin_background_ui_review();
        }
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(560.0), px(420.0)),
                cx,
            ))),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let pilot = PilotServerBuilder::new(&args.socket)
                .install_prompt_builder(true)
                .start(SimpleHost, cx)
                .expect("bind Pilot socket");
            eprintln!("Pilot socket: {}", args.socket.display());
            let view = cx.new(|cx| ComponentCheckView::new(pilot, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
        if !args.background {
            cx.activate(true);
        }
    });
}
