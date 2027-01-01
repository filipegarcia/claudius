//! Accessibility tree dump for checks and U21 (U22n): when
//! `CLAUDIUS_A11Y_DUMP=<path>` is set to a non-empty path and an accessibility
//! client is active on the window (`Window::is_a11y_active`), writes
//! `Window::debug_a11y_tree_json()` atomically to `<path>` after each frame
//! finishes building its AccessKit tree, skipping writes when the JSON has not
//! changed.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Context, Window};

use crate::shell::Shell;

/// Environment variable naming the file path to dump the window's AccessKit
/// debug JSON tree to whenever an accessibility client is active.
pub const ENV_VAR: &str = "CLAUDIUS_A11Y_DUMP";

/// Parses a raw environment variable value into a dump path.
///
/// Returns `None` when the variable is unset, empty, or whitespace-only.
pub fn parse_env_path(value: Option<OsString>) -> Option<PathBuf> {
    let value = value?;
    if value.is_empty() || value.to_str().is_some_and(|s| s.trim().is_empty()) {
        return None;
    }
    Some(PathBuf::from(value))
}

/// Reads [`ENV_VAR`] from the process environment.
pub fn env_path() -> Option<PathBuf> {
    parse_env_path(std::env::var_os(ENV_VAR))
}

/// Result of attempting to dump an accessibility tree JSON snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpOutcome {
    /// No dump path is configured.
    Disabled,
    /// The JSON matched the last successfully written snapshot; no I/O ran.
    Unchanged,
    /// The JSON was written atomically to the configured path.
    Written,
    /// Writing failed (the error was logged; `last_written` is left unchanged
    /// so a subsequent frame can retry).
    Failed,
}

/// Stateful accessibility tree JSON writer with deduplication and atomic
/// replacement.
#[derive(Debug, Default)]
pub struct A11yDumper {
    path: Option<PathBuf>,
    last_written: Option<String>,
}

impl A11yDumper {
    /// A disabled dumper that performs no I/O.
    pub fn disabled() -> Self {
        Self::default()
    }

    /// A dumper targeting `path` (or disabled when `None`).
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            last_written: None,
        }
    }

    /// A dumper configured from [`ENV_VAR`].
    pub fn from_env() -> Self {
        Self::new(env_path())
    }

    /// The configured output path, if enabled.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether dumping is enabled.
    pub fn is_enabled(&self) -> bool {
        self.path.is_some()
    }

    /// Writes `json` atomically to the configured path if it differs from the
    /// last successfully written snapshot. Errors are logged to stderr and
    /// never panic.
    pub fn dump_if_changed(&mut self, json: &str) -> DumpOutcome {
        self.dump_if_changed_with(json, write_atomic, |path, err| {
            eprintln!("[a11y-dump] failed to write {}: {err}", path.display());
        })
    }

    /// Testable core of [`Self::dump_if_changed`] with injectable write and
    /// error-logging callbacks.
    pub fn dump_if_changed_with<W, E>(&mut self, json: &str, write: W, on_err: E) -> DumpOutcome
    where
        W: FnOnce(&Path, &str) -> io::Result<()>,
        E: FnOnce(&Path, &io::Error),
    {
        let Some(path) = self.path.as_deref() else {
            return DumpOutcome::Disabled;
        };
        if self.last_written.as_deref() == Some(json) {
            return DumpOutcome::Unchanged;
        }
        match write(path, json) {
            Ok(()) => {
                self.last_written = Some(json.to_owned());
                DumpOutcome::Written
            }
            Err(err) => {
                on_err(path, &err);
                DumpOutcome::Failed
            }
        }
    }
}

/// Dumps the window's last-frame accessibility tree JSON if `dumper` is
/// enabled, an accessibility client is active, and GPUI captured a tree.
///
/// Returns `None` when dumping is enabled but accessibility is inactive or no
/// tree has been captured yet.
pub fn dump_window(dumper: &mut A11yDumper, window: &Window) -> Option<DumpOutcome> {
    if !dumper.is_enabled() {
        return Some(DumpOutcome::Disabled);
    }
    if !window.is_a11y_active() {
        return None;
    }
    let json = window.debug_a11y_tree_json()?;
    Some(dumper.dump_if_changed(&json))
}

/// Writes `content` to `path` atomically via a sibling temporary file and
/// rename, creating any missing parent directories first.
pub fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = temp_path_for(path);
    if let Err(err) = std::fs::write(&tmp, content.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(OsString::from)
        .unwrap_or_else(|| OsString::from("a11y-dump"));
    name.push(format!(".{}.{seq}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// Per-window slot held by [`Shell`] to schedule post-frame dumps without
/// triggering extra redraws.
pub(crate) struct A11yDumpSlot {
    dumper: A11yDumper,
    pending: bool,
}

impl A11yDumpSlot {
    pub(crate) fn from_env() -> Self {
        Self {
            dumper: A11yDumper::from_env(),
            pending: false,
        }
    }

    pub(crate) fn set_path(&mut self, path: Option<PathBuf>) {
        self.dumper = A11yDumper::new(path);
    }
}

/// Schedules a post-frame accessibility tree dump at the end of the current
/// render cycle whenever `CLAUDIUS_A11Y_DUMP` is configured and an
/// accessibility client is active.
///
/// GPUI finalizes `Window::debug_a11y_tree_json()` at the end of `draw_roots`
/// (after `render`, `prepaint`, and `paint`), so `window.defer` runs once the
/// just-rendered frame's tree is captured without dirtying the window.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    if !shell.a11y_dump.dumper.is_enabled() || !window.is_a11y_active() {
        return;
    }
    window.keep_debug_a11y_tree(true);
    if shell.a11y_dump.pending {
        return;
    }
    shell.a11y_dump.pending = true;
    let entity = cx.entity().downgrade();
    window.defer(cx, move |window, cx| {
        let _ = entity.update(cx, |shell, _cx| {
            shell.a11y_dump.pending = false;
            dump_window(&mut shell.a11y_dump.dumper, window);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn unique_temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "claudius-a11y-dump-test-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn parse_env_path_ignores_unset_empty_and_whitespace() {
        assert_eq!(parse_env_path(None), None);
        assert_eq!(parse_env_path(Some(OsString::from(""))), None);
        assert_eq!(parse_env_path(Some(OsString::from("   \t\n "))), None);
        assert_eq!(
            parse_env_path(Some(OsString::from("/tmp/tree.json"))),
            Some(PathBuf::from("/tmp/tree.json"))
        );
        assert_eq!(
            parse_env_path(Some(OsString::from("relative/tree.json"))),
            Some(PathBuf::from("relative/tree.json"))
        );
    }

    #[test]
    fn disabled_dumper_performs_no_writes() {
        let mut dumper = A11yDumper::disabled();
        assert!(!dumper.is_enabled());
        assert_eq!(dumper.path(), None);

        let writes = Cell::new(0);
        let outcome = dumper.dump_if_changed_with(
            r#"{"nodes":[]}"#,
            |_, _| {
                writes.set(writes.get() + 1);
                Ok(())
            },
            |_, _| panic!("disabled dumper must not log errors"),
        );
        assert_eq!(outcome, DumpOutcome::Disabled);
        assert_eq!(writes.get(), 0);
    }

    #[test]
    fn deduplicates_identical_json_and_writes_on_change() {
        let mut dumper = A11yDumper::new(Some(PathBuf::from("/virtual/a11y.json")));
        let writes = Cell::new(0);
        let mut seen = Vec::new();

        let first = dumper.dump_if_changed_with(
            r#"{"frame":1}"#,
            |path, json| {
                writes.set(writes.get() + 1);
                seen.push((path.to_path_buf(), json.to_owned()));
                Ok(())
            },
            |_, _| panic!("unexpected error"),
        );
        assert_eq!(first, DumpOutcome::Written);
        assert_eq!(writes.get(), 1);

        let dup = dumper.dump_if_changed_with(
            r#"{"frame":1}"#,
            |_, _| {
                writes.set(writes.get() + 1);
                Ok(())
            },
            |_, _| panic!("unexpected error"),
        );
        assert_eq!(dup, DumpOutcome::Unchanged);
        assert_eq!(writes.get(), 1);

        let second = dumper.dump_if_changed_with(
            r#"{"frame":2}"#,
            |path, json| {
                writes.set(writes.get() + 1);
                seen.push((path.to_path_buf(), json.to_owned()));
                Ok(())
            },
            |_, _| panic!("unexpected error"),
        );
        assert_eq!(second, DumpOutcome::Written);
        assert_eq!(writes.get(), 2);
        assert_eq!(
            seen,
            vec![
                (PathBuf::from("/virtual/a11y.json"), r#"{"frame":1}"#.into()),
                (PathBuf::from("/virtual/a11y.json"), r#"{"frame":2}"#.into()),
            ]
        );
    }

    #[test]
    fn write_error_logs_without_panicking_and_allows_retry() {
        let mut dumper = A11yDumper::new(Some(PathBuf::from("/virtual/a11y.json")));
        let mut logged = Vec::new();

        let failed = dumper.dump_if_changed_with(
            r#"{"frame":1}"#,
            |_, _| Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied")),
            |path, err| logged.push((path.to_path_buf(), err.kind())),
        );
        assert_eq!(failed, DumpOutcome::Failed);
        assert_eq!(
            logged,
            vec![(
                PathBuf::from("/virtual/a11y.json"),
                io::ErrorKind::PermissionDenied
            )]
        );

        // Same JSON must be retried because the previous write failed.
        let retried = dumper.dump_if_changed_with(
            r#"{"frame":1}"#,
            |_, _| Ok(()),
            |_, _| panic!("retry succeeded"),
        );
        assert_eq!(retried, DumpOutcome::Written);

        // Now that it succeeded, the same JSON is deduplicated.
        let deduped = dumper.dump_if_changed_with(
            r#"{"frame":1}"#,
            |_, _| panic!("should not rewrite unchanged JSON"),
            |_, _| panic!("unexpected error"),
        );
        assert_eq!(deduped, DumpOutcome::Unchanged);
    }

    #[test]
    fn write_atomic_creates_missing_parents_replaces_atomically_and_leaves_no_tmp() {
        let base = unique_temp_dir("atomic");
        let target = base.join("nested").join("dir").join("a11y-tree.json");
        let mut dumper = A11yDumper::new(Some(target.clone()));

        assert_eq!(
            dumper.dump_if_changed(r#"{"nodes":[1]}"#),
            DumpOutcome::Written
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            r#"{"nodes":[1]}"#
        );

        // Unchanged write does not touch disk.
        assert_eq!(
            dumper.dump_if_changed(r#"{"nodes":[1]}"#),
            DumpOutcome::Unchanged
        );

        // Updated JSON replaces the file cleanly.
        assert_eq!(
            dumper.dump_if_changed(r#"{"nodes":[1,2]}"#),
            DumpOutcome::Written
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            r#"{"nodes":[1,2]}"#
        );

        // No leftover .tmp files in the parent directory.
        let entries: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("a11y-tree.json")]);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn write_atomic_error_on_directory_target_logs_and_cleans_up_tmp() {
        let base = unique_temp_dir("dir-target");
        let dir_target = base.join("already-a-dir");
        std::fs::create_dir_all(&dir_target).unwrap();

        let mut dumper = A11yDumper::new(Some(dir_target.clone()));
        assert_eq!(
            dumper.dump_if_changed(r#"{"nodes":[]}"#),
            DumpOutcome::Failed
        );

        // Only the directory itself should remain; no leftover .tmp files.
        let entries: Vec<_> = std::fs::read_dir(&base)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("already-a-dir")]);

        let _ = std::fs::remove_dir_all(&base);
    }
}
