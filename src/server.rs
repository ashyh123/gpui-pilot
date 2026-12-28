//! Built-in local IPC JSON-RPC server and optional GPUI foreground bridge.

use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::protocol::PilotError;
use crate::transport::{TransportListener, TransportStream};

/// Requests carry at most 8 KiB of text plus a selector, so 1 MiB is generous.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often blocked connection threads check for shutdown and peer disconnect.
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Unix reports partial writes on timeout, so short slices are safe there. Cancelling a
/// Windows overlapped write may lose the transferred count, so wait the full budget.
const WRITE_SLICE: Duration = if cfg!(windows) {
    WRITE_STALL_TIMEOUT
} else {
    POLL_INTERVAL
};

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
        any(feature = "gpui", feature = "gpui-fast")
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

/// Optional observer notified with each UI RPC request and its reply before returning to the client.
pub type RpcObserver = Arc<dyn Fn(&Value, &Result<Value, PilotError>) + Send + Sync + 'static>;

const TICKET_PENDING: u8 = 0;
const TICKET_STARTED: u8 = 1;
const TICKET_CANCELLED: u8 = 2;

/// Decides exactly once whether a queued request runs or is abandoned.
///
/// The connection thread cancels when nobody can receive the reply any more; the
/// executor must [`begin`](Self::begin) before causing any side effect.
#[derive(Clone, Default)]
struct RequestTicket(Arc<AtomicU8>);

impl RequestTicket {
    fn transition(&self, to: u8) -> bool {
        self.0
            .compare_exchange(TICKET_PENDING, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Claim the request for execution. `false` means it was abandoned and must not run.
    fn begin(&self) -> bool {
        self.transition(TICKET_STARTED)
    }

    /// Abandon the request. `false` means it already started, so its outcome is unknown.
    fn cancel(&self) -> bool {
        self.transition(TICKET_CANCELLED)
    }
}

struct QueuedRequest {
    params: Value,
    respond: RpcResponder,
    ticket: RequestTicket,
}

/// A request on a connection, or `None` once that connection has closed.
type ScopedRequest = (u64, Option<QueuedRequest>);

type ConnectionHandler = Box<dyn Fn(QueuedRequest)>;

enum LineRead {
    /// `buf` holds a complete request (or the final unterminated one).
    Line,
    /// More bytes are needed. `buf` keeps what has arrived so far.
    Partial,
    TooLong,
    Eof,
}

/// Read one chunk of a newline-delimited request into `buf`.
///
/// On a read timeout the bytes already in `buf` stay valid, so a request split across
/// timeouts is resumed by calling again with the same buffer.
fn read_request_chunk(
    reader: &mut impl BufRead,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<LineRead> {
    let available = reader.fill_buf()?;
    if available.is_empty() {
        return Ok(if buf.is_empty() {
            LineRead::Eof
        } else {
            LineRead::Line
        });
    }
    let newline = available.iter().position(|byte| *byte == b'\n');
    let used = newline.map_or(available.len(), |ix| ix + 1);
    if buf.len() + used > max_bytes {
        return Ok(LineRead::TooLong);
    }
    buf.extend_from_slice(&available[..used]);
    reader.consume(used);
    Ok(if newline.is_some() {
        LineRead::Line
    } else {
        LineRead::Partial
    })
}

fn is_timeout(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// Write a whole reply, giving up when the peer stalls or the server stops.
fn write_bytes(writer: &mut impl Write, mut bytes: &[u8], shutdown: &AtomicBool) -> bool {
    let mut stalled_since = Instant::now();
    while !bytes.is_empty() {
        match writer.write(bytes) {
            Ok(0) => return false,
            Ok(n) => {
                bytes = &bytes[n..];
                stalled_since = Instant::now();
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if is_timeout(&e) => {
                if shutdown.load(Ordering::Relaxed)
                    || stalled_since.elapsed() >= WRITE_STALL_TIMEOUT
                {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    writer.flush().is_ok()
}

/// Returns `false` when the connection can no longer be used.
fn write_reply(
    writer: &mut TransportStream,
    id: Value,
    result: Result<Value, PilotError>,
    shutdown: &AtomicBool,
) -> bool {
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
    write_bytes(writer, line.as_bytes(), shutdown)
}

/// Wait for a reply without outliving the client or the server.
///
/// Returns `None` when the peer is gone. In every early exit the ticket is cancelled first,
/// so a request that has not started yet can never run later.
fn wait_for_reply(
    replies: &Receiver<Result<Value, PilotError>>,
    ticket: &RequestTicket,
    timeout: Duration,
    shutdown: &AtomicBool,
    peer_closed: impl Fn() -> bool,
) -> Option<Result<Value, PilotError>> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match replies.recv_timeout(remaining.min(POLL_INTERVAL)) {
            Ok(reply) => return Some(reply),
            Err(RecvTimeoutError::Disconnected) => {
                return Some(Err(PilotError::failed("handler dropped responder")));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let stopping = shutdown.load(Ordering::Relaxed);
        if stopping || Instant::now() >= deadline {
            let cancelled = ticket.cancel();
            // The reply may have landed between the timeout and this check.
            if let Ok(reply) = replies.try_recv() {
                return Some(reply);
            }
            let reason = if stopping {
                "server stopped"
            } else {
                "handler timed out"
            };
            let effect = if cancelled {
                "the request was not executed"
            } else {
                "the request had already started, so its outcome is unknown"
            };
            let message = format!("{reason}; {effect}");
            return Some(Err(if stopping {
                PilotError::disconnected(message)
            } else {
                PilotError::failed(message)
            }));
        }
        if peer_closed() {
            ticket.cancel();
            return None;
        }
    }
}

fn serve_connection(
    stream: TransportStream,
    config: &ServerConfig,
    handler: ConnectionHandler,
    shutdown: &AtomicBool,
) {
    if !stream.peer_same_user() {
        return;
    }
    // On macOS/BSD, accepted streams inherit O_NONBLOCK from a nonblocking listener.
    // Restore blocking mode so large replies (e.g. PNG screenshots) don't hit WouldBlock.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(POLL_INTERVAL));
    let _ = stream.set_write_timeout(Some(WRITE_SLICE));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();

    while !shutdown.load(Ordering::Relaxed) {
        match read_request_chunk(&mut reader, &mut line, MAX_REQUEST_BYTES) {
            Ok(LineRead::Line) => {}
            Ok(LineRead::Partial) => continue,
            Ok(LineRead::Eof) => break,
            Ok(LineRead::TooLong) => {
                // The rest of the line cannot be resynchronized, so close the connection.
                let err = PilotError::bad_request(format!(
                    "request exceeds the {MAX_REQUEST_BYTES} byte limit"
                ));
                write_reply(&mut writer, Value::Null, Err(err), shutdown);
                break;
            }
            Err(e) if is_timeout(&e) || e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        let request = std::mem::take(&mut line);
        let trimmed = request.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        let (id, reply) = match serde_json::from_slice::<Value>(trimmed) {
            Err(e) => (
                Value::Null,
                Err(PilotError::bad_request(format!("invalid JSON: {e}"))),
            ),
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                let is_ui_method = method == config.method
                    || (config.accept_legacy_method && method == "dev_verify_ui");
                let reply = if method == "hello" {
                    Ok(json!({
                        "protocol": 1,
                        "server": "gpui-pilot",
                        "version": env!("CARGO_PKG_VERSION"),
                        "capabilities": {
                            "capture": crate::supports_capture(),
                            "multi_subscriber": true,
                        },
                    }))
                } else if is_ui_method {
                    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ticket = RequestTicket::default();
                    handler(QueuedRequest {
                        params,
                        respond: Box::new(move |res| {
                            let _ = tx.send(res);
                        }),
                        ticket: ticket.clone(),
                    });
                    let Some(reply) =
                        wait_for_reply(&rx, &ticket, REQUEST_TIMEOUT, shutdown, || {
                            writer.peer_closed()
                        })
                    else {
                        break;
                    };
                    reply
                } else {
                    Err(PilotError::bad_request(format!("Unknown method: {method}")))
                };
                (id, reply)
            }
        };
        if !write_reply(&mut writer, id, reply, shutdown) {
            break;
        }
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
    ///
    /// `handler` runs on the connection thread, and the request counts as started once it is
    /// called. [`Self::stop`] does not wait for a responder the handler has kept for later.
    pub fn bind<F>(config: ServerConfig, handler: F) -> Result<Self, PilotError>
    where
        F: Fn(Value, RpcResponder) + Send + Sync + 'static,
    {
        Self::bind_with_observer(config, None, handler)
    }

    /// Bind a private local IPC endpoint with an optional [`RpcObserver`] invoked before each reply.
    pub fn bind_with_observer<F>(
        config: ServerConfig,
        observer: Option<RpcObserver>,
        handler: F,
    ) -> Result<Self, PilotError>
    where
        F: Fn(Value, RpcResponder) + Send + Sync + 'static,
    {
        Self::bind_scoped(config, observer, move |(_, request)| {
            if let Some(request) = request {
                if request.ticket.begin() {
                    handler(request.params, request.respond);
                }
            }
        })
    }

    fn bind_scoped(
        config: ServerConfig,
        observer: Option<RpcObserver>,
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
                            let obs = observer.clone();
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
                                        &cfg,
                                        Box::new(move |mut request| {
                                            if let Some(observer) = obs.clone() {
                                                let params = request.params.clone();
                                                let respond = request.respond;
                                                request.respond = Box::new(move |res| {
                                                    observer(&params, &res);
                                                    respond(res);
                                                });
                                            }
                                            send((id, Some(request)));
                                        }),
                                        &sd,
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
    ///
    /// Requests that have not started are abandoned, never executed later. This does not wait
    /// for in-flight handlers, so it is safe to call from the thread that runs them.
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
    any(feature = "gpui", feature = "gpui-fast")
))]
mod gpui_server {
    use super::*;
    use crate::engine::handle_request;
    use crate::host::{SimpleHost, UiReviewHost};
    use crate::prompt::install_prompt_builder;

    /// Handle for a running GPUI-integrated pilot server.
    pub struct PilotServerHandle {
        server: UnixRpcServer,
        _pump_task: Option<crate::gpui::Task<()>>,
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
        observer: Option<RpcObserver>,
    }

    impl PilotServerBuilder {
        pub fn new(socket_path: impl Into<PathBuf>) -> Self {
            Self {
                config: ServerConfig::new(socket_path),
                install_prompt: true,
                background_mode: false,
                observer: None,
            }
        }

        pub fn from_env() -> Option<Self> {
            let (config, background_mode) = env_server_config_from_env()?;
            Some(Self {
                config,
                install_prompt: true,
                background_mode,
                observer: None,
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

        /// Attach an [`RpcObserver`] notified for every UI RPC request and response.
        pub fn with_observer(mut self, observer: RpcObserver) -> Self {
            self.observer = Some(observer);
            self
        }

        pub fn start<H: UiReviewHost>(
            self,
            host: H,
            cx: &mut crate::gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            if self.install_prompt {
                install_prompt_builder(cx);
            }
            if self.background_mode {
                cx.begin_background_ui_review();
            }

            let (tx, rx) = wake_queue::<ScopedRequest>();
            let server = UnixRpcServer::bind_scoped(self.config, self.observer, move |message| {
                tx.send(message);
            })?;

            let host = Arc::new(host);
            let pump_task = cx.spawn(async move |cx| {
                while let Some(batch) = rx.recv_batch().await {
                    for (connection, req) in batch {
                        match req {
                            // The client left, timed out, or the server stopped.
                            Some(request) if !request.ticket.begin() => {}
                            Some(QueuedRequest {
                                params, respond, ..
                            }) => {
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
                            None => cx.update(|cx| crate::timeline::disconnect(connection, cx)),
                        }
                    }
                }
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
            cx: &mut crate::gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            PilotServerBuilder::new(socket_path).start(host, cx)
        }

        pub fn start_default(
            socket_path: impl Into<PathBuf>,
            cx: &mut crate::gpui::App,
        ) -> Result<PilotServerHandle, PilotError> {
            Self::start(socket_path, SimpleHost, cx)
        }

        pub fn start_from_env(
            cx: &mut crate::gpui::App,
        ) -> Result<Option<PilotServerHandle>, PilotError> {
            Self::start_from_env_with(SimpleHost, cx)
        }

        pub fn start_from_env_with<H: UiReviewHost>(
            host: H,
            cx: &mut crate::gpui::App,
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
    any(feature = "gpui", feature = "gpui-fast")
))]
pub use gpui_server::{PilotServer, PilotServerBuilder, PilotServerHandle};

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
struct WakeState<T> {
    queue: std::collections::VecDeque<T>,
    closed: bool,
    waker: Option<std::task::Waker>,
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
struct WakeSenderInner<T> {
    state: Arc<std::sync::Mutex<WakeState<T>>>,
}

impl<T> Drop for WakeSenderInner<T> {
    fn drop(&mut self) {
        let waker = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.closed = true;
            guard.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
struct WakeSender<T> {
    inner: Arc<WakeSenderInner<T>>,
}

impl<T> Clone for WakeSender<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
impl<T> WakeSender<T> {
    fn send(&self, item: T) {
        let waker = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.closed {
                return;
            }
            guard.queue.push_back(item);
            guard.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
struct WakeReceiver<T> {
    state: Arc<std::sync::Mutex<WakeState<T>>>,
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
impl<T> WakeReceiver<T> {
    fn recv_batch(&self) -> RecvBatch<'_, T> {
        RecvBatch { state: &self.state }
    }
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
struct RecvBatch<'a, T> {
    state: &'a Arc<std::sync::Mutex<WakeState<T>>>,
}

impl<T> std::future::Future for RecvBatch<'_, T> {
    type Output = Option<Vec<T>>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.queue.is_empty() {
            let batch: Vec<T> = guard.queue.drain(..).collect();
            return std::task::Poll::Ready(Some(batch));
        }
        if guard.closed {
            return std::task::Poll::Ready(None);
        }
        let needs_update = guard
            .waker
            .as_ref()
            .is_none_or(|existing| !existing.will_wake(cx.waker()));
        if needs_update {
            guard.waker = Some(cx.waker().clone());
        }
        std::task::Poll::Pending
    }
}

#[cfg_attr(
    not(all(
        any(target_os = "macos", target_os = "linux", target_os = "windows"),
        any(feature = "gpui", feature = "gpui-fast")
    )),
    allow(dead_code)
)]
fn wake_queue<T>() -> (WakeSender<T>, WakeReceiver<T>) {
    let state = Arc::new(std::sync::Mutex::new(WakeState {
        queue: std::collections::VecDeque::new(),
        closed: false,
        waker: None,
    }));
    let sender = WakeSender {
        inner: Arc::new(WakeSenderInner {
            state: Arc::clone(&state),
        }),
    };
    let receiver = WakeReceiver { state };
    (sender, receiver)
}

#[cfg(test)]
mod tests {
    use super::wake_queue;
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Arc, Condvar, Mutex};
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread;
    use std::time::{Duration, Instant};

    struct FlagWaker {
        pair: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Wake for FlagWaker {
        fn wake(self: Arc<Self>) {
            let (lock, cvar) = &*self.pair;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
    }

    fn make_waker() -> (Waker, Arc<(Mutex<bool>, Condvar)>) {
        let pair = Arc::new((Mutex::new(false), Condvar::new()));
        let waker = Waker::from(Arc::new(FlagWaker {
            pair: Arc::clone(&pair),
        }));
        (waker, pair)
    }

    #[test]
    fn wake_queue_wakes_pending_receiver_from_other_thread() {
        let (tx, rx) = wake_queue::<u32>();
        let (waker, flag) = make_waker();
        let mut cx = Context::from_waker(&waker);
        let mut fut = pin!(rx.recv_batch());
        assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);

        let start = Instant::now();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(5));
            tx.send(42);
        });

        let (lock, cvar) = &*flag;
        let guard = lock.lock().unwrap();
        let (guard, timeout) = cvar
            .wait_timeout_while(guard, Duration::from_secs(2), |woken| !*woken)
            .unwrap();
        assert!(!timeout.timed_out() && *guard);
        drop(guard);
        handle.join().unwrap();

        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(fut.as_mut().poll(&mut cx), Poll::Ready(Some(vec![42])));
    }

    #[test]
    fn wake_queue_drains_multiple_items_in_fifo_order() {
        let (tx, rx) = wake_queue::<&str>();
        tx.send("first");
        tx.send("second");
        tx.send("third");
        drop(tx);

        let (waker, _) = make_waker();
        let mut cx = Context::from_waker(&waker);
        assert_eq!(
            pin!(rx.recv_batch()).poll(&mut cx),
            Poll::Ready(Some(vec!["first", "second", "third"]))
        );
        assert_eq!(pin!(rx.recv_batch()).poll(&mut cx), Poll::Ready(None));
    }

    #[test]
    fn wake_queue_closes_only_after_last_sender_drops_and_wakes_receiver() {
        let (tx1, rx) = wake_queue::<u8>();
        let tx2 = tx1.clone();
        let (waker, flag) = make_waker();
        let mut cx = Context::from_waker(&waker);
        let mut fut = pin!(rx.recv_batch());
        assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);

        drop(tx1);
        assert_eq!(fut.as_mut().poll(&mut cx), Poll::Pending);
        assert!(!*flag.0.lock().unwrap());

        drop(tx2);
        assert!(*flag.0.lock().unwrap());
        assert_eq!(fut.as_mut().poll(&mut cx), Poll::Ready(None));
    }

    #[test]
    fn bind_with_observer_receives_ok_and_err_pairs() {
        use super::{RpcObserver, ServerConfig, UnixRpcServer};
        use crate::client::SocketClient;
        use crate::protocol::PilotError;
        use serde_json::{json, Value};

        let dir = std::env::temp_dir().join(format!("gp-obs-{}", std::process::id()));
        crate::transport::ensure_private_dir(&dir).expect("private dir");
        let sock = crate::transport::default_auto_endpoint_path(&dir, "obs", std::process::id())
            .expect("endpoint");
        let seen: Arc<Mutex<Vec<(Value, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_obs = Arc::clone(&seen);
        let observer: RpcObserver = Arc::new(move |params, res| {
            seen_obs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((params.clone(), res.is_ok()));
        });

        let _server = UnixRpcServer::bind_with_observer(
            ServerConfig::new(sock.clone()),
            Some(observer),
            |params, respond| {
                if params.get("op").and_then(Value::as_str) == Some("list_windows") {
                    respond(Ok(json!({ "windows": [] })));
                } else {
                    respond(Err(PilotError::bad_request("boom")));
                }
            },
        )
        .expect("bind");

        let mut client = SocketClient::connect(&sock, "pilot").expect("connect");
        let ok_res = client.call_ui(json!({ "op": "list_windows" }));
        assert!(ok_res.is_ok());
        let err_res = client.call_ui(json!({ "op": "observe" }));
        assert!(err_res.is_err());

        let log = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].0["op"], "list_windows");
        assert!(log[0].1);
        assert_eq!(log[1].0["op"], "observe");
        assert!(!log[1].1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Binds a server whose requests stay queued until the test drains them, like a UI
    /// thread that is busy.
    fn queued_server(
        name: &str,
    ) -> (
        super::UnixRpcServer,
        super::WakeReceiver<super::ScopedRequest>,
        std::path::PathBuf,
    ) {
        let dir = std::env::temp_dir().join(format!("gp-{name}-{}", std::process::id()));
        crate::transport::ensure_private_dir(&dir).expect("private dir");
        let sock = crate::transport::default_auto_endpoint_path(&dir, name, std::process::id())
            .expect("endpoint");
        let (tx, rx) = wake_queue();
        let server =
            super::UnixRpcServer::bind_scoped(super::ServerConfig::new(sock), None, move |msg| {
                tx.send(msg)
            })
            .expect("bind");
        (server, rx, dir)
    }

    fn drain(rx: &super::WakeReceiver<super::ScopedRequest>) -> Vec<super::ScopedRequest> {
        let (waker, _) = make_waker();
        match pin!(rx.recv_batch()).poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(Some(batch)) => batch,
            _ => Vec::new(),
        }
    }

    fn drain_until(
        rx: &super::WakeReceiver<super::ScopedRequest>,
        done: impl Fn(&[super::ScopedRequest]) -> bool,
    ) -> Vec<super::ScopedRequest> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        while !done(&seen) {
            assert!(Instant::now() < deadline, "timed out draining requests");
            seen.extend(drain(rx));
            thread::sleep(Duration::from_millis(5));
        }
        seen
    }

    const CLICK: &[u8] = b"{\"id\":1,\"method\":\"pilot\",\"params\":{\"op\":\"click\"}}\n";

    #[test]
    fn queued_request_is_abandoned_when_the_client_disconnects() {
        use std::io::Write;
        let (server, rx, dir) = queued_server("gone");
        let mut client =
            crate::transport::TransportStream::connect(server.socket_path()).expect("connect");
        client.write_all(CLICK).expect("write");
        let mut seen = drain_until(&rx, |seen| !seen.is_empty());
        drop(client);
        // The close notification follows the request, so timelines are still released.
        seen.extend(drain_until(&rx, |seen| {
            seen.iter().any(|(_, request)| request.is_none())
        }));
        let request = seen.remove(0).1.expect("request");
        assert_eq!(request.params["op"], "click");
        assert!(!request.ticket.begin(), "abandoned click must not run");
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_abandons_queued_requests_without_waiting_for_them() {
        use std::io::{Read, Write};
        let (mut server, rx, dir) = queued_server("stop");
        let mut client =
            crate::transport::TransportStream::connect(server.socket_path()).expect("connect");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        client.write_all(CLICK).expect("write");
        let mut seen = drain_until(&rx, |seen| !seen.is_empty());

        let start = Instant::now();
        server.stop();
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "stop took {:?}",
            start.elapsed()
        );
        let request = seen.remove(0).1.expect("request");
        assert!(!request.ticket.begin(), "abandoned click must not run");

        // Windows discards unread pipe data when the server closes its end.
        if cfg!(unix) {
            let mut reply = String::new();
            client.read_to_string(&mut reply).expect("reply");
            assert!(reply.contains("not executed"), "{reply}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timed_out_request_reports_whether_it_started() {
        use super::{wait_for_reply, RequestTicket};
        let shutdown = std::sync::atomic::AtomicBool::new(false);
        for started in [false, true] {
            let (_tx, rx) = std::sync::mpsc::channel();
            let ticket = RequestTicket::default();
            if started {
                assert!(ticket.begin());
            }
            let err = wait_for_reply(&rx, &ticket, Duration::from_millis(20), &shutdown, || false)
                .expect("peer is connected")
                .unwrap_err();
            assert_eq!(err.message.contains("not executed"), !started, "{err}");
            assert!(!ticket.begin(), "a request never starts after its timeout");
        }
    }

    #[cfg(unix)]
    #[test]
    fn half_closed_client_still_gets_its_reply() {
        use std::io::{Read, Write};
        let (server, rx, dir) = queued_server("half");
        let mut client =
            std::os::unix::net::UnixStream::connect(server.socket_path()).expect("connect");
        client.write_all(CLICK).expect("write");
        client
            .shutdown(std::net::Shutdown::Write)
            .expect("half close");
        let mut seen = drain_until(&rx, |seen| !seen.is_empty());
        // Outlast several disconnect checks before answering.
        thread::sleep(super::POLL_INTERVAL * 3);
        let request = seen.remove(0).1.expect("request");
        assert!(request.ticket.begin());
        (request.respond)(Ok(serde_json::json!({ "dispatched": true })));
        let mut reply = String::new();
        client.read_to_string(&mut reply).expect("reply");
        assert!(reply.contains("dispatched"), "{reply}");
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_requests_are_reassembled_and_oversized_ones_rejected() {
        use std::io::{BufRead, BufReader, Write};
        let dir = std::env::temp_dir().join(format!("gp-split-{}", std::process::id()));
        crate::transport::ensure_private_dir(&dir).expect("private dir");
        let sock = crate::transport::default_auto_endpoint_path(&dir, "split", std::process::id())
            .expect("endpoint");
        let _server =
            super::UnixRpcServer::bind(super::ServerConfig::new(&sock), |params, respond| {
                respond(Ok(params));
            })
            .expect("bind");
        let connect = || {
            let stream = crate::transport::TransportStream::connect(&sock).expect("connect");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("read timeout");
            BufReader::new(stream)
        };

        let request =
            "{\"id\":7,\"method\":\"pilot\",\"params\":{\"text\":\"\u{4f60}\"}}\n".as_bytes();
        // Split inside the multi-byte character, across several read timeouts.
        let split = request.iter().position(|b| !b.is_ascii()).unwrap() + 1;
        let mut client = connect();
        client.get_mut().write_all(&request[..split]).unwrap();
        thread::sleep(super::POLL_INTERVAL * 3);
        client.get_mut().write_all(&request[split..]).unwrap();
        let mut reply = String::new();
        client.read_line(&mut reply).expect("reply");
        let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["text"], "\u{4f60}");

        let mut client = connect();
        // The server may close before the write finishes.
        let _ = client
            .get_mut()
            .write_all(&vec![b'x'; super::MAX_REQUEST_BYTES + 1]);
        let mut reply = String::new();
        client.read_line(&mut reply).expect("reply");
        assert!(reply.contains("byte limit"), "{reply}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
