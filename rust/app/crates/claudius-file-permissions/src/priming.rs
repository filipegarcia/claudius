//! `electron/ipc/permission-priming.ts`: the folders the priming touches,
//! the scan, the "priming done" marker and the status the gate reads, with
//! the home root and the marker's directory as parameters (the app passes
//! the real ones, the tests a temp dir).
//!
//! In Electron the scan runs in the main process because TCC attributes
//! the prompt to the GUI app's code signature; in the native app the GUI
//! process is the app, so [`DiskPriming`] runs it in-process (off the UI
//! thread: a `readdir` on a protected folder waits while macOS asks).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use claudius_core::{js_string, node_fs, tcc_protected};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `PROTECTED_FOLDERS` (permission-priming.ts:51-61): each TCC category and
/// the `app.getPath()` key Electron resolves it with (`videos` is `~/Movies`
/// on macOS). The categories are `CATEGORY_DIRS` (`lib/shared/tcc-protected.ts`,
/// [`tcc_protected::CATEGORY_DIRS`]), in its order.
pub const PROTECTED_FOLDERS: [(&str, &str); 6] = [
    ("Desktop", "desktop"),
    ("Documents", "documents"),
    ("Downloads", "downloads"),
    ("Movies", "videos"),
    ("Music", "music"),
    ("Pictures", "pictures"),
];

/// The marker's file name in the app's data dir (`primingFilePath`,
/// permission-priming.ts:79).
pub const MARKER_FILE: &str = "file-permissions.json";

/// The folder a category's `app.getPath(key)` names on macOS: `~/<Category>`
/// (`desktop` → `~/Desktop`, `videos` → `~/Movies`, ...).
pub fn folder_path(home: &Path, category: &str) -> PathBuf {
    home.join(category)
}

/// The native app's data dir, Electron's `app.getPath("userData")`: the
/// directory the app's `localStorage` file lives in
/// (`<claudius_root>/native-app`, `claudius-app/src/store.rs`).
pub fn app_marker_dir(claudius_root: &Path) -> PathBuf {
    claudius_root.join("native-app")
}

/// `primingFilePath()`: the marker in `dir`.
pub fn marker_path(dir: &Path) -> PathBuf {
    dir.join(MARKER_FILE)
}

/// One folder's outcome (`ScanResult`, `FilePermissionScanResult` in
/// `lib/shared/electron.d.ts`): `error` is the read's `err.message` (absent
/// when it worked).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    /// The display label (`Desktop`, ..., `Pictures`).
    pub category: String,
    /// The absolute path that was touched.
    pub path: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `permission:status`'s answer: `{ completed, platform }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Has the priming already run (or been seen) on this install?
    pub completed: bool,
    /// `process.platform`.
    pub platform: String,
}

/// `runPermissionScan` (permission-priming.ts:121-142): one non-recursive
/// `readdir` per protected folder, each independent (a denial or a missing
/// folder doesn't stop the rest); `[]` off macOS, where there is no TCC.
pub fn run_scan(home: &Path, platform: &str) -> Vec<ScanResult> {
    if platform != "darwin" {
        return Vec::new();
    }
    PROTECTED_FOLDERS
        .iter()
        .map(|(category, _)| {
            let dir = folder_path(home, category);
            let path = dir.to_string_lossy().into_owned();
            match node_fs::readdir(&path) {
                Ok(_) => ScanResult {
                    category: (*category).to_owned(),
                    path,
                    ok: true,
                    error: None,
                },
                // `err.message`: libuv's `CODE: description, scandir 'path'`.
                Err(e) => ScanResult {
                    category: (*category).to_owned(),
                    error: Some(node_fs::uv_exception(&e, "scandir", Some(&dir), None).message),
                    path,
                    ok: false,
                },
            }
        })
        .collect()
}

/// The marker's text (`writePrimingFile`, permission-priming.ts:98-115):
/// `JSON.stringify({ completed: true, ts, lastResult? }, null, 2)`, with
/// `lastResult` only after a scan (an empty scan's `[]` included: it is
/// truthy in JS).
pub fn marker_json(ts: i64, last_result: Option<&[ScanResult]>) -> String {
    let mut m = Map::new();
    m.insert("completed".into(), Value::Bool(true));
    m.insert("ts".into(), Value::from(ts));
    if let Some(r) = last_result {
        m.insert(
            "lastResult".into(),
            serde_json::to_value(r).unwrap_or(Value::Array(Vec::new())),
        );
    }
    js_string::stringify_pretty(&Value::Object(m))
}

/// `readPrimingFile` (permission-priming.ts:82-91): the marker's JSON when
/// it is an object (`parsed && typeof parsed === "object"`: an array too);
/// `None` for a missing, unreadable or unparsable file, or another value.
pub fn read_marker(dir: &Path) -> Option<Value> {
    let bytes = std::fs::read(marker_path(dir)).ok()?;
    let parsed = js_string::parse(&String::from_utf8_lossy(&bytes)).ok()?;
    matches!(parsed, Value::Object(_) | Value::Array(_)).then_some(parsed)
}

/// `hasCompletedPriming`: `file?.completed === true`.
pub fn has_completed(dir: &Path) -> bool {
    read_marker(dir).is_some_and(|m| m.get("completed") == Some(&Value::Bool(true)))
}

/// Writes the marker into `dir`. Electron's `userData` always exists; the
/// native data dir may not yet, so it is made first. The error is Node's
/// `err.message`.
pub fn write_marker(dir: &Path, ts: i64, last_result: Option<&[ScanResult]>) -> Result<(), String> {
    let dir_text = dir.to_string_lossy();
    node_fs::mkdir_recursive(&dir_text, 0o777).map_err(|e| e.message)?;
    let file = marker_path(dir);
    let file_text = file.to_string_lossy();
    node_fs::write_file(&file_text, &marker_json(ts, last_result), 0o666).map_err(|e| e.message)
}

/// A priming call's answer, as the bridge's promises.
pub type PrimingFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// `window.claudius.permission.*` (`lib/shared/electron.d.ts`), with the
/// preload's `platform`. Each call is blocking work: the host runs the
/// futures on its background executor.
pub trait Priming: Send + Sync {
    /// `bridge.platform`: `process.platform`.
    fn platform(&self) -> String;
    /// `permission:status`.
    fn status(&self) -> PrimingFuture<Status>;
    /// `permission:run-scan`: the scan, then the marker with its result.
    fn run_scan(&self) -> PrimingFuture<Vec<ScanResult>>;
    /// `permission:mark-seen`: the marker without a scan.
    fn mark_seen(&self) -> PrimingFuture<bool>;
}

/// The priming on disk: the folders under `home`, the marker in
/// `marker_dir`. The app passes the real home and its data dir; tests a
/// temp dir. Never point it at the real home outside the app: a scan there
/// raises the real macOS prompts.
#[derive(Clone, Debug)]
pub struct DiskPriming {
    home: PathBuf,
    marker_dir: PathBuf,
    platform: String,
}

impl DiskPriming {
    pub fn new(
        home: impl Into<PathBuf>,
        marker_dir: impl Into<PathBuf>,
        platform: impl Into<String>,
    ) -> Self {
        DiskPriming {
            home: home.into(),
            marker_dir: marker_dir.into(),
            platform: platform.into(),
        }
    }

    /// The build's platform (`process.platform`).
    pub fn this_platform(home: impl Into<PathBuf>, marker_dir: impl Into<PathBuf>) -> Self {
        Self::new(home, marker_dir, tcc_protected::platform())
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn marker_dir(&self) -> &Path {
        &self.marker_dir
    }
}

/// Best effort (permission-priming.ts:111-114): a failed write only warns;
/// the worst case is the modal showing again next launch.
fn persist(dir: &Path, last_result: Option<&[ScanResult]>) {
    if let Err(e) = write_marker(dir, claudius_core::now_ms(), last_result) {
        eprintln!("[permission-priming] could not persist marker: {e}");
    }
}

impl Priming for DiskPriming {
    fn platform(&self) -> String {
        self.platform.clone()
    }

    fn status(&self) -> PrimingFuture<Status> {
        let this = self.clone();
        Box::pin(async move {
            Status {
                completed: has_completed(&this.marker_dir),
                platform: this.platform,
            }
        })
    }

    fn run_scan(&self) -> PrimingFuture<Vec<ScanResult>> {
        let this = self.clone();
        Box::pin(async move {
            let results = run_scan(&this.home, &this.platform);
            persist(&this.marker_dir, Some(&results));
            results
        })
    }

    fn mark_seen(&self) -> PrimingFuture<bool> {
        let this = self.clone();
        Box::pin(async move {
            persist(&this.marker_dir, None);
            true
        })
    }
}
