use gpui_pilot::protocol::Operation;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

#[allow(dead_code)]
pub struct TempDir(PathBuf);

#[allow(dead_code)]
impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from("/tmp").join(format!(
            "{prefix}-{}-{:x}-{id}",
            std::process::id(),
            nanos & 0xffff_ffff
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[allow(dead_code)]
pub fn validate_ui_operation(params: &Value) -> Result<Operation, String> {
    let mut stripped = params.clone();
    if let Some(map) = stripped.as_object_mut() {
        map.remove("window");
        map.remove("guard");
    }
    serde_json::from_value::<Operation>(stripped).map_err(|e| e.to_string())
}
