//! `~/.claude/keybindings.json`: `lib/server/keybindings.ts`. Read as
//! `JSON.parse` of the file (any JSON value; a missing file is `{}`, a
//! malformed one throws V8's `SyntaxError`), written as
//! `JSON.stringify(data, null, 2)` and a newline. Values go through
//! [`js_string`], so a lone surrogate escape reads and writes back as the
//! same escape.
//!
//! A write is atomic (CC 2.1.319, main's `d2955de1`): the body goes to a
//! sibling temp file `.keybindings.json.tmp-<pid>-<n>`, which takes the old
//! file's mode and is renamed over it, so a full disk mid-save leaves the
//! old file whole. The counter is per process, so concurrent saves never
//! share a temp name; there is no lock (as in the TS: the last rename wins,
//! and each one replaces the whole file). A symlinked file is written
//! through in place instead, so a dotfiles link stays a link.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};

use crate::js_string;
use crate::node_fs;
use crate::node_path;
use crate::safe_path;
use crate::skills::Thrown;

/// `keybindingsPath()`.
pub fn keybindings_path(home: &str) -> String {
    node_path::join(&[home, ".claude", "keybindings.json"])
}

/// The folder every fs call here is checked against.
fn base(home: &str) -> String {
    node_path::resolve(&[home, ".claude"])
}

/// `readKeybindings()`: `{ path, exists, data }`. `Err` is the `readFile`
/// error (not ENOENT) or the `SyntaxError`.
pub fn read_keybindings(home: &str) -> Result<Value, Thrown> {
    let path = keybindings_path(home);
    let base = base(home);
    let target = node_path::resolve(&[&path]);
    if !target.starts_with(&format!("{base}/")) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    let bytes = match node_fs::sys::read_file(Path::new(&target)) {
        Ok(b) => b,
        Err(e) if e.code == "ENOENT" => {
            return Ok(json!({ "path": path, "exists": false, "data": Map::new() }));
        }
        Err(e) => return Err(e.into()),
    };
    let data = js_string::parse(&String::from_utf8_lossy(&bytes)).map_err(|message| Thrown {
        name: "SyntaxError",
        message,
    })?;
    Ok(json!({ "path": path, "exists": true, "data": data }))
}

/// Whether the file holds the flat `{key, command}` entries the web page
/// writes, which Claude Code can't read (GF266).
pub fn has_flat_entries(data: &Value) -> bool {
    let text = |v: &Value, k: &str| v.get(k).is_some_and(Value::is_string);
    let list = data.get("bindings").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .any(|v| v.get("bindings").is_none() && text(v, "key") && text(v, "command"))
}

/// `writeSeq`: per process, so concurrent saves never share a temp name.
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

/// `.${basename(path)}.tmp-${process.pid}-${writeSeq++}`.
fn temp_name(path: &str) -> String {
    let n = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        ".{}.tmp-{}-{n}",
        node_path::basename(path),
        std::process::id()
    )
}

/// `st.mode & 0o777` of an `lstat`.
#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// `fs.chmod(path, mode)`.
#[cfg(unix)]
fn chmod(path: &Path, mode: u32) -> Result<(), node_fs::NodeError> {
    node_fs::sys::chmod(path, mode)
}

#[cfg(not(unix))]
fn chmod(_: &Path, _: u32) -> Result<(), node_fs::NodeError> {
    Ok(())
}

/// `writeKeybindings(data)`: `mkdir -p` of `~/.claude`, then (CC 2.1.319)
/// the temp file, its mode and the rename. A failed step removes the temp
/// file (`rm --force`, its own error ignored) and throws that step's error:
/// `open` of the temp file (a read-only folder), `chmod`, or `rename` onto
/// the real name (EISDIR when `keybindings.json` is a folder). An `lstat`
/// that fails for any reason means no file, so no mode. A symlink is
/// written through (`open` of the link, which follows it).
pub fn write_keybindings(home: &str, data: &Value) -> Result<(), Thrown> {
    let path = keybindings_path(home);
    let base = base(home);
    let target = node_path::resolve(&[&path]);
    let dir = node_path::dirname(&target);
    if dir != base {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    node_fs::sys::mkdir_recursive(Path::new(&dir))?;
    let mut body = js_string::stringify_pretty(data);
    body.push('\n');
    if !target.starts_with(&format!("{base}/")) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    let st = node_fs::sys::lstat(Path::new(&target)).ok();
    if st.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        node_fs::sys::write_file(Path::new(&target), body.as_bytes())?;
        return Ok(());
    }
    let tmp =
        safe_path::assert_within(&dir, &temp_name(&target)).map_err(Thrown::path_injection)?;
    if !tmp.starts_with(&format!("{base}/")) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    let mode = st.as_ref().and_then(mode_of);
    let saved = node_fs::sys::write_file(Path::new(&tmp), body.as_bytes())
        .and_then(|()| mode.map_or(Ok(()), |m| chmod(Path::new(&tmp), m)))
        .and_then(|()| node_fs::sys::rename(Path::new(&tmp), Path::new(&target)));
    if let Err(e) = saved {
        let _ = node_fs::rm_force(&tmp);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn temp_names_are_per_save() {
        let a = temp_name("/h/.claude/keybindings.json");
        let b = temp_name("/h/.claude/keybindings.json");
        let pid = std::process::id();
        let prefix = format!(".keybindings.json.tmp-{pid}-");
        assert!(a.starts_with(&prefix) && b.starts_with(&prefix), "{a} {b}");
        let n = |s: &str| s[prefix.len()..].parse::<u64>().unwrap();
        assert!(n(&b) > n(&a), "{a} then {b}");
    }
}
