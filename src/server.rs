//! Built-in Unix domain socket JSON-RPC server and optional GPUI foreground bridge.

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::protocol::PilotError;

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

#[cfg_attr(not(all(target_os = "macos", feature = "gpui")), allow(dead_code))]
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

fn ensure_private_parent(socket_path: &Path) -> Result<(), PilotError> {
    if let Some(parent) = socket_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| {
                PilotError::failed(format!("create socket dir {}: {e}", parent.display()))
            })?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(|e| {
                PilotError::failed(format!("chmod socket dir {}: {e}", parent.display()))
            })?;
        }
    }
    Ok(())
}

/// Only remove a stale socket owned by this user. A typo in a caller's
/// path must never turn an existing file or symlink into a socket.
fn clear_stale_socket(path: &Path) -> Result<(), PilotError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(PilotError::failed(format!(
                "inspect {}: {e}",
                path.display()
            )))
        }
    };
    if !meta.file_type().is_socket() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(PilotError::failed(format!(
            "refusing to replace {}",
            path.display()
        )));
    }
    match UnixStream::connect(path) {
        Ok(_) => Err(PilotError::failed(format!(
            "socket already in use: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            remove_socket(path, (meta.dev(), meta.ino())).map_err(|e| {
                PilotError::failed(format!("remove stale socket {}: {e}", path.display()))
            })
        }
        Err(e) => Err(PilotError::failed(format!(
            "check socket {}: {e}",
            path.display()
        ))),
    }
}

fn remove_socket(path: &Path, identity: (u64, u64)) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_socket() && (meta.dev(), meta.ino()) == identity {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn peer_same_uid(stream: &UnixStream) -> bool {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    rc == 0 && uid == unsafe { libc::geteuid() }
}

#[cfg(target_os = "linux")]
fn peer_same_uid(stream: &UnixStream) -> bool {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    rc == 0 && cred.uid == unsafe { libc::geteuid() }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "linux"
)))]
fn peer_same_uid(_stream: &UnixStream) -> bool {
    false
}

fn write_reply(
    writer: &Arc<std::sync::Mutex<UnixStream>>,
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
    stream: UnixStream,
    config: Arc<ServerConfig>,
    handler: RpcHandler,
    shutdown: Arc<AtomicBool>,
) {
    if !peer_same_uid(&stream) {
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

/// Cross-platform Unix domain socket JSON-RPC server with same-UID peer verification.
pub struct UnixRpcServer {
    socket_path: PathBuf,
    socket_identity: (u64, u64),
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    _registration: Option<crate::discovery::RegistrationGuard>,
}

impl UnixRpcServer {
    /// Bind a private Unix socket at `config.socket_path` and start serving requests.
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
        ensure_private_parent(&config.socket_path)?;
        clear_stale_socket(&config.socket_path)?;

        let listener = UnixListener::bind(&config.socket_path).map_err(|e| {
            PilotError::failed(format!("bind {}: {e}", config.socket_path.display()))
        })?;
        let metadata = fs::symlink_metadata(&config.socket_path)
            .map_err(|e| PilotError::failed(format!("inspect bound socket: {e}")))?;
        let socket_identity = (metadata.dev(), metadata.ino());
        fs::set_permissions(&config.socket_path, fs::Permissions::from_mode(0o600)).map_err(
            |e| PilotError::failed(format!("chmod {}: {e}", config.socket_path.display())),
        )?;
        listener
            .set_nonblocking(true)
            .map_err(|e| PilotError::failed(format!("set_nonblocking: {e}")))?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let config_arc = Arc::new(config);
        let socket_path = config_arc.socket_path.clone();
        let registration =
            crate::discovery::register_instance(&socket_path, &config_arc.method, None).ok();
        let handler_arc = Arc::new(handler);

        let accept_thread = thread::Builder::new()
            .name("gpui-pilot-accept".to_owned())
            .spawn(move || {
                while !shutdown_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let cfg = Arc::clone(&config_arc);
                            let h = Arc::clone(&handler_arc);
                            let sd = Arc::clone(&shutdown_bg);
                            let _ = thread::Builder::new()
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
                                });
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
            socket_identity,
            shutdown,
            accept_thread: Some(accept_thread),
            _registration: registration,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Stop accepting new connections, join the accept thread, and remove the socket file.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self._registration.take();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
            let _ = remove_socket(&self.socket_path, self.socket_identity);
        }
    }
}

impl Drop for UnixRpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(all(target_os = "macos", feature = "gpui"))]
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

#[cfg(all(target_os = "macos", feature = "gpui"))]
pub use gpui_server::{PilotServer, PilotServerBuilder, PilotServerHandle};
