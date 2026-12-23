//! Native CLI and stdio MCP server for `gpui-pilot`.

use gpui_pilot::client::{LazySession, Session, SocketClient};
use gpui_pilot::discovery::{self, InstanceRecord};
use gpui_pilot::locator::{Locator, WaitState};
use gpui_pilot::mcp;
use gpui_pilot::protocol::{code, PilotError};
use gpui_pilot::transport::{diagnose_endpoint, EndpointDiagnosis};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;
use std::time::Duration;

const DEFAULT_METHOD: &str = "dev_verify_ui";
const DEFAULT_OUT_DIR: &str = "target/gpui-pilot";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subcommand {
    Ps,
    Shell,
    Mcp,
    Doctor,
    Windows,
    Snapshot,
    Screenshot,
    Find,
    Click,
    Hover,
    Drag,
    Scroll,
    Type,
    Press,
    Resize,
    WaitFor,
}

impl Subcommand {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "ps" => Some(Self::Ps),
            "shell" => Some(Self::Shell),
            "mcp" => Some(Self::Mcp),
            "doctor" => Some(Self::Doctor),
            "windows" => Some(Self::Windows),
            "snapshot" => Some(Self::Snapshot),
            "screenshot" => Some(Self::Screenshot),
            "find" => Some(Self::Find),
            "click" => Some(Self::Click),
            "hover" => Some(Self::Hover),
            "drag" => Some(Self::Drag),
            "scroll" => Some(Self::Scroll),
            "type" => Some(Self::Type),
            "press" => Some(Self::Press),
            "resize" => Some(Self::Resize),
            "wait-for" => Some(Self::WaitFor),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Ps => "ps",
            Self::Shell => "shell",
            Self::Mcp => "mcp",
            Self::Doctor => "doctor",
            Self::Windows => "windows",
            Self::Snapshot => "snapshot",
            Self::Screenshot => "screenshot",
            Self::Find => "find",
            Self::Click => "click",
            Self::Hover => "hover",
            Self::Drag => "drag",
            Self::Scroll => "scroll",
            Self::Type => "type",
            Self::Press => "press",
            Self::Resize => "resize",
            Self::WaitFor => "wait-for",
        }
    }
}

#[derive(Debug, Default)]
struct SelectorFlags {
    ref_id: Option<String>,
    id: Option<String>,
    role: Option<String>,
    name: Option<String>,
    contains: Option<String>,
    within_id: Option<String>,
    within_role: Option<String>,
    selected: Option<bool>,
    focused: Option<bool>,
    disabled: Option<bool>,
    hit: Option<bool>,
}

impl SelectorFlags {
    fn has_any(&self) -> bool {
        self.ref_id.is_some()
            || self.id.is_some()
            || self.role.is_some()
            || self.name.is_some()
            || self.contains.is_some()
            || self.within_id.is_some()
            || self.within_role.is_some()
            || self.selected.is_some()
            || self.focused.is_some()
            || self.disabled.is_some()
            || self.hit.is_some()
    }

    fn build_locator(&self) -> Result<Locator, String> {
        if let Some(ref_id) = &self.ref_id {
            let loc = Locator::ref_id(ref_id.clone());
            // Validate no filters were mixed with --ref.
            let mut mixed = false;
            mixed |= self.id.is_some()
                || self.role.is_some()
                || self.name.is_some()
                || self.contains.is_some()
                || self.within_id.is_some()
                || self.within_role.is_some()
                || self.selected.is_some()
                || self.focused.is_some()
                || self.disabled.is_some()
                || self.hit.is_some();
            if mixed {
                return Err("cannot mix --ref with other selector flags".to_owned());
            }
            return Ok(loc);
        }

        let mut loc = Locator::new();
        if let Some(v) = &self.id {
            loc = loc.with_id(v.clone());
        }
        if let Some(v) = &self.role {
            loc = loc.with_role(v.clone());
        }
        if let Some(v) = &self.name {
            loc = loc.with_name(v.clone());
        }
        if let Some(v) = &self.contains {
            loc = loc.with_contains(v.clone());
        }
        if let Some(v) = self.selected {
            loc = loc.selected(v);
        }
        if let Some(v) = self.focused {
            loc = loc.focused(v);
        }
        if let Some(v) = self.disabled {
            loc = loc.disabled(v);
        }
        if let Some(v) = self.hit {
            loc = loc.hit(v);
        }
        if self.within_id.is_some() || self.within_role.is_some() {
            let mut ancestor = Locator::new();
            if let Some(v) = &self.within_id {
                ancestor = ancestor.with_id(v.clone());
            }
            if let Some(v) = &self.within_role {
                ancestor = ancestor.with_role(v.clone());
            }
            loc = loc.within(ancestor);
        }
        // Validate non-empty early.
        loc.to_value().map_err(|e| e.message)?;
        Ok(loc)
    }
}

struct Config {
    follow: bool,
    subcommand: Subcommand,
    explicit_subcommand: bool,
    socket: Option<PathBuf>,
    app: Option<String>,
    pid: Option<u32>,
    method: String,
    method_explicit: bool,
    out_dir: PathBuf,
    window: Option<u64>,
    json_output: bool,
    batch: bool,
    help: bool,
    selector: SelectorFlags,
    right: bool,
    double: bool,
    dx: Option<f32>,
    dy: Option<f32>,
    state: String,
    timeout_secs: f64,
    positionals: Vec<String>,
}

fn print_main_help() {
    println!(
        "\
gpui-pilot - Inspect, drive, and automate GPUI desktop applications

USAGE:
    gpui-pilot [GLOBAL OPTIONS] [SUBCOMMAND] [ARGS]
    gpui-pilot --socket <path> [--method <name>] [--out <dir>] [--mcp]

GLOBAL OPTIONS:
    --socket <path>     Unix socket exposed by the target GPUI app
                        (optional when a single app is running; env: GPUI_PILOT_SOCKET)
    --app <name>        Select discovered instance matching app name
    --pid <pid>         Select discovered instance matching process id
    --method <name>     JSON-RPC method name (default: {DEFAULT_METHOD})
                        (env: GPUI_PILOT_METHOD)
    --out <dir>         Output directory for report.md, steps.json, and PNGs
                        (default: {DEFAULT_OUT_DIR}, env: GPUI_PILOT_OUT)
    --window <id>       Target a specific window id from `windows`
    --json              Emit machine-readable JSON output
    --follow            Stream JSONL and record a timeline in a fresh --out directory
    --batch             Stop on first failure and require an assertion (shell mode)
    --mcp               Legacy flag equivalent to the `mcp` subcommand
    -V, --version       Print the installed version
    -h, --help          Show help (use `<subcommand> --help` for details)

SUBCOMMANDS:
    ps                  List running discoverable gpui-pilot instances
    doctor              Verify socket connectivity, hello handshake, and windows
    windows             List open inspectable windows
    snapshot            Print the settled accessibility tree (no screenshot)
    screenshot          Capture a composited PNG screenshot and save it
    find                Find nodes matching a ref or semantic selector
    click               Click a target node (--right, --double)
    hover               Hover over a target node
    drag                Drag from a target node (--dx <f32> --dy <f32>)
    scroll              Scroll at a target node (--dx <f32> --dy <f32>)
    type <text>         Type text into the focused input or a target selector
    press <key>         Send a keystroke (e.g. enter, escape, cmd-w)
    resize <w> <h>      Resize the active window (320x240..4096x3072)
    wait-for            Poll until a target reaches a state (--state, --timeout)
    mcp                 Run as a lazy stdio MCP JSON-RPC 2.0 server
    shell               Run interactive JSONL shell (default when omitted)

EXAMPLES:
    gpui-pilot --socket /tmp/app.sock doctor
    gpui-pilot --socket /tmp/app.sock snapshot
    gpui-pilot --socket /tmp/app.sock find --role Button --contains Save
    gpui-pilot --socket /tmp/app.sock click --id save-btn
    gpui-pilot --socket /tmp/app.sock wait-for --id toast --state visible --timeout 10
    gpui-pilot --socket /tmp/app.sock --mcp --out target/ui-review"
    );
}

const SELECTOR_HELP: &str = "\
SELECTOR OPTIONS:
    --ref <ref>             Snapshot ref string (cannot be mixed with filters)
    --id <id>               Match element id
    --role <role>           Match accessibility role (e.g. Button, TextInput)
    --name <name>           Match exact accessible name
    --contains <text>       Match substring in name or value
    --within-id <id>        Restrict matches to descendants of element id
    --within-role <role>    Restrict matches to descendants of role
    --selected[=bool]       Match selected state (default: true when bare flag)
    --focused[=bool]        Match focused state (default: true when bare flag)
    --disabled[=bool]       Match disabled state (default: true when bare flag)
    --hit[=bool]            Match hit-testable state (default: true when bare flag)";

fn print_subcommand_help(sub: Subcommand) {
    let text = match sub {
        Subcommand::Ps => {
            "\
USAGE: gpui-pilot ps [--json] [--app <name>] [--pid <pid>]

List running discoverable gpui-pilot instances in the private per-user registry
directory (GPUI_PILOT_REGISTRY_DIR or <tmp>/gpui-pilot-<uid>). Dead or stale
entries owned by the current user are cleaned up automatically.

EXAMPLE:
    gpui-pilot ps
    gpui-pilot ps --json --app my-app"
        }
        Subcommand::Doctor => {
            "\
USAGE: gpui-pilot doctor [GLOBAL OPTIONS]

Connect to the target socket, perform the `hello` handshake, call `windows`,
and print a connectivity health summary. Exits non-zero with diagnostics if
the app is unreachable.

EXAMPLE:
    gpui-pilot doctor --socket /tmp/app.sock
    gpui-pilot doctor --socket /tmp/app.sock --json"
        }
        Subcommand::Windows => {
            "\
USAGE: gpui-pilot windows [GLOBAL OPTIONS]

List open inspectable application windows front-to-back.

EXAMPLE:
    gpui-pilot windows --socket /tmp/app.sock
    gpui-pilot windows --socket /tmp/app.sock --json"
        }
        Subcommand::Snapshot => {
            "\
USAGE: gpui-pilot snapshot [GLOBAL OPTIONS]

Settle layout and print the current accessibility tree without taking a PNG.

EXAMPLE:
    gpui-pilot snapshot --socket /tmp/app.sock
    gpui-pilot snapshot --socket /tmp/app.sock --window 100 --json"
        }
        Subcommand::Screenshot => {
            "\
USAGE: gpui-pilot screenshot [GLOBAL OPTIONS]

Settle layout, capture a composited PNG screenshot into --out, and print its
saved path and summary.

EXAMPLE:
    gpui-pilot screenshot --socket /tmp/app.sock --out target/shots"
        }
        Subcommand::Find => {
            return println!(
                "\
USAGE: gpui-pilot find [GLOBAL OPTIONS] [SELECTOR OPTIONS]

Find UI nodes matching a snapshot ref or semantic selector.

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot find --socket /tmp/app.sock --role Button --contains Save
    gpui-pilot find --socket /tmp/app.sock --id submit --within-id dialog --json"
            );
        }
        Subcommand::Click => {
            return println!(
                "\
USAGE: gpui-pilot click [GLOBAL OPTIONS] [SELECTOR OPTIONS] [--right] [--double]

Click a single target control via GPUI pointer dispatch.

OPTIONS:
    --right                 Send a secondary (right) click
    --double                Send a double click

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot click --socket /tmp/app.sock --id save-btn
    gpui-pilot click --socket /tmp/app.sock --role Button --name Options --right"
            );
        }
        Subcommand::Hover => {
            return println!(
                "\
USAGE: gpui-pilot hover [GLOBAL OPTIONS] [SELECTOR OPTIONS]

Move the pointer over a single target control.

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot hover --socket /tmp/app.sock --id card-1"
            );
        }
        Subcommand::Drag => {
            return println!(
                "\
USAGE: gpui-pilot drag [GLOBAL OPTIONS] [SELECTOR OPTIONS] --dx <f32> --dy <f32>

Drag from a single target control by logical pixel delta (dx, dy).

OPTIONS:
    --dx <f32>              Horizontal delta in logical pixels (required)
    --dy <f32>              Vertical delta in logical pixels (required)

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot drag --socket /tmp/app.sock --id splitter --dx 120 --dy 0"
            );
        }
        Subcommand::Scroll => {
            return println!(
                "\
USAGE: gpui-pilot scroll [GLOBAL OPTIONS] [SELECTOR OPTIONS] --dx <f32> --dy <f32>

Scroll at a single target control by logical pixel delta (dx, dy).

OPTIONS:
    --dx <f32>              Horizontal scroll delta in logical pixels (required)
    --dy <f32>              Vertical scroll delta in logical pixels (required)

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot scroll --socket /tmp/app.sock --id list --dx 0 --dy -240"
            );
        }
        Subcommand::Type => {
            return println!(
                "\
USAGE: gpui-pilot type [GLOBAL OPTIONS] [SELECTOR OPTIONS] <text>

Type text into the focused plain text input (or the selected target).

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot type --socket /tmp/app.sock \"hello world\"
    gpui-pilot type --socket /tmp/app.sock --id search \"gpui\""
            );
        }
        Subcommand::Press => {
            return println!(
                "\
USAGE: gpui-pilot press [GLOBAL OPTIONS] [SELECTOR OPTIONS] <key>

Send a GPUI keystroke to the focused control or window.

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot press --socket /tmp/app.sock enter
    gpui-pilot press --socket /tmp/app.sock cmd-w"
            );
        }
        Subcommand::Resize => {
            "\
USAGE: gpui-pilot resize [GLOBAL OPTIONS] <width> <height>

Resize the active window within 320x240..4096x3072.

EXAMPLE:
    gpui-pilot resize --socket /tmp/app.sock 1280 800"
        }
        Subcommand::WaitFor => {
            return println!(
                "\
USAGE: gpui-pilot wait-for [GLOBAL OPTIONS] [SELECTOR OPTIONS] [--state <s>] [--timeout <secs>]

Poll until a selector target reaches a given UI state.

OPTIONS:
    --state <state>         visible | hidden | focused | enabled | disabled | hit
                            (default: visible)
    --timeout <secs>        Timeout in seconds in (0, 60] (default: 5)

{SELECTOR_HELP}

EXAMPLE:
    gpui-pilot wait-for --socket /tmp/app.sock --id dialog --state visible --timeout 10
    gpui-pilot wait-for --socket /tmp/app.sock --role Button --name Save --state enabled"
            );
        }
        Subcommand::Mcp => {
            "\
USAGE: gpui-pilot mcp [GLOBAL OPTIONS]
       gpui-pilot --socket <path> --mcp [--method <name>] [--out <dir>]

Run as a stdio MCP JSON-RPC 2.0 server. Connects lazily on the first tool call
and reconnects cleanly after transport errors.

EXAMPLE:
    gpui-pilot mcp --socket /tmp/app.sock --out target/ui-review"
        }
        Subcommand::Shell => {
            "\
USAGE: gpui-pilot shell [GLOBAL OPTIONS]
       gpui-pilot --socket <path> [--method <name>] [--out <dir>]

Run an interactive newline-delimited JSON command shell on stdin/stdout.
Send {\"op\":\"quit\"} or EOF to exit and write report.md.

EXAMPLE:
    gpui-pilot shell --socket /tmp/app.sock"
        }
    };
    println!("{text}");
}

fn parse_bool_value(flag: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(format!(
            "invalid boolean value '{other}' for {flag} (expected true or false)"
        )),
    }
}

fn parse_f32(flag: &str, value: &str) -> Result<f32, String> {
    value
        .parse::<f32>()
        .map_err(|_| format!("invalid number '{value}' for {flag}"))
}

fn parse_args() -> Result<Config, String> {
    let env_socket = env::var_os("GPUI_PILOT_SOCKET")
        .filter(|v| {
            let text = v.to_string_lossy();
            let trimmed = text.trim();
            !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto")
        })
        .map(PathBuf::from);
    let env_method_raw = env::var("GPUI_PILOT_METHOD").ok().filter(|v| !v.is_empty());
    let method_explicit = env_method_raw.is_some();
    let env_method = env_method_raw.unwrap_or_else(|| DEFAULT_METHOD.to_owned());
    let env_out = env::var_os("GPUI_PILOT_OUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_OUT_DIR));

    let mut cfg = Config {
        follow: false,
        subcommand: Subcommand::Shell,
        explicit_subcommand: false,
        socket: env_socket,
        app: None,
        pid: None,
        method: env_method,
        method_explicit,
        out_dir: env_out,
        window: None,
        json_output: false,
        batch: false,
        help: false,
        selector: SelectorFlags::default(),
        right: false,
        double: false,
        dx: None,
        dy: None,
        state: "visible".to_owned(),
        timeout_secs: 5.0,
        positionals: Vec::new(),
    };

    let mut args = env::args().skip(1);
    let mut after_double_dash = false;
    while let Some(arg) = args.next() {
        if after_double_dash {
            cfg.positionals.push(arg);
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            continue;
        }
        match arg.as_str() {
            "--help" | "-h" => cfg.help = true,
            "--mcp" => {
                cfg.subcommand = Subcommand::Mcp;
                cfg.explicit_subcommand = true;
            }
            "--follow" => cfg.follow = true,
            "--batch" => cfg.batch = true,
            "--json" => cfg.json_output = true,
            "--socket" => {
                let val = args.next().ok_or("missing value for --socket")?;
                cfg.socket = Some(PathBuf::from(val));
            }
            "--app" => {
                cfg.app = Some(args.next().ok_or("missing value for --app")?);
            }
            "--pid" => {
                let val = args.next().ok_or("missing value for --pid")?;
                let pid = val
                    .parse::<u32>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| format!("invalid pid '{val}' for --pid"))?;
                cfg.pid = Some(pid);
            }
            "--method" => {
                cfg.method = args.next().ok_or("missing value for --method")?;
                cfg.method_explicit = true;
            }
            "--out" => {
                let val = args.next().ok_or("missing value for --out")?;
                cfg.out_dir = PathBuf::from(val);
            }
            "--window" => {
                let val = args.next().ok_or("missing value for --window")?;
                let id = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid window id '{val}' for --window"))?;
                cfg.window = Some(id);
            }
            // Selector flags
            "--ref" => {
                cfg.selector.ref_id = Some(args.next().ok_or("missing value for --ref")?);
            }
            "--id" => {
                cfg.selector.id = Some(args.next().ok_or("missing value for --id")?);
            }
            "--role" => {
                cfg.selector.role = Some(args.next().ok_or("missing value for --role")?);
            }
            "--name" => {
                cfg.selector.name = Some(args.next().ok_or("missing value for --name")?);
            }
            "--contains" => {
                cfg.selector.contains = Some(args.next().ok_or("missing value for --contains")?);
            }
            "--within-id" => {
                cfg.selector.within_id = Some(args.next().ok_or("missing value for --within-id")?);
            }
            "--within-role" => {
                cfg.selector.within_role =
                    Some(args.next().ok_or("missing value for --within-role")?);
            }
            "--selected" => cfg.selector.selected = Some(true),
            "--focused" => cfg.selector.focused = Some(true),
            "--disabled" => cfg.selector.disabled = Some(true),
            "--hit" => cfg.selector.hit = Some(true),
            s if s.starts_with("--selected=") => {
                cfg.selector.selected = Some(parse_bool_value("--selected", &s[11..])?);
            }
            s if s.starts_with("--focused=") => {
                cfg.selector.focused = Some(parse_bool_value("--focused", &s[10..])?);
            }
            s if s.starts_with("--disabled=") => {
                cfg.selector.disabled = Some(parse_bool_value("--disabled", &s[11..])?);
            }
            s if s.starts_with("--hit=") => {
                cfg.selector.hit = Some(parse_bool_value("--hit", &s[6..])?);
            }
            // Action flags
            "--right" => cfg.right = true,
            "--double" => cfg.double = true,
            "--dx" => {
                let val = args.next().ok_or("missing value for --dx")?;
                cfg.dx = Some(parse_f32("--dx", &val)?);
            }
            "--dy" => {
                let val = args.next().ok_or("missing value for --dy")?;
                cfg.dy = Some(parse_f32("--dy", &val)?);
            }
            "--state" => {
                cfg.state = args.next().ok_or("missing value for --state")?;
            }
            "--timeout" => {
                let val = args.next().ok_or("missing value for --timeout")?;
                let secs = val
                    .parse::<f64>()
                    .map_err(|_| format!("invalid number '{val}' for --timeout"))?;
                if !(secs > 0.0 && secs <= 60.0) {
                    return Err("--timeout must be in (0, 60]".to_owned());
                }
                cfg.timeout_secs = secs;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown argument: {other}"));
            }
            word => {
                if !cfg.explicit_subcommand {
                    if let Some(sub) = Subcommand::from_name(word) {
                        cfg.subcommand = sub;
                        cfg.explicit_subcommand = true;
                        continue;
                    }
                    return Err(format!("unknown subcommand: {word} (try --help)"));
                }
                cfg.positionals.push(word.to_owned());
            }
        }
    }

    if cfg.follow && (cfg.batch || cfg.explicit_subcommand) {
        return Err("Use --follow without a subcommand or --batch".to_owned());
    }
    if cfg.batch && cfg.subcommand == Subcommand::Mcp {
        return Err("--mcp and --batch are mutually exclusive".to_owned());
    }
    if cfg.batch && cfg.subcommand != Subcommand::Shell {
        return Err("--batch is only supported in shell mode".to_owned());
    }

    Ok(cfg)
}

fn emit_json(value: &Value) {
    if let Ok(line) = serde_json::to_string(value) {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn emit_error(json_mode: bool, msg: &str) {
    if json_mode {
        emit_json(&json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("error: {msg}");
    }
}

fn connect_diagnostic(socket: &Path, err: &PilotError) -> String {
    match diagnose_endpoint(socket) {
        EndpointDiagnosis::Missing => format!(
            "cannot reach {}: {err}\n\
             hint: socket file does not exist. Check that the target GPUI app is running \
             (debug build with `--features pilot` or `gpui-pilot` with `features = [\"gpui\"]`), GPUI_PILOT_SOCKET matches the app's socket path, \
             and PilotServerHandle was not dropped (note: release builds keep the socket closed).",
            socket.display()
        ),
        EndpointDiagnosis::NotEndpoint => format!(
            "cannot reach {}: {err}\n\
             hint: path exists as a non-socket file, directory, or symlink. Point `--socket` or \
             GPUI_PILOT_SOCKET at the app's Unix socket path instead.",
            socket.display()
        ),
        EndpointDiagnosis::Other => {
            let err_str = err.to_string();
            if err_str.contains("Permission denied")
                || err_str.contains("Access is denied")
                || err_str.contains("EACCES")
                || err_str.contains("EPERM")
            {
                format!(
                    "cannot reach {}: {err}\n\
                     hint: socket exists but permission was denied. Check socket permissions or \
                     whether the app is running under a different user.",
                    socket.display()
                )
            } else {
                format!(
                    "cannot reach {}: {err}\n\
                     hint: socket exists but refused or dropped the connection. It may be a stale \
                     socket from an exited app, or the listener is not ready yet.",
                    socket.display()
                )
            }
        }
    }
}

fn open_session(cfg: &Config, socket: &Path) -> Result<Session, String> {
    let mut client = SocketClient::connect(socket, cfg.method.clone())
        .map_err(|e| connect_diagnostic(socket, &e))?;
    client
        .hello()
        .map_err(|e| format!("hello failed on {}: {e}", socket.display()))?;
    let mut session = Session::new(client, cfg.out_dir.clone()).map_err(|e| e.to_string())?;
    if let Some(win_id) = cfg.window {
        session
            .select_window_id(Some(win_id))
            .map_err(|e| format!("select window {win_id} failed: {e}"))?;
    }
    Ok(session)
}

fn run_mcp(mut lazy: LazySession) -> ExitCode {
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            emit_json(&json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": "Parse error" }
            }));
            continue;
        };
        if let Some(reply) = mcp::handle_message_lazy(msg, &mut lazy) {
            emit_json(&reply);
        }
    }
    ExitCode::SUCCESS
}

fn run_shell(mut session: Session, batch: bool) -> ExitCode {
    session.set_batch_mode(batch);
    let mut verified = false;
    let mut failed = false;
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            if batch {
                let msg = "Failed to read batch input from stdin";
                emit_json(&json!({ "ok": false, "error": msg }));
                let _ = session.record_batch_error(code::FAILED, msg);
            }
            failed = true;
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let command: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let msg = e.to_string();
                emit_json(&json!({ "ok": false, "error": &msg }));
                if batch {
                    let _ = session.record_batch_error(code::BAD_REQUEST, msg);
                    failed = true;
                    break;
                }
                continue;
            }
        };
        if command == json!({ "op": "quit" }) {
            break;
        }
        let result = session.request(command);
        emit_json(&result);
        if batch {
            if result["ok"] != true {
                failed = true;
                break;
            }
            if result.get("dispatched").is_some() {
                verified = false;
            }
            verified |= result.get("verified").is_some() || result.get("waited").is_some();
        }
    }
    if batch && !failed && !verified {
        let msg = "Batch requires an assertion after the last input";
        emit_json(&json!({
            "ok": false,
            "error": msg
        }));
        let _ = session.record_batch_error(code::BAD_REQUEST, msg);
        failed = true;
    }
    emit_json(&json!({ "report": session.report_path().display().to_string() }));
    if failed {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn format_instances_table(instances: &[InstanceRecord]) -> String {
    if instances.is_empty() {
        return "No running gpui-pilot instances found.\n\
                hint: start the target GPUI app in a debug build with `--features pilot` or `gpui-pilot` with `features = [\"gpui\"]` and set \
                GPUI_PILOT=1 (or GPUI_PILOT_SOCKET=auto / /path/to/app.sock)."
            .to_owned();
    }

    let rows: Vec<[String; 4]> = instances
        .iter()
        .map(|rec| {
            [
                rec.pid.to_string(),
                rec.app.clone(),
                rec.method.clone(),
                rec.socket.display().to_string(),
            ]
        })
        .collect();
    let headers = ["PID", "APP", "METHOD", "SOCKET"];
    let mut widths = [headers[0].len(), headers[1].len(), headers[2].len()];
    for row in &rows {
        for (i, w) in widths.iter_mut().enumerate() {
            *w = (*w).max(row[i].len());
        }
    }
    let mut lines = Vec::with_capacity(rows.len() + 1);
    lines.push(format!(
        "{:<w0$}  {:<w1$}  {:<w2$}  {}",
        headers[0],
        headers[1],
        headers[2],
        headers[3],
        w0 = widths[0],
        w1 = widths[1],
        w2 = widths[2],
    ));
    for row in &rows {
        lines.push(format!(
            "{:<w0$}  {:<w1$}  {:<w2$}  {}",
            row[0],
            row[1],
            row[2],
            row[3],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
        ));
    }
    lines.join("\n")
}

fn run_ps(cfg: &Config) -> ExitCode {
    let instances =
        discovery::filter_instances(discovery::discover_instances(), cfg.app.as_deref(), cfg.pid);
    if cfg.json_output {
        emit_json(&json!({ "ok": true, "instances": instances }));
    } else {
        println!("{}", format_instances_table(&instances));
    }
    ExitCode::SUCCESS
}

fn run_doctor(cfg: &Config, socket: &Path) -> ExitCode {
    let mut client = match SocketClient::connect(socket, cfg.method.clone()) {
        Ok(c) => c,
        Err(e) => {
            emit_error(cfg.json_output, &connect_diagnostic(socket, &e));
            return ExitCode::from(1);
        }
    };
    let hello = match client.hello() {
        Ok(v) => v,
        Err(e) => {
            emit_error(cfg.json_output, &format!("hello failed: {e}"));
            return ExitCode::from(1);
        }
    };
    let windows_res = match client.call_ui(json!({ "op": "list_windows" })) {
        Ok(v) => v,
        Err(e) => {
            emit_error(
                cfg.json_output,
                &format!("list_windows failed using method '{}': {e}", cfg.method),
            );
            return ExitCode::from(1);
        }
    };
    let window_count = windows_res
        .get("windows")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    let diagnostics = collect_doctor_id_diagnostics(&mut client, window_count, cfg.window);

    if cfg.json_output {
        let mut out = json!({
            "ok": true,
            "socket": socket.display().to_string(),
            "method": cfg.method,
            "hello": hello,
            "window_count": window_count,
            "windows": windows_res.get("windows").cloned().unwrap_or_else(|| json!([])),
        });
        match &diagnostics {
            DoctorDiagnostics::SkippedNoWindows => {
                out["diagnostics_checked"] = json!(false);
            }
            DoctorDiagnostics::Checked {
                node_count,
                root_only,
                unstable,
                duplicates,
            } => {
                out["diagnostics_checked"] = json!(true);
                out["node_count"] = json!(node_count);
                let warnings = build_doctor_warnings(*node_count, *root_only, unstable, duplicates);
                if !warnings.is_empty() {
                    out["warnings"] = json!(warnings);
                }
            }
            DoctorDiagnostics::ObserveFailed(err) => {
                out["diagnostics_checked"] = json!(false);
                out["observation_error"] = json!(err);
                out["warnings"] = json!([format!(
                    "control diagnostics skipped (observe failed: {err})"
                )]);
            }
        }
        emit_json(&out);
    } else {
        print_doctor_text(cfg, socket, &hello, window_count, &diagnostics);
    }
    ExitCode::SUCCESS
}

enum DoctorDiagnostics {
    SkippedNoWindows,
    Checked {
        node_count: usize,
        root_only: bool,
        unstable: Vec<UnstableControl>,
        duplicates: Vec<(String, usize)>,
    },
    ObserveFailed(String),
}

fn collect_doctor_id_diagnostics(
    client: &mut SocketClient,
    window_count: usize,
    window: Option<u64>,
) -> DoctorDiagnostics {
    if window_count == 0 {
        return DoctorDiagnostics::SkippedNoWindows;
    }
    let mut req = json!({ "op": "observe", "capture": false });
    if let Some(w) = window {
        req["window"] = json!(w);
    }
    let obs = match client.call_ui(req) {
        Ok(v) => v,
        Err(e) => return DoctorDiagnostics::ObserveFailed(e.to_string()),
    };
    let Some(nodes) = obs.get("nodes").and_then(Value::as_array) else {
        return DoctorDiagnostics::ObserveFailed("observe response missing nodes array".to_owned());
    };
    let root_only =
        nodes.len() == 1 && nodes[0].get("role").and_then(Value::as_str) == Some("Window");
    DoctorDiagnostics::Checked {
        node_count: nodes.len(),
        root_only,
        unstable: find_unstable_id_controls(nodes),
        duplicates: find_duplicate_interactive_ids(nodes),
    }
}

fn build_doctor_warnings(
    node_count: usize,
    root_only: bool,
    unstable: &[UnstableControl],
    duplicates: &[(String, usize)],
) -> Vec<String> {
    let mut warnings = Vec::new();
    if node_count == 0 {
        warnings.push(
            "observe returned 0 nodes (empty UI tree); window may have zero viewport size, be unrendered, or lack accessibility nodes"
                .to_owned(),
        );
    } else if root_only {
        warnings.push(
            "observe returned only the root Window node (0 child controls); controls may lack AccessKit roles/labels (.role(...).aria_label(...))"
                .to_owned(),
        );
    }
    if !unstable.is_empty() {
        let preview = format_unstable_preview(unstable, 3);
        warnings.push(format!(
            "{} interactive control(s) lack a stable ID ({preview}); \
             add .id(\"my-control\").role(Role::Button).aria_label(\"...\")",
            unstable.len()
        ));
    }
    if !duplicates.is_empty() {
        let preview = format_duplicate_preview(duplicates, 3);
        warnings.push(format!(
            "{} duplicate interactive ID(s) ({preview}); \
             give each interactive control a unique .id(\"...\")",
            duplicates.len()
        ));
    }
    warnings
}

fn print_doctor_text(
    cfg: &Config,
    socket: &Path,
    hello: &Value,
    window_count: usize,
    diagnostics: &DoctorDiagnostics,
) {
    let protocol = hello
        .get("protocol")
        .and_then(Value::as_u64)
        .map_or_else(|| "unknown".to_owned(), |v| v.to_string());
    let server_name = hello
        .get("server")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let server_ver = hello.get("version").and_then(Value::as_str).unwrap_or("");
    println!("ok: connected to {}", socket.display());
    println!("protocol: {protocol}");
    if server_ver.is_empty() {
        println!("server: {server_name}");
    } else {
        println!("server: {server_name} {server_ver}");
    }
    println!("method: {}", cfg.method);
    println!("windows: {window_count}");
    match diagnostics {
        DoctorDiagnostics::SkippedNoWindows => {
            println!("info: control diagnostics skipped (no open windows)");
        }
        DoctorDiagnostics::Checked {
            node_count,
            root_only,
            unstable,
            duplicates,
        } => {
            if *node_count == 0 {
                println!("warning: observe returned 0 nodes (empty UI tree)");
                println!(
                    "hint: check that the window has non-zero viewport size and has rendered accessibility nodes"
                );
            } else if *root_only {
                println!("warning: observe returned only the root Window node (0 child controls)");
                println!(
                    "hint: add .id(\"...\").role(Role::Button).aria_label(\"...\") to interactive controls"
                );
            }
            if !unstable.is_empty() {
                let preview = format_unstable_preview(unstable, 3);
                println!(
                    "warning: {} interactive control(s) lack a stable ID ({preview})",
                    unstable.len()
                );
                println!("hint: add .id(\"my-control\").role(Role::Button).aria_label(\"...\")");
            }
            if !duplicates.is_empty() {
                let preview = format_duplicate_preview(duplicates, 3);
                println!(
                    "warning: {} duplicate interactive ID(s) ({preview})",
                    duplicates.len()
                );
                println!("hint: give each interactive control a unique .id(\"...\")");
            }
        }
        DoctorDiagnostics::ObserveFailed(err) => {
            println!("warning: control diagnostics skipped (observe failed: {err})");
        }
    }
}

fn format_windows_table(res: &Value) -> String {
    let windows = res
        .get("windows")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if windows.is_empty() {
        return "No open windows.".to_owned();
    }

    let rows: Vec<[String; 5]> = windows
        .iter()
        .map(|w| {
            let id = w
                .get("window")
                .and_then(Value::as_u64)
                .map_or_else(|| "-".to_owned(), |v| v.to_string());
            let kind = w.get("kind").and_then(Value::as_str).unwrap_or("-");
            let focused = if w.get("focused").and_then(Value::as_bool) == Some(true) {
                "yes"
            } else {
                "no"
            };
            let active = if w.get("active").and_then(Value::as_bool) == Some(true) {
                "yes"
            } else {
                "no"
            };
            let title = w.get("title").and_then(Value::as_str).unwrap_or("");
            [
                id,
                kind.to_owned(),
                focused.to_owned(),
                active.to_owned(),
                title.to_owned(),
            ]
        })
        .collect();

    let headers = ["ID", "KIND", "FOCUSED", "ACTIVE", "TITLE"];
    let mut widths = [
        headers[0].len(),
        headers[1].len(),
        headers[2].len(),
        headers[3].len(),
    ];
    for row in &rows {
        for (i, w) in widths.iter_mut().enumerate() {
            *w = (*w).max(row[i].len());
        }
    }

    let mut lines = Vec::with_capacity(rows.len() + 1);
    lines.push(format!(
        "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}",
        headers[0],
        headers[1],
        headers[2],
        headers[3],
        headers[4],
        w0 = widths[0],
        w1 = widths[1],
        w2 = widths[2],
        w3 = widths[3],
    ));
    for row in &rows {
        lines.push(format!(
            "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}",
            row[0],
            row[1],
            row[2],
            row[3],
            row[4],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
        ));
    }
    lines.join("\n")
}

fn format_node_line(node: &Value) -> String {
    let ref_str = node.get("ref").and_then(Value::as_str).unwrap_or("-");
    let role = node.get("role").and_then(Value::as_str).unwrap_or("Node");
    let mut line = format!("[{ref_str}] {role}");
    if let Some(id) = node.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            line.push('#');
            line.push_str(id);
        }
    }
    if let Some(name) = node.get("name").and_then(Value::as_str) {
        if !name.is_empty() {
            line.push_str(&format!(" \"{name}\""));
        }
    }
    let mut states = Vec::new();
    for flag in ["focused", "selected", "disabled", "expanded"] {
        if node.get(flag).and_then(Value::as_bool) == Some(true) {
            states.push(flag);
        }
    }
    if !states.is_empty() {
        line.push_str(&format!(" [{}]", states.join(", ")));
    }
    line
}

fn append_tree_node(
    ref_id: &str,
    depth: usize,
    by_ref: &HashMap<&str, &Value>,
    visited: &mut HashSet<String>,
    lines: &mut Vec<String>,
) {
    if !visited.insert(ref_id.to_owned()) {
        return;
    }
    let Some(node) = by_ref.get(ref_id) else {
        return;
    };
    let indent = "  ".repeat(depth);
    lines.push(format!("{indent}{}", format_node_line(node)));
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            if let Some(child_ref) = child.as_str() {
                append_tree_node(child_ref, depth + 1, by_ref, visited, lines);
            }
        }
    }
}

fn format_snapshot_tree(frame: &Value) -> String {
    let nodes = frame
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if nodes.is_empty() {
        return "(no nodes)".to_owned();
    }

    let mut by_ref: HashMap<&str, &Value> = HashMap::with_capacity(nodes.len());
    let mut has_parent: HashSet<&str> = HashSet::new();
    for node in nodes {
        if let Some(r) = node.get("ref").and_then(Value::as_str) {
            by_ref.insert(r, node);
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                if let Some(child_ref) = child.as_str() {
                    has_parent.insert(child_ref);
                }
            }
        }
    }

    let mut visited = HashSet::new();
    let mut lines = Vec::with_capacity(nodes.len());
    for node in nodes {
        if let Some(r) = node.get("ref").and_then(Value::as_str) {
            if !has_parent.contains(r) {
                append_tree_node(r, 0, &by_ref, &mut visited, &mut lines);
            }
        }
    }
    // Emit any remaining nodes (e.g. nodes without refs or disconnected cycles).
    for node in nodes {
        match node.get("ref").and_then(Value::as_str) {
            Some(r) if !visited.contains(r) => {
                append_tree_node(r, 0, &by_ref, &mut visited, &mut lines);
            }
            None => lines.push(format_node_line(node)),
            _ => {}
        }
    }
    lines.join("\n")
}

fn print_action_summary(verb: &str, res: &Value) {
    let dispatched = res
        .get("dispatched")
        .and_then(Value::as_str)
        .unwrap_or("<target>");
    let layer = res.get("layer").and_then(Value::as_str).unwrap_or("-");
    let focus = res.get("focus").and_then(Value::as_str).unwrap_or("-");
    println!("{verb}: {dispatched} (layer: {layer}, focus: {focus})");
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UnstableControl {
    role: String,
    name: String,
    ref_id: String,
    id: String,
}

impl UnstableControl {
    fn display_label(&self) -> String {
        let mut out = if self.ref_id.is_empty() {
            self.role.clone()
        } else {
            format!("[{}] {}", self.ref_id, self.role)
        };
        if !self.id.is_empty() {
            out.push('#');
            out.push_str(&self.id);
        }
        if !self.name.is_empty() {
            out.push_str(&format!(" \"{}\"", self.name));
        }
        out
    }
}

fn is_interactive_control(node: &Value) -> bool {
    let role = node.get("role").and_then(Value::as_str).unwrap_or("");
    if role == "Window" {
        return false;
    }
    let clickable = node.get("clickable").and_then(Value::as_bool) == Some(true);
    let interactive_role = matches!(
        role,
        "Button"
            | "TextInput"
            | "MultilineTextInput"
            | "PasswordInput"
            | "SearchInput"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "Slider"
            | "MenuItem"
            | "Tab"
            | "Link"
            | "ComboBox"
    );
    clickable || interactive_role
}

fn is_source_location_id(id: &str) -> bool {
    let mut rest = id;
    while let Some(idx) = rest.find(".rs:") {
        let after = &rest[idx + 4..];
        if after.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return true;
        }
        rest = after;
    }
    false
}

fn is_unstable_id(id: &str) -> bool {
    id.is_empty() || id.chars().all(|c| c.is_ascii_digit()) || is_source_location_id(id)
}

fn find_unstable_id_controls(nodes: &[Value]) -> Vec<UnstableControl> {
    let mut out = Vec::new();
    for node in nodes {
        if !is_interactive_control(node) {
            continue;
        }
        let id = node.get("id").and_then(Value::as_str).unwrap_or("");
        if is_unstable_id(id) {
            let role = node.get("role").and_then(Value::as_str).unwrap_or("");
            let name = node
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let ref_id = node
                .get("ref")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            out.push(UnstableControl {
                role: if role.is_empty() {
                    "Node".to_owned()
                } else {
                    role.to_owned()
                },
                name,
                ref_id,
                id: id.to_owned(),
            });
        }
    }
    out
}

fn find_duplicate_interactive_ids(nodes: &[Value]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for node in nodes {
        if !is_interactive_control(node) {
            continue;
        }
        let id = node.get("id").and_then(Value::as_str).unwrap_or("");
        if !is_unstable_id(id) {
            *counts.entry(id).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .map(|(id, count)| (id.to_owned(), count))
        .collect()
}

fn format_unstable_preview(controls: &[UnstableControl], limit: usize) -> String {
    let shown: Vec<String> = controls
        .iter()
        .take(limit)
        .map(UnstableControl::display_label)
        .collect();
    if controls.len() > limit {
        format!("{}, +{} more", shown.join(", "), controls.len() - limit)
    } else {
        shown.join(", ")
    }
}

fn format_duplicate_preview(duplicates: &[(String, usize)], limit: usize) -> String {
    let shown: Vec<String> = duplicates
        .iter()
        .take(limit)
        .map(|(id, count)| format!("#{id} ({count}x)"))
        .collect();
    if duplicates.len() > limit {
        format!("{}, +{} more", shown.join(", "), duplicates.len() - limit)
    } else {
        shown.join(", ")
    }
}

fn is_not_found_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("found 0")
        || lower.contains("not_found")
        || lower.contains("not found")
        || lower.contains("target vanished")
}

fn print_matches(res: &Value) {
    let matches = res
        .get("matches")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if matches.is_empty() {
        println!("No matching nodes.");
        println!(
            "hint: run `gpui-pilot snapshot` to inspect available nodes and ensure the control \
             has a stable .id(\"...\") and accessible role/label"
        );
        return;
    }
    for node in matches {
        println!("{}", format_node_line(node));
    }
}

fn with_ok(value: Value) -> Value {
    match value {
        Value::Object(mut m) => {
            m.insert("ok".to_owned(), Value::Bool(true));
            Value::Object(m)
        }
        other => json!({ "ok": true, "result": other }),
    }
}

fn run_subcommand(cfg: &Config, mut session: Session) -> ExitCode {
    let result: Result<Value, String> = match cfg.subcommand {
        Subcommand::Ps => unreachable!("ps handled before opening session"),
        Subcommand::Shell => return run_shell(session, cfg.batch),
        Subcommand::Mcp => unreachable!("mcp handled before opening session"),
        Subcommand::Doctor => unreachable!("doctor handled before opening session"),
        Subcommand::Windows => session.list_windows().map_err(|e| e.to_string()),
        Subcommand::Snapshot => session.snapshot().map_err(|e| e.to_string()),
        Subcommand::Screenshot => session.screenshot().map_err(|e| e.to_string()),
        Subcommand::Find => (|| {
            let loc = cfg.selector.build_locator()?;
            if loc.is_ref() {
                session.snapshot().map_err(|e| e.to_string())?;
            }
            session.find_locator(&loc).map_err(|e| e.to_string())
        })(),
        Subcommand::Click => (|| {
            let loc = cfg.selector.build_locator()?;
            session.snapshot().map_err(|e| e.to_string())?;
            let res = if cfg.right {
                session.right_click_locator(&loc)
            } else if cfg.double {
                session.double_click_locator(&loc)
            } else {
                session.click_locator(&loc)
            };
            res.map_err(|e| e.to_string())
        })(),
        Subcommand::Hover => (|| {
            let loc = cfg.selector.build_locator()?;
            session.snapshot().map_err(|e| e.to_string())?;
            session.hover_locator(&loc).map_err(|e| e.to_string())
        })(),
        Subcommand::Drag => (|| {
            let loc = cfg.selector.build_locator()?;
            let dx = cfg.dx.ok_or("drag requires --dx <f32>")?;
            let dy = cfg.dy.ok_or("drag requires --dy <f32>")?;
            session.snapshot().map_err(|e| e.to_string())?;
            session
                .drag_locator(&loc, dx, dy)
                .map_err(|e| e.to_string())
        })(),
        Subcommand::Scroll => (|| {
            let loc = cfg.selector.build_locator()?;
            let dx = cfg.dx.ok_or("scroll requires --dx <f32>")?;
            let dy = cfg.dy.ok_or("scroll requires --dy <f32>")?;
            session.snapshot().map_err(|e| e.to_string())?;
            session
                .scroll_locator(&loc, dx, dy)
                .map_err(|e| e.to_string())
        })(),
        Subcommand::Type => (|| {
            let text = cfg
                .positionals
                .first()
                .ok_or("type requires <text> argument")?;
            session.snapshot().map_err(|e| e.to_string())?;
            if cfg.selector.has_any() {
                let loc = cfg.selector.build_locator()?;
                session
                    .type_into(&loc, text.clone())
                    .map_err(|e| e.to_string())
            } else {
                session.type_text(text.clone()).map_err(|e| e.to_string())
            }
        })(),
        Subcommand::Press => (|| {
            let key = cfg
                .positionals
                .first()
                .ok_or("press requires <key> argument")?;
            session.snapshot().map_err(|e| e.to_string())?;
            if cfg.selector.has_any() {
                let loc = cfg.selector.build_locator()?;
                let mut args = Map::new();
                args.insert("target".to_owned(), loc.to_value().map_err(|e| e.message)?);
                args.insert("key".to_owned(), Value::String(key.clone()));
                session.action("press", args).map_err(|e| e.to_string())
            } else {
                session.press_key(key.clone()).map_err(|e| e.to_string())
            }
        })(),
        Subcommand::Resize => (|| {
            if cfg.positionals.len() < 2 {
                return Err("resize requires <width> <height> arguments".to_owned());
            }
            let w = parse_f32("<width>", &cfg.positionals[0])?;
            let h = parse_f32("<height>", &cfg.positionals[1])?;
            session.snapshot().map_err(|e| e.to_string())?;
            session.resize_window(w, h).map_err(|e| e.to_string())
        })(),
        Subcommand::WaitFor => (|| {
            let loc = cfg.selector.build_locator()?;
            let state = WaitState::from_str(&cfg.state).map_err(|e| e.message)?;
            session
                .wait_for_locator(&loc, state, Duration::from_secs_f64(cfg.timeout_secs))
                .map_err(|e| e.to_string())
        })(),
    };

    let val = match result {
        Ok(v) => v,
        Err(msg) => {
            let msg = if is_not_found_error(&msg) {
                format!(
                    "{msg}\nhint: run `gpui-pilot snapshot` to inspect available nodes and ensure \
                     the control has a stable .id(\"...\") and accessible role/label"
                )
            } else {
                msg
            };
            emit_error(cfg.json_output, &msg);
            return ExitCode::from(1);
        }
    };

    if cfg.json_output {
        emit_json(&with_ok(val));
        return ExitCode::SUCCESS;
    }

    print_subcommand_result(cfg, &val);
    ExitCode::SUCCESS
}

fn print_subcommand_result(cfg: &Config, val: &Value) {
    match cfg.subcommand {
        Subcommand::Windows => println!("{}", format_windows_table(val)),
        Subcommand::Snapshot => {
            println!("{}", format_snapshot_tree(val));
            let _ = io::stdout().flush();
            if val.get("focus_state").and_then(Value::as_str) == Some("non_a11y_handle") {
                eprintln!(
                    "hint: window focus rests on a GPUI FocusHandle without an accessibility role (not lost focus)"
                );
            }
            if let Some(nodes) = val.get("nodes").and_then(Value::as_array) {
                print_snapshot_id_hints(nodes);
            }
        }
        Subcommand::Screenshot => {
            let file = val
                .get("screenshot")
                .and_then(Value::as_str)
                .unwrap_or("unknown.png");
            let full_path = cfg.out_dir.join(file);
            let nodes = val
                .get("nodes")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let layer = val.get("layer").and_then(Value::as_str).unwrap_or("-");
            println!(
                "saved: {} (layer: {layer}, nodes: {nodes})",
                full_path.display()
            );
        }
        Subcommand::Find => print_matches(val),
        Subcommand::Click
        | Subcommand::Hover
        | Subcommand::Drag
        | Subcommand::Scroll
        | Subcommand::Type
        | Subcommand::Press
        | Subcommand::Resize => print_action_summary(cfg.subcommand.as_str(), val),
        Subcommand::WaitFor => {
            let count = val
                .get("matches")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            println!("ok: state '{}' matched {count} node(s)", cfg.state);
        }
        Subcommand::Ps | Subcommand::Shell | Subcommand::Mcp | Subcommand::Doctor => {}
    }
}

fn print_snapshot_id_hints(nodes: &[Value]) {
    let unstable = find_unstable_id_controls(nodes);
    if !unstable.is_empty() {
        let preview = format_unstable_preview(&unstable, 3);
        eprintln!(
            "hint: {} interactive control(s) lack a stable ID ({preview}); \
             add .id(\"...\") so selectors stay reliable",
            unstable.len()
        );
    }
    let duplicates = find_duplicate_interactive_ids(nodes);
    if !duplicates.is_empty() {
        let preview = format_duplicate_preview(&duplicates, 3);
        eprintln!(
            "hint: {} duplicate interactive ID(s) ({preview}); \
             give each interactive control a unique .id(\"...\")",
            duplicates.len()
        );
    }
}

fn main() -> ExitCode {
    if matches!(env::args().nth(1).as_deref(), Some("-V" | "--version")) {
        println!("gpui-pilot {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let mut cfg = match parse_args() {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };
    if cfg.help {
        if cfg.explicit_subcommand {
            print_subcommand_help(cfg.subcommand);
        } else {
            print_main_help();
        }
        return ExitCode::SUCCESS;
    }
    if cfg.subcommand == Subcommand::Ps {
        return run_ps(&cfg);
    }
    if cfg.subcommand == Subcommand::Mcp && !cfg.follow {
        let lazy = match cfg.socket.clone() {
            Some(socket) => LazySession::new(socket, cfg.method, cfg.out_dir),
            None => LazySession::new_auto(cfg.app, cfg.pid, cfg.method, cfg.out_dir),
        };
        return run_mcp(lazy);
    }
    let socket = match cfg.socket.clone() {
        Some(socket) => socket,
        None => match discovery::resolve_instance(cfg.app.as_deref(), cfg.pid) {
            Ok(rec) => {
                if !cfg.method_explicit && !rec.method.is_empty() {
                    cfg.method = rec.method;
                }
                rec.socket
            }
            Err(err) => {
                emit_error(cfg.json_output, &err.to_string());
                return ExitCode::from(1);
            }
        },
    };

    if cfg.follow {
        return match gpui_pilot::client::follow::follow(
            &socket,
            cfg.method,
            cfg.window,
            &cfg.out_dir,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                if e.code == gpui_pilot::protocol::code::DISCONNECTED || !socket.exists() {
                    emit_error(cfg.json_output, &connect_diagnostic(&socket, &e));
                } else {
                    eprintln!("Pilot timeline: {e}");
                }
                ExitCode::FAILURE
            }
        };
    }
    if cfg.subcommand == Subcommand::Mcp {
        unreachable!("mcp handled before socket resolution");
    }
    if cfg.subcommand == Subcommand::Doctor {
        return run_doctor(&cfg, &socket);
    }

    let session = match open_session(&cfg, &socket) {
        Ok(s) => s,
        Err(msg) => {
            emit_error(cfg.json_output, &msg);
            return ExitCode::from(1);
        }
    };
    run_subcommand(&cfg, session)
}
