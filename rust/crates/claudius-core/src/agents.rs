//! File-based subagents (`<scope>/.claude/agents/<name>.md`): port of
//! `lib/server/agents.ts`. User agents live under `homedir()`, project
//! agents under the trusted cwd. A file is YAML frontmatter between `---`
//! lines (parsed by [`crate::yaml`], the `yaml` package's port) and a body.
//!
//! Known differences, all at the edges of what a filename or a frontmatter
//! can hold: [`crate::collate`] orders non-Latin names by code point where
//! ICU orders them by script, and [`crate::yaml`]'s own (lone surrogates,
//! nesting depth, `Date` keys in UTC).

use std::io;
use std::sync::LazyLock;

use claudius_agent::js;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::auto_memory::{self, Refusal};
use crate::node_path::{join, resolve};
use crate::real_place::{self, Change};
use crate::{
    collate, db_agents, node_fs, node_path, paths, save_guard, write_file_replacing, yaml,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentScope {
    User,
    Project,
}

impl AgentScope {
    /// `SCOPES.includes(s)`.
    pub fn parse(s: &str) -> Option<AgentScope> {
        match s {
            "user" => Some(AgentScope::User),
            "project" => Some(AgentScope::Project),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AgentScope::User => "user",
            AgentScope::Project => "project",
        }
    }
}

/// CC 2.1.292: agent names allow at most 256 characters.
pub const MAX_AGENT_NAME_LENGTH: usize = 256;

/// `/^[\w.\-]+$/` (`\w` is ASCII in JS).
static NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.\-]+$").expect("name regex"));

pub fn is_name(s: &str) -> bool {
    NAME_RE.is_match(s)
}

#[derive(Clone, Debug)]
pub struct AgentFile {
    pub scope: AgentScope,
    /// The filename without `.md`.
    pub name: String,
    pub path: String,
    pub frontmatter: yaml::Frontmatter,
    pub body: String,
    pub raw: String,
}

impl AgentFile {
    /// The object `NextResponse.json` serializes; `None` when
    /// `JSON.stringify` throws on it (a cyclic frontmatter).
    pub fn to_json(&self) -> Option<Value> {
        let mut m = Map::new();
        m.insert("scope".into(), json!(self.scope.as_str()));
        m.insert("name".into(), json!(self.name));
        m.insert("path".into(), json!(self.path));
        m.insert("frontmatter".into(), self.frontmatter.json.clone()?);
        m.insert("body".into(), json!(self.body));
        m.insert("raw".into(), json!(self.raw));
        Some(Value::Object(m))
    }
}

/// `agentsDir(scope, projectCwd)` with an explicit home directory.
pub fn agents_dir_in(home: &str, scope: AgentScope, project_cwd: &str) -> String {
    match scope {
        AgentScope::User => join(&[home, ".claude", "agents"]),
        AgentScope::Project => join(&[project_cwd, ".claude", "agents"]),
    }
}

/// `agentsDir(scope, projectCwd)`.
pub fn agents_dir(scope: AgentScope, project_cwd: &str) -> String {
    agents_dir_in(&paths::home_dir().display().to_string(), scope, project_cwd)
}

/// Why a call threw (the route turns it into Next's bare 500).
#[derive(Debug)]
pub struct Thrown(pub String);

/// `agentPath(scope, projectCwd, name)`: the file's path, or the throw for a
/// name outside `[\w.-]`.
pub fn agent_path(scope: AgentScope, project_cwd: &str, name: &str) -> Result<String, Thrown> {
    if !is_name(name) {
        return Err(Thrown("invalid agent name".into()));
    }
    // assertWithin(dir, `${name}.md`)
    let base = resolve(&[&agents_dir(scope, project_cwd)]);
    let child = resolve(&[&base, &format!("{name}.md")]);
    if child != base && !child.starts_with(&format!("{base}/")) {
        return Err(Thrown("path escapes base directory".into()));
    }
    Ok(child)
}

/// `listAgents(scope, projectCwd)` with an explicit home directory.
pub fn list_agents_in(
    home: &str,
    scope: AgentScope,
    project_cwd: &str,
) -> Result<Vec<AgentFile>, Thrown> {
    let dir = agents_dir_in(home, scope, project_cwd);
    let base = resolve(&[&dir]);
    let entries = match std::fs::read_dir(&base) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Thrown(e.to_string())),
    };
    // libuv's scandir sorts by `strcmp`; the sort below is stable.
    let mut names: Vec<String> = entries
        .flatten()
        // A name that isn't UTF-8 reads back (lossily) as a missing file.
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    let mut out = Vec::new();
    for filename in names {
        if !filename.ends_with(".md") {
            continue;
        }
        let full = join(&[&dir, &filename]);
        let target = resolve(&[&base, &filename]);
        if !target.starts_with(&format!("{base}/")) {
            continue;
        }
        let Ok(bytes) = node_fs::read(&target) else {
            continue; // skip unreadable
        };
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let parsed = parse_frontmatter(&raw);
        out.push(AgentFile {
            scope,
            name: filename[..filename.len() - 3].to_owned(),
            path: full,
            frontmatter: parsed.frontmatter,
            body: parsed.body,
            raw,
        });
    }
    out.sort_by(|a, b| collate::locale_compare(&a.name, &b.name));
    Ok(out)
}

/// `listAgents(scope, projectCwd)`: the `.md` files of the scope's dir
/// (none when it doesn't exist), sorted by `localeCompare` of their names;
/// unreadable files are skipped. `Err` when `readdir` throws otherwise.
pub fn list_agents(scope: AgentScope, project_cwd: &str) -> Result<Vec<AgentFile>, Thrown> {
    list_agents_in(&paths::home_dir().display().to_string(), scope, project_cwd)
}

/// `readAgent(scope, projectCwd, name)`: `None` when the file is missing.
pub fn read_agent(
    scope: AgentScope,
    project_cwd: &str,
    name: &str,
) -> Result<Option<AgentFile>, Thrown> {
    let p = agent_path(scope, project_cwd, name)?;
    let base = resolve(&[&agents_dir(scope, project_cwd)]);
    if !p.starts_with(&format!("{base}/")) {
        return Err(Thrown("path escapes base directory".into()));
    }
    let bytes = match node_fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Thrown(e.to_string())),
    };
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = parse_frontmatter(&raw);
    Ok(Some(AgentFile {
        scope,
        name: name.to_owned(),
        path: p,
        frontmatter: parsed.frontmatter,
        body: parsed.body,
        raw,
    }))
}

/// `name.length` for a JSON value: a string's UTF-16 length, an array's
/// length; `undefined` (no limit applies) otherwise.
fn js_length(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(a.len()),
        v => db_agents::as_str(v).map(|s| s.encode_utf16().count()),
    }
}

/// `TEMPLATE` (agents/page.tsx): what "New agent" saves, under the new name.
const TEMPLATE: &str = r##"---
name: my-agent
description: One-line description of when to use this agent
tools: [Read, Grep, Glob, Bash]
model: claude-opus-4-7
# Optional advanced fields (uncomment as needed):
# effort: high                 # low | medium | high | xhigh | max
# maxTurns: 20                 # cap agentic round-trips before stopping
# autoCompactWindow: 100000    # token count at which this subagent auto-compacts (can only lower the inherited window)
# background: false            # run as a non-blocking background task when invoked
# omitClaudeMd: false          # run without user/project/local CLAUDE.md files (managed policy files still load)
# memory: project              # user | project | local — auto-load agent memory
# isolation: worktree         # run the agent in a temporary git worktree (isolated copy of the repo)
# permissionMode: default      # default | acceptEdits | bypassPermissions | plan | dontAsk
# skills: [pdf, docx]          # preload these skills into the agent's context
# disallowedTools: [Bash]      # explicitly remove tools from the inherited set
# experimental:                # advanced/experimental options (object form)
#   cacheTtl: 1h               # 5m | 1h — prompt-cache TTL for this agent's turns
# mcpServers:                  # object form (or a flat list of server names)
#   my-server:
#     command: node
#     args: [./server.js]
---

You are a focused subagent. Describe how it should behave here.
"##;

/// What [`crate::save_guard`] knows the Agents page's copy of a file by.
pub fn guard_key(path: &str) -> String {
    format!("agent:{}", resolve(&[path]))
}

/// `writeAgent(scope, projectCwd, name, raw)`. `name` is whatever the
/// request body held (from [`db_agents::json_parse`]), which the checks and
/// the filename see through `String(name)`. `Err` is what the route answers:
/// the thrown error's `message` with 400.
///
/// Refused with 409, where the TS replaces the file: "New agent" (the same
/// request as Save, told by its template) over an existing one (GF365), and
/// a save over a file that changed since it was opened (GF368; `base_hash` is
/// the request's `baseHash`). Refused with 400: a project whose folder is
/// gone (GF896).
pub fn write_agent(
    scope: AgentScope,
    project_cwd: &str,
    name: &Value,
    raw: &str,
    base_hash: Option<&str>,
) -> Result<(), Refusal> {
    let bad = |m: &str| Refusal::new(400, m);
    // `/^[\w.\-]+$/.test(name)`: `String(name)` throws first for an object
    // with its own `toString`.
    let name_text =
        db_agents::js_string(name).map_err(|_| bad("Cannot convert object to primitive value"))?;
    if !is_name(&name_text) {
        return Err(bad("invalid agent name"));
    }
    let fm = parse_frontmatter(raw).frontmatter;
    if fm
        .name
        .as_ref()
        .is_some_and(|n| n.contains(&u16::from(b':')))
    {
        return Err(bad(
            "agent name cannot contain ':' \u{2014} reserved for plugin namespacing",
        ));
    }
    if name.is_null() {
        // `null.length` (the route never gets here: it wants a truthy name)
        return Err(bad("Cannot read properties of null (reading 'length')"));
    }
    let too_long = format!("agent name too long (max {MAX_AGENT_NAME_LENGTH} characters)");
    if js_length(name).is_some_and(|n| n > MAX_AGENT_NAME_LENGTH) {
        return Err(bad(&too_long));
    }
    if fm
        .name
        .as_ref()
        .is_some_and(|n| n.len() > MAX_AGENT_NAME_LENGTH)
    {
        return Err(bad(&too_long));
    }
    let base = resolve(&[&agents_dir(scope, project_cwd)]);
    let p = resolve(&[&base, &format!("{name_text}.md")]);
    if p != base && !p.starts_with(&format!("{base}/")) {
        return Err(bad("path escapes base directory"));
    }
    if scope == AgentScope::Project
        && let Some(gone) = save_guard::folder_gone(project_cwd)
    {
        return Err(bad(&gone));
    }
    if scope == AgentScope::Project
        && let Some(why) = real_place::outside_project(project_cwd, &p, Change::Content)
    {
        return Err(bad(&why));
    }
    node_fs::mkdir_recursive(&node_path::dirname(&p), 0o777).map_err(|e| bad(&e.message))?;
    // (the barrier again, at the sink)
    if !p.starts_with(&format!("{base}/")) {
        return Err(bad("path escapes base directory"));
    }
    let key = guard_key(&p);
    if raw == TEMPLATE.replacen("name: my-agent", &format!("name: {name_text}"), 1) {
        if node_fs::read(&p).is_ok_and(|there| there == raw.as_bytes()) {
            return Ok(());
        }
        // Exclusive, so that `rev` doesn't replace `Rev.md` on a disk that
        // ignores case.
        auto_memory::write_new(&p, raw).map_err(|e| match e.code.as_deref() {
            Some("EEXIST") => Refusal::with_code(
                409,
                format!("An agent named \"{name_text}\" already exists here. Pick another name."),
                "exists",
            ),
            _ => bad(&e.message),
        })?;
    } else {
        save_guard::check_file(&key, node_fs::read(&p), raw, base_hash)?;
        write_file_replacing::write(&p, raw.as_bytes(), &base).map_err(|e| bad(e.message()))?;
    }
    save_guard::opened(&key, Some(raw));
    Ok(())
}

/// Why [`delete_agent`] leaves a project's agent alone, if it does: its
/// agents folder is somewhere else (GF465).
pub fn delete_refused(scope: AgentScope, project_cwd: &str, name: &str) -> Option<String> {
    let p = agent_path(scope, project_cwd, name).ok()?;
    if scope == AgentScope::User {
        return None;
    }
    real_place::outside_project(project_cwd, &p, Change::Entry)
}

/// `deleteAgent(scope, projectCwd, name)`: whether a file was removed.
pub fn delete_agent(scope: AgentScope, project_cwd: &str, name: &str) -> Result<bool, Thrown> {
    let p = agent_path(scope, project_cwd, name)?;
    let base = resolve(&[&agents_dir(scope, project_cwd)]);
    if !p.starts_with(&format!("{base}/")) {
        return Err(Thrown("path escapes base directory".into()));
    }
    if let Some(why) = delete_refused(scope, project_cwd, name) {
        return Err(Thrown(why));
    }
    match std::fs::remove_file(&p) {
        Ok(()) => {
            save_guard::forget(&guard_key(&p));
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Thrown(e.to_string())),
    }
}

// ─── frontmatter ──────────────────────────────────────────────────────────

/// `parseFrontmatter(raw)`'s result.
#[derive(Clone, Debug)]
pub struct Parsed {
    pub frontmatter: yaml::Frontmatter,
    pub body: String,
}

fn empty_frontmatter() -> yaml::Frontmatter {
    yaml::Frontmatter {
        json: Some(Value::Object(Map::new())),
        name: None,
    }
}

/// `parseFrontmatter(raw)`: one leading BOM dropped, then
/// `/^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/`; the first group is the
/// YAML, the second the body. No match: `{}` and the whole text.
pub fn parse_frontmatter(raw: &str) -> Parsed {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let Some(rest) = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))
    else {
        return Parsed {
            frontmatter: empty_frontmatter(),
            body: text.to_owned(),
        };
    };
    // The lazy group ends at the first `\r?\n---`.
    let b = rest.as_bytes();
    let found = (0..b.len()).find_map(|i| {
        if b[i..].starts_with(b"\r\n---") {
            Some((i, i + 5))
        } else if b[i..].starts_with(b"\n---") {
            Some((i, i + 4))
        } else {
            None
        }
    });
    let Some((end, after)) = found else {
        return Parsed {
            frontmatter: empty_frontmatter(),
            body: text.to_owned(),
        };
    };
    let mut body_start = after;
    if b.get(body_start) == Some(&b'\r') {
        body_start += 1;
    }
    if b.get(body_start) == Some(&b'\n') {
        body_start += 1;
    }
    let fm = &rest[..end];
    let frontmatter = match yaml::check_yaml(fm) {
        yaml::YamlCheck::Error(_) => yaml::frontmatter(&rescue_frontmatter_yaml(fm)),
        _ => yaml::frontmatter(fm),
    };
    Parsed {
        frontmatter,
        body: rest[body_start..].to_owned(),
    }
}

/// Claude Code 2.1.340 skips a project/plugin file whose frontmatter is larger.
pub const FRONTMATTER_MAX_BYTES: usize = 64 * 1024;

/// Split a raw markdown file into `(frontmatter_yaml, body)` matching `FM_RE`
/// (`/^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/`) after stripping a single
/// leading UTF-8 BOM.
fn split_frontmatter(raw: &str) -> Option<(&str, &str)> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let rest = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    let b = rest.as_bytes();
    let (end, after) = (0..b.len()).find_map(|i| {
        if b[i..].starts_with(b"\r\n---") {
            Some((i, i + 5))
        } else if b[i..].starts_with(b"\n---") {
            Some((i, i + 4))
        } else {
            None
        }
    })?;
    let mut body_start = after;
    if b.get(body_start) == Some(&b'\r') {
        body_start += 1;
    }
    if b.get(body_start) == Some(&b'\n') {
        body_start += 1;
    }
    Some((&rest[..end], &rest[body_start..]))
}

/// JS `LineTerminator`s: where `.` stops and where `/^/m` starts a line.
fn is_js_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `/^([a-zA-Z_-]+):\s+(\S.*)$/.exec(line)`, read the way V8 does: `\s` is
/// JS whitespace ([`js::is_whitespace`]: U+FEFF and the line terminators,
/// not U+0085) and `.` stops at a line terminator, so a value holding a CR
/// (a CRLF file's line), U+2028 or U+2029 doesn't match. `(key, value)`.
fn kv_line(line: &str) -> Option<(&str, &str)> {
    let key_len = line
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'-'))
        .count();
    if key_len == 0 {
        return None;
    }
    let rest = line[key_len..].strip_prefix(':')?;
    // `\s+` gives nothing back: `\S` is its complement.
    let value = rest.trim_start_matches(js::is_whitespace);
    if value.len() == rest.len() || value.is_empty() || value.contains(is_js_line_terminator) {
        return None;
    }
    Some((&line[..key_len], value))
}

/// `.replace(/^\t+/gm, (tabs) => "  ".repeat(tabs.length))`: a line starts
/// the text and follows each JS line terminator.
fn expand_leading_tabs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut line_start = true;
    for c in text.chars() {
        if line_start && c == '\t' {
            out.push_str("  ");
            continue;
        }
        out.push(c);
        line_start = is_js_line_terminator(c);
    }
    out
}

fn has_yaml_special_value(value: &str) -> bool {
    value.contains(": ")
        || value.bytes().any(|b| {
            matches!(
                b,
                b'{' | b'}'
                    | b'['
                    | b']'
                    | b'*'
                    | b'&'
                    | b'#'
                    | b'!'
                    | b'|'
                    | b'>'
                    | b'%'
                    | b'@'
                    | b'`'
            )
        })
}

/// Engine's rescue step for `parseFrontmatterYaml`: quote-wrap top-level
/// `key: value` lines ([`kv_line`]) whose value holds YAML indicator chars
/// or `: `, then turn leading tabs into two spaces each
/// ([`expand_leading_tabs`]).
fn rescue_frontmatter_yaml(text: &str) -> String {
    let quoted = text
        .split('\n')
        .map(|line| {
            let Some((key, value)) = kv_line(line) else {
                return line.to_owned();
            };
            let already_quoted = (value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\''));
            let valid_flow_list =
                value.starts_with('[') && value.ends_with(']') && yaml::is_array(value);
            if already_quoted || valid_flow_list || !has_yaml_special_value(value) {
                line.to_owned()
            } else {
                let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
                format!("{key}: \"{escaped}\"")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    expand_leading_tabs(&quoted)
}

/// CC 2.1.340 parity — `frontmatterTooLarge(raw)`.
/// Returns the reason when the frontmatter block (between `---` lines, after
/// BOM strip) exceeds 64 KB UTF-8 bytes, or `None`.
pub fn frontmatter_too_large(raw: &str) -> Option<&'static str> {
    let (fm, _) = split_frontmatter(raw)?;
    if fm.len() > FRONTMATTER_MAX_BYTES {
        Some("Frontmatter is over 64 KB, so Claude Code won't load this file")
    } else {
        None
    }
}

/// CC 2.1.327 parity — `frontmatterError(raw)`.
/// Returns the reason `parseFrontmatter` would drop the file's frontmatter,
/// or `None` when the frontmatter is valid or absent.
pub fn frontmatter_error(raw: &str) -> Option<String> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let Some((fm, _)) = split_frontmatter(text) else {
        // An empty block (`---` straight after `---`) is fine.
        if let Some(rest) = text
            .strip_prefix("---\r\n---")
            .or_else(|| text.strip_prefix("---\n---"))
            && (rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n"))
        {
            return None;
        }
        return if text.starts_with("---\r\n") || text.starts_with("---\n") {
            Some("Frontmatter has no closing --- line".into())
        } else {
            None
        };
    };
    let check = match yaml::check_yaml(fm) {
        yaml::YamlCheck::Error(_) => yaml::check_yaml(&rescue_frontmatter_yaml(fm)),
        other => other,
    };
    match check {
        yaml::YamlCheck::ValidMap | yaml::YamlCheck::Null => None,
        yaml::YamlCheck::NotMap => Some("Frontmatter is not a list of key: value fields".into()),
        yaml::YamlCheck::Error(msg) => Some(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_delimiters() {
        let p = parse_frontmatter("\u{feff}---\r\nname: a\r\n---\r\nbody\n");
        assert_eq!(p.frontmatter.json, Some(json!({"name": "a"})));
        assert_eq!(p.body, "body\n");
        let p = parse_frontmatter("---\n---\nbody");
        assert_eq!(p.frontmatter.json, Some(json!({})));
        assert_eq!(p.body, "---\n---\nbody", "no match: the whole text");
        let p = parse_frontmatter("---\n\n---\rx");
        assert_eq!(p.body, "x");
    }

    /// `writeAgent` tests the name with `/^[\w.\-]+$/.test(name)`, whose
    /// `String(name)` throws V8's `TypeError` for an object with an own
    /// `toString` (the route answers 400 with its message), before any fs
    /// call; other values are refused by the regex or pass as their text.
    #[test]
    fn names_are_tested_through_string() {
        let cwd = "/nonexistent-i14d-agents";
        let raw = "---\ndescription: d\n---\nx";
        for name in [json!({"toString": 1}), json!([{"toString": 1}])] {
            assert_eq!(
                write_agent(AgentScope::Project, cwd, &name, raw, None),
                Err(Refusal::new(
                    400,
                    "Cannot convert object to primitive value"
                ))
            );
        }
        for name in [json!({"a": 1}), json!([1, null, 2]), json!("../x")] {
            assert_eq!(
                write_agent(AgentScope::Project, cwd, &name, raw, None),
                Err(Refusal::new(400, "invalid agent name"))
            );
        }
    }

    /// `writeAgent`'s `fs.mkdir(dirname(p), { recursive: true })` and
    /// `fs.writeFile(p, raw)` create with Node's default modes (0o777 and
    /// 0o666, less the umask), as a plain `create_dir` / `File::create` do.
    #[cfg(unix)]
    #[test]
    fn writes_with_node_default_modes() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().canonicalize().unwrap();
        let mode =
            |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        std::fs::create_dir(cwd.join("ref-dir")).unwrap();
        std::fs::File::create(cwd.join("ref-file")).unwrap();
        let cwd_s = cwd.to_str().unwrap();
        write_agent(
            AgentScope::Project,
            cwd_s,
            &json!("a"),
            "---\nname: a\n---\nbody\n",
            None,
        )
        .unwrap();
        let dir = cwd.join(".claude/agents");
        assert_eq!(mode(&cwd.join(".claude")), mode(&cwd.join("ref-dir")));
        assert_eq!(mode(&dir), mode(&cwd.join("ref-dir")));
        assert_eq!(mode(&dir.join("a.md")), mode(&cwd.join("ref-file")));
        assert_eq!(
            std::fs::read_to_string(dir.join("a.md")).unwrap(),
            "---\nname: a\n---\nbody\n"
        );
    }
}
