//! Standalone GPUI UI review engine, compositor, socket client, server, and MCP server.

// Feature-unify the upstream platform backend with the app.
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
    feature = "gpui"
))]
pub mod engine;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub mod host;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub mod prompt;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub mod timeline;

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub use engine::handle_request;
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub use host::{HostSurface, OverlaySurface, SimpleHost, UiReviewHost, WindowInfo};
pub use locator::{Expectation, Locator, WaitState};
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub use prompt::install_prompt_builder;
pub use protocol::{code, PilotError};
#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub use server::{PilotServer, PilotServerBuilder, PilotServerHandle};
#[cfg(any(unix, windows))]
pub use server::{RpcServer, ServerConfig, UnixRpcServer};
