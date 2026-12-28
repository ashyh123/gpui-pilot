use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::EndpointDiagnosis;
use crate::protocol::PilotError;

const MAX_UNIX_SOCKET_PATH_BYTES: usize = 100;

#[derive(Debug)]
pub(super) struct Stream(UnixStream);

impl Stream {
    pub(super) fn connect(endpoint: &Path) -> Result<Self, PilotError> {
        UnixStream::connect(endpoint)
            .map(Self)
            .map_err(|e| PilotError::disconnected(format!("connect {}: {e}", endpoint.display())))
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(super) fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        self.0.set_nonblocking(nonblocking)
    }

    pub(super) fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }

    pub(super) fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(timeout)
    }

    pub(super) fn peer_same_user(&self) -> bool {
        peer_same_uid(&self.0)
    }

    /// `POLLHUP` means both directions are gone. A client that only shut down its
    /// write half (`printf ... | nc -U`) is still waiting for the reply.
    pub(super) fn peer_closed(&self) -> bool {
        let mut fd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `fd` is one valid pollfd and a zero timeout never blocks.
        let ready = unsafe { libc::poll(&mut fd, 1, 0) };
        ready > 0 && fd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
    }
}

impl Read for &Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(buf)
    }
}

impl Write for &Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.0).flush()
    }
}

#[derive(Debug)]
pub(super) struct Listener {
    listener: UnixListener,
    path: PathBuf,
    identity: (u64, u64),
    cleaned: AtomicBool,
}

impl Listener {
    pub(super) fn bind(endpoint: &Path) -> Result<Self, PilotError> {
        ensure_private_parent(endpoint)?;
        clear_stale_socket(endpoint)?;

        let listener = UnixListener::bind(endpoint)
            .map_err(|e| PilotError::failed(format!("bind {}: {e}", endpoint.display())))?;
        let metadata = match fs::symlink_metadata(endpoint) {
            Ok(meta) => meta,
            Err(e) => {
                let _ = fs::remove_file(endpoint);
                return Err(PilotError::failed(format!("inspect bound socket: {e}")));
            }
        };
        let identity = (metadata.dev(), metadata.ino());
        if let Err(e) = fs::set_permissions(endpoint, fs::Permissions::from_mode(0o600)) {
            let _ = remove_socket(endpoint, identity);
            return Err(PilotError::failed(format!(
                "chmod {}: {e}",
                endpoint.display()
            )));
        }
        if let Err(e) = listener.set_nonblocking(true) {
            let _ = remove_socket(endpoint, identity);
            return Err(PilotError::failed(format!("set_nonblocking: {e}")));
        }

        Ok(Self {
            listener,
            path: endpoint.to_path_buf(),
            identity,
            cleaned: AtomicBool::new(false),
        })
    }

    pub(super) fn accept(&self) -> io::Result<Stream> {
        self.listener.accept().map(|(stream, _)| Stream(stream))
    }

    pub(super) fn cleanup(&self) {
        if !self.cleaned.swap(true, Ordering::AcqRel) {
            let _ = remove_socket(&self.path, self.identity);
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn ensure_private_parent(socket_path: &Path) -> Result<(), PilotError> {
    if let Some(parent) = socket_path.parent() {
        if !parent.as_os_str().is_empty()
            && matches!(fs::symlink_metadata(parent), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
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
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(PilotError::failed(format!(
                "inspect {}: {e}",
                path.display()
            )))
        }
    };
    if !meta.file_type().is_socket() || meta.uid() != current_user_id() {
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
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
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

fn remove_socket(path: &Path, identity: (u64, u64)) -> io::Result<()> {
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
    rc == 0 && uid == current_user_id()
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
    rc == 0 && cred.uid == current_user_id()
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

pub(super) fn diagnose_endpoint(path: &Path) -> EndpointDiagnosis {
    match fs::symlink_metadata(path) {
        Err(_) => EndpointDiagnosis::Missing,
        Ok(meta) if !meta.file_type().is_socket() => EndpointDiagnosis::NotEndpoint,
        Ok(_) => EndpointDiagnosis::Other,
    }
}

pub(super) fn is_live_endpoint(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

pub(super) fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

pub(super) fn current_user_id() -> u32 {
    unsafe { libc::geteuid() }
}

pub(super) fn current_user_key() -> String {
    current_user_id().to_string()
}

pub(super) fn ensure_private_dir(dir: &Path) -> Result<(), PilotError> {
    let my_uid = current_user_id();
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                return Err(PilotError::failed(format!(
                    "registry path {} is not a real directory (refusing symlink or non-directory)",
                    dir.display()
                )));
            }
            if meta.uid() != my_uid {
                return Err(PilotError::failed(format!(
                    "registry directory {} is not owned by uid {my_uid}",
                    dir.display()
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|err| {
                PilotError::failed(format!("create registry dir {}: {err}", dir.display()))
            })?;
            let meta = fs::symlink_metadata(dir).map_err(|err| {
                PilotError::failed(format!("inspect registry dir {}: {err}", dir.display()))
            })?;
            if !meta.file_type().is_dir() || meta.uid() != my_uid {
                return Err(PilotError::failed(format!(
                    "registry directory {} failed ownership check",
                    dir.display()
                )));
            }
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|err| {
                PilotError::failed(format!("chmod registry dir {}: {err}", dir.display()))
            })?;
            Ok(())
        }
        Err(e) => Err(PilotError::failed(format!(
            "inspect registry dir {}: {e}",
            dir.display()
        ))),
    }
}

pub(super) fn is_private_dir_owned_by_current_user(dir: &Path) -> bool {
    let my_uid = current_user_id();
    fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_dir() && meta.uid() == my_uid)
}

pub(super) fn is_private_file_owned_by_current_user(path: &Path) -> bool {
    let my_uid = current_user_id();
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file() && meta.uid() == my_uid)
}

pub(super) fn create_private_file_new(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}

pub(super) fn write_private_file_atomic(
    tmp_path: &Path,
    final_path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        fs::set_permissions(tmp_path, fs::Permissions::from_mode(0o600))?;
        fs::rename(tmp_path, final_path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(tmp_path);
    }
    write_res
}

pub(super) fn default_auto_endpoint_path(
    registry_dir: &Path,
    sanitized_app: &str,
    pid: u32,
) -> Result<PathBuf, PilotError> {
    let suffix = format!("-{pid}.sock");
    let dir_bytes = registry_dir.as_os_str().len() + 1; // + '/'
    let remaining = MAX_UNIX_SOCKET_PATH_BYTES.saturating_sub(dir_bytes + suffix.len());
    if remaining < 4 {
        return Err(PilotError::failed(format!(
            "registry directory path {} is too long for a Unix socket",
            registry_dir.display()
        )));
    }
    let max_app_bytes = remaining.min(32);

    let mut app = sanitized_app.to_owned();
    if app.len() > max_app_bytes {
        let mut end = max_app_bytes;
        while end > 0 && !app.is_char_boundary(end) {
            end -= 1;
        }
        app.truncate(end);
        let trimmed = app.trim_end_matches('-');
        app = if trimmed.is_empty() {
            "app".to_owned()
        } else {
            trimmed.to_owned()
        };
    }

    Ok(registry_dir.join(format!("{app}{suffix}")))
}

pub(super) fn normalize_endpoint_path(path: &Path) -> PathBuf {
    if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}
