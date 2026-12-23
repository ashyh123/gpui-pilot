//! Native Shell adapter and automated bug-capture plugin for GPUI Pilot.

#[cfg(all(feature = "gpui", feature = "gpui-fast"))]
compile_error!("features `gpui` and `gpui-fast` are mutually exclusive");

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub(crate) use ::gpui;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui-fast",
    not(feature = "gpui")
))]
pub(crate) use gpui_fast as gpui;

/// Whether automated bug capture is active for this build configuration.
pub const fn is_capture_enabled() -> bool {
    cfg!(any(debug_assertions, feature = "pilot-bug-capture"))
}

pub mod bridge;
pub mod bundle;
pub mod collector;
pub mod detector;
pub mod redaction;
pub mod shell;

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use bridge::attach_from_env;
pub use bridge::ShellBugMonitor;
pub use bundle::BundleWriter;
pub use collector::{install_panic_hook, BugCollector};
pub use detector::{default_detectors, BugDetector, Finding, Severity};
pub use gpui_pilot::protocol::{RegionBounds, ShellRegion, ShellRegionKind, WindowRole};
pub use redaction::{redact_event, redact_message, ControlSample, EventKind, ShellEvent};
pub use shell::ShellHostConfig;
