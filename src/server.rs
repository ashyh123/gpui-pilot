//! Built-in local IPC JSON-RPC server and optional GPUI foreground bridge.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::protocol::PilotError;
use crate::transport::{TransportListener, TransportStream};

/// Configuration for [`UnixRpcServer`].
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub socket_path: PathBuf,
    pub method: String,
    pub accept_legacy_method: bool,
}

impl ServerConfig {
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            method: "pilot".to_owned(),
            accept_legacy_method: true,
        }
    }

    pub fn method(mut self, method: impl Into<String>) -> Self {
        self.method = method.into();
        self
    }

    pub fn accept_legacy_method(mut self, accept: bool) -> Self {
        self.accept_legacy_method = accept;
        self
    }
}

fn is_truthy(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

/// Parse Pilot server configuration from environment-like values.
///
/// Returns `None` when `socket` is `None` or empty/whitespace-only.
/// When `socket` is `"auto"` (ASCII case-insensitive), allocates a private socket path
/// under [`crate::discovery::registry_dir()`] via [`crate::discovery::default_auto_socket_path`].
/// Non-empty `method` overrides [`ServerConfig::method`].
/// `background` values of `"1"` or ASCII case-insensitive `"true"` enable background mode.
#[doc(hidden)]
pub fn env_server_config(
    socket: Option<std::ffi::OsString>,
    method: Option<String>,
    background: Option<String>,
) -> Option<(ServerConfig, bool)> {
    let socket = socket?;
    let socket_text = socket.to_string_lossy();
    let trimmed = socket_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let socket_path = if trimmed.eq_ignore_ascii_case("auto") {
        let app_name = crate::discovery::current_app_name();
        crate::discovery::default_auto_socket_path(&app_name).ok()?
    } else {
        PathBuf::from(socket)
    };
    let mut config = ServerConfig::new(socket_path);
    if let Some(method) = method {
        if !method.is_empty() {
            config = config.method(method);
        }
    }
    let bg = background.as_deref().map(is_truthy).unwrap_or(false);
    Some((config, bg))
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        feature = "gpui"
    )),
    allow(dead_code)
)]
fn env_server_config_from_env() -> Option<(ServerConfig, bool)> {
    let mut socket = std::env::var_os("GPUI_PILOT_SOCKET");
    let has_explicit_socket = socket
        .as_ref()
        .is_some_and(|v| !v.to_string_lossy().trim().is_empty());
    if !has_explicit_socket
        && std::env::var("GPUI_PILOT")
            .ok()
            .is_some_and(|v| is_truthy(&v))
    {
        socket = Some(std::ffi::OsString::from("auto"));
    }
    env_server_config(
        socket,
        std::env::var("GPUI_PILOT_METHOD").ok(),
        std::env::var("GPUI_PILOT_BACKGROUND").ok(),
    )
}

/// Callback invoked when a client sends a reply for a JSON-RPC request.
pub type RpcResponder = Box<dyn FnOnce(Result<Value, PilotError>) + Send + 'static>;

/// Request handler for [`UnixRpcServer`].
pub type RpcHandler = Arc<dyn Fn(Value, RpcResponder) + Send + Sync + 'static>;

type ScopedRequest = (u64, Option<(Value, RpcResponder)>);

fn write_reply(
    writer: &Arc<std::sync::Mutex<TransportStream>>,
    id: Value,
    result: Result<Value, PilotError>,
) {
    let payload = match result {
        Ok(value) => json!({ "id": id, "result": value }),
        Err(err) => json!({
            "id": id,
            "error": {
                "code": err.code,
                "message": err.message,
            }
        }),
    };
    let mut line = serde_json::to_string(&payload).unwrap_or_else(|_| {
        r#"{"id":null,"error":{"code":"failed","message":"serialize reply failed"}}"#.to_owned()
    });
    line.push('\n');
    if let Ok(mut guard) = writer.lock() {
        let _ = guard.write_all(line.as_bytes());
        let _ = guard.flush();
    }
}

fn serve_connection(
    stream: TransportStream,
    config: Arc<ServerConfig>,
    handler: RpcHandler,
    shutdown: Arc<AtomicBool>,
) {
    if !stream.peer_same_user() {
        return;
    }
    // On macOS/BSD, accepted streams inherit O_NONBLOCK from a nonblocking listener.
    // Restore blocking mode so large replies (e.g. PNG screenshots) don't hit WouldBlock.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let writer = Arc::new(std::sync::Mutex::new(writer_stream));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    while !shutdown.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => break,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                write_reply(
                    &writer,
                    Value::Null,
                    Err(PilotError::bad_request(format!("invalid JSON: {e}"))),
                );
                continue;
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        if method == "hello" {
            write_reply(
                &writer,
                id,
                Ok(json!({
                    "protocol": 1,
                    "server": "gpui-pilot",
                    "version": env!("CARGO_PKG_VERSION"),
                    "capabilities": {
                        "capture": crate::supports_capture(),
                        "multi_subscriber": true,
                    },
                })),
            );
            continue;
        }

        let is_ui_method =
            method == config.method || (config.accept_legacy_method && method == "dev_verify_ui");
        if !is_ui_method {
            write_reply(
                &writer,
                id,
                Err(PilotError::bad_request(format!("Unknown method: {method}"))),
            );
            continue;
        }

        let (tx, rx) = std::sync::mpsc::channel();
        handler(
            params,
            Box::new(move |res| {
                let _ = tx.send(res);
            }),
        );
        let reply = rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| Err(PilotError::failed("handler timed out or dropped responder")));
        write_reply(&writer, id, reply);
    }
}

/// Cross-platform local IPC JSON-RPC server with same-user peer verification.
pub struct UnixRpcServer {
    socket_path: PathBuf,
    listener: Arc<TransportListener>,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    conn_threads: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
    _registration: Option<crate::discovery::RegistrationGuard>,
}

/// Platform-neutral alias for [`UnixRpcServer`].
pub type RpcServer = UnixRpcServer;

impl UnixRpcServer {
    /// Bind a private local IPC endpoint at `config.socket_path` and start serving requests.
    pub fn bind<F>(config: ServerConfig, handler: F) -> Result<Self, PilotError>
    where
        F: Fn(Value, RpcResponder) + Send + Sync + 'static,
    {
        Self::bind_scoped(config, move |(_, request)| {
            if let Some((params, respond)) = request {
                handler(params, respond);
            }
        })
    }

    fn bind_scoped(
        config: ServerConfig,
        handler: impl Fn(ScopedRequest) + Send + Sync + 'static,
    ) -> Result<Self, PilotError> {
        let listener = Arc::new(TransportListener::bind(&config.socket_path)?);
        let listener_bg = Arc::clone(&listener);

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let conn_threads = Arc::new(std::sync::Mutex::new(Vec::<JoinHandle<()>>::new()));
        let conn_threads_bg = Arc::clone(&conn_threads);
        let config_arc = Arc::new(config);
        let socket_path = config_arc.socket_path.clone();
        let registration =
            crate::discovery::register_instance(&socket_path, &config_arc.method, None).ok();
        let handler_arc = Arc::new(handler);

        let accept_thread = thread::Builder::new()
            .name("gpui-pilot-accept".to_owned())
            .spawn(move || {
                while !shutdown_bg.load(Ordering::Relaxed) {
                    match listener_bg.accept() {
                        Ok(stream) => {
                            let cfg = Arc::clone(&config_arc);
                            let h = Arc::clone(&handler_arc);
                            let sd = Arc::clone(&shutdown_bg);
                            if let Ok(handle) = thread::Builder::new()
                                .name("gpui-pilot-conn".to_owned())
                                .spawn(move || {
                                    use std::sync::atomic::AtomicU64;
                                    static NEXT: AtomicU64 = AtomicU64::new(1);
                                    let id = NEXT.fetch_add(1, Ordering::Relaxed);
                                    let send = h.clone();
                                    serve_connection(
                                        stream,
                                        cfg,
                                        Arc::new(move |params, respond| {
                                            send((id, Some((params, respond))));
                                        }),
                                        sd,
                                    );
                                    h((id, None));
                                })
                            {
                                let mut threads =
                                    conn_threads_bg.lock().unwrap_or_else(|e| e.into_inner());
                                threads.retain(|h| !h.is_finished());
                                threads.push(handle);
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => {
                            if shutdown_bg.load(Ordering::Relaxed) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            })
            .map_err(|e| PilotError::failed(format!("spawn accept thread: {e}")))?;

        Ok(Self {
            socket_path,
            listener,
            shutdown,
            accept_thread: Some(accept_thread),
            conn_threads,
            _registration: registration,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Stop accepting new connections, join the accept and connection threads, and clean up the endpoint.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self._registration.take();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
            self.listener.cleanup();
        }
        let handles: Vec<JoinHandle<()>> = self
            .conn_threads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for handle in handles {
            let _ = handle.join();
        }
    }
}

impl Drop for UnixRpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
mod gpui_server {
    use super::*;
    use crate::engine::handle_request;
    use crate::host::{SimpleHost, UiReviewHost};
    use crate::prompt::install_prompt_builder;

    /// Handle for a running GPUI-integrated pilot server.
    pub struct PilotServerHandle {
        server: UnixRpcServer,
        _pump_task: Option<gpui::Task<()>>,
    }

    impl PilotServerHandle {
        pub fn socket_path(&self) -> &Path {
            self.server.socket_path()
        }

        pub fn stop(&mut self) {
            self.server.stop();
            // Drain connection-close notifications, then exit when the senders drop.
            if let Some(task) = self._pump_task.take() {
                task.detach();
            }
        }
    }

    impl Drop for PilotServerHandle {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// Builder for starting a built-in `gpui-pilot` server inside a GPUI app.
    pub struct PilotServerBuilder {
        config: ServerConfig,
        install_prompt: bool,
        background_mode: bool,
    }

    impl PilotServerBuilder {
        pub fn new(socket_path: impl Into<PathBuf>) -> Self {
            Self {
                config: ServerConfig::new(socket_path),
                install_prompt: true,
                background_mode: false,
            }
        }

        pub fn from_env() -> Option<Self> {
            let (config, background_mode) = env_server_config_from_env()?;
            Some(Self {
                config,
                install_prompt: true,
                background_mode,
            })
        }

        pub fn method(mut self, method: impl Into<String>) -> Self {
            self.config.method = method.into();
            self
        }

        pub fn install_prompt_builder(mut self, install: bool) -> Self {
            self.install_prompt = install;
            self
        }

        pub fn background_mode(mut self, enabled: bool) -> Self {
            self.background_mode = enabled;
            self
        }

        pub fn start<H: UiReviewHost>(
            self,
            host: H,
            cx: &mut gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            if self.install_prompt {
                install_prompt_builder(cx);
            }
            if self.background_mode {
                cx.begin_background_ui_review();
            }

            let (tx, rx) = std::sync::mpsc::channel::<ScopedRequest>();
            let server = UnixRpcServer::bind_scoped(self.config, move |message| {
                let _ = tx.send(message);
            })?;

            let host = Arc::new(host);
            let pump_task = cx.spawn(async move |cx| loop {
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok((connection, Some((params, respond)))) => {
                            let host_ref = Arc::clone(&host);
                            cx.update(|cx| {
                                if params["op"] == "timeline" {
                                    crate::timeline::request(
                                        connection, host_ref, params, cx, respond,
                                    );
                                } else {
                                    handle_request(host_ref.as_ref(), params, cx, respond);
                                }
                            });
                        }
                        Ok((connection, None)) => {
                            cx.update(|cx| crate::timeline::disconnect(connection, cx))
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if disconnected {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
            });

            Ok(PilotServerHandle {
                server,
                _pump_task: Some(pump_task),
            })
        }
    }

    /// Convenience entrypoints for embedding `gpui-pilot` directly in a GPUI application.
    pub struct PilotServer;

    impl PilotServer {
        pub fn start<H: UiReviewHost>(
            socket_path: impl Into<PathBuf>,
            host: H,
            cx: &mut gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            PilotServerBuilder::new(socket_path).start(host, cx)
        }

        pub fn start_default(
            socket_path: impl Into<PathBuf>,
            cx: &mut gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            Self::start(socket_path, SimpleHost, cx)
        }

        pub fn start_from_env(cx: &mut gpui::App) -> Result<Option<PilotServerHandle>, PilotError> {
            Self::start_from_env_with(SimpleHost, cx)
        }

        pub fn start_from_env_with<H: UiReviewHost>(
            host: H,
            cx: &mut gpui::App,
        ) -> Result<Option<PilotServerHandle>, PilotError> {
            #[cfg(debug_assertions)]
            {
                let Some(builder) = PilotServerBuilder::from_env() else {
                    return Ok(None);
                };
                builder.start(host, cx).map(Some)
            }
            #[cfg(not(debug_assertions))]
            {
                let _ = (host, cx);
                Ok(None)
            }
        }
    }
}

#[cfg(all(
    any(target_os = "macos", target_os = "linux", target_os = "windows"),
    feature = "gpui"
))]
pub use gpui_server::{PilotServer, PilotServerBuilder, PilotServerHandle};
