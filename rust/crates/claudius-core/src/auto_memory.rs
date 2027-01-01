//! `lib/server/auto-memory.ts`: Claude Code's per-project auto-memory
//! directory ([`auto_memory_dir`]), and the `memory-update`
//! reminder (session.ts `MemoryUpdate` / `memoryUpdateReminderBody`) the
//! `/api/memory/auto` route fans out to the live sessions in that cwd.
//! Replayed against the TS in `tests/memory_golden.rs`.
//!
//! * Listing: `readdir` (raw-byte order), every `*.md` name `stat`ed
//!   (following symlinks; a failure skips the entry), stable-sorted by
//!   `mtimeMs` descending.
//! * Names: `^[\w.\-]+\.md$` (ASCII), checked before any disk access, so
//!   `..`, separators (also once a query's `%2F` is decoded), absolute
//!   paths and NUL never reach the disk. The directory comes from
//!   `encodeProjectDir`, which leaves only `[A-Za-z0-9-]`.
//! * Writes: a new file is created exclusively (`wx`: an existing name, a
//!   directory or any symlink, even a dangling one, is a 409), with the
//!   front matter `name` / `description` / `type` / `modified` and the
//!   `MEMORY.md` index line appended (refused, and the file removed again,
//!   past [`MEMORY_INDEX_READ_LIMIT_BYTES`] of loaded index text). A patch
//!   edits only the keys it changes, in place (GF364: the TS rebuilds the
//!   front matter and drops every key it doesn't know), and, when the
//!   description changes, the first index line naming the file.
//! * The values a patch takes are JSON values coerced as TS does: `??`
//!   keeps `0` / `false` / `""`, `String()` / `+` print them, and
//!   `yamlScalar` on a non-string either `JSON.stringify`s it (when its
//!   text has a risky character) or throws V8's `TypeError`.
//!
//! Like TS, symlinks inside the directory (and the directory itself being
//! one) are followed by reads, patches and listings. Every call that takes
//! a request-supplied name also checks, right before its fs call, that the
//! resolved target sits under the resolved directory (the CLAUDE.md
//! containment form); the name check already guarantees it.

use std::io;

use claudius_agent::js;
use serde_json::{Map, Value};

use crate::node_fs::{self, FsError};
use crate::text_encoding::{self, Detected, Editable};
use crate::{js_string, node_path, project_folders, safe_path, write_file_replacing};

pub use crate::paths::encode_project_dir;

/// `MEMORY_INDEX_READ_LIMIT_BYTES`: the engine loads only the first 25KB of
/// `MEMORY.md` (CC 2.1.354), so appends are refused past it. 25_000 rather
/// than 25_600, as the TS picks: the smaller "KB" never lets an append
/// through that the engine would cut.
pub const MEMORY_INDEX_READ_LIMIT_BYTES: usize = 25_000;

/// `MEMORY_INDEX_MAX_LINES` (CC 2.1.354): the engine loads only the first
/// 200 lines of `MEMORY.md`. A load limit only: appends aren't refused.
pub const MEMORY_INDEX_MAX_LINES: usize = 200;

/// `STALE_MEMORY_ERROR` (CC 2.1.347): returned on 409 (`code: "stale"`) when
/// `expectedModifiedMs` doesn't match the file's current mtime.
pub const STALE_MEMORY_ERROR: &str = "This memory changed on disk since you opened it. Reload to get the latest (your unsaved edits will be discarded).";

/// The memory types `writeMemoryFile` / `patchMemoryFile` accept.
pub const MEMORY_TYPES: [&str; 4] = ["user", "feedback", "project", "reference"];

/// What a TS call threw instead of returning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Thrown {
    /// A rejected `fs` call (an `Error` with Node's `code` and `message`).
    Fs(FsError),
    /// V8's `TypeError`, by message.
    Type(String),
    /// `PathInjectionError` (`lib/server/safe-path.ts`), by message.
    PathInjection(String),
}

impl Thrown {
    /// The error's `name`.
    pub fn name(&self) -> &'static str {
        match self {
            Thrown::Fs(_) => "Error",
            Thrown::Type(_) => "TypeError",
            Thrown::PathInjection(_) => "PathInjectionError",
        }
    }

    /// Node's `err.code`, for an fs error.
    pub fn code(&self) -> Option<&str> {
        match self {
            Thrown::Fs(e) => e.code.as_deref(),
            _ => None,
        }
    }

    /// The error's `message`.
    pub fn message(&self) -> &str {
        match self {
            Thrown::Fs(e) => &e.message,
            Thrown::Type(m) | Thrown::PathInjection(m) => m,
        }
    }
}

impl std::fmt::Display for Thrown {
    /// `${err.name}: ${err.message}`, as Node prints an uncaught error.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name(), self.message())
    }
}

impl From<FsError> for Thrown {
    fn from(e: FsError) -> Thrown {
        Thrown::Fs(e)
    }
}

/// A `{ ok: false, status, error, code? }` result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub error: String,
    pub code: Option<&'static str>,
}

impl Refusal {
    pub fn new(status: u16, error: impl Into<String>) -> Refusal {
        Refusal {
            status,
            error: error.into(),
            code: None,
        }
    }

    pub fn with_code(status: u16, error: impl Into<String>, code: &'static str) -> Refusal {
        Refusal {
            status,
            error: error.into(),
            code: Some(code),
        }
    }
}

/// A call that returns `{ ok: true, … }` or `{ ok: false, status, error }`,
/// or throws.
pub type Outcome<T> = Result<Result<T, Refusal>, Thrown>;

/// The folder Claude Code reads the memories of a chat in `cwd` from
/// ([`project_folders::memory_dir`]); `home` is `homedir()`. The TS has
/// [`old_memory_dir`] (GF506).
pub fn auto_memory_dir(home: &str, cwd: &str) -> String {
    project_folders::memory_dir(home, cwd)
}

/// `autoMemoryDir(projectCwd)`, where the TS saves them.
fn old_memory_dir(home: &str, cwd: &str) -> String {
    node_path::join(&[
        home,
        ".claude",
        "projects",
        &encode_project_dir(cwd),
        "memory",
    ])
}

/// The folder that `name` is in: Claude Code's, unless only the one the TS
/// uses has it.
fn dir_of(home: &str, cwd: &str, name: &str) -> String {
    let dir = auto_memory_dir(home, cwd);
    let old = old_memory_dir(home, cwd);
    let has = |dir: &str| {
        let base = node_path::resolve(&[dir]);
        let target = node_path::resolve(&[&base, name]);
        target.starts_with(&format!("{base}/")) && std::fs::metadata(&target).is_ok()
    };
    if old != dir && !has(&dir) && has(&old) {
        return old;
    }
    dir
}

/// The path of the memory `name`, which is checked already.
pub fn memory_path(home: &str, cwd: &str, name: &str) -> String {
    node_path::join(&[&dir_of(home, cwd, name), name])
}

/// A `MemoryFile` (also the rules routes' `RuleFile`).
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryFile {
    pub name: String,
    pub path: String,
    pub size: u64,
    /// Node's `stat.mtimeMs`.
    pub modified_ms: f64,
}

impl MemoryFile {
    /// `{ name, path, size, modifiedMs }`.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("path".into(), Value::String(self.path.clone()));
        m.insert("size".into(), Value::from(self.size));
        m.insert(
            "modifiedMs".into(),
            serde_json::Number::from_f64(self.modified_ms).map_or(Value::Null, Value::Number),
        );
        Value::Object(m)
    }
}

/// Node's `stat.mtimeMs`: the double `sec * 1e3 + nsec / 1e6`.
pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    use std::time::UNIX_EPOCH;
    let nanos = match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    };
    let (sec, nsec) = (
        nanos.div_euclid(1_000_000_000),
        nanos.rem_euclid(1_000_000_000),
    );
    sec as f64 * 1e3 + nsec as f64 / 1e6
}

/// `fs.readdir(dir)`: the names in raw-byte order (libuv's `scandir`
/// sorts with `strcmp`), decoded with U+FFFD for invalid UTF-8.
fn read_dir_names(dir: &str) -> Result<Vec<String>, FsError> {
    let fail = |e: &io::Error| FsError::new(e, "scandir", Some(dir), None);
    let mut raw: Vec<Vec<u8>> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| fail(&e))? {
        let entry = entry.map_err(|e| fail(&e))?;
        raw.push(name_bytes(&entry.file_name()));
    }
    raw.sort();
    Ok(raw
        .into_iter()
        .map(|n| String::from_utf8_lossy(&n).into_owned())
        .collect())
}

#[cfg(unix)]
fn name_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    name.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn name_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    name.to_string_lossy().into_owned().into_bytes()
}

/// `listAutoMemory` / `listRules` over `dir`: a missing directory is empty.
/// When `files_only` is true (`listRules`, CC 2.1.345), entries that resolve
/// to non-files (e.g. a directory or symlink to a directory named `x.md`) are
/// skipped.
pub(crate) fn list_md_files(dir: &str, files_only: bool) -> Result<Vec<MemoryFile>, FsError> {
    let names = match read_dir_names(dir) {
        Ok(n) => n,
        Err(e) if e.is_not_found() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out: Vec<MemoryFile> = Vec::new();
    for name in names {
        if !name.ends_with(".md") {
            continue;
        }
        let path = node_path::join(&[dir, &name]);
        if let Ok(meta) = std::fs::metadata(&path) {
            if files_only && !meta.is_file() {
                continue;
            }
            out.push(MemoryFile {
                size: meta.len(),
                modified_ms: mtime_ms(&meta),
                name,
                path,
            });
        }
    }
    // `out.sort((a, b) => b.modifiedMs - a.modifiedMs)`: stable.
    out.sort_by(|a, b| b.modified_ms.total_cmp(&a.modified_ms));
    Ok(out)
}

/// `listAutoMemory(projectCwd)`.
pub fn list_auto_memory(home: &str, cwd: &str) -> Result<Vec<MemoryFile>, FsError> {
    let dir = auto_memory_dir(home, cwd);
    let mut all = list_md_files(&dir, false)?;
    let old = old_memory_dir(home, cwd);
    if old != dir && !crate::same_folder::same_entry(&old, &dir) {
        let files = match list_md_files(&old, false) {
            // The TS can't have saved one there.
            Err(e) if e.code.as_deref() == Some("ENAMETOOLONG") => vec![],
            files => files?,
        };
        for file in files {
            if !all.iter().any(|f| f.name == file.name) {
                all.push(file);
            }
        }
        all.sort_by(|a, b| b.modified_ms.total_cmp(&a.modified_ms));
    }
    Ok(all)
}

/// `/^[\w.\-]+\.md$/` (also `isValidRuleFilename`).
pub fn is_valid_memory_filename(name: &str) -> bool {
    name.len() > 3
        && name.ends_with(".md")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// `{ content, modifiedMs }` returned by [`read_memory_file_with_stat`].
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryFileContent {
    pub content: String,
    pub modified_ms: f64,
}

/// `readMemoryFileWithStat(projectCwd, name)`: `stat` runs *before* reading
/// bytes so a concurrent edit produces a safe 409 rather than a silent clobber
/// (CC 2.1.347), and non-UTF-8 files decode through [`text_encoding`]
/// (CC 2.1.335).
pub fn read_memory_file_with_stat(
    home: &str,
    cwd: &str,
    name: &str,
) -> Result<Option<MemoryFileContent>, FsError> {
    if !is_valid_memory_filename(name) {
        return Ok(None);
    }
    let base = node_path::resolve(&[&dir_of(home, cwd, name)]);
    let target = node_path::resolve(&[&base, name]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(None);
    }
    let meta = match std::fs::metadata(&target) {
        Ok(m) => m,
        Err(e) => {
            let fe = FsError::new(&e, "stat", Some(&target), None);
            if fe.is_not_found() {
                return Ok(None);
            }
            return Err(fe);
        }
    };
    let bytes = match node_fs::read_file(&target) {
        Ok(b) => b,
        Err(e) if e.is_not_found() => return Ok(None),
        Err(e) => return Err(e),
    };
    let detected = text_encoding::detect(&bytes);
    let content = text_encoding::content(&bytes, detected);
    Ok(Some(MemoryFileContent {
        content,
        modified_ms: mtime_ms(&meta),
    }))
}

/// `readMemoryFile(projectCwd, name)`: `None` for an invalid name or a
/// missing file.
pub fn read_memory_file(home: &str, cwd: &str, name: &str) -> Result<Option<String>, FsError> {
    Ok(read_memory_file_with_stat(home, cwd, name)?.map(|r| r.content))
}

/// Read a file and sniff its encoding; returns `Ok(Err(reason))` when its
/// encoding cannot be round-tripped without conversion (CC 2.1.335).
fn read_encoded(path: &str) -> Result<Result<(String, Editable), &'static str>, FsError> {
    let bytes = node_fs::read_file(path)?;
    match text_encoding::detect(&bytes) {
        Detected::Editable(enc) => Ok(Ok((
            text_encoding::decode_text(&bytes, enc).unwrap_or_default(),
            enc,
        ))),
        Detected::Unsupported(guess) => Ok(Err(guess.reason())),
    }
}

/// `writeFileReplacing(path, encodeText(text, encoding), { within })`:
/// `text` encoded in `encoding`, saved through a temp file renamed over
/// `path` (CC 2.1.354, [`write_file_replacing`]).
pub(crate) fn write_encoded(
    path: &str,
    text: &str,
    encoding: Editable,
    within: &str,
) -> Result<(), FsError> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = text_encoding::encode_text(&units, encoding);
    Ok(write_file_replacing::write(path, &bytes, within)?)
}

/// Why `MEMORY.md` can't be written back (its text-encoding `reason`), or
/// `None` when it can — including when it doesn't exist yet.
fn memory_index_unwritable_reason(dir: &str) -> Result<Option<&'static str>, FsError> {
    let index_path = node_path::join(&[dir, "MEMORY.md"]);
    match read_encoded(&index_path) {
        Ok(Ok(_)) => Ok(None),
        Ok(Err(reason)) => Ok(Some(reason)),
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(e),
    }
}

/// `yamlScalar(value)`: `value` as it is when it's a plain safe scalar,
/// else `JSON.stringify(value)`.
pub fn yaml_scalar(value: &str) -> String {
    let risky = value.is_empty()
        || value.contains(RISKY)
        || js::trim(value) != value
        || value.starts_with(RISKY_FIRST);
    if risky {
        js::stringify(&Value::String(value.to_owned()))
    } else {
        value.to_owned()
    }
}

/// `/[:#\n\r"'\\]/`
const RISKY: [char; 7] = [':', '#', '\n', '\r', '"', '\'', '\\'];
/// `/^[-?&*!|>%@`[\]{},]/`
const RISKY_FIRST: [char; 15] = [
    '-', '?', '&', '*', '!', '|', '>', '%', '@', '`', '[', ']', '{', '}', ',',
];

/// `String(v)` (and `"…" + v`) for a JSON value ([`js_string::to_js_string`]):
/// an object with an own `toString` key throws V8's `TypeError`, also as an
/// array item.
fn string_of(v: &Value) -> Result<String, Thrown> {
    js_string::to_js_string(v)
        .map_err(|_| Thrown::Type("Cannot convert object to primitive value".into()))
}

/// `yamlScalar(value)` for any JSON value: a string as [`yaml_scalar`]; any
/// other value is `JSON.stringify`ed when its `String()` holds a character
/// of `/[:#\n\r"'\\]/`, and otherwise reaches `value.trim()`, which it
/// doesn't have.
fn yaml_scalar_value(value: &Value) -> Result<String, Thrown> {
    match value {
        Value::String(s) => Ok(yaml_scalar(s)),
        v if string_of(v)?.contains(RISKY) => Ok(js::stringify(v)),
        _ => Err(Thrown::Type("value.trim is not a function".into())),
    }
}

/// `new Date(ms).toISOString()`.
fn iso_string(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// `fs.writeFile(path, text, { flag: "wx" })`: created (mode 0666, less the
/// umask), never through an existing entry; `EEXIST` when there is one.
pub(crate) fn write_new(path: &str, text: &str) -> Result<(), FsError> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o666);
    let mut f = o
        .open(path)
        .map_err(|e| FsError::new(&e, "open", Some(path), None))?;
    f.write_all(text.as_bytes())
        .map_err(|e| FsError::new(&e, "write", None, None))
}

/// `fs.unlink(path)`.
pub(crate) fn unlink(path: &str) -> Result<(), FsError> {
    std::fs::remove_file(path).map_err(|e| FsError::new(&e, "unlink", Some(path), None))
}

/// `WriteMemoryInput`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteMemoryInput {
    pub filename: String,
    pub type_: String,
    pub name: String,
    pub description: String,
    pub body: String,
}

/// `{ ok: true, name, path }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub name: String,
    pub path: String,
}

/// `writeMemoryFile(projectCwd, input)` at `now_ms` (`new Date()`).
pub fn write_memory_file(
    home: &str,
    cwd: &str,
    input: &WriteMemoryInput,
    now_ms: i64,
) -> Outcome<Written> {
    if !is_valid_memory_filename(&input.filename) {
        return Ok(Err(Refusal::new(400, "invalid filename")));
    }
    if js::trim(&input.name).is_empty() || js::trim(&input.description).is_empty() {
        return Ok(Err(Refusal::new(400, "name and description required")));
    }
    if !MEMORY_TYPES.contains(&input.type_.as_str()) {
        return Ok(Err(Refusal::new(400, "invalid type")));
    }
    let dir = auto_memory_dir(home, cwd);
    if let Some(reason) = memory_index_unwritable_reason(&dir)? {
        return Ok(Err(Refusal::new(409, reason)));
    }
    node_fs::mkdir_recursive(&dir, 0o777)?;
    let target = safe_path::assert_within(&dir, &input.filename)
        .map_err(|m| Thrown::PathInjection(m.into()))?;
    // The barrier again, inline above the sink (CodeQL doesn't carry it
    // out of the call). The name passed `isValidMemoryFilename`, so it
    // never resolves to `dir` itself, which `assertWithin` would allow.
    let base = node_path::resolve(&[&dir]);
    if !target.starts_with(&format!("{base}/")) {
        return Err(Thrown::PathInjection("path escapes base directory".into()));
    }
    let content = format!(
        "---\nname: {}\ndescription: {}\ntype: {}\nmodified: {}\n---\n\n{}",
        yaml_scalar(&input.name),
        yaml_scalar(&input.description),
        yaml_scalar(&input.type_),
        iso_string(now_ms),
        input.body
    );
    if let Err(e) = write_new(&target, &content) {
        return Ok(Err(if e.code.as_deref() == Some("EEXIST") {
            Refusal::new(409, "file already exists")
        } else {
            Refusal::new(500, e.message)
        }));
    }
    if let Err(refused) =
        append_memory_index(home, cwd, &input.filename, &input.name, &input.description)?
    {
        // Roll the file back, so a refused index entry leaves nothing behind.
        let rollback = node_path::resolve(&[&base, &input.filename]);
        if rollback.starts_with(&format!("{base}/")) {
            let _ = unlink(&rollback);
        }
        return Ok(Err(refused));
    }
    Ok(Ok(Written {
        name: input.filename.clone(),
        path: target,
    }))
}

/// A `ParsedMemory`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedMemory {
    pub name: String,
    pub description: String,
    pub type_: String,
    pub body: String,
    pub modified: Option<String>,
}

impl ParsedMemory {
    /// `{ name, description, type, body, modified? }`.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert(
            "description".into(),
            Value::String(self.description.clone()),
        );
        m.insert("type".into(), Value::String(self.type_.clone()));
        m.insert("body".into(), Value::String(self.body.clone()));
        if let Some(modified) = &self.modified {
            m.insert("modified".into(), Value::String(modified.clone()));
        }
        Value::Object(m)
    }
}

/// A JS line terminator (what `.` doesn't match and `^` / `$` sit next to
/// in a multiline regex).
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `fm.match(new RegExp(`^${key}:\\s*(.*)$`, "m"))?.[1]`: on the first line
/// starting with `key:`, the text after the whitespace that follows (which
/// can run over line ends) up to the next line terminator.
fn front_matter_value<'a>(fm: &'a str, key: &str) -> Option<&'a str> {
    let starts = std::iter::once(0).chain(
        fm.char_indices()
            .filter(|(_, c)| is_line_terminator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    );
    for start in starts {
        let Some(rest) = fm[start..]
            .strip_prefix(key)
            .and_then(|r| r.strip_prefix(':'))
        else {
            continue;
        };
        let rest = rest.trim_start_matches(js::is_whitespace);
        let end = rest.find(is_line_terminator).unwrap_or(rest.len());
        return Some(&rest[..end]);
    }
    None
}

/// `parseMemoryFrontmatter(raw)`: `None` without a `---` block opening the
/// text or without a `name`.
pub fn parse_memory_frontmatter(raw: &str) -> Option<ParsedMemory> {
    // `/^---\n([\s\S]*?)\n---\n?\n?([\s\S]*)$/`
    let rest = raw.strip_prefix("---\n")?;
    let close = rest.find("\n---")?;
    let fm = &rest[..close];
    let mut body = &rest[close + 4..];
    for _ in 0..2 {
        body = body.strip_prefix('\n').unwrap_or(body);
    }
    let get = |key: &str| -> Option<String> {
        let v = js::trim(front_matter_value(fm, key)?);
        // Reverse the writer's double-quoting.
        if v.len() >= 2
            && v.starts_with('"')
            && v.ends_with('"')
            && let Ok(Value::String(s)) = js::json_parse(v)
        {
            return Some(s);
        }
        Some(v.to_owned())
    };
    let name = get("name").unwrap_or_default();
    if name.is_empty() {
        return None;
    }
    Some(ParsedMemory {
        name,
        description: get("description").unwrap_or_default(),
        // Claude Code nests it under `metadata:` (GF364; the TS says "user").
        type_: get("type")
            .or_else(|| nested_metadata(fm, "type"))
            .unwrap_or_else(|| "user".into()),
        body: body.to_owned(),
        modified: get("modified"),
    })
}

/// The lines a key's value takes from line `at` on: the key's own, then every
/// deeper-indented one (a block, a folded text, a list), and a list written
/// at the key's own indent. Blank lines count only inside the value.
fn key_span(lines: &[&str], at: usize) -> std::ops::Range<usize> {
    let indent = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let own = indent(lines[at]);
    let bare = lines[at].trim_end().ends_with(':');
    let mut end = at + 1;
    for (i, line) in lines.iter().enumerate().skip(at + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let item = bare && indent(line) == own && {
            let l = line.trim_start();
            l == "-" || l.starts_with("- ")
        };
        if indent(line) <= own && !line.starts_with('\t') && !item {
            break;
        }
        end = i + 1;
    }
    at..end
}

/// The line of the top-level `key:`.
fn top_level_key(lines: &[&str], key: &str) -> Option<usize> {
    lines
        .iter()
        .position(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))
}

/// The line of `key:` directly under the top-level `metadata:`, where Claude
/// Code writes the type and the session id.
fn nested_key(lines: &[&str], key: &str) -> Option<usize> {
    let span = key_span(lines, top_level_key(lines, "metadata")?);
    let inner = span.start + 1..span.end;
    let first = lines[inner.clone()].iter().find(|l| !l.trim().is_empty())?;
    let pad = &first[..first.len() - first.trim_start().len()];
    inner.into_iter().find(|&i| {
        lines[i]
            .strip_prefix(pad)
            .and_then(|l| l.strip_prefix(key))
            .is_some_and(|r| r.starts_with(':'))
    })
}

/// The one-line value of `metadata.<key>`, its quotes taken off.
pub fn nested_metadata(fm: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = fm.split('\n').collect();
    let line = lines[nested_key(&lines, key)?];
    let v = js::trim(line.split_once(':')?.1);
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        return serde_json::from_str(v).ok();
    }
    let v = v
        .strip_prefix('\'')
        .and_then(|v| v.strip_suffix('\''))
        .unwrap_or(v);
    (!v.is_empty()).then(|| v.to_owned())
}

/// Set `key` to the scalar `text` in the front matter's lines: where it is
/// now (top level, else under `metadata:`), or as a new line, before
/// `modified:` when that comes last as this module writes it.
fn set_key(lines: &mut Vec<String>, key: &str, text: &str) {
    let view: Vec<&str> = lines.iter().map(String::as_str).collect();
    let at = top_level_key(&view, key).or_else(|| nested_key(&view, key));
    if let Some(at) = at {
        let span = key_span(&view, at);
        let pad = " ".repeat(view[at].len() - view[at].trim_start().len());
        lines.splice(span, [format!("{pad}{key}: {text}")]);
        return;
    }
    let end = match top_level_key(&view, "modified") {
        Some(m) if m + 1 == view.len() => m,
        _ => view.len(),
    };
    lines.insert(end, format!("{key}: {text}"));
}

/// `raw` (which [`parse_memory_frontmatter`] reads) with the given fields
/// changed and `modified` set; every other byte stays.
fn edit_memory(
    raw: &str,
    description: Option<&str>,
    type_: Option<&str>,
    modified: &str,
    body: Option<&str>,
) -> String {
    let Some((fm, tail)) = raw
        .strip_prefix("---\n")
        .and_then(|rest| rest.find("\n---").map(|at| (&rest[..at], &rest[at + 4..])))
    else {
        return raw.to_owned();
    };
    let mut lines: Vec<String> = fm.split('\n').map(str::to_owned).collect();
    if let Some(t) = description {
        set_key(&mut lines, "description", t);
    }
    if let Some(t) = type_ {
        set_key(&mut lines, "type", t);
    }
    set_key(&mut lines, "modified", modified);
    let tail = match body {
        None => tail.to_owned(),
        // One line end after the `---` stays one, unless the new body would
        // lose its own first line end to it.
        Some(b) if tail.starts_with('\n') && !tail.starts_with("\n\n") && !b.starts_with('\n') => {
            format!("\n{b}")
        }
        Some(b) => format!("\n\n{b}"),
    };
    format!("---\n{}\n---{tail}", lines.join("\n"))
}

/// `PatchMemoryInput`: each field a JSON value, `None` for `undefined`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatchMemoryInput {
    pub filename: String,
    pub description: Option<Value>,
    pub type_: Option<Value>,
    pub body: Option<Value>,
    /// CC 2.1.347 — mtime the editor loaded the file with (`GET modifiedMs`).
    pub expected_modified_ms: Option<f64>,
}

/// `{ ok: true, path, parsed }`: `parsed` is the patched `ParsedMemory` as
/// `JSON.stringify` sees it (the patch's raw values where it set them).
#[derive(Clone, Debug, PartialEq)]
pub struct Patched {
    pub path: String,
    pub parsed: Value,
}

/// `a ?? b` for a patch field.
fn or_existing(v: &Option<Value>, existing: &str) -> Value {
    match v {
        None | Some(Value::Null) => Value::String(existing.to_owned()),
        Some(v) => v.clone(),
    }
}

/// `patchMemoryFile(projectCwd, input)` at `now_ms`.
pub fn patch_memory_file(
    home: &str,
    cwd: &str,
    input: &PatchMemoryInput,
    now_ms: i64,
) -> Outcome<Patched> {
    if !is_valid_memory_filename(&input.filename) {
        return Ok(Err(Refusal::new(400, "invalid filename")));
    }
    // `input.type && !TYPES.includes(input.type)`
    if let Some(t) = &input.type_
        && js::truthy(t)
        && !t.as_str().is_some_and(|s| MEMORY_TYPES.contains(&s))
    {
        return Ok(Err(Refusal::new(400, "invalid type")));
    }
    let dir = dir_of(home, cwd, &input.filename);
    let base = node_path::resolve(&[&dir]);
    let target = node_path::resolve(&[&base, &input.filename]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(Err(Refusal::new(400, "invalid path")));
    }
    if let Some(expected) = input.expected_modified_ms {
        let current_ms = match std::fs::metadata(&target) {
            Ok(meta) => mtime_ms(&meta),
            Err(e) => {
                let fe = FsError::new(&e, "stat", Some(&target), None);
                return Ok(Err(if fe.is_not_found() {
                    Refusal::new(404, "not found")
                } else {
                    Refusal::new(500, fe.message)
                }));
            }
        };
        if current_ms != expected {
            return Ok(Err(Refusal::with_code(409, STALE_MEMORY_ERROR, "stale")));
        }
    }
    let (raw, encoding) = match read_encoded(&target) {
        Ok(Ok(pair)) => pair,
        Ok(Err(reason)) => return Ok(Err(Refusal::new(409, reason))),
        Err(e) if e.is_not_found() => return Ok(Err(Refusal::new(404, "not found"))),
        Err(e) => return Ok(Err(Refusal::new(500, e.message))),
    };
    let Some(parsed) = parse_memory_frontmatter(&raw) else {
        return Ok(Err(Refusal::new(400, "unparseable frontmatter")));
    };
    // `input.description !== undefined && input.description !== parsed.description`
    let description_changed = input
        .description
        .as_ref()
        .is_some_and(|d| d.as_str() != Some(parsed.description.as_str()));
    if description_changed && let Some(reason) = memory_index_unwritable_reason(&dir)? {
        return Ok(Err(Refusal::new(409, reason)));
    }
    let modified = iso_string(now_ms);
    let description = or_existing(&input.description, &parsed.description);
    let type_ = or_existing(&input.type_, &parsed.type_);
    let body = or_existing(&input.body, &parsed.body);
    // Not the TS's rebuilt front matter, which keeps four keys and drops the
    // rest (GF364): only the keys that change are edited, in place.
    let description_text = yaml_scalar_value(&description)?;
    let type_text = yaml_scalar(&string_of(&type_)?);
    let body_text = string_of(&body)?;
    let given = |v: &Option<Value>, is: &str| {
        v.as_ref()
            .is_some_and(|v| !v.is_null() && v.as_str() != Some(is))
    };
    let content = edit_memory(
        &raw,
        given(&input.description, &parsed.description).then_some(description_text.as_str()),
        given(&input.type_, &parsed.type_).then_some(type_text.as_str()),
        &modified,
        given(&input.body, &parsed.body).then_some(body_text.as_str()),
    );
    if let Err(e) = write_encoded(&target, &content, encoding, &dir) {
        return Ok(Err(Refusal::new(500, e.message)));
    }
    if description_changed {
        replace_memory_index_line(
            &dir,
            &input.filename,
            &parsed.name,
            &parsed.description,
            &string_of(&description)?,
        )?;
    }
    let mut next = Map::new();
    next.insert("name".into(), Value::String(parsed.name));
    next.insert("description".into(), description);
    next.insert("type".into(), type_);
    next.insert("body".into(), body);
    next.insert("modified".into(), Value::String(modified));
    Ok(Ok(Patched {
        path: target,
        parsed: Value::Object(next),
    }))
}

/// `deleteMemoryFile(projectCwd, filename)`.
pub fn delete_memory_file(home: &str, cwd: &str, filename: &str) -> Outcome<()> {
    if !is_valid_memory_filename(filename) {
        return Ok(Err(Refusal::new(400, "invalid filename")));
    }
    let dir = dir_of(home, cwd, filename);
    let base = node_path::resolve(&[&dir]);
    let target = node_path::resolve(&[&base, filename]);
    if !target.starts_with(&format!("{base}/")) {
        return Ok(Err(Refusal::new(400, "invalid path")));
    }
    if let Err(e) = std::fs::metadata(&target) {
        let fe = FsError::new(&e, "access", Some(&target), None);
        return Ok(Err(if fe.is_not_found() {
            Refusal::new(404, "not found")
        } else {
            Refusal::new(500, fe.message)
        }));
    }
    if let Some(reason) = memory_index_unwritable_reason(&dir)? {
        return Ok(Err(Refusal::new(409, reason)));
    }
    if let Err(e) = unlink(&target) {
        return Ok(Err(if e.is_not_found() {
            Refusal::new(404, "not found")
        } else {
            Refusal::new(500, e.message)
        }));
    }
    remove_memory_index_line(&dir, filename)?;
    Ok(Ok(()))
}

/// `MEMORY.md` for an in-place line edit: `None` when missing or when its
/// encoding can't be written back.
fn read_memory_index_for_edit(index_path: &str) -> Result<Option<(String, Editable)>, FsError> {
    match read_encoded(index_path) {
        Ok(Ok(pair)) => Ok(Some(pair)),
        Ok(Err(reason)) => {
            tracing::warn!("[auto-memory] not updating {index_path}: {reason}");
            Ok(None)
        }
        Err(e) if e.is_not_found() => Ok(None),
        Err(e) => Err(e),
    }
}

/// The links to `filename` in an index line, `[text](<filename>)`.
fn links_to(line: &str, filename: &str) -> Vec<std::ops::Range<usize>> {
    let marker = format!("]({filename})");
    let mut found: Vec<std::ops::Range<usize>> = Vec::new();
    for (at, _) in line.match_indices(&marker) {
        let from = found.last().map_or(0, |l| l.end);
        // The `[` that the `]` at `at` closes: a name may hold brackets too.
        let mut depth = 0;
        let open = line[from..at].char_indices().rev().find(|(_, c)| {
            match c {
                ']' => depth += 1,
                '[' if depth == 0 => return true,
                '[' => depth -= 1,
                _ => {}
            }
            false
        });
        if let Some((open, _)) = open {
            found.push(from + open..at + marker.len());
        }
    }
    found
}

/// The text after the link when `line` is an entry of `filename` and of no
/// other memory: a list item that starts with its link.
fn entry_text<'a>(line: &'a str, filename: &str) -> Option<&'a str> {
    let links = links_to(line, filename);
    let link = links.first()?;
    let bullet = line[..link.start].trim();
    (matches!(bullet, "-" | "*" | "+") && line.matches("](").count() == links.len())
        .then(|| &line[link.end..])
}

/// `replaceMemoryIndexLine`, for the first entry of the file. The TS writes
/// over the first line that mentions it, and what was written there by hand
/// is gone (GF1022): here the line is made anew only if its text is the old
/// description, and in other text only the old description changes.
fn replace_memory_index_line(
    dir: &str,
    filename: &str,
    name: &str,
    was: &str,
    description: &str,
) -> Result<(), FsError> {
    let index_path = node_path::join(&[dir, "MEMORY.md"]);
    let Some((existing, encoding)) = read_memory_index_for_edit(&index_path)? else {
        return Ok(());
    };
    let mut lines: Vec<String> = existing.split('\n').map(str::to_owned).collect();
    let Some((line, text)) = lines.iter_mut().find_map(|l| {
        let text = entry_text(l, filename)?.to_owned();
        Some((l, text))
    }) else {
        return Ok(());
    };
    let cr = if line.ends_with('\r') { "\r" } else { "" };
    let bare = text
        .trim()
        .trim_start_matches(['\u{2014}', '\u{2013}', '-', ':'])
        .trim();
    if bare.is_empty() || bare == was.trim() {
        *line = format!("- [{name}]({filename}) \u{2014} {description}{cr}");
    } else if !was.trim().is_empty()
        && bare
            .strip_prefix(was.trim())
            .is_some_and(|more| !more.starts_with(char::is_alphanumeric))
    {
        let was = was.trim();
        let at = line.len() - text.len() + text.find(was).unwrap_or_default();
        line.replace_range(at..at + was.len(), description);
    } else {
        return Ok(());
    }
    write_encoded(&index_path, &lines.join("\n"), encoding, dir)
}

/// `line` without its links to `filename`: one in a list goes with its
/// comma, and of one in a sentence the name stays.
fn without_links(line: &str, filename: &str) -> String {
    let links = links_to(line, filename);
    let listed = line.matches("](").count() > links.len();
    let mut line = line.to_owned();
    for link in links.into_iter().rev() {
        let after = line[link.end..].strip_prefix(',').filter(|_| listed);
        if let Some(after) = after {
            let end = line.len() - after.trim_start_matches(' ').len();
            line.replace_range(link.start..end, "");
        } else if listed && line[..link.start].trim_end().ends_with(',') {
            let start = line[..link.start].trim_end().len() - 1;
            line.replace_range(start..link.end, "");
        } else {
            let text = line[link.start + 1..link.end - filename.len() - 3].to_owned();
            line.replace_range(link, &text);
        }
    }
    line
}

/// `removeMemoryIndexLine`: the entries of the file dropped. Of any other
/// line only the link goes, where the TS drops every line that mentions the
/// file, with its notes and links to other memories (GF1022).
fn remove_memory_index_line(dir: &str, filename: &str) -> Result<(), FsError> {
    let index_path = node_path::join(&[dir, "MEMORY.md"]);
    let Some((existing, encoding)) = read_memory_index_for_edit(&index_path)? else {
        return Ok(());
    };
    let kept: Vec<String> = existing
        .split('\n')
        .filter(|l| entry_text(l, filename).is_none())
        .map(|l| without_links(l, filename))
        .collect();
    let kept = kept.join("\n");
    if kept == existing {
        return Ok(());
    }
    write_encoded(&index_path, &kept, encoding, dir)
}

/// `text.replace(/^---\n[\s\S]*?\n---\n?/, "")`: a leading `--- … ---`
/// block (and the newline after it) removed.
fn strip_front_matter(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| {
            let close = rest.find("\n---")?;
            let after = &rest[close + 4..];
            Some(after.strip_prefix('\n').unwrap_or(after))
        })
        .unwrap_or(text)
}

/// `measureMemoryIndexLoadedBytes(text)`: the UTF-8 length once a leading
/// `--- … ---` block and every terminated `<!-- … -->` are gone.
pub fn measure_memory_index_loaded_bytes(text: &str) -> usize {
    strip_html_comments(strip_front_matter(text)).len()
}

/// `countMemoryIndexLines(text)`: lines in loaded `MEMORY.md` text; a
/// trailing newline doesn't start a line (as `wc -l` counts).
pub fn count_memory_index_lines(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let parts = text.split('\n').count();
    if text.ends_with('\n') {
        parts - 1
    } else {
        parts
    }
}

/// `MemoryIndexLoadStatus` (CC 2.1.354): how much of a project's
/// `MEMORY.md` the engine loads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryIndexLoadStatus {
    /// `join(autoMemoryDir(projectCwd), "MEMORY.md")`.
    pub path: String,
    /// Lines of loaded content (front matter and HTML comments excluded).
    pub lines: usize,
    /// UTF-8 bytes of loaded content (same exclusions).
    pub bytes: usize,
    pub over_lines: bool,
    pub over_bytes: bool,
}

/// `memoryIndexLoadStatus(projectCwd)`: `MEMORY.md`'s loaded line and byte
/// counts against [`MEMORY_INDEX_MAX_LINES`] /
/// [`MEMORY_INDEX_READ_LIMIT_BYTES`], read with its sniffed encoding (a
/// UTF-16 index is counted by its text); `None` without a `MEMORY.md`.
pub fn memory_index_load_status(
    home: &str,
    cwd: &str,
) -> Result<Option<MemoryIndexLoadStatus>, FsError> {
    let path = node_path::join(&[&auto_memory_dir(home, cwd), "MEMORY.md"]);
    // Claude doesn't load the one that the TS left in its own folder.
    if memory_path(home, cwd, "MEMORY.md") != path {
        return Ok(None);
    }
    let Some(read) = read_memory_file_with_stat(home, cwd, "MEMORY.md")? else {
        return Ok(None);
    };
    // `.replace(/^\uFEFF/, "")`, then the front matter.
    let text = read
        .content
        .strip_prefix('\u{feff}')
        .unwrap_or(&read.content);
    let loaded = strip_html_comments(strip_front_matter(text));
    let lines = count_memory_index_lines(&loaded);
    let bytes = loaded.len();
    Ok(Some(MemoryIndexLoadStatus {
        path,
        lines,
        bytes,
        over_lines: lines > MEMORY_INDEX_MAX_LINES,
        over_bytes: bytes > MEMORY_INDEX_READ_LIMIT_BYTES,
    }))
}

/// `memoryIndexLimitReason(status)`: the /status and start-up wording for an
/// over-limit `MEMORY.md`, one sentence part per limit it's over; `None`
/// within both.
pub fn memory_index_limit_reason(status: Option<&MemoryIndexLoadStatus>) -> Option<String> {
    let status = status.filter(|s| s.over_lines || s.over_bytes)?;
    let mut parts: Vec<String> = Vec::new();
    if status.over_lines {
        parts.push(format!(
            "MEMORY.md is {} lines \u{2014} only the first {MEMORY_INDEX_MAX_LINES} load",
            status.lines
        ));
    }
    if status.over_bytes {
        // The size rounds up, so 25,001 bytes reads "25.1KB", never "25KB":
        // `${Math.ceil(n / 100) / 10}KB`.
        let kb_up = (status.bytes.div_ceil(100)) as f64 / 10.0;
        let limit_kb = MEMORY_INDEX_READ_LIMIT_BYTES as f64 / 1000.0;
        parts.push(format!(
            "MEMORY.md is {}KB \u{2014} only the first {}KB load",
            js::number_to_string(kb_up),
            js::number_to_string(limit_kb)
        ));
    }
    Some(format!(
        "{}. Move detail into topic files and keep MEMORY.md a short index.",
        parts.join("; ")
    ))
}

/// `stripHtmlComments`: each `<!--` up to the first `-->` after it removed;
/// an unterminated one (and all after it) kept.
fn strip_html_comments(text: &str) -> String {
    let mut result = String::new();
    let mut cursor = 0;
    loop {
        let Some(start) = text[cursor..].find("<!--").map(|i| cursor + i) else {
            result.push_str(&text[cursor..]);
            return result;
        };
        let Some(end) = text[start + 4..].find("-->").map(|i| start + 4 + i) else {
            result.push_str(&text[cursor..]);
            return result;
        };
        result.push_str(&text[cursor..start]);
        cursor = end + 3;
    }
}

/// Where the comment starts that `text` never closes.
fn unclosed_comment(text: &str) -> Option<usize> {
    let mut cursor = 0;
    loop {
        let start = cursor + text[cursor..].find("<!--")?;
        match text[start + 4..].find("-->") {
            Some(end) => cursor = start + 4 + end + 3,
            None => return Some(start),
        }
    }
}

/// `appendMemoryIndex(projectCwd, filename, name, description)`: nothing
/// when a line already names `(<filename>)`; a 413 when the index would
/// pass the read limit; a 409 when `MEMORY.md` is in an unsupported encoding.
pub fn append_memory_index(
    home: &str,
    cwd: &str,
    filename: &str,
    name: &str,
    description: &str,
) -> Outcome<()> {
    let dir = auto_memory_dir(home, cwd);
    let index_path = node_path::join(&[&dir, "MEMORY.md"]);
    let (existing, encoding) = match read_encoded(&index_path) {
        Ok(Ok(pair)) => pair,
        Ok(Err(reason)) => return Ok(Err(Refusal::new(409, reason))),
        Err(e) if e.is_not_found() => (String::new(), Editable::Utf8),
        Err(e) => return Err(e.into()),
    };
    if existing.contains(&format!("({filename})")) {
        return Ok(Ok(()));
    }
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let line = format!("- [{name}]({filename}) \u{2014} {description}{eol}");
    // Not inside a comment that isn't closed (GF1022): before its line.
    let (head, tail) = existing.split_at(match unclosed_comment(&existing) {
        Some(at) => existing[..at].rfind('\n').map_or(0, |nl| nl + 1),
        None => existing.len(),
    });
    let sep = if !head.is_empty() && !head.ends_with('\n') {
        eol
    } else {
        ""
    };
    let next = format!("{head}{sep}{line}{tail}");
    if measure_memory_index_loaded_bytes(&next) > MEMORY_INDEX_READ_LIMIT_BYTES {
        return Ok(Err(Refusal::new(
            413,
            format!(
                "MEMORY.md index would exceed its {MEMORY_INDEX_READ_LIMIT_BYTES}-byte read limit \u{2014} trim older entries before adding more"
            ),
        )));
    }
    write_encoded(&index_path, &next, encoding, &dir)?;
    Ok(Ok(()))
}

// ───────────────────────────── memory-update ─────────────────────────────

/// `MemoryUpdate["op"]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryOp {
    Created,
    Updated,
    Deleted,
}

impl MemoryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryOp::Created => "created",
            MemoryOp::Updated => "updated",
            MemoryOp::Deleted => "deleted",
        }
    }

    pub fn parse(s: &str) -> Option<MemoryOp> {
        match s {
            "created" => Some(MemoryOp::Created),
            "updated" => Some(MemoryOp::Updated),
            "deleted" => Some(MemoryOp::Deleted),
            _ => None,
        }
    }
}

/// session.ts `MemoryUpdate`: one write to the memory directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryUpdate {
    pub op: MemoryOp,
    pub path: String,
}

/// session.ts `memoryUpdateReminderBody(updates, inContextPaths)`: `None`
/// when no update has a path.
pub fn memory_update_reminder_body(
    updates: &[MemoryUpdate],
    in_context: &[&str],
) -> Option<String> {
    let valid: Vec<&MemoryUpdate> = updates.iter().filter(|u| !u.path.is_empty()).collect();
    if valid.is_empty() {
        return None;
    }
    let summary: Vec<String> = valid
        .iter()
        .map(|u| {
            let base = u.path.rsplit('/').next().unwrap_or(&u.path);
            format!("{} {base}", u.op.as_str())
        })
        .collect();
    let paths: Vec<&str> = valid.iter().map(|u| u.path.as_str()).collect();
    let mut lines = vec![
        format!(
            "The user updated your memory directory: {}.",
            summary.join(", ")
        ),
        format!("Files changed: {}.", paths.join(", ")),
    ];
    let stale: Vec<&str> = in_context
        .iter()
        .copied()
        .filter(|p| !p.is_empty())
        .collect();
    if !stale.is_empty() {
        lines.push(format!(
            "Your loaded copy of {} is now stale relative to disk \u{2014} Read it again if you need current contents.",
            stale.join(", ")
        ));
    }
    Some(lines.join("\n"))
}

/// The body `Session.notifyMemoryUpdate(updates)` queues for a session that
/// has Read `read_paths` (in order): the changed paths it has in context
/// are the stale ones. `None` (nothing queued) for no updates.
pub fn memory_update_reminder<'a>(
    updates: &[MemoryUpdate],
    read_paths: impl IntoIterator<Item = &'a String>,
) -> Option<String> {
    let in_context: Vec<&str> = read_paths
        .into_iter()
        .map(String::as_str)
        .filter(|p| updates.iter().any(|u| u.path == *p))
        .collect();
    memory_update_reminder_body(updates, &in_context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_regex() {
        for ok in ["a.md", "..md", "-rf.md", "A_1.b-c.md", "MEMORY.md"] {
            assert!(is_valid_memory_filename(ok), "{ok}");
        }
        for bad in [
            "",
            ".md",
            "md",
            "a.MD",
            "a/b.md",
            "../a.md",
            "a b.md",
            "a.md\n",
            "\u{e9}.md",
            "a\0.md",
        ] {
            assert!(!is_valid_memory_filename(bad), "{bad:?}");
        }
    }

    #[test]
    fn non_string_scalars_coerce_as_v8() {
        let t = |v: Value| yaml_scalar_value(&v);
        assert_eq!(t(serde_json::json!([":", 2])), Ok(r#"[":",2]"#.into()));
        assert_eq!(
            t(serde_json::json!(3)),
            Err(Thrown::Type("value.trim is not a function".into()))
        );
        assert_eq!(
            t(serde_json::json!({"toString": 1})),
            Err(Thrown::Type(
                "Cannot convert object to primitive value".into()
            ))
        );
        assert_eq!(
            string_of(&serde_json::json!([1, null, [2, [3]]])),
            Ok("1,,2,3".into())
        );
    }

    /// GF364: what Claude Code wrote stays; the TS's save keeps four keys.
    #[test]
    fn a_patch_changes_only_its_own_keys() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_string_lossy().into_owned();
        let folder = auto_memory_dir(&home, "/p");
        std::fs::create_dir_all(&folder).unwrap();
        let file = format!("{folder}/m.md");
        let raw = "---\nname: 'it''s fine'\ndescription: >-\n  a folded\n\n  text\ntags:\n- one\n- two\nmetadata:\n  node_type: memory\n  type: project\n  originSessionId: abc\npaths:\n  - src/**\n---\n\nold\n";
        std::fs::write(&file, raw).unwrap();
        assert_eq!(parse_memory_frontmatter(raw).unwrap().type_, "project");
        let patch = |p: PatchMemoryInput| {
            let p = PatchMemoryInput {
                filename: "m.md".into(),
                ..p
            };
            patch_memory_file(&home, "/p", &p, 0).unwrap().unwrap();
            std::fs::read_to_string(&file).unwrap()
        };
        let now = "\nmodified: 1970-01-01T00:00:00.000Z\n---\n\n";
        let got = patch(PatchMemoryInput {
            body: Some("new\n".into()),
            ..Default::default()
        });
        let want = raw.replace("\n---\n\nold", &format!("{now}new"));
        assert_eq!(got, want);
        // A changed key is changed where it is, with all of its old value.
        let got = patch(PatchMemoryInput {
            description: Some("short".into()),
            type_: Some("user".into()),
            ..Default::default()
        });
        let want = want
            .replace(">-\n  a folded\n\n  text", "short")
            .replace("  type: project", "  type: user");
        assert_eq!(got, want);
    }

    #[test]
    fn a_key_the_memory_lacks_is_added() {
        let edited = edit_memory("---\nname: a\n---\nb", Some("d"), Some("user"), "M", None);
        assert_eq!(
            edited,
            "---\nname: a\ndescription: d\ntype: user\nmodified: M\n---\nb"
        );
        let edited = edit_memory(
            "---\nname: a\nmodified: L\n---\nb",
            Some("d"),
            None,
            "M",
            Some("\nc"),
        );
        assert_eq!(
            edited,
            "---\nname: a\ndescription: d\nmodified: M\n---\n\n\nc"
        );
    }

    #[test]
    fn read_with_stat_and_expected_modified_ms_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let home = format!("{root}/home");
        let cwd = format!("{root}/project");

        write_memory_file(
            &home,
            &cwd,
            &WriteMemoryInput {
                filename: "note.md".into(),
                type_: "user".into(),
                name: "Note".into(),
                description: "desc".into(),
                body: "hello".into(),
            },
            1_000,
        )
        .unwrap()
        .unwrap();

        let stat_read = read_memory_file_with_stat(&home, &cwd, "note.md")
            .unwrap()
            .unwrap();
        assert!(stat_read.content.contains("hello"));

        // Stale mtime is refused with 409 + code: "stale" and leaves file untouched.
        let refused = patch_memory_file(
            &home,
            &cwd,
            &PatchMemoryInput {
                filename: "note.md".into(),
                body: Some(Value::String("clobber".into())),
                expected_modified_ms: Some(stat_read.modified_ms - 1000.0),
                ..Default::default()
            },
            2_000,
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(refused.status, 409);
        assert_eq!(refused.code, Some("stale"));
        assert_eq!(refused.error, STALE_MEMORY_ERROR);
        assert!(
            read_memory_file(&home, &cwd, "note.md")
                .unwrap()
                .unwrap()
                .contains("hello")
        );

        // Matching mtime succeeds.
        let patched = patch_memory_file(
            &home,
            &cwd,
            &PatchMemoryInput {
                filename: "note.md".into(),
                body: Some(Value::String("updated".into())),
                expected_modified_ms: Some(stat_read.modified_ms),
                ..Default::default()
            },
            3_000,
        )
        .unwrap()
        .unwrap();
        assert_eq!(patched.parsed["body"], Value::String("updated".into()));
    }

    #[test]
    fn non_utf8_memory_index_and_files_refuse_with_409_and_preserve_editable_encodings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let home = format!("{root}/home");
        let cwd = format!("{root}/project");
        let mem_dir = auto_memory_dir(&home, &cwd);
        std::fs::create_dir_all(&mem_dir).unwrap();

        // Unsupported MEMORY.md blocks write_memory_file before writing the file.
        let index_path = format!("{mem_dir}/MEMORY.md");
        let legacy_index = b"- [Old](old.md) \xe9\n".to_vec();
        std::fs::write(&index_path, &legacy_index).unwrap();

        let refused = write_memory_file(
            &home,
            &cwd,
            &WriteMemoryInput {
                filename: "new.md".into(),
                type_: "user".into(),
                name: "New".into(),
                description: "desc".into(),
                body: "body".into(),
            },
            1_000,
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(refused.status, 409);
        assert!(!std::path::Path::new(&format!("{mem_dir}/new.md")).exists());

        // Unsupported memory file refuses patch with 409 and leaves bytes untouched.
        let legacy_mem = b"---\nname: Leg\ndescription: d\ntype: user\n---\n\ncaf\xe9".to_vec();
        let legacy_path = format!("{mem_dir}/leg.md");
        std::fs::write(&legacy_path, &legacy_mem).unwrap();
        let refused = patch_memory_file(
            &home,
            &cwd,
            &PatchMemoryInput {
                filename: "leg.md".into(),
                body: Some(Value::String("changed".into())),
                ..Default::default()
            },
            2_000,
        )
        .unwrap()
        .unwrap_err();
        assert_eq!(refused.status, 409);
        assert_eq!(std::fs::read(&legacy_path).unwrap(), legacy_mem);

        // Delete refuses when MEMORY.md is unsupported, leaving the file intact.
        let refused = delete_memory_file(&home, &cwd, "leg.md")
            .unwrap()
            .unwrap_err();
        assert_eq!(refused.status, 409);
        assert!(std::path::Path::new(&legacy_path).exists());

        // UTF-8 BOM on MEMORY.md and memory file is preserved on write/patch.
        std::fs::write(&index_path, [0xef, 0xbb, 0xbf]).unwrap();
        write_memory_file(
            &home,
            &cwd,
            &WriteMemoryInput {
                filename: "bom.md".into(),
                type_: "user".into(),
                name: "Bom".into(),
                description: "first".into(),
                body: "hello".into(),
            },
            3_000,
        )
        .unwrap()
        .unwrap();
        assert!(
            std::fs::read(&index_path)
                .unwrap()
                .starts_with(&[0xef, 0xbb, 0xbf])
        );
    }

    /// GF1022: what `MEMORY.md` says besides the file's own entry stays.
    #[test]
    fn the_index_keeps_what_was_written_by_hand() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = format!("{}/home", root.display());
        let cwd = format!("{}/project", root.display());
        let index = format!("{}/MEMORY.md", auto_memory_dir(&home, &cwd));
        let add = |name: &str| {
            let input = WriteMemoryInput {
                filename: format!("{name}.md"),
                type_: "user".into(),
                name: name.into(),
                description: format!("about {name}"),
                body: "b".into(),
            };
            write_memory_file(&home, &cwd, &input, 1_000)
                .unwrap()
                .unwrap();
        };
        let describe = |name: &str, text: &str| {
            let input = PatchMemoryInput {
                filename: format!("{name}.md"),
                description: Some(Value::String(text.into())),
                ..Default::default()
            };
            patch_memory_file(&home, &cwd, &input, 2_000)
                .unwrap()
                .unwrap();
        };
        let delete = |name: &str| {
            delete_memory_file(&home, &cwd, &format!("{name}.md"))
                .unwrap()
                .unwrap();
        };
        let put = |text: &str| std::fs::write(&index, text).unwrap();
        let is = |text: &str| assert_eq!(std::fs::read_to_string(&index).unwrap(), text);

        add("x");
        add("y");
        is("- [x](x.md) \u{2014} about x\n- [y](y.md) \u{2014} about y\n");
        put(
            "- Builds: [x](x.md), [y](y.md) - read both before a release\n\
             see [x](x.md) first\r\n- [x](x.md) \u{2014} about x (old)\r\n- [y](y.md)\r\n",
        );
        describe("x", "new");
        is(
            "- Builds: [x](x.md), [y](y.md) - read both before a release\n\
            see [x](x.md) first\r\n- [x](x.md) \u{2014} new (old)\r\n- [y](y.md)\r\n",
        );
        describe("y", "all");
        delete("x");
        is("- Builds: [y](y.md) - read both before a release\n\
            see x first\r\n- [y](y.md) \u{2014} all\r\n");
        put("- [y](y.md) \u{2014} my own words\n<!-- open\n");
        describe("y", "other");
        add("z");
        is("- [y](y.md) \u{2014} my own words\n- [z](z.md) \u{2014} about z\n<!-- open\n");
        put("- a: [z](z.md), [y](y.md)");
        delete("y");
        is("- a: [z](z.md)");
    }
}
