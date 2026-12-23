use gpui_pilot::protocol::{ActionGuard, Operation};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

#[allow(dead_code)]
pub struct TempDir {
    path: PathBuf,
    tag: String,
}

#[allow(dead_code)]
impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let tag = format!("{}-{:x}-{id}", std::process::id(), nanos & 0xffff_ffff);
        #[cfg(unix)]
        let base = PathBuf::from("/tmp");
        #[cfg(not(unix))]
        let base = std::env::temp_dir();
        let path = base.join(format!("{prefix}-{tag}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path, tag }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(unix)]
    pub fn endpoint(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    #[cfg(windows)]
    pub fn endpoint(&self, name: &str) -> PathBuf {
        let sanitized: String = name
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        PathBuf::from(format!(r"\\.\pipe\gpui-pilot-t-{}-{}", self.tag, sanitized))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[allow(dead_code)]
pub fn accept_stream(
    listener: &gpui_pilot::transport::TransportListener,
) -> gpui_pilot::transport::TransportStream {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match listener.accept() {
            Ok(stream) => {
                // On macOS/BSD, accepted streams inherit O_NONBLOCK from a nonblocking listener.
                let _ = stream.set_nonblocking(false);
                return stream;
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "timed out waiting for accept");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(err) => panic!("unexpected accept error: {err}"),
        }
    }
}

#[allow(dead_code)]
pub fn validate_ui_operation(params: &Value) -> Result<Operation, String> {
    let mut stripped = params.clone();
    let guard = stripped.as_object_mut().and_then(|map| {
        map.remove("window");
        map.remove("guard")
    });
    let op = serde_json::from_value::<Operation>(stripped).map_err(|e| e.to_string())?;
    if let Some(guard) = guard {
        serde_json::from_value::<ActionGuard>(guard).map_err(|e| e.to_string())?;
    }
    Ok(op)
}
