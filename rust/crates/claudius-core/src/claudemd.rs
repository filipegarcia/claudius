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

use crate::auto_memory::Refusal;
use crate::claude_config_dir::{self, ConfigDirTilde};
use crate::errno_hint::errno_hint;
use crate::js_string;
use crate::node_fs::{self, NodeError};
use crate::node_path;
use crate::real_place;
use crate::safe_path;
use crate::save_guard;
use crate::skills::Thrown;
use crate::text_encoding::{self, Detected, Editable, Guess};
use crate::write_file_replacing::{self, SaveError};

/// `MAX_IMPORT_HOPS`.
pub const MAX_IMPORT_HOPS: usize = 5;

/// CC 2.1.352 — why the user CLAUDE.md is read-only under a `~` `CLAUDE_CONFIG_DIR`.
pub const TILDE_READ_ONLY_REASON: &str = "Read-only: CLAUDE_CONFIG_DIR starts with ~, so this isn't the file Claude Code loads. Set it to a full path and restart Claudius to edit it here.";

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
        ClaudeMdScope::User => (claude_config_dir::user_claude_dir(home), "CLAUDE.md"),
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

/// `relativeFromHome(p)`: abbreviates `p` with `~/` when it sits under `home`.
pub fn relative_from_home(home: &str, p: &str) -> String {
    let prefix = format!("{home}/");
    if p.starts_with(&prefix) {
        format!("~/{}", node_path::relative(home, p))
    } else {
        p.to_owned()
    }
}

/// `encodingReadOnlyReason(fileName, detected)` (CC 2.1.335).
pub fn encoding_read_only_reason(file_name: &str, guess: Guess) -> String {
    let what = match guess {
        Guess::Legacy => "isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK)".to_owned(),
        Guess::Binary => {
            "contains NUL bytes (binary, or UTF-16 Claudius couldn't identify)".to_owned()
        }
        other => format!("is saved as {}", other.label()),
    };
    format!("This {file_name} {what}. Claudius opens it read-only so saving can't corrupt it.")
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
    /// User scope only: `path` abbreviated with `~/` when under `home`.
    pub display_path: Option<String>,
    /// User scope only: stranded `~/.claude` instruction paths.
    pub stranded_defaults: Option<Vec<String>>,
    /// User scope only (with `stranded_defaults`): `~`-relative active config dir.
    pub config_dir_display: Option<String>,
    /// User scope only: `CLAUDE_CONFIG_DIR` tilde warning payload.
    pub config_dir_tilde: Option<ConfigDirTilde>,
    /// Sniffed encoding (`"utf-8"`, `"utf-8-bom"`, `"utf-16le"`, `"unsupported"`).
    pub encoding: &'static str,
    /// Human label for `encoding`.
    pub encoding_label: &'static str,
    /// False when the encoding can't be round-tripped or `CLAUDE_CONFIG_DIR` starts with `~`.
    pub editable: bool,
    /// Why `editable` is false, when `editable` is false.
    pub read_only_reason: Option<String>,
}

impl ScopeFile {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("scope".into(), json!(self.scope.as_str()));
        m.insert("path".into(), json!(self.path));
        m.insert("exists".into(), json!(self.exists));
        m.insert("content".into(), json!(self.content));
        m.insert("encoding".into(), json!(self.encoding));
        m.insert("encodingLabel".into(), json!(self.encoding_label));
        m.insert("editable".into(), json!(self.editable));
        if let Some(reason) = &self.read_only_reason {
            m.insert("readOnlyReason".into(), json!(reason));
        }
        m.insert("writable".into(), json!(self.writable));
        if self.using_agents_fallback {
            m.insert("usingAgentsFallback".into(), json!(true));
        }
        if let Some(display_path) = &self.display_path {
            m.insert("displayPath".into(), json!(display_path));
        }
        if let Some(stranded) = &self.stranded_defaults {
            m.insert("strandedDefaults".into(), json!(stranded));
        }
        if let Some(config_dir_display) = &self.config_dir_display {
            m.insert("configDirDisplay".into(), json!(config_dir_display));
        }
        if let Some(tilde) = &self.config_dir_tilde {
            m.insert("configDirTilde".into(), tilde.to_json());
        }
        Value::Object(m)
    }
}

/// `readFile(path)` of a path checked to be under `base`.
fn read_bytes(base: &str, path: &str) -> Result<Option<Vec<u8>>, Thrown> {
    let target = node_path::resolve(&[path]);
    if !inside(base, &target) {
        return Err(Thrown::path_injection("path escapes base directory"));
    }
    match node_fs::sys::read_file(Path::new(&target)) {
        Ok(bytes) => Ok(Some(bytes)),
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

fn scope_file_from_bytes(
    home: &str,
    scope: ClaudeMdScope,
    path: String,
    bytes: Option<Vec<u8>>,
    fallback: bool,
) -> ScopeFile {
    let exists = bytes.is_some();
    let writable = is_writable(&path, exists);
    let display_path = (scope == ClaudeMdScope::User).then(|| relative_from_home(home, &path));
    match bytes {
        None => ScopeFile {
            scope,
            path,
            exists: false,
            content: String::new(),
            writable,
            using_agents_fallback: fallback,
            display_path,
            stranded_defaults: None,
            config_dir_display: None,
            config_dir_tilde: None,
            encoding: Editable::Utf8.as_str(),
            encoding_label: Editable::Utf8.label(),
            editable: true,
            read_only_reason: None,
        },
        Some(bytes) => {
            let detected = text_encoding::detect(&bytes);
            let (content, editable, read_only_reason) = match detected {
                Detected::Editable(enc) => (
                    text_encoding::decode_text(&bytes, enc).unwrap_or_default(),
                    true,
                    None,
                ),
                Detected::Unsupported(guess) => (
                    text_encoding::decode_preview(&bytes, guess),
                    false,
                    Some(encoding_read_only_reason(
                        &node_path::basename(&path),
                        guess,
                    )),
                ),
            };
            ScopeFile {
                scope,
                path,
                exists: true,
                content,
                writable,
                using_agents_fallback: fallback,
                display_path,
                stranded_defaults: None,
                config_dir_display: None,
                config_dir_tilde: None,
                encoding: detected.encoding(),
                encoding_label: detected.label(),
                editable,
                read_only_reason,
            }
        }
    }
}

fn read_scope_at(
    home: &str,
    scope: ClaudeMdScope,
    project_cwd: &str,
    path: String,
) -> Result<ScopeFile, Thrown> {
    let base = base_of(home, scope, project_cwd);
    if let Some(bytes) = read_bytes(&base, &path)? {
        return Ok(scope_file_from_bytes(home, scope, path, Some(bytes), false));
    }
    if scope != ClaudeMdScope::Project {
        return Ok(scope_file_from_bytes(home, scope, path, None, false));
    }
    let agents_path = agents_path_for(project_cwd)?;
    match read_bytes(&base, &agents_path)? {
        Some(bytes) => Ok(scope_file_from_bytes(
            home,
            scope,
            agents_path,
            Some(bytes),
            true,
        )),
        None => Ok(scope_file_from_bytes(home, scope, path, None, false)),
    }
}

/// `withConfigDirNotice(scopes, stranded, tilde)`: attach `CLAUDE_CONFIG_DIR`
/// notice data to the user scope.
pub fn with_config_dir_notice(
    home: &str,
    scopes: Vec<ScopeFile>,
    stranded: &[String],
    tilde: Option<&ConfigDirTilde>,
) -> Vec<ScopeFile> {
    if let Some(t) = tilde {
        return scopes
            .into_iter()
            .map(|mut f| {
                if f.scope == ClaudeMdScope::User {
                    f.config_dir_tilde = Some(t.clone());
                    f.editable = false;
                    f.read_only_reason = Some(TILDE_READ_ONLY_REASON.to_owned());
                }
                f
            })
            .collect();
    }
    if stranded.is_empty() {
        return scopes;
    }
    let config_dir_display = relative_from_home(home, &claude_config_dir::user_claude_dir(home));
    scopes
        .into_iter()
        .map(|mut f| {
            if f.scope == ClaudeMdScope::User {
                f.stranded_defaults = Some(stranded.to_vec());
                f.config_dir_display = Some(config_dir_display.clone());
            }
            f
        })
        .collect()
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
/// with no `code` or `path`), an unsupported existing encoding
/// (`ClaudeMdEncodingError`, 409), or an fs call's `SystemError` (`mkdir`
/// names the folder it failed on, `open` the file, a failed `write` nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    Refused(Thrown),
    Fs(NodeError),
    UnsupportedEncoding {
        path: String,
        reason: String,
    },
    /// An error `writeFileReplacing` throws itself (CC 2.1.354): its path
    /// guards (no `code`), a short store (`ESHORTWRITE`) or Node's argument
    /// check on the temp path.
    Save(SaveError),
    /// The file changed since it was opened (GF368), or the project's folder
    /// is gone (GF896); not in the TS.
    NotSaved(Refusal),
}

impl From<SaveError> for WriteError {
    fn from(e: SaveError) -> WriteError {
        match e {
            SaveError::Fs(e) => WriteError::Fs(e),
            e => WriteError::Save(e),
        }
    }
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
            WriteError::UnsupportedEncoding { reason, .. } => Thrown {
                name: "ClaudeMdEncodingError",
                message: reason,
            },
            WriteError::NotSaved(r) => Thrown::error(r.error),
            WriteError::Save(e) => Thrown {
                name: e.name(),
                message: e.message().to_owned(),
            },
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
            WriteError::UnsupportedEncoding { reason, .. } => reason.clone(),
            WriteError::NotSaved(r) => r.error.clone(),
            WriteError::Save(e) => {
                format_claude_md_write_error(e.code(), e.path(), e.message(), None)
            }
        }
    }
}

/// What [`save_guard`] knows the Memory page's copy of a scope by: the
/// scope's own file, also while AGENTS.md stands in for it.
fn guard_key(home: &str, scope: ClaudeMdScope, project_cwd: &str) -> Result<String, Thrown> {
    Ok(format!("claudemd:{}", path_for(home, scope, project_cwd)?))
}

/// `writeScope(scope, projectCwd, content)`: the path written. Unlike the
/// TS it refuses a file that changed since it was opened (GF368;
/// `base_hash` is the request's `baseHash`) and a project folder that is gone
/// (GF896).
pub fn write_scope(
    home: &str,
    scope: ClaudeMdScope,
    project_cwd: &str,
    content: &str,
    base_hash: Option<&str>,
) -> Result<String, WriteError> {
    if scope != ClaudeMdScope::User
        && let Some(gone) = save_guard::folder_gone(project_cwd)
    {
        return Err(WriteError::NotSaved(Refusal::new(500, gone)));
    }
    let path = match scope {
        ClaudeMdScope::Project => resolve_project_write_path(project_cwd)?,
        _ => path_for(home, scope, project_cwd)?,
    };
    let base = base_of(home, scope, project_cwd);
    if !inside(&base, &path) {
        return Err(Thrown::path_injection("path escapes base directory").into());
    }
    if scope != ClaudeMdScope::User
        && let Some(why) =
            real_place::outside_project(project_cwd, &path, real_place::Change::Content)
    {
        return Err(WriteError::NotSaved(Refusal::new(400, why)));
    }
    let mut current = None;
    let encoding = match node_fs::sys::read_file(Path::new(&path)) {
        Ok(existing) => match text_encoding::detect(&existing) {
            Detected::Editable(enc) => {
                current = text_encoding::decode_text(&existing, enc).ok();
                enc
            }
            Detected::Unsupported(guess) => {
                let reason = encoding_read_only_reason(&node_path::basename(&path), guess);
                return Err(WriteError::UnsupportedEncoding { path, reason });
            }
        },
        Err(e) if e.code == "ENOENT" => Editable::Utf8,
        Err(e) => return Err(e.into()),
    };
    let key = guard_key(home, scope, project_cwd)?;
    save_guard::check(&key, current.as_deref(), content, base_hash)
        .map_err(WriteError::NotSaved)?;
    node_fs::sys::mkdir_recursive(Path::new(&node_path::dirname(&path)))?;
    let units: Vec<u16> = content.encode_utf16().collect();
    let encoded = text_encoding::encode_text(&units, encoding);
    // Temp file + rename (CC 2.1.354): a write the disk can't complete
    // fails the save and keeps the old file.
    write_file_replacing::write(&path, &encoded, &node_path::dirname(&path))?;
    save_guard::saved(&key, content, encoding);
    Ok(path)
}

// ---- lib/shared/claudemd-writable.ts ------------------------------------------

/// `MEMORY_READONLY_NOTICE`: the Memory page's warning over a file that
/// exists but isn't `writable`.
pub const MEMORY_READONLY_NOTICE: &str = "This file is read-only \u{2014} changes may not save.";

/// `MEMORY_READONLY_FOLDER_NOTICE`: the same warning when the file doesn't
/// exist yet and its folder can't be written.
pub const MEMORY_READONLY_FOLDER_NOTICE: &str =
    "This folder is read-only \u{2014} the file may not be created.";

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

/// A scope that is there and can't be read: shown read-only, saying why, so
/// that its empty editor can't be saved over it and the other scopes still
/// open (GF367). The TS fails the whole answer.
fn unreadable_scope(home: &str, scope: ClaudeMdScope, path: String, e: &Thrown) -> ScopeFile {
    let name = node_path::basename(&path);
    // Whichever file can't be read: CLAUDE.md, or AGENTS.md in its place.
    let code = e.message.split(':').next().unwrap_or_default();
    let why = match errno_hint(code) {
        Some(hint) => format!("{code}, {hint}"),
        None => e.message.clone(),
    };
    let mut file = scope_file_from_bytes(home, scope, path, Some(Vec::new()), false);
    file.editable = false;
    file.read_only_reason = Some(format!(
        "This {name} can't be read ({why}). Claudius opens it read-only so saving can't replace it."
    ));
    file
}

/// The Memory page was answered with these files (see [`save_guard`]).
pub fn opened(home: &str, project_cwd: &str, files: &[ScopeFile]) {
    for f in files.iter().filter(|f| f.editable) {
        if let Ok(key) = guard_key(home, f.scope, project_cwd) {
            save_guard::opened(&key, f.exists.then_some(f.content.as_str()));
        }
    }
}

/// `readAllScopes(projectCwd)`: the four scopes. A `pathFor` refusal throws;
/// a file that can't be read is an [`unreadable_scope`].
pub fn read_all_scopes(home: &str, project_cwd: &str) -> Result<Vec<ScopeFile>, Thrown> {
    let paths = ClaudeMdScope::ALL
        .into_iter()
        .map(|s| path_for(home, s, project_cwd).map(|p| (s, p)))
        .collect::<Result<Vec<_>, _>>()?;
    paths
        .into_iter()
        .map(|(s, p)| {
            read_scope_at(home, s, project_cwd, p.clone())
                .or_else(|e| Ok(unreadable_scope(home, s, p, &e)))
        })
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

/// `importPathFromLine(line)`: the path of an `@path` line (`/^\s*@(\S+)\s*$/`),
/// stripping trailing `.` or `,` immediately after `.md` (CC 2.1.339).
pub fn import_path_from_line(line: &str) -> Option<&str> {
    let path = js::trim(line).strip_prefix('@')?;
    if path.is_empty() || path.chars().any(js::is_whitespace) {
        return None;
    }
    let trimmed = path.trim_end_matches(['.', ',']);
    // Compared as bytes: three back from the end can be inside a character.
    let ext = trimmed.as_bytes().last_chunk::<3>();
    if trimmed.len() < path.len() && ext.is_some_and(|e| e.eq_ignore_ascii_case(b".md")) {
        Some(trimmed)
    } else {
        Some(path)
    }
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
        let Some(import_path) = import_path_from_line(line) else {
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
    }

    /// `WriteError::describe` reads the `SystemError`'s own `code` and
    /// `path` (`open` names the file when `.claude` is a regular file and
    /// `readFile` runs before `mkdir`), and a refusal's message.
    #[test]
    fn a_failed_write_scope_describes_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        let home = format!("{root}/home");
        std::fs::write(format!("{root}/.claude"), "a file\n").unwrap();
        let e = write_scope(&home, ClaudeMdScope::ProjectClaude, &root, "x", None).unwrap_err();
        assert_eq!(
            e.describe(),
            format!("Couldn't save {root}/.claude/CLAUDE.md: ENOTDIR (not a directory)")
        );
        assert_eq!(
            Thrown::from(e).message,
            format!("ENOTDIR: not a directory, open '{root}/.claude/CLAUDE.md'")
        );
        let e = write_scope(
            &home,
            ClaudeMdScope::Local,
            &format!("{root}/a\0b"),
            "x",
            None,
        )
        .unwrap_err();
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

    #[test]
    fn import_path_strips_trailing_punctuation_after_md_only() {
        assert_eq!(import_path_from_line("@notes.md"), Some("notes.md"));
        assert_eq!(import_path_from_line("@notes.md."), Some("notes.md"));
        assert_eq!(import_path_from_line("@notes.md,"), Some("notes.md"));
        assert_eq!(
            import_path_from_line("  @sub/GUIDE.MD., "),
            Some("sub/GUIDE.MD")
        );
        assert_eq!(import_path_from_line("@notes.txt."), Some("notes.txt."));
        // GF120: a multi-byte character near the end is kept whole.
        for path in ["Mu\u{f1}oz,", "\u{e9}ab.", "team\u{1f389}.", "\u{f1},"] {
            assert_eq!(import_path_from_line(&format!("@{path}")), Some(path));
        }
        let segments = resolve_content("@Mu\u{f1}oz,", "/nonexistent", &mut HashSet::new(), 0);
        assert_eq!(segments[0].source, "Mu\u{f1}oz, (missing)");
        assert_eq!(import_path_from_line("@notes.md extra"), None);
        assert_eq!(import_path_from_line("@"), None);
        assert_eq!(import_path_from_line("plain text"), None);
    }

    #[test]
    fn resolve_content_loads_md_imports_with_trailing_period_or_comma() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        std::fs::write(format!("{root}/a.md"), "alpha").unwrap();
        std::fs::write(format!("{root}/b.md"), "beta").unwrap();
        let segs = resolve_content("@a.md.\n@b.md,", &root, &mut HashSet::new(), 0);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].source, "@a.md \u{2192} (inline)");
        assert_eq!(segs[0].content, "alpha");
        assert_eq!(segs[1].source, "@b.md \u{2192} (inline)");
        assert_eq!(segs[1].content, "beta");
    }

    #[test]
    fn encoding_round_trip_and_unsupported_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        let home = format!("{root}/home");

        // UTF-8 BOM preserved on write
        let project_md = format!("{root}/CLAUDE.md");
        std::fs::write(&project_md, [0xef, 0xbb, 0xbf, b'h', b'i']).unwrap();
        let sf = read_scope(&home, ClaudeMdScope::Project, &root).unwrap();
        assert_eq!(sf.encoding, "utf-8-bom");
        assert_eq!(sf.encoding_label, "UTF-8 with BOM");
        assert!(sf.editable);
        assert_eq!(sf.content, "hi");
        write_scope(&home, ClaudeMdScope::Project, &root, "updated", None).unwrap();
        assert_eq!(
            std::fs::read(&project_md).unwrap(),
            [0xef, 0xbb, 0xbf, b'u', b'p', b'd', b'a', b't', b'e', b'd']
        );

        // UTF-16LE preserved on write
        let local_md = format!("{root}/CLAUDE.local.md");
        let mut u16_bytes = vec![0xff, 0xfe];
        for u in "caf\u{e9}".encode_utf16() {
            u16_bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&local_md, &u16_bytes).unwrap();
        let sf = read_scope(&home, ClaudeMdScope::Local, &root).unwrap();
        assert_eq!(sf.encoding, "utf-16le");
        assert_eq!(sf.encoding_label, "UTF-16LE");
        assert!(sf.editable);
        assert_eq!(sf.content, "caf\u{e9}");
        write_scope(&home, ClaudeMdScope::Local, &root, "ok", None).unwrap();
        assert_eq!(
            std::fs::read(&local_md).unwrap(),
            vec![0xff, 0xfe, b'o', 0, b'k', 0]
        );

        // Windows-1252 (legacy) opens read-only and write_scope refuses with UnsupportedEncoding
        let legacy_bytes = b"caf\xe9".to_vec();
        std::fs::write(&project_md, &legacy_bytes).unwrap();
        let sf = read_scope(&home, ClaudeMdScope::Project, &root).unwrap();
        assert_eq!(sf.encoding, "unsupported");
        assert_eq!(sf.encoding_label, "non-UTF-8");
        assert!(!sf.editable);
        assert_eq!(sf.content, "caf\u{e9}");
        assert_eq!(
            sf.read_only_reason.as_deref(),
            Some(
                "This CLAUDE.md isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK). Claudius opens it read-only so saving can't corrupt it."
            )
        );
        let err = write_scope(&home, ClaudeMdScope::Project, &root, "overwrite", None).unwrap_err();
        assert!(matches!(err, WriteError::UnsupportedEncoding { .. }));
        assert_eq!(std::fs::read(&project_md).unwrap(), legacy_bytes);
    }

    #[test]
    fn with_config_dir_notice_sets_tilde_or_stranded_on_user_scope_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().display().to_string();
        let home = format!("{root}/home");
        let scopes = read_all_scopes(&home, &root).unwrap();

        let tilde = ConfigDirTilde {
            value: "~/cc".into(),
            suggested: Some(format!("{home}/cc")),
        };
        let with_tilde = with_config_dir_notice(
            &home,
            scopes.clone(),
            &["~/.claude/CLAUDE.md".into()],
            Some(&tilde),
        );
        let user = &with_tilde[0];
        assert_eq!(user.scope, ClaudeMdScope::User);
        assert_eq!(user.config_dir_tilde.as_ref(), Some(&tilde));
        assert!(!user.editable);
        assert_eq!(
            user.read_only_reason.as_deref(),
            Some(TILDE_READ_ONLY_REASON)
        );
        assert!(user.stranded_defaults.is_none());
        assert!(with_tilde[1].config_dir_tilde.is_none());
        assert!(with_tilde[1].editable);

        let with_stranded =
            with_config_dir_notice(&home, scopes, &["~/.claude/CLAUDE.md".into()], None);
        assert_eq!(
            with_stranded[0].stranded_defaults.as_deref(),
            Some(&["~/.claude/CLAUDE.md".to_owned()][..])
        );
        assert!(with_stranded[0].config_dir_display.is_some());
        assert!(with_stranded[1].stranded_defaults.is_none());
    }
}
