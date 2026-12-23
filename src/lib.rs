//! Standalone GPUI UI review engine, compositor, socket client, server, and MCP server.

#[cfg(all(feature = "gpui", feature = "gpui-fast"))]
compile_error!("features `gpui` and `gpui-fast` are mutually exclusive");

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
#[doc(hidden)]
pub use ::gpui as __gpui;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub(crate) use __gpui as gpui;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui-fast",
    not(feature = "gpui")
))]
#[doc(hidden)]
pub use gpui_fast as __gpui;

// Feature-unify the upstream platform backend with the app.
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui-fast",
    not(feature = "gpui")
))]
use gpui_fast_platform as _;
#[cfg(all(target_os = "linux", feature = "gpui"))]
use gpui_platform_linux as _;
#[cfg(all(target_os = "macos", feature = "gpui"))]
use gpui_platform_macos as _;
#[cfg(all(target_os = "windows", feature = "gpui"))]
use gpui_platform_windows as _;

/// Whether this platform backend implements offscreen `Window::render_to_image()`.
pub const fn supports_capture() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

#[cfg(any(unix, windows))]
pub mod client;
pub mod compositor;
#[cfg(any(unix, windows))]
pub mod discovery;
pub mod locator;
pub mod mcp;
pub mod protocol;
#[cfg(any(unix, windows))]
pub mod server;
#[cfg(any(unix, windows))]
pub mod transport;

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub mod engine;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub mod host;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub mod prompt;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub mod timeline;

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use engine::handle_request;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use host::{HostSurface, OverlaySurface, SimpleHost, UiReviewHost, WindowInfo};
pub use locator::{Expectation, Locator, WaitState};
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use prompt::install_prompt_builder;
pub use protocol::{code, PilotError};
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use server::{PilotServer, PilotServerBuilder, PilotServerHandle};
#[cfg(any(unix, windows))]
pub use server::{RpcServer, ServerConfig, UnixRpcServer};
