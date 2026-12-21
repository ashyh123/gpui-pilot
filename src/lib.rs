//! Standalone GPUI UI review engine, compositor, socket client, server, and MCP server.

// Feature-unify the upstream Metal capture implementation with the app.
#[cfg(all(target_os = "macos", feature = "gpui"))]
use gpui_platform_macos as _;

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

#[cfg(all(target_os = "macos", feature = "gpui"))]
pub mod engine;
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub mod host;
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub mod prompt;
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub mod timeline;

#[cfg(all(target_os = "macos", feature = "gpui"))]
pub use engine::handle_request;
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub use host::{HostSurface, OverlaySurface, SimpleHost, UiReviewHost, WindowInfo};
pub use locator::{Expectation, Locator, WaitState};
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub use prompt::install_prompt_builder;
pub use protocol::{code, PilotError};
#[cfg(all(target_os = "macos", feature = "gpui"))]
pub use server::{PilotServer, PilotServerBuilder, PilotServerHandle};
#[cfg(any(unix, windows))]
pub use server::{RpcServer, ServerConfig, UnixRpcServer};
