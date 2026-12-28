//! Cross-platform local IPC transport abstraction (Unix domain sockets and Windows Named Pipes).

#![cfg(any(unix, windows))]

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::protocol::PilotError;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// Diagnosis returned by [`diagnose_endpoint`] when connecting to an endpoint fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointDiagnosis {
    Missing,
    NotEndpoint,
    Other,
}

/// Connected local IPC stream (Unix domain socket or Windows Named Pipe).
#[derive(Debug)]
pub struct TransportStream(imp::Stream);

impl TransportStream {
    pub fn connect(endpoint: &Path) -> Result<Self, PilotError> {
        imp::Stream::connect(endpoint).map(Self)
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.0.set_nonblocking(nonblocking)
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(timeout)
    }

    pub fn peer_same_user(&self) -> bool {
        self.0.peer_same_user()
    }

    /// Whether the peer closed the whole connection, checked without blocking or consuming data.
    ///
    /// A Unix peer that only shut down its write half still counts as connected.
    pub fn peer_closed(&self) -> bool {
        self.0.peer_closed()
    }
}

impl Read for TransportStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(buf)
    }
}

impl Write for TransportStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.0).flush()
    }
}

impl Read for &TransportStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(buf)
    }
}

impl Write for &TransportStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.0).flush()
    }
}

/// Nonblocking local IPC listener with safe idempotent cleanup on [`Self::cleanup`] and [`Drop`].
#[derive(Debug)]
pub struct TransportListener(imp::Listener);

impl TransportListener {
    /// Bind a private endpoint and enable nonblocking accepts.
    ///
    /// Creates a private parent directory if needed, clears stale same-user sockets on Unix,
    /// and restricts access to the current user (`0o600` on Unix, protected same-user DACL and
    /// `PIPE_REJECT_REMOTE_CLIENTS` on Windows).
    pub fn bind(endpoint: &Path) -> Result<Self, PilotError> {
        imp::Listener::bind(endpoint).map(Self)
    }

    /// Accept the next pending client, returning [`io::ErrorKind::WouldBlock`] if none is waiting.
    pub fn accept(&self) -> io::Result<TransportStream> {
        self.0.accept().map(TransportStream)
    }

    /// Safely and idempotently clean up the listener endpoint (also called on [`Drop`]).
    pub fn cleanup(&self) {
        self.0.cleanup();
    }
}

pub fn diagnose_endpoint(path: &Path) -> EndpointDiagnosis {
    imp::diagnose_endpoint(path)
}

pub fn is_live_endpoint(path: &Path) -> bool {
    imp::is_live_endpoint(path)
}

pub fn process_alive(pid: u32) -> bool {
    imp::process_alive(pid)
}

pub fn current_user_id() -> u32 {
    imp::current_user_id()
}

pub fn current_user_key() -> String {
    imp::current_user_key()
}

pub fn ensure_private_dir(dir: &Path) -> Result<(), PilotError> {
    imp::ensure_private_dir(dir)
}

pub fn is_private_dir_owned_by_current_user(dir: &Path) -> bool {
    imp::is_private_dir_owned_by_current_user(dir)
}

pub fn is_private_file_owned_by_current_user(path: &Path) -> bool {
    imp::is_private_file_owned_by_current_user(path)
}

pub fn create_private_file_new(path: &Path) -> io::Result<File> {
    imp::create_private_file_new(path)
}

pub fn write_private_file_atomic(
    tmp_path: &Path,
    final_path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    imp::write_private_file_atomic(tmp_path, final_path, bytes)
}

pub fn default_auto_endpoint_path(
    registry_dir: &Path,
    sanitized_app: &str,
    pid: u32,
) -> Result<PathBuf, PilotError> {
    imp::default_auto_endpoint_path(registry_dir, sanitized_app, pid)
}

pub fn normalize_endpoint_path(path: &Path) -> PathBuf {
    imp::normalize_endpoint_path(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(prefix: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unix_round_trip_and_peer_same_user() {
        let dir = TestDir::new("gp-tr-rt");
        let sock = dir.path().join("sub").join("ipc.sock");

        let listener = TransportListener::bind(&sock).expect("bind");
        let parent_mode = fs::symlink_metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent_mode, 0o700);
        let sock_mode = fs::symlink_metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(sock_mode, 0o600);

        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );

        let mut client = TransportStream::connect(&sock).expect("connect");
        let server = listener.accept().expect("accept");
        server.set_nonblocking(false).expect("blocking");
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        server
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("write timeout");

        assert!(client.peer_same_user());
        assert!(server.peer_same_user());

        let mut client_clone = client.try_clone().expect("try_clone");
        client_clone.write_all(b"ping\n").expect("write");
        client_clone.flush().expect("flush");

        let mut buf = [0u8; 5];
        (&server).read_exact(&mut buf).expect("read");
        assert_eq!(&buf, b"ping\n");

        (&server).write_all(b"pong\n").expect("write reply");
        client.read_exact(&mut buf).expect("read reply");
        assert_eq!(&buf, b"pong\n");

        // Second bind on live endpoint must fail with "socket already in use".
        let err = TransportListener::bind(&sock).unwrap_err();
        assert!(
            err.message.contains("socket already in use"),
            "unexpected error: {}",
            err.message
        );

        // Idempotent cleanup removes the socket.
        listener.cleanup();
        assert!(!sock.exists());
        listener.cleanup();
    }

    #[test]
    fn stale_socket_cleanup_and_identity_guard() {
        let dir = TestDir::new("gp-tr-stale");
        let sock = dir.path().join("stale.sock");

        // Create and drop a raw UnixListener to leave a stale socket file behind.
        {
            let _raw = UnixListener::bind(&sock).expect("raw bind");
        }
        assert!(sock.exists());

        // Binding replaces the stale socket.
        let listener = TransportListener::bind(&sock).expect("rebind stale");
        assert!(is_live_endpoint(&sock));

        // Replace socket with a regular file; cleanup must NOT delete the replacement.
        fs::remove_file(&sock).unwrap();
        fs::write(&sock, b"replacement").unwrap();
        listener.cleanup();
        assert!(sock.exists(), "cleanup must not remove a replaced path");
        assert_eq!(fs::read(&sock).unwrap(), b"replacement");
    }

    #[test]
    fn symlink_refusal_for_bind_and_private_dir() {
        let dir = TestDir::new("gp-tr-sym");
        let real_file = dir.path().join("real.txt");
        fs::write(&real_file, b"keep").unwrap();
        let sym_sock = dir.path().join("sym.sock");
        std::os::unix::fs::symlink(&real_file, &sym_sock).unwrap();

        let err = TransportListener::bind(&sym_sock).unwrap_err();
        assert!(
            err.message.contains("refusing to replace"),
            "unexpected error: {}",
            err.message
        );
        assert_eq!(fs::read(&real_file).unwrap(), b"keep");

        // Regular file is also refused.
        let err = TransportListener::bind(&real_file).unwrap_err();
        assert!(
            err.message.contains("refusing to replace"),
            "unexpected error: {}",
            err.message
        );

        // Symlink registry dir is refused.
        let real_dir = dir.path().join("real-dir");
        fs::create_dir_all(&real_dir).unwrap();
        let sym_dir = dir.path().join("sym-dir");
        std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();
        let err = ensure_private_dir(&sym_dir).unwrap_err();
        assert!(
            err.message.contains("is not a real directory"),
            "unexpected error: {}",
            err.message
        );
        assert!(!is_private_dir_owned_by_current_user(&sym_dir));
    }

    #[test]
    fn diagnose_endpoint_and_liveness() {
        let dir = TestDir::new("gp-tr-diag");
        let missing = dir.path().join("missing.sock");
        assert_eq!(diagnose_endpoint(&missing), EndpointDiagnosis::Missing);
        assert!(!is_live_endpoint(&missing));

        let regular = dir.path().join("regular.txt");
        fs::write(&regular, b"hi").unwrap();
        assert_eq!(diagnose_endpoint(&regular), EndpointDiagnosis::NotEndpoint);
        assert!(!is_live_endpoint(&regular));

        let sock = dir.path().join("live.sock");
        let _listener = TransportListener::bind(&sock).expect("bind");
        assert_eq!(diagnose_endpoint(&sock), EndpointDiagnosis::Other);
        assert!(is_live_endpoint(&sock));

        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
        assert!(!process_alive(u32::MAX));
        assert_eq!(current_user_key(), current_user_id().to_string());
    }

    #[test]
    fn private_file_helpers() {
        let dir = TestDir::new("gp-tr-file");
        let priv_dir = dir.path().join("priv");
        ensure_private_dir(&priv_dir).expect("ensure private dir");
        assert!(is_private_dir_owned_by_current_user(&priv_dir));
        assert_eq!(
            fs::symlink_metadata(&priv_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );

        let created = priv_dir.join("new.jsonl");
        let mut f = create_private_file_new(&created).expect("create new");
        f.write_all(b"{}\n").unwrap();
        drop(f);
        assert_eq!(
            fs::symlink_metadata(&created).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(is_private_file_owned_by_current_user(&created));
        assert!(create_private_file_new(&created).is_err());

        let tmp = priv_dir.join(".rec.tmp");
        let fin = priv_dir.join("rec.json");
        write_private_file_atomic(&tmp, &fin, b"{\"ok\":true}").expect("atomic write");
        assert!(!tmp.exists());
        assert_eq!(fs::read(&fin).unwrap(), b"{\"ok\":true}");
        assert_eq!(
            fs::symlink_metadata(&fin).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn default_auto_endpoint_path_and_normalize() {
        let reg = Path::new("/tmp/gp");
        let path = default_auto_endpoint_path(reg, "my-app", 1234).expect("auto path");
        assert_eq!(path, PathBuf::from("/tmp/gp/my-app-1234.sock"));

        let long_app = "a".repeat(80);
        let truncated = default_auto_endpoint_path(reg, &long_app, 1234).expect("truncated");
        assert!(truncated.as_os_str().len() <= 100);
        assert!(truncated.to_string_lossy().ends_with("-1234.sock"));

        let too_long_dir = PathBuf::from(format!("/{}", "d".repeat(95)));
        let err = default_auto_endpoint_path(&too_long_dir, "app", 1234).unwrap_err();
        assert!(
            err.message.contains("too long for a Unix socket"),
            "unexpected error: {}",
            err.message
        );

        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            normalize_endpoint_path(Path::new("rel.sock")),
            cwd.join("rel.sock")
        );
        assert_eq!(
            normalize_endpoint_path(Path::new("/abs/app.sock")),
            PathBuf::from("/abs/app.sock")
        );
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(prefix: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn unique_pipe() -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        PathBuf::from(format!(
            r"\\.\pipe\gpui-pilot-ut-{}-{id}",
            std::process::id()
        ))
    }

    fn accept_stream(listener: &TransportListener) -> TransportStream {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match listener.accept() {
                Ok(stream) => return stream,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for pipe accept"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(err) => panic!("unexpected accept error: {err}"),
            }
        }
    }

    #[test]
    fn windows_round_trip_and_peer_same_user() {
        let pipe = unique_pipe();
        let listener = TransportListener::bind(&pipe).expect("bind");

        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );

        let mut client = TransportStream::connect(&pipe).expect("connect");
        let server = accept_stream(&listener);
        server.set_nonblocking(false).expect("blocking");
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        server
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("write timeout");
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("client read timeout");
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("client write timeout");

        assert!(client.peer_same_user());
        assert!(server.peer_same_user());

        let mut client_clone = client.try_clone().expect("try_clone");
        client_clone.write_all(b"ping\n").expect("write");
        client_clone.flush().expect("flush");

        let mut buf = [0u8; 5];
        (&server).read_exact(&mut buf).expect("read");
        assert_eq!(&buf, b"ping\n");

        (&server).write_all(b"pong\n").expect("write reply");
        client.read_exact(&mut buf).expect("read reply");
        assert_eq!(&buf, b"pong\n");

        listener.cleanup();
        listener.cleanup();
    }

    #[test]
    fn windows_read_timeout_returns_timed_out() {
        let pipe = unique_pipe();
        let listener = TransportListener::bind(&pipe).expect("bind");

        let mut client = TransportStream::connect(&pipe).expect("connect");
        let _server = accept_stream(&listener);
        client
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("set read timeout");

        let mut buf = [0u8; 16];
        let err = client.read(&mut buf).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "unexpected err: {err}");

        listener.cleanup();
    }

    #[test]
    fn windows_duplicate_bind_rejected() {
        let pipe = unique_pipe();
        let listener = TransportListener::bind(&pipe).expect("bind");

        let err = TransportListener::bind(&pipe).unwrap_err();
        assert!(
            err.message.contains("socket already in use"),
            "unexpected error: {}",
            err.message
        );

        listener.cleanup();
    }

    #[test]
    fn windows_diagnose_endpoint_and_liveness() {
        let dir = TestDir::new("gp-tr-win-diag");
        let missing = unique_pipe();
        assert_eq!(diagnose_endpoint(&missing), EndpointDiagnosis::Missing);
        assert!(!is_live_endpoint(&missing));

        let regular = dir.path().join("regular.txt");
        fs::write(&regular, b"hi").unwrap();
        assert_eq!(diagnose_endpoint(&regular), EndpointDiagnosis::NotEndpoint);
        assert!(!is_live_endpoint(&regular));

        let pipe = unique_pipe();
        let listener = TransportListener::bind(&pipe).expect("bind");
        assert_eq!(diagnose_endpoint(&pipe), EndpointDiagnosis::Other);
        assert!(is_live_endpoint(&pipe));

        assert!(process_alive(std::process::id()));
        listener.cleanup();
    }

    #[test]
    fn windows_private_dir_and_file_helpers() {
        let dir = TestDir::new("gp-tr-win-file");
        let priv_dir = dir.path().join("priv");
        ensure_private_dir(&priv_dir).expect("ensure private dir");
        assert!(is_private_dir_owned_by_current_user(&priv_dir));
        ensure_private_dir(&priv_dir).expect("ensure private dir idempotent");

        let created = priv_dir.join("new.jsonl");
        let mut f = create_private_file_new(&created).expect("create new");
        f.write_all(b"{}\n").unwrap();
        drop(f);
        assert!(is_private_file_owned_by_current_user(&created));
        assert!(create_private_file_new(&created).is_err());

        let tmp = priv_dir.join(".rec.tmp");
        let fin = priv_dir.join("rec.json");
        write_private_file_atomic(&tmp, &fin, b"{\"ok\":true}").expect("atomic write");
        assert!(!tmp.exists());
        assert_eq!(fs::read(&fin).unwrap(), b"{\"ok\":true}");
        assert!(is_private_file_owned_by_current_user(&fin));
    }

    #[test]
    fn windows_default_auto_endpoint_path_and_normalize() {
        let reg = Path::new(r"C:\Temp\gp");
        let path = default_auto_endpoint_path(reg, "my-app", 1234).expect("auto path");
        let text = path.to_string_lossy();
        assert!(
            text.starts_with(r"\\.\pipe\gpui-pilot-"),
            "unexpected pipe path: {text}"
        );
        assert!(
            text.ends_with("-my-app-1234"),
            "unexpected pipe path: {text}"
        );
        assert!(text.chars().count() <= 256, "len={}", text.chars().count());

        let long_app = "a".repeat(300);
        let truncated = default_auto_endpoint_path(reg, &long_app, 1234).expect("truncated");
        let truncated_text = truncated.to_string_lossy();
        assert!(truncated_text.starts_with(r"\\.\pipe\gpui-pilot-"));
        assert!(
            truncated_text.chars().count() <= 256,
            "len={}",
            truncated_text.chars().count()
        );
        assert!(truncated_text.ends_with("-1234"));

        let pipe = Path::new(r"\\.\pipe\gpui-pilot-custom");
        assert_eq!(
            normalize_endpoint_path(pipe),
            PathBuf::from(r"\\.\pipe\gpui-pilot-custom")
        );
    }
}
