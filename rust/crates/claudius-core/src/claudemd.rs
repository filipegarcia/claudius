//! CLAUDE.md files: `lib/server/claudemd.ts`. Four scopes: user
//! (`homedir()/.claude/CLAUDE.md`), project (`<cwd>/CLAUDE.md`, falling
//! back to `<cwd>/AGENTS.md` when only that exists, as Claude Code 2.1.277
//! reads it), project-claude (`<cwd>/.claude/CLAUDE.md`) and local
//! (`<cwd>/CLAUDE.local.md`). Every function takes `home` (`homedir()`).
//!
//! [`resolve_content`] expands `@path` import lines the way the TS does:
//! a path relative to the importing file's folder, or an absolute one,
//! anywhere on disk (the import graph is the user's own files, which Claude
//! Code reads the same way), five hops at most, each file once per tree.
//! Those reads are the one place here without a containment check.
//!
//! Each scope read says whether a save is expected to succeed (`writable`,
//! CC 2.1.326, main's `1267537b`): `access(W_OK)` on the file, or for a
//! missing one on the nearest folder that exists, walking up from its own
//! (`mkdir -p` creates the rest). The walk only probes; it may climb above
//! the scope's folder. A failed write names the file and errno
//! ([`format_claude_md_write_error`], `lib/shared/claudemd-writable.ts`).

use std::collections::HashSet;
use std::path::Path;

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::js_string;
use crate::node_fs::{self, NodeError};
use crate::node_path;
use crate::safe_path;
use crate::skills::Thrown;

/// `MAX_IMPORT_HOPS`.
pub const MAX_IMPORT_HOPS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaudeMdScope {
    User,
    Project,
    ProjectClaude,
    Local,
}

impl ClaudeMdScope {
    /// The four scopes, in `readAllScopes` / `resolveHierarchy` order.
    pub const ALL: [ClaudeMdScope; 4] = [
        ClaudeMdScope::User,
        ClaudeMdScope::Project,
        ClaudeMdScope::ProjectClaude,
        ClaudeMdScope::Local,
    ];

    /// `SCOPES.includes(s)`.
    pub fn parse(s: &str) -> Option<ClaudeMdScope> {
        ClaudeMdScope::ALL.into_iter().find(|c| c.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ClaudeMdScope::User => "user",
            ClaudeMdScope::Project => "project",
            ClaudeMdScope::ProjectClaude => "project-claude",
            ClaudeMdScope::Local => "local",
        }
    }
}

/// The folder a scope's file lives under, and the file relative to it.
fn parts(home: &str, scope: ClaudeMdScope, project_cwd: &str) -> (String, &'static str) {
    match scope {
        ClaudeMdScope::User => (node_path::join(&[home, ".claude"]), "CLAUDE.md"),
        ClaudeMdScope::Project => (project_cwd.to_owned(), "CLAUDE.md"),
        ClaudeMdScope::ProjectClaude => (project_cwd.to_owned(), ".claude/CLAUDE.md"),
        ClaudeMdScope::Local => (project_cwd.to_owned(), "CLAUDE.local.md"),
    }
}

/// `pathFor(scope, projectCwd)`, through `assertWithin`.
pub fn path_for(home: &str, scope: ClaudeMdScope, project_cwd: &str) -> Result<String, Thrown> {
    let (base, child) = parts(home, scope, project_cwd);
    safe_path::assert_within(&base, child).map_err(Thrown::path_injection)
}

/// `agentsPathFor(projectCwd)`.
fn agents_path_for(project_cwd: &str) -> Result<String, Thrown> {
    safe_path::assert_within(project_cwd, "AGENTS.md").map_err(Thrown::path_injection)
}

/// The resolved folder a scope's fs calls are checked against.
fn base_of(home: &str, scope: ClaudeMdScope, project_cwd: &str) -> String {
    node_path::resolve(&[&parts(home, scope, project_cwd).0])
}

fn inside(base: &str, target: &str) -> bool {
    target.starts_with(&format!("{base}/"))
}

/// A `ScopeFile`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeFile {
    pub scope: ClaudeMdScope,
    pub path: String,
    pub exists: bool,
    pub content: String,
    /// Whether a save is expected to succeed ([`is_writable`]).
    pub writable: bool,
    /// The project scope's file is AGENTS.md (the key is absent otherwise).
    pub using_agents_fallback: bool,
}

impl ScopeFile {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("scope".into(), json!(self.scope.as_str()));
        m.insert("path".into(), json!(self.path));
        m.insert("exists".into(), json!(self.exists));
        m.insert("content".into(), json!(self.content));
        m.insert("writable".into(), json!(self.writable));
        if self.using_agents_fallback {
            m.insert("usingAgentsFallback".into(), json!(true));
        }
        Value::Object(m)
    }
}

/// `readFile(path, "utf8")` of a path checked to be under `base`.
fn read_text(base: &str, path: &str) -> Result<Option<String>, Thrown> {
    let target = node_path::resolve(&[path]);
    if !inside(base, &target) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    match node_fs::sys::read_file(Path::new(&target)) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.code == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// `readScope(scope, projectCwd)`. A missing file is `exists: false` with
/// empty content; any other read error throws.
pub fn read_scope(
    home: &str,
    scope: ClaudeMdScope,
    project_cwd: &str,
) -> Result<ScopeFile, Thrown> {
    let path = path_for(home, scope, project_cwd)?;
    read_scope_at(home, scope, project_cwd, path)
}

fn read_scope_at(
    home: &str,
    scope: ClaudeMdScope,
    project_cwd: &str,
    path: String,
) -> Result<ScopeFile, Thrown> {
    let base = base_of(home, scope, project_cwd);
    let file = |path: String, content: Option<String>, fallback: bool| ScopeFile {
        scope,
        writable: is_writable(&path, content.is_some()),
        path,
        exists: content.is_some(),
        content: content.unwrap_or_default(),
        using_agents_fallback: fallback,
    };
    if let Some(content) = read_text(&base, &path)? {
        return Ok(file(path, Some(content), false));
    }
    if scope != ClaudeMdScope::Project {
        return Ok(file(path, None, false));
    }
    let agents_path = agents_path_for(project_cwd)?;
    match read_text(&base, &agents_path)? {
        Some(content) => Ok(file(agents_path, Some(content), true)),
        None => Ok(file(path, None, false)),
    }
}

/// `isWritable(path, exists)`: `access(W_OK)` on the file when it exists
/// (any error is `false`); else on its folder, and on up past each one
/// that is missing (ENOENT), until one answers: `true` when it can be
/// written, `false` for any other error, or at `/`. `path` is a scope path
/// already checked to be under its base; the probes above it only ask.
fn is_writable(path: &str, exists: bool) -> bool {
    let mut probe = if exists {
        path.to_owned()
    } else {
        node_path::dirname(path)
    };
    loop {
        match node_fs::access(&probe, node_fs::W_OK) {
            Ok(()) => return true,
            Err(e) if exists || e.code.as_deref() != Some("ENOENT") => return false,
            Err(_) => {}
        }
        let parent = node_path::dirname(&probe);
        if parent == probe {
            return false;
        }
        probe = parent;
    }
}

/// `fs.access(path)` (`F_OK`): whether it can be reached.
fn accessible(path: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(Path::new(path).as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        unsafe { libc::access(c.as_ptr(), libc::F_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        Path::new(path).exists()
    }
}

/// `resolveProjectWritePath(projectCwd)`: CLAUDE.md if it's there, else
/// AGENTS.md if that is, else CLAUDE.md.
fn resolve_project_write_path(project_cwd: &str) -> Result<String, Thrown> {
    let base = node_path::resolve(&[project_cwd]);
    let claude_path =
        safe_path::assert_within(project_cwd, "CLAUDE.md").map_err(Thrown::path_injection)?;
    if !inside(&base, &claude_path) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    if accessible(&claude_path) {
        return Ok(claude_path);
    }
    let agents_path = agents_path_for(project_cwd)?;
    if !inside(&base, &agents_path) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    if accessible(&agents_path) {
        return Ok(agents_path);
    }
    Ok(claude_path)
}

/// What `writeScope` rejects with: a refused path (`PathInjectionError`,
/// with no `code` or `path`) or an fs call's `SystemError` (`mkdir` names
/// the folder it failed on, `open` the file, a failed `write` nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    Refused(Thrown),
    Fs(NodeError),
}

impl From<Thrown> for WriteError {
    fn from(t: Thrown) -> WriteError {
        WriteError::Refused(t)
    }
}

impl From<NodeError> for WriteError {
    fn from(e: NodeError) -> WriteError {
        WriteError::Fs(e)
    }
}

impl From<WriteError> for Thrown {
    fn from(e: WriteError) -> Thrown {
        match e {
            WriteError::Refused(t) => t,
            WriteError::Fs(e) => e.into(),
        }
    }
}

impl WriteError {
    /// `formatClaudeMdWriteError(err)`: what `PUT /api/claudemd` answers.
    pub fn describe(&self) -> String {
        match self {
            WriteError::Refused(t) => format_claude_md_write_error(None, None, &t.message, None),
            WriteError::Fs(e) => {
                format_claude_md_write_error(Some(&e.code), e.path.as_deref(), &e.message, None)
            }
        }
    }
}

/// `writeScope(scope, projectCwd, content)`: the path written.
pub fn write_scope(
    home: &str,
    scope: ClaudeMdScope,
    project_cwd: &str,
    content: &str,
) -> Result<String, WriteError> {
    let path = match scope {
        ClaudeMdScope::Project => resolve_project_write_path(project_cwd)?,
        _ => path_for(home, scope, project_cwd)?,
    };
    let base = base_of(home, scope, project_cwd);
    if !inside(&base, &path) {
        return Err(Thrown::path_injection("path escapes base directory").into());
    }
    node_fs::sys::mkdir_recursive(Path::new(&node_path::dirname(&path)))?;
    node_fs::sys::write_file(Path::new(&path), content.as_bytes())?;
    Ok(path)
}

// ---- lib/shared/claudemd-writable.ts, errno-hint.ts ---------------------------

/// `MEMORY_READONLY_NOTICE`: the Memory page's warning over a file that
/// exists but isn't `writable`.
pub const MEMORY_READONLY_NOTICE: &str = "This file is read-only \u{2014} changes may not save.";

/// `MEMORY_READONLY_FOLDER_NOTICE`: the same warning when the file doesn't
/// exist yet and its folder can't be written.
pub const MEMORY_READONLY_FOLDER_NOTICE: &str =
    "This folder is read-only \u{2014} the file may not be created.";

/// `errnoHint(code)`: plain words for the errno codes a failed settings or
/// memory-file write reports, `None` for one it doesn't name.
pub fn errno_hint(code: &str) -> Option<&'static str> {
    Some(match code {
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EROFS" => "read-only file system",
        "ENOSPC" => "no space left on device",
        "EISDIR" => "is a directory",
        "ENOTDIR" => "not a directory",
        _ => return None,
    })
}

/// `formatClaudeMdWriteError(err, fallbackPath?)` over the error's `code`,
/// `path` and `message`: `Couldn't save <path>: <CODE> (<hint>)` (no hint
/// for a code [`errno_hint`] doesn't name), `Couldn't save <path>:
/// <message>` with no code, `Couldn't save file` with no path (an empty
/// one counts as none), and `unknown error` with no message either.
pub fn format_claude_md_write_error(
    code: Option<&str>,
    path: Option<&str>,
    message: &str,
    fallback_path: Option<&str>,
) -> String {
    let path = path.filter(|p| !p.is_empty()).or(fallback_path);
    let target = match path.filter(|p| !p.is_empty()) {
        Some(p) => format!("Couldn't save {p}"),
        None => "Couldn't save file".to_owned(),
    };
    if let Some(code) = code.filter(|c| !c.is_empty()) {
        return match errno_hint(code) {
            Some(hint) => format!("{target}: {code} ({hint})"),
            None => format!("{target}: {code}"),
        };
    }
    let message = if message.is_empty() {
        "unknown error"
    } else {
        message
    };
    format!("{target}: {message}")
}

/// `readAllScopes(projectCwd)`: the four scopes. Under `Promise.all` a
/// `pathFor` refusal (thrown before any read) wins over a read error.
pub fn read_all_scopes(home: &str, project_cwd: &str) -> Result<Vec<ScopeFile>, Thrown> {
    let paths = ClaudeMdScope::ALL
        .into_iter()
        .map(|s| path_for(home, s, project_cwd).map(|p| (s, p)))
        .collect::<Result<Vec<_>, _>>()?;
    paths
        .into_iter()
        .map(|(s, p)| read_scope_at(home, s, project_cwd, p))
        .collect()
}

/// A `ResolvedSegment` (`scope` is always `"import"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub source: String,
    pub content: String,
    pub depth: usize,
}

impl Segment {
    pub fn to_json(&self) -> Value {
        json!({
            "scope": "import",
            "source": self.source,
            "content": self.content,
            "depth": self.depth,
        })
    }
}

/// The path of an `@path` line: `/^@(\S+)\s*$/` on the trimmed line.
fn import_line(line: &str) -> Option<&str> {
    let path = js::trim(line).strip_prefix('@')?;
    (!path.is_empty() && !path.chars().any(js::is_whitespace)).then_some(path)
}

/// `resolveContent(content, baseDir, visited, depth)`: `content` cut into
/// `(inline)` runs and the files its `@path` lines import (recursively,
/// each source prefixed `@path → `), a file already inlined in this tree
/// marked `(cycle)`, an unreadable one `(missing)`, and past five hops a
/// single `(max import depth exceeded)` segment.
pub fn resolve_content(
    content: &str,
    base_dir: &str,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Vec<Segment> {
    if depth > MAX_IMPORT_HOPS {
        return vec![Segment {
            source: "(max import depth exceeded)".into(),
            content: String::new(),
            depth,
        }];
    }
    let mut segments = Vec::new();
    let mut buffer: Vec<&str> = Vec::new();
    let flush = |buffer: &mut Vec<&str>, segments: &mut Vec<Segment>| {
        if !buffer.is_empty() {
            segments.push(Segment {
                source: "(inline)".into(),
                content: buffer.join("\n"),
                depth,
            });
            buffer.clear();
        }
    };
    let marked = |import_path: &str, mark: &str| Segment {
        source: format!("{import_path} ({mark})"),
        content: String::new(),
        depth,
    };
    for line in content.split('\n') {
        let Some(import_path) = import_line(line) else {
            buffer.push(line);
            continue;
        };
        flush(&mut buffer, &mut segments);
        let abs = if node_path::is_absolute(import_path) {
            import_path.to_owned()
        } else {
            node_path::resolve(&[base_dir, import_path])
        };
        if visited.contains(&abs) {
            segments.push(marked(import_path, "cycle"));
            continue;
        }
        // Anywhere on disk, as in TS (see the module doc).
        let Ok(bytes) = node_fs::sys::read_file(Path::new(&abs)) else {
            segments.push(marked(import_path, "missing"));
            continue;
        };
        let inner = String::from_utf8_lossy(&bytes).into_owned();
        visited.insert(abs.clone());
        for s in resolve_content(&inner, &node_path::dirname(&abs), visited, depth + 1) {
            segments.push(Segment {
                source: format!("@{import_path} \u{2192} {}", s.source),
                ..s
            });
        }
    }
    flush(&mut buffer, &mut segments);
    segments
}

/// `resolveHierarchy(projectCwd)`: each scope's segments (none for a
/// missing file) and the total UTF-16 length of their content.
pub fn resolve_hierarchy(home: &str, project_cwd: &str) -> Result<Value, Thrown> {
    let mut scopes = Vec::new();
    let mut total_chars = 0usize;
    for scope in ClaudeMdScope::ALL {
        let file = read_scope(home, scope, project_cwd)?;
        let segments = if file.exists {
            let segments = resolve_content(
                &file.content,
                &node_path::dirname(&file.path),
                &mut HashSet::new(),
                0,
            );
            total_chars += segments
                .iter()
                .map(|s| js_string::len16(&s.content))
                .sum::<usize>();
            segments
        } else {
            Vec::new()
        };
        scopes.push(json!({
            "scope": scope.as_str(),
            "path": file.path,
            "exists": file.exists,
            "segments": segments.iter().map(Segment::to_json).collect::<Vec<_>>(),
        }));
    }
    Ok(json!({ "cwd": project_cwd, "scopes": scopes, "totalChars": total_chars }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// `formatClaudeMdWriteError` (claudemd-writable.ts:26) on each shape
    /// an error can have.
    #[test]
    fn write_errors_name_the_file_and_errno() {
        let f = format_claude_md_write_error;
        assert_eq!(
            f(Some("EACCES"), Some("/p/CLAUDE.md"), "EACCES: x", None),
            "Couldn't save /p/CLAUDE.md: EACCES (permission denied)"
        );
        assert_eq!(
            f(Some("EEXIST"), Some("/p/.claude"), "EEXIST: x", None),
            "Couldn't save /p/.claude: EEXIST"
        );
        assert_eq!(
            f(Some("ENOSPC"), None, "ENOSPC: x, write", Some("/fb")),
            "Couldn't save /fb: ENOSPC (no space left on device)"
        );
        assert_eq!(
            f(Some("ENOSPC"), Some(""), "x", Some("")),
            "Couldn't save file: ENOSPC (no space left on device)"
        );
        assert_eq!(
            f(Some(""), Some("/p"), "boom", None),
            "Couldn't save /p: boom"
        );
        assert_eq!(
            f(None, None, "null byte in path", None),
            "Couldn't save file: null byte in path"
        );
        assert_eq!(f(None, None, "", None), "Couldn't save file: unknown error");
        assert_eq!(
            f(Some("EROFS"), Some("/ro/CLAUDE.md"), "x", None),
            "Couldn't save /ro/CLAUDE.md: EROFS (read-only file system)"
        );
        assert_eq!(
            MEMORY_READONLY_NOTICE,
            "This file is read-only \u{2014} changes may not save."
        );
        assert_eq!(
            MEMORY_READONLY_FOLDER_NOTICE,
            "This folder is read-only \u{2014} the file may not be created."
        );
        for (code, hint) in [
            ("EACCES", "permission denied"),
            ("EPERM", "operation not permitted"),
            ("EROFS", "read-only file system"),
            ("ENOSPC", "no space left on device"),
            ("EISDIR", "is a directory"),
            ("ENOTDIR", "not a directory"),
        ] {
            assert_eq!(errno_hint(code), Some(hint));
        }
        for code in ["ENOENT", "EEXIST", "eacces", "toString", "__proto__", ""] {
            assert_eq!(errno_hint(code), None, "{code}");
        }
    }

    /// `WriteError::describe` reads the `SystemError`'s own `code` and
    /// `path` (`mkdir` names the folder), and a refusal's message.
    #[test]
    fn a_failed_write_scope_describes_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        let home = format!("{root}/home");
        std::fs::write(format!("{root}/.claude"), "a file\n").unwrap();
        let e = write_scope(&home, ClaudeMdScope::ProjectClaude, &root, "x").unwrap_err();
        assert_eq!(
            e.describe(),
            format!("Couldn't save {root}/.claude: EEXIST")
        );
        assert_eq!(
            Thrown::from(e).message,
            format!("EEXIST: file already exists, mkdir '{root}/.claude'")
        );
        let e = write_scope(&home, ClaudeMdScope::Local, &format!("{root}/a\0b"), "x").unwrap_err();
        assert_eq!(e.describe(), "Couldn't save file: null byte in path");
        assert_eq!(Thrown::from(e).name, "PathInjectionError");
    }

    /// `isWritable`: the file itself when it exists; else the nearest
    /// folder that does, past every missing one.
    #[test]
    fn writable_is_the_file_or_the_nearest_folder() {
        if unsafe { libc::geteuid() } == 0 {
            return; // root writes anything
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        let mode = |p: &str, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let file = format!("{root}/CLAUDE.md");
        std::fs::write(&file, "x").unwrap();
        assert!(is_writable(&file, true));
        mode(&file, 0o444);
        assert!(!is_writable(&file, true));
        // Exists, so the file alone answers, not its folder.
        assert!(!is_writable(&format!("{root}/missing"), true));
        let deep = format!("{root}/a/b/c/CLAUDE.md");
        assert!(is_writable(&deep, false));
        mode(&root, 0o555);
        assert!(!is_writable(&deep, false));
        assert!(!is_writable(&format!("{root}/CLAUDE.local.md"), false));
        mode(&root, 0o755);
        assert!(!is_writable("/usr/claudius-missing/x/CLAUDE.md", false));
    }
}
