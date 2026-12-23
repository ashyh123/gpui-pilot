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
            if let Some((params, respond)) = request {
                handler(params, respond);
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
                                        cfg,
                                        Arc::new(move |params, respond| {
                                            let wrapped: RpcResponder = match obs.clone() {
                                                Some(observer) => {
                                                    let params_copy = params.clone();
                                                    Box::new(move |res| {
                                                        observer(&params_copy, &res);
                                                        respond(res);
                                                    })
                                                }
                                                None => respond,
                                            };
                                            send((id, Some((params, wrapped))));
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
                            Some((params, respond)) => {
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
}
