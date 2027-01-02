//! The bookkeeping that outlives a quit (U19e): updater.ts's pending-update
//! marker (`persistPendingUpdate` / `consumePendingUpdate`, L383-486), its
//! installed-release record (`readInstalledRelease` /
//! `writeInstalledRelease`, L546-575), the first check after a launch that
//! reads them (L639-664), and clearing the bundles earlier stages left in
//! the staging directory.
//!
//! **Where they live.** Electron keeps them in its `userData` directory
//! (`claudius-pending-update.json`, `claudius-installed-release.json`,
//! `claudius-self-replace.log`). The native app has none: they go in one
//! directory the caller names, `<home>/.claude/.claudius/native-app` in the
//! app ([`marker_dir`]), as [`PENDING_UPDATE_FILE`],
//! [`INSTALLED_RELEASE_FILE`] and [`SELF_REPLACE_LOG`]. The names are fixed;
//! nothing from the feed is ever part of them. The directory is created on
//! the first write.
//!
//! Reads mirror the TS's tolerance: a missing, unreadable or corrupt file,
//! or one whose fields have the wrong types, reads as no marker (no
//! record). Writes are best-effort in the TS (a failure is only logged); here
//! they return the error, Node's text ([`FsError`]), for the caller to log.

use claudius_core::node_fs::{self, FsError};
use claudius_core::node_path;
use serde_json::Value;

use crate::mac::swap_failure_path;
use crate::stage::{EXTRACT_PREFIX, PART_SUFFIX};
use crate::status::UpdaterStatus;
use crate::updater::{
    InstalledRelease, PendingUpdate, SwapCheck, classify_updater_error,
    detect_post_quit_swap_failure,
};

/// The pending-update marker (updater.ts L422-424's
/// `claudius-pending-update.json`).
pub const PENDING_UPDATE_FILE: &str = "pending-update.json";

/// The installed-release record (L553-555's
/// `claudius-installed-release.json`).
pub const INSTALLED_RELEASE_FILE: &str = "installed-release.json";

/// The swap script's log (L1033's `claudius-self-replace.log`).
pub const SELF_REPLACE_LOG: &str = "self-replace.log";

/// The marker directory under a home directory:
/// `<home>/.claude/.claudius/native-app` (`path.join`, as
/// `claudius_core::limits_store` builds its directory).
pub fn marker_dir(home: &str) -> String {
    node_path::join(&[home, ".claude", ".claudius", "native-app"])
}

fn file_in(dir: &str, name: &str) -> String {
    node_path::join(&[dir, name])
}

/// `fs.writeFileSync(path, text, "utf8")`, after `mkdir -p` of the
/// directory (Electron's `userData` always exists; this one may not).
fn write_in(dir: &str, name: &str, text: &str) -> Result<(), FsError> {
    node_fs::mkdir_recursive(dir, 0o777)?;
    node_fs::write_file(&file_in(dir, name), text, 0o666)
}

/// `JSON.parse(fs.readFileSync(path, "utf8"))`, `None` on any failure.
fn read_json(path: &str) -> Option<Value> {
    serde_json::from_str(&node_fs::read_to_string(path).ok()?).ok()
}

/// What [`persist_pending_update`] records (`persistPendingUpdate`'s
/// `target`, L426-431).
#[derive(Clone, Copy, Debug, Default)]
pub struct PendingTarget<'a> {
    /// The semver the new build runs.
    pub version: &'a str,
    /// Its release counter, when known.
    pub release: Option<f64>,
    /// The release tag; an empty one is left out, as the TS's falsy `""`.
    pub tag: Option<&'a str>,
    /// The bundle's inode before the swap, when it could be read.
    pub bundle_ino: Option<f64>,
}

/// `persistPendingUpdate` (L426-447): writes `<dir>/pending-update.json`,
/// "we asked to become `version` on the next launch", stamped `now`
/// (`Date.now()`, epoch ms). Returns what it wrote.
pub fn persist_pending_update(
    dir: &str,
    target: &PendingTarget<'_>,
    now: f64,
) -> Result<PendingUpdate, FsError> {
    let data = PendingUpdate {
        target_version: target.version.to_string(),
        attempted_at: now,
        target_release: target.release,
        target_tag: target.tag.filter(|t| !t.is_empty()).map(str::to_string),
        bundle_ino: target.bundle_ino,
    };
    let text = serde_json::to_string(&data).expect("a marker serializes");
    write_in(dir, PENDING_UPDATE_FILE, &text)?;
    Ok(data)
}

/// `consumePendingUpdate` (L449-486): reads the marker and deletes it, so
/// only the first launch after the download compares against it. `None`
/// when there is none, or it can't be read, isn't JSON, or lacks a string
/// `targetVersion` and a numeric `attemptedAt` (an unreadable marker that
/// does exist is still deleted). The optional fields are kept only with
/// their types (a numeric `targetRelease` and `bundleIno`, a string
/// `targetTag`).
pub fn consume_pending_update(dir: &str) -> Option<PendingUpdate> {
    let path = file_in(dir, PENDING_UPDATE_FILE);
    let raw = node_fs::read_to_string(&path).ok()?;
    // Already gone (a parallel launch) is fine: what was read is honoured.
    let _ = std::fs::remove_file(&path);
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let target_version = parsed.get("targetVersion")?.as_str()?.to_string();
    let attempted_at = parsed.get("attemptedAt")?.as_f64()?;
    Some(PendingUpdate {
        target_version,
        attempted_at,
        target_release: parsed.get("targetRelease").and_then(Value::as_f64),
        target_tag: parsed
            .get("targetTag")
            .and_then(Value::as_str)
            .map(str::to_string),
        bundle_ino: parsed.get("bundleIno").and_then(Value::as_f64),
    })
}

/// `readInstalledRelease` (L557-566): the last same-version re-release this
/// machine verifiably installed, `None` without a readable record holding a
/// string `tag` and `version`. The feed check's `Running::installed`.
pub fn read_installed_release(dir: &str) -> Option<InstalledRelease> {
    let parsed = read_json(&file_in(dir, INSTALLED_RELEASE_FILE))?;
    Some(InstalledRelease {
        tag: parsed.get("tag")?.as_str()?.to_string(),
        version: parsed.get("version")?.as_str()?.to_string(),
    })
}

/// `writeInstalledRelease` (L568-575): `{"tag":..,"version":..}`.
pub fn write_installed_release(dir: &str, rec: &InstalledRelease) -> Result<(), FsError> {
    let text = serde_json::to_string(rec).expect("a record serializes");
    write_in(dir, INSTALLED_RELEASE_FILE, &text)
}

/// The running bundle's inode (`runningBundleIno`, L115-123: `fs.statSync`,
/// so a symlink is followed), `None` when it can't be read.
pub fn bundle_ino(bundle: &str) -> Option<f64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(bundle).ok().map(|m| m.ino() as f64)
    }
    #[cfg(not(unix))]
    {
        let _ = bundle;
        None
    }
}

/// How old (ms) a `<bundle>.new` can be with its swap script still at work:
/// a copy takes seconds.
const SWAP_MS: f64 = 10. * 60_000.;

/// Whether a swap script is still copying into `<bundle>.new` (its
/// `STAGE`): the app was started by hand while the swap ran. The staged
/// bundle it copies from must not be cleared then. One that is older than
/// [`SWAP_MS`] was left by a script that was ended, and is removed (GF402).
pub fn swap_in_progress(bundle: &str, now: f64) -> bool {
    let stage = format!("{bundle}.new");
    let Ok(meta) = std::fs::symlink_metadata(&stage) else {
        return false;
    };
    // Not the mtime: `ditto` copies that one.
    #[cfg(unix)]
    let made = std::os::unix::fs::MetadataExt::ctime(&meta) as f64 * 1000.;
    #[cfg(not(unix))]
    let made = now;
    if now - made <= SWAP_MS {
        return true;
    }
    let _ = if meta.is_dir() {
        std::fs::remove_dir_all(&stage)
    } else {
        std::fs::remove_file(&stage)
    };
    false
}

/// Why the last swap's copy failed, as its script left it; read once.
fn take_swap_failure(dir: &str) -> Option<String> {
    let path = swap_failure_path(&file_in(dir, SELF_REPLACE_LOG));
    let why = node_fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let why = why.trim();
    (!why.is_empty()).then(|| why.to_string())
}

/// Clears what earlier stages left in `staging_dir`: every
/// `claudius-update-<label>` entry (an unpacked bundle, about 370 MB) and
/// every `<asset>.part` download, except `keep` (the resolved path of the
/// bundle about to be swapped in, when there is one). Each entry is
/// resolved against the directory and must be a direct child of it,
/// checked right before it is removed; a symlink is removed, never followed.
/// Everything else in the directory stays. Returns the paths removed.
///
/// The stage clears only its own label's paths (U19d); this runs at the
/// next launch ([`check_after_launch`]) and right before a swap
/// ([`crate::apply::apply`]). `staging_dir` must be the updater's own
/// directory, as the stage's.
///
/// Nothing is removed while another running app has an update there
/// ([`crate::staging_lock`]).
pub fn clear_staged_bundles(staging_dir: &str, keep: Option<&str>) -> Vec<String> {
    let root = node_path::resolve(&[staging_dir]);
    crate::staging_lock::alone(&root, || clear(&root, keep)).unwrap_or_default()
}

fn clear(root: &str, keep: Option<&str>) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let inside = format!("{root}/");
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with(EXTRACT_PREFIX) && !name.ends_with(PART_SUFFIX) {
            continue;
        }
        let path = node_path::resolve(&[root, &name]);
        if !path.starts_with(&inside) || path[inside.len()..].contains('/') {
            continue;
        }
        if keep == Some(path.as_str()) {
            continue;
        }
        let gone = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        if gone.is_ok() {
            removed.push(path);
        }
    }
    removed.sort();
    removed
}

/// What the first check after a launch reads (updater.ts L644-653).
#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchCheck<'a> {
    /// The marker directory ([`marker_dir`]).
    pub marker_dir: &'a str,
    /// `process.platform`'s name ([`crate::node_platform`]).
    pub platform: &'a str,
    /// The running semver (`app.getVersion()`).
    pub current_version: &'a str,
    /// The running build's release counter, when it has one.
    pub current_release: Option<f64>,
    /// The running bundle (`app_bundle_from_exec_path`), `None` outside one.
    pub running_bundle: Option<&'a str>,
    /// The updater's staging directory, cleared of earlier stages' bundles
    /// ([`clear_staged_bundles`]); `None` leaves it alone.
    pub staging_dir: Option<&'a str>,
    /// `Date.now()`.
    pub now: f64,
}

/// What [`check_after_launch`] found and did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchReport {
    /// `blocked-app-management` when the last launch's swap didn't take
    /// (L654-657), or the reason its script left: the check shows it instead
    /// of checking the feed.
    pub status: Option<UpdaterStatus>,
    /// The marker read (and deleted), if any.
    pub consumed: Option<PendingUpdate>,
    /// The re-release recorded as installed (L658-663), if any.
    pub recorded: Option<InstalledRelease>,
    /// Why the record couldn't be written (the TS's `console.warn`).
    pub record_error: Option<String>,
    /// The earlier stages' leftovers removed.
    pub cleared: Vec<String>,
}

/// The first check after a launch (L639-664), which runs once per process,
/// before any feed check or stage: consumes the pending marker and reports
/// a swap the OS denied after the quit ([`detect_post_quit_swap_failure`],
/// macOS only: elsewhere the marker stays); when the swap took and the
/// marker named a tag for the running semver, records it as installed so
/// the same re-release is never offered again. Then clears earlier stages'
/// bundles from the staging directory (none is staged yet in this process),
/// unless a swap is still copying from one ([`swap_in_progress`]).
pub fn check_after_launch(check: &LaunchCheck<'_>) -> LaunchReport {
    let mut report = LaunchReport::default();
    let deps = SwapCheck {
        platform: check.platform,
        current_version: check.current_version,
        current_release: check.current_release,
        current_bundle_ino: check.running_bundle.and_then(bundle_ino),
        now: check.now,
    };
    report.status = detect_post_quit_swap_failure(&deps, || {
        report.consumed = consume_pending_update(check.marker_dir);
        report.consumed.clone()
    });
    // The script knows better than the guess (App Management).
    if report.consumed.is_some()
        && let Some(why) = take_swap_failure(check.marker_dir)
        && report.status.is_some()
    {
        report.status = Some(classify_updater_error(
            &format!("The update couldn't be copied into place: {why}"),
            check.platform,
        ));
    }
    if report.status.is_none()
        && let Some(done) = &report.consumed
        && let Some(tag) = done.target_tag.as_deref().filter(|t| !t.is_empty())
        && done.target_version == check.current_version
    {
        let rec = InstalledRelease {
            tag: tag.to_string(),
            version: done.target_version.clone(),
        };
        match write_installed_release(check.marker_dir, &rec) {
            Ok(()) => report.recorded = Some(rec),
            Err(e) => report.record_error = Some(e.message),
        }
    }
    if let Some(staging) = check.staging_dir
        && !check
            .running_bundle
            .is_some_and(|b| swap_in_progress(b, check.now))
    {
        report.cleared = clear_staged_bundles(staging, None);
    }
    report
}
