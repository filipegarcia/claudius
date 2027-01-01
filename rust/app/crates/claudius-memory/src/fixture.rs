//! [`FixtureMemoryData`]: the page's data from memory, for the tests and
//! the screenshots. It keeps the four CLAUDE.md scopes, the auto-memory
//! files and both scopes' rules, and every call; each read and write can
//! be made to fail, and each kind of answer held back (to see "Loading…",
//! "Saving…" and the like).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use claudius_core::js_string;
use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};

use crate::data::{FileRead, Kind, MemoryData, NewFile, Patch, Reply};
use crate::types::{
    self, ClaudeMdRead, Listing, MdFile, MemoryType, Resolved, ResolvedScope, RuleScope, Scope,
    ScopeFile, Segment, is_valid_filename, parse_frontmatter,
};
use crate::view::RouteInfo;

/// The demo workspace's root.
pub const DEMO_CWD: &str = "/Users/demo/src/claudius";
/// The demo workspace's id (the shell fixture's first workspace).
pub const DEMO_WORKSPACE: &str = "wks_3f2a9c81d0e4";

/// The route on [`DEMO_WORKSPACE`]: what the tests and the screenshots
/// sync the screen to.
pub fn demo_route() -> RouteInfo {
    RouteInfo {
        workspace: DEMO_WORKSPACE.into(),
        cwd: DEMO_CWD.into(),
    }
}
/// The demo home.
pub const DEMO_HOME: &str = "/Users/demo";

/// The demo's auto-memory folder.
pub fn auto_dir() -> String {
    format!("{DEMO_HOME}/.claude/projects/-Users-demo-src-claudius/memory")
}

/// A rule scope's folder.
pub fn rules_dir(scope: RuleScope) -> String {
    match scope {
        RuleScope::User => format!("{DEMO_HOME}/.claude/rules"),
        RuleScope::Project => format!("{DEMO_CWD}/.claude/rules"),
    }
}

/// A scope's CLAUDE.md path.
pub fn scope_path(scope: Scope) -> String {
    match scope {
        Scope::User => format!("{DEMO_HOME}/.claude/CLAUDE.md"),
        Scope::Project => format!("{DEMO_CWD}/CLAUDE.md"),
        Scope::ProjectClaude => format!("{DEMO_CWD}/.claude/CLAUDE.md"),
        Scope::Local => format!("{DEMO_CWD}/CLAUDE.local.md"),
    }
}

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    ClaudeMd {
        cwd: String,
    },
    SaveClaudeMd {
        scope: Scope,
        cwd: String,
        content: String,
    },
    List {
        kind: Kind,
        cwd: String,
    },
    Read {
        kind: Kind,
        cwd: String,
        name: String,
    },
    Create {
        kind: Kind,
        cwd: String,
        file: NewFile,
    },
    Update {
        kind: Kind,
        cwd: String,
        filename: String,
        patch: Patch,
    },
    Delete {
        kind: Kind,
        cwd: String,
        filename: String,
    },
}

/// The answers that can be held back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    ClaudeMd,
    Save,
    List,
    Read,
    Create,
    Update,
    Delete,
}

/// A stored file: its listing and its text.
#[derive(Clone, Debug)]
struct Stored {
    file: MdFile,
    content: String,
}

struct State {
    scopes: Vec<ScopeFile>,
    /// Extra resolved segments (imports) per scope.
    imports: Vec<(Scope, Segment)>,
    files: HashMap<Kind, Vec<Stored>>,
    now_ms: f64,
    claude_md_error: Option<String>,
    list_error: Option<String>,
    save_reply: Option<Reply>,
    create_reply: Option<Reply<Option<String>>>,
    update_reply: Option<Reply>,
    delete_reply: Option<Reply>,
    read_fails: bool,
    held: Vec<(Gate, oneshot::Sender<()>)>,
    holding: Vec<Gate>,
    calls: Vec<Call>,
}

/// See the module docs. Clones share their state.
#[derive(Clone)]
pub struct FixtureMemoryData {
    state: Arc<Mutex<State>>,
}

impl Default for FixtureMemoryData {
    fn default() -> Self {
        Self::empty()
    }
}

/// A missing CLAUDE.md scope.
pub fn missing(scope: Scope) -> ScopeFile {
    ScopeFile {
        scope,
        path: Some(scope_path(scope)),
        exists: false,
        content: String::new(),
        read_only: false,
        using_agents_fallback: false,
        display_path: None,
        stranded_defaults: Vec::new(),
        config_dir_display: None,
        config_dir_tilde: None,
        editable: None,
        read_only_reason: None,
        encoding_label: None,
    }
}

/// An existing CLAUDE.md scope.
pub fn present(scope: Scope, content: &str) -> ScopeFile {
    ScopeFile {
        exists: true,
        content: content.to_owned(),
        ..missing(scope)
    }
}

/// A memory file's text as the server writes it.
pub fn memory_md(
    name: &str,
    description: &str,
    t: MemoryType,
    modified: &str,
    body: &str,
) -> String {
    format!(
        "---\nname: {name}\ndescription: {description}\ntype: {}\nmodified: {modified}\n---\n\n{body}",
        t.as_str()
    )
}

fn iso(ms: f64) -> String {
    claudius_core::js_date::to_iso_string(ms).unwrap_or_default()
}

impl FixtureMemoryData {
    /// No files anywhere (the four CLAUDE.md scopes missing).
    pub fn empty() -> Self {
        let mut files = HashMap::new();
        files.insert(Kind::Auto, Vec::new());
        files.insert(Kind::Rules(RuleScope::User), Vec::new());
        files.insert(Kind::Rules(RuleScope::Project), Vec::new());
        FixtureMemoryData {
            state: Arc::new(Mutex::new(State {
                scopes: Scope::ALL.into_iter().map(missing).collect(),
                imports: Vec::new(),
                files,
                now_ms: types::now_ms(),
                claude_md_error: None,
                list_error: None,
                save_reply: None,
                create_reply: None,
                update_reply: None,
                delete_reply: None,
                read_fails: false,
                held: Vec::new(),
                holding: Vec::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// A user and a project CLAUDE.md (the project one importing a style
    /// guide), a local one; four auto-memory files with the index; two
    /// project rules and a user one.
    pub fn demo() -> Self {
        let f = Self::empty();
        let now = f.with(|s| s.now_ms);
        f.set_scopes(vec![
            present(
                Scope::User,
                "# Me\n\n- Prefer small, reviewable commits.\n- Explain the why, not the what.\n",
            ),
            present(
                Scope::Project,
                "# Claudius\n\nNext.js 16 + React 19 app that wraps the Claude Agent SDK.\n\n## Commands\n\n- `bun run dev` \u{2014} dev server on :3000\n- `bun run lint` \u{2014} ESLint\n\n@docs/style.md\n",
            ),
            missing(Scope::ProjectClaude),
            present(Scope::Local, "Use the staging API in local runs.\n"),
        ]);
        f.with(|s| {
            s.imports.push((
                Scope::Project,
                Segment {
                    source: "@docs/style.md".into(),
                    content: "Two-space indent. No default exports.\n".into(),
                    depth: 1.0,
                },
            ))
        });
        let min = 60_000.0;
        let day = 86_400_000.0;
        f.put_file(
            Kind::Auto,
            "MEMORY.md",
            "- [User role](user_role.md) \u{2014} senior engineer, prefers terse answers\n- [Testing](feedback_testing.md) \u{2014} run the scoped tests first\n- [Release](project_release.md) \u{2014} 2.4 ships on the 12th\n",
            now - 5.0 * min,
        );
        f.put_file(
            Kind::Auto,
            "user_role.md",
            &memory_md(
                "user_role",
                "senior engineer, prefers terse answers",
                MemoryType::User,
                &iso(now - 3.0 * 3_600_000.0),
                "Works mostly on the Rust port.\n",
            ),
            now - 3.0 * 3_600_000.0,
        );
        f.put_file(
            Kind::Auto,
            "feedback_testing.md",
            &memory_md(
                "testing",
                "run the scoped tests first",
                MemoryType::Feedback,
                &iso(now - 2.0 * day),
                "Run `cargo test -p <crate>` before the full gate.\n\n**Why:** the full gate takes ten minutes.\n**How to apply:** scope first, then the gate once.\n",
            ),
            now - 2.0 * day,
        );
        f.put_file(
            Kind::Auto,
            "project_release.md",
            &memory_md(
                "release",
                "2.4 ships on the 12th",
                MemoryType::Project,
                &iso(now - 40.0 * day),
                "Freeze on the 10th.\n",
            ),
            now - 40.0 * day,
        );
        f.put_file(
            Kind::Rules(RuleScope::Project),
            "style.md",
            "# Style\n\nTwo-space indent. No default exports.\n",
            now - day,
        );
        f.put_file(
            Kind::Rules(RuleScope::Project),
            "testing.md",
            "# Testing\n\nEvery route gets a Playwright spec.\n",
            now - 3.0 * day,
        );
        f.put_file(
            Kind::Rules(RuleScope::User),
            "tone.md",
            "Be brief. No emojis.\n",
            now - day,
        );
        f
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    pub fn set_scopes(&self, scopes: Vec<ScopeFile>) {
        self.with(|s| s.scopes = scopes);
    }

    /// The CLAUDE.md scopes as the fixture holds them now.
    pub fn scopes(&self) -> Vec<ScopeFile> {
        self.with(|s| s.scopes.clone())
    }

    /// Adds or replaces a file of that list.
    pub fn put_file(&self, kind: Kind, name: &str, content: &str, modified_ms: f64) {
        let dir = match kind {
            Kind::Auto => auto_dir(),
            Kind::Rules(scope) => rules_dir(scope),
        };
        let stored = Stored {
            file: MdFile {
                name: name.to_owned(),
                path: format!("{dir}/{name}"),
                size: js_string::len16(content) as f64,
                modified_ms,
                not_loaded: false,
            },
            content: content.to_owned(),
        };
        self.with(|s| {
            let list = s.files.entry(kind).or_default();
            match list.iter_mut().find(|f| f.file.name == name) {
                Some(f) => *f = stored,
                None => list.push(stored),
            }
        });
    }

    /// A file's text as the fixture holds it now.
    pub fn content(&self, kind: Kind, name: &str) -> Option<String> {
        self.with(|s| {
            s.files
                .get(&kind)?
                .iter()
                .find(|f| f.file.name == name)
                .map(|f| f.content.clone())
        })
    }

    /// The file names of that list, newest first (as the route sorts).
    pub fn names(&self, kind: Kind) -> Vec<String> {
        self.with(|s| {
            sorted(s.files.get(&kind))
                .into_iter()
                .map(|f| f.name)
                .collect()
        })
    }

    /// Makes both CLAUDE.md reads answer this error (`None`: answer again).
    pub fn fail_claude_md(&self, e: Option<&str>) {
        self.with(|s| s.claude_md_error = e.map(str::to_owned));
    }

    /// Makes every list answer this error.
    pub fn fail_list(&self, e: Option<&str>) {
        self.with(|s| s.list_error = e.map(str::to_owned));
    }

    /// Makes every file read answer not-ok.
    pub fn fail_reads(&self, fail: bool) {
        self.with(|s| s.read_fails = fail);
    }

    pub fn set_save_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.save_reply = reply);
    }

    pub fn set_create_reply(&self, reply: Option<Reply<Option<String>>>) {
        self.with(|s| s.create_reply = reply);
    }

    pub fn set_update_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.update_reply = reply);
    }

    pub fn set_delete_reply(&self, reply: Option<Reply>) {
        self.with(|s| s.delete_reply = reply);
    }

    /// Holds that kind of answer back until [`FixtureMemoryData::release`].
    pub fn hold(&self, gate: Gate) {
        self.with(|s| s.holding.push(gate));
    }

    /// Lets the held answers of that kind through, and stops holding them.
    pub fn release(&self, gate: Gate) {
        let senders = self.with(|s| {
            s.holding.retain(|g| *g != gate);
            let (go, keep): (Vec<_>, Vec<_>) = s.held.drain(..).partition(|(g, _)| *g == gate);
            s.held = keep;
            go
        });
        for (_, tx) in senders {
            let _ = tx.send(());
        }
    }

    /// Lets only the latest held answer of that kind through: the earlier
    /// ones stay held, and the gate keeps holding (a newer reply landing
    /// first).
    pub fn release_newest(&self, gate: Gate) {
        let tx = self.with(|s| {
            let i = s.held.iter().rposition(|(g, _)| *g == gate)?;
            Some(s.held.remove(i).1)
        });
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }

    /// Every request so far.
    pub fn calls(&self) -> Vec<Call> {
        self.with(|s| s.calls.clone())
    }

    pub fn clear_calls(&self) {
        self.with(|s| s.calls.clear());
    }

    fn gate(&self, gate: Gate) -> Option<oneshot::Receiver<()>> {
        self.with(|s| {
            s.holding.contains(&gate).then(|| {
                let (tx, rx) = oneshot::channel();
                s.held.push((gate, tx));
                rx
            })
        })
    }

    /// Runs `answer` once the gate (if held) opens.
    fn later<T: Send + 'static>(
        &self,
        gate: Gate,
        call: Call,
        answer: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> BoxFuture<'static, T> {
        let rx = self.gate(gate);
        self.with(|s| s.calls.push(call));
        let me = self.clone();
        async move {
            if let Some(rx) = rx {
                let _ = rx.await;
            }
            me.with(answer)
        }
        .boxed()
    }
}

/// A list's files, newest first (`b.modifiedMs - a.modifiedMs`, stable).
fn sorted(list: Option<&Vec<Stored>>) -> Vec<MdFile> {
    let mut files: Vec<MdFile> = list
        .map(|l| l.iter().map(|f| f.file.clone()).collect())
        .unwrap_or_default();
    files.sort_by(|a, b| b.modified_ms.total_cmp(&a.modified_ms));
    files
}

/// The hierarchy: each existing scope's text as one inline segment, then
/// its imports.
fn resolved_of(scopes: &[ScopeFile], imports: &[(Scope, Segment)]) -> Resolved {
    let mut total = 0usize;
    let scopes = Scope::ALL
        .into_iter()
        .map(|scope| {
            let f = scopes
                .iter()
                .find(|f| f.scope == scope)
                .cloned()
                .unwrap_or_else(|| missing(scope));
            let mut segments = Vec::new();
            if f.exists {
                if !f.content.is_empty() {
                    segments.push(Segment {
                        source: "(inline)".into(),
                        content: f.content.clone(),
                        depth: 0.0,
                    });
                }
                segments.extend(
                    imports
                        .iter()
                        .filter(|(s, _)| *s == scope)
                        .map(|(_, g)| g.clone()),
                );
            }
            total += segments
                .iter()
                .map(|g| js_string::len16(&g.content))
                .sum::<usize>();
            ResolvedScope {
                scope,
                path: f.path.unwrap_or_default(),
                exists: f.exists,
                segments,
            }
        })
        .collect();
    Resolved {
        scopes,
        total_chars: total as f64,
    }
}

fn refused<T>(status: u16, error: &str) -> Reply<T> {
    Reply::Failed {
        status,
        error: error.into(),
    }
}

impl MemoryData for FixtureMemoryData {
    fn claude_md(&self, cwd: &str) -> BoxFuture<'static, Result<ClaudeMdRead, String>> {
        self.later(
            Gate::ClaudeMd,
            Call::ClaudeMd {
                cwd: cwd.to_owned(),
            },
            |s| {
                if let Some(e) = &s.claude_md_error {
                    return Err(e.clone());
                }
                Ok(ClaudeMdRead {
                    scopes: s.scopes.clone(),
                    resolved: Some(resolved_of(&s.scopes, &s.imports)),
                })
            },
        )
    }

    fn save_claude_md(&self, scope: Scope, cwd: &str, content: &str) -> BoxFuture<'static, Reply> {
        let text = content.to_owned();
        self.later(
            Gate::Save,
            Call::SaveClaudeMd {
                scope,
                cwd: cwd.to_owned(),
                content: content.to_owned(),
            },
            move |s| {
                if let Some(r) = &s.save_reply {
                    return r.clone();
                }
                match s.scopes.iter_mut().find(|f| f.scope == scope) {
                    Some(f) => {
                        f.exists = true;
                        f.content = text;
                    }
                    None => s.scopes.push(present(scope, &text)),
                }
                Reply::Ok(())
            },
        )
    }

    fn list(&self, kind: Kind, cwd: &str) -> BoxFuture<'static, Result<Listing, String>> {
        self.later(
            Gate::List,
            Call::List {
                kind,
                cwd: cwd.to_owned(),
            },
            move |s| {
                if let Some(e) = &s.list_error {
                    return Err(e.clone());
                }
                Ok(Listing {
                    dir: Some(match kind {
                        Kind::Auto => auto_dir(),
                        Kind::Rules(scope) => rules_dir(scope),
                    }),
                    files: sorted(s.files.get(&kind)),
                })
            },
        )
    }

    fn read(&self, kind: Kind, cwd: &str, name: &str) -> BoxFuture<'static, Option<FileRead>> {
        let n = name.to_owned();
        self.later(
            Gate::Read,
            Call::Read {
                kind,
                cwd: cwd.to_owned(),
                name: name.to_owned(),
            },
            move |s| {
                if s.read_fails {
                    return None;
                }
                s.files
                    .get(&kind)?
                    .iter()
                    .find(|f| f.file.name == n)
                    .map(|f| FileRead {
                        content: f.content.clone(),
                        modified_ms: Some(f.file.modified_ms),
                    })
            },
        )
    }

    fn create(
        &self,
        kind: Kind,
        cwd: &str,
        file: &NewFile,
    ) -> BoxFuture<'static, Reply<Option<String>>> {
        let f = file.clone();
        self.later(
            Gate::Create,
            Call::Create {
                kind,
                cwd: cwd.to_owned(),
                file: file.clone(),
            },
            move |s| {
                if let Some(r) = &s.create_reply {
                    return r.clone();
                }
                let (filename, content) = match &f {
                    NewFile::Memory {
                        filename,
                        type_,
                        name,
                        description,
                        body,
                    } => (
                        filename.clone(),
                        memory_md(name, description, *type_, &iso(s.now_ms), body),
                    ),
                    NewFile::Rule { filename, body } => (filename.clone(), body.clone()),
                };
                if !is_valid_filename(&filename) {
                    return refused(400, "invalid filename");
                }
                let list = s.files.entry(kind).or_default();
                if list.iter().any(|x| x.file.name == filename) {
                    return refused(409, "file already exists");
                }
                let now = s.now_ms;
                let dir = match kind {
                    Kind::Auto => auto_dir(),
                    Kind::Rules(scope) => rules_dir(scope),
                };
                list.push(Stored {
                    file: MdFile {
                        name: filename.clone(),
                        path: format!("{dir}/{filename}"),
                        size: js_string::len16(&content) as f64,
                        modified_ms: now + 1.0,
                        not_loaded: false,
                    },
                    content,
                });
                Reply::Ok(Some(filename))
            },
        )
    }

    fn update(
        &self,
        kind: Kind,
        cwd: &str,
        filename: &str,
        patch: &Patch,
    ) -> BoxFuture<'static, Reply> {
        let (name, p) = (filename.to_owned(), patch.clone());
        self.later(
            Gate::Update,
            Call::Update {
                kind,
                cwd: cwd.to_owned(),
                filename: filename.to_owned(),
                patch: patch.clone(),
            },
            move |s| {
                if let Some(r) = &s.update_reply {
                    return r.clone();
                }
                let now = s.now_ms;
                let Some(f) = s
                    .files
                    .get_mut(&kind)
                    .and_then(|l| l.iter_mut().find(|f| f.file.name == name))
                else {
                    return refused(404, "not found");
                };
                let text = match p {
                    Patch::Rule { body } => body,
                    Patch::Memory {
                        type_,
                        description,
                        body,
                        expected_modified_ms,
                    } => {
                        if let Some(expected) = expected_modified_ms
                            && f.file.modified_ms != expected
                        {
                            return Reply::Stale(types::STALE_MEMORY_ERROR.into());
                        }
                        let Some(old) = parse_frontmatter(&f.content) else {
                            return refused(400, "unparseable frontmatter");
                        };
                        memory_md(
                            &old.name,
                            &description.unwrap_or(old.description),
                            type_.unwrap_or(old.type_),
                            &iso(now),
                            &body.unwrap_or(old.body),
                        )
                    }
                };
                f.file.size = js_string::len16(&text) as f64;
                f.file.modified_ms = now + 2.0;
                f.content = text;
                Reply::Ok(())
            },
        )
    }

    fn delete(&self, kind: Kind, cwd: &str, filename: &str) -> BoxFuture<'static, Reply> {
        let name = filename.to_owned();
        self.later(
            Gate::Delete,
            Call::Delete {
                kind,
                cwd: cwd.to_owned(),
                filename: filename.to_owned(),
            },
            move |s| {
                if let Some(r) = &s.delete_reply {
                    return r.clone();
                }
                let Some(list) = s.files.get_mut(&kind) else {
                    return refused(404, "not found");
                };
                let before = list.len();
                list.retain(|f| f.file.name != name);
                if list.len() == before {
                    refused(404, "not found")
                } else {
                    Reply::Ok(())
                }
            },
        )
    }
}
