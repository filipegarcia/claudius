//! The worktree picker's rules (`WorktreesOverlay.tsx`, `/worktrees`): the
//! listing it fetches for the session's cwd, Refresh, its loading / error
//! / empty states, each worktree's row and what "Open session" hands the
//! host (ChatSurface's `onOpen`: close, `createSessionAt(path)`, the
//! toast). [`crate::view::worktrees::WorktreesOverlayView`] draws it.

use serde_json::Value;

use crate::data::{Fetched, OverlayRequest};
use crate::js;

/// `<Overlay title="Git worktrees" width={640}>`.
pub const TITLE: &str = "Git worktrees";
pub const WIDTH: f32 = 640.;
/// The strip under the header (WorktreesOverlay.tsx:69-70).
pub const INTRO: &str = "Pick a worktree to open a fresh chat session in that path. Useful for parallel branches: each worktree has its own checkout, so Claude won't fight your other workflows.";
pub const REFRESH: &str = "Refresh";
pub const LOADING: &str = "Loading…";
/// The empty state, around its `<code>` (WorktreesOverlay.tsx:87).
pub const EMPTY_LEAD: &str = "No worktrees found. Create one with ";
pub const EMPTY_CODE: &str = "git worktree add ../path branch";
pub const EMPTY_TAIL: &str = ".";
/// A row's button and the current one's badge.
pub const OPEN: &str = "Open session";
pub const CURRENT: &str = "current";

/// The header's subtitle (WorktreesOverlay.tsx:64).
pub fn subtitle(cwd: Option<&str>) -> String {
    match cwd.filter(|c| !c.is_empty()) {
        Some(c) => format!("Repo: {c}"),
        None => "No active session cwd".to_owned(),
    }
}

/// The host's toast once a worktree opens (ChatSurface.tsx:3087).
pub fn opened_toast(path: &str) -> String {
    format!("New session in {path}")
}

/// One `git worktree list --porcelain` entry (`Worktree`, worktrees.ts).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

impl Worktree {
    /// An entry of the reply's `worktrees`: the strings the row prints
    /// (`w.branch && …`: an empty one is absent), the flags by JS
    /// truthiness.
    pub fn of(v: &Value) -> Worktree {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let flag = |k: &str| v.get(k).is_some_and(truthy);
        Worktree {
            path: v
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            head: text("head"),
            branch: text("branch"),
            detached: flag("detached"),
            bare: flag("bare"),
            locked: flag("locked"),
            prunable: flag("prunable"),
        }
    }

    /// `w.head.slice(0, 8)`: the first 8 UTF-16 units.
    pub fn short_head(&self) -> Option<String> {
        self.head.as_deref().map(|h| {
            let units = js::units(h);
            String::from_utf16_lossy(&units[..units.len().min(8)])
        })
    }
}

/// JS truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0. && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `err.message` of an `Error`: `String(err)` without its `TypeError: `
/// name.
fn message_of(rejection: &str) -> String {
    rejection
        .strip_prefix("TypeError: ")
        .unwrap_or(rejection)
        .to_owned()
}

/// What the listing's promise chain leaves (WorktreesOverlay.tsx:38-49).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    /// `setWorktrees(d.worktrees); setError(null)`.
    Worktrees(Vec<Worktree>),
    /// `setError(err.message)`: `HTTP <status>` for a non-2xx, the
    /// `SyntaxError`'s message for a body that isn't JSON, `fetch`'s.
    Error(String),
}

/// The listing's answer as the component reads it. A 2xx whose
/// `worktrees` isn't an array lists none (the TS would throw rendering
/// `undefined.length`).
pub fn listed(fetched: &Fetched) -> Listed {
    let reply = match fetched {
        Err(e) => return Listed::Error(message_of(e)),
        Ok(r) => r,
    };
    if !reply.ok() {
        return Listed::Error(format!("HTTP {}", reply.status));
    }
    match reply.json() {
        Err(e) => Listed::Error(e),
        // `null.worktrees` throws: its message.
        Ok(Value::Null) => {
            Listed::Error("Cannot read properties of null (reading 'worktrees')".into())
        }
        Ok(d) => Listed::Worktrees(match d.get("worktrees") {
            Some(Value::Array(items)) => items.iter().map(Worktree::of).collect(),
            _ => Vec::new(),
        }),
    }
}

/// One row as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeRow {
    pub worktree: Worktree,
    /// `w.path === cwd`: the accent border, the "current" badge, and
    /// "Open session" disabled.
    pub current: bool,
}

/// The overlay's state (`worktrees`, `loading`, `error`, the refetch
/// trigger).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreesModel {
    cwd: Option<String>,
    worktrees: Vec<Worktree>,
    loading: bool,
    error: Option<String>,
    /// The fetch out now (the effect's run); an older one's answer is
    /// aborted (`controller.abort()`), so ignored.
    generation: u64,
}

impl WorktreesModel {
    /// The overlay as it mounts, over the session's cwd.
    pub fn new(cwd: Option<&str>) -> Self {
        WorktreesModel {
            cwd: cwd.map(str::to_owned),
            worktrees: Vec::new(),
            loading: true,
            error: None,
            generation: 0,
        }
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn worktrees(&self) -> &[Worktree] {
        &self.worktrees
    }

    /// The session's cwd came or changed under the open overlay (GF290).
    pub fn set_cwd(&mut self, cwd: Option<&str>) {
        self.cwd = cwd.map(str::to_owned);
        self.loading = true;
    }

    /// The effect's run (as it mounts, and after each Refresh): the
    /// listing to fetch and its generation, or `None` without a cwd
    /// (`if (!cwd) return`: "Loading…" stays, WorktreesOverlay.tsx:34).
    pub fn fetch(&mut self) -> Option<(u64, OverlayRequest)> {
        let cwd = self.cwd.clone().filter(|c| !c.is_empty())?;
        self.generation += 1;
        Some((self.generation, OverlayRequest::Worktrees { cwd }))
    }

    /// Refresh (`refresh()`, WorktreesOverlay.tsx:56-59): loading again,
    /// and the effect runs again (aborting the fetch still out).
    pub fn refresh(&mut self) -> Option<(u64, OverlayRequest)> {
        self.loading = true;
        self.fetch()
    }

    /// A fetch settled; an aborted one (an older generation) changes
    /// nothing. An error keeps the list it had (only a success clears the
    /// error); `loading` ends either way (the `finally`).
    pub fn on_listed(&mut self, generation: u64, fetched: &Fetched) -> bool {
        if generation != self.generation {
            return false;
        }
        match listed(fetched) {
            Listed::Worktrees(w) => {
                self.worktrees = w;
                self.error = None;
            }
            Listed::Error(e) => self.error = Some(e),
        }
        self.loading = false;
        true
    }

    /// The empty state: `!loading && worktrees.length === 0 && !error`.
    pub fn empty(&self) -> bool {
        !self.loading && self.worktrees.is_empty() && self.error.is_none()
    }

    /// The rows (drawn under the states, even while loading or after an
    /// error).
    pub fn rows(&self) -> Vec<WorktreeRow> {
        self.worktrees
            .iter()
            .map(|w| WorktreeRow {
                current: Some(w.path.as_str()) == self.cwd.as_deref(),
                worktree: w.clone(),
            })
            .collect()
    }

    /// A row's "Open session": the path to open, unless it's the current
    /// one (`disabled={w.path === cwd}`).
    pub fn open(&self, path: &str) -> Option<String> {
        let row = self.worktrees.iter().find(|w| w.path == path)?;
        (Some(row.path.as_str()) != self.cwd.as_deref()).then(|| row.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{FAILED_TO_FETCH, Reply};
    use crate::fixture::demo_worktrees;
    use serde_json::json;

    fn ok(v: Value) -> Fetched {
        Ok(Reply::json_ok(&v))
    }

    #[test]
    fn the_subtitle_names_the_repo_or_says_there_is_no_cwd() {
        // WorktreesOverlay.tsx:64, `cwd ? … : …` (an empty cwd is falsy).
        assert_eq!(subtitle(Some("/demo")), "Repo: /demo");
        assert_eq!(subtitle(None), "No active session cwd");
        assert_eq!(subtitle(Some("")), "No active session cwd");
        assert_eq!(opened_toast("/w/x"), "New session in /w/x");
    }

    #[test]
    fn an_entry_reads_its_strings_and_flags_by_truthiness() {
        let w = Worktree::of(&json!({
            "path": "/r", "head": "0123456789abcdef", "branch": "",
            "detached": 1, "bare": false, "locked": "yes", "prunable": null
        }));
        assert_eq!(w.path, "/r");
        assert_eq!(w.branch, None, "`w.branch &&`");
        assert!(w.detached && w.locked && !w.bare && !w.prunable);
        // `w.head.slice(0, 8)`.
        assert_eq!(w.short_head().as_deref(), Some("01234567"));
        let short = Worktree::of(&json!({"path": "/s", "head": "abc"}));
        assert_eq!(short.short_head().as_deref(), Some("abc"));
        assert_eq!(Worktree::of(&json!({"path": "/s"})).short_head(), None);
        // UTF-16 units: an astral character counts two.
        let astral = Worktree::of(&json!({"path": "/s", "head": "1234567😀9"}));
        assert_eq!(astral.short_head().as_deref(), Some("1234567\u{fffd}"));
        // Numbers: 0 / NaN-free JSON.
        assert!(!Worktree::of(&json!({"locked": 0})).locked);
        assert!(Worktree::of(&json!({"locked": [], "bare": {}})).locked);
    }

    #[test]
    fn the_listing_reads_res_ok_then_the_json() {
        // WorktreesOverlay.tsx:38-49.
        let Listed::Worktrees(w) = listed(&ok(demo_worktrees())) else {
            panic!("worktrees")
        };
        assert_eq!(w.len(), 4);
        assert_eq!(w[1].branch.as_deref(), Some("feat/search-ui"));
        let bad = Ok(Reply {
            status: 400,
            body: r#"{"error":"unknown cwd"}"#.into(),
        });
        assert_eq!(listed(&bad), Listed::Error("HTTP 400".into()));
        assert_eq!(
            listed(&Err(FAILED_TO_FETCH.into())),
            Listed::Error("Failed to fetch".into())
        );
        let html = Ok(Reply {
            status: 200,
            body: "<!DOCTYPE html>".into(),
        });
        let Listed::Error(e) = listed(&html) else {
            panic!("error")
        };
        assert!(e.contains("is not valid JSON"), "{e}");
        assert_eq!(listed(&ok(json!({"cwd": "/r"}))), Listed::Worktrees(vec![]));
        assert_eq!(
            listed(&ok(Value::Null)),
            Listed::Error("Cannot read properties of null (reading 'worktrees')".into())
        );
        assert_eq!(message_of("plain"), "plain");
    }

    #[test]
    fn without_a_cwd_nothing_is_fetched_and_loading_stays() {
        // WorktreesOverlay.tsx:34, `if (!cwd) return`.
        let mut m = WorktreesModel::new(None);
        assert_eq!(m.fetch(), None);
        assert!(m.loading());
        assert!(!m.empty());
        assert_eq!(m.refresh(), None);
        assert!(m.loading());
        let mut e = WorktreesModel::new(Some(""));
        assert_eq!(e.fetch(), None);
    }

    #[test]
    fn the_listing_loads_marks_the_current_one_and_opens_the_others() {
        let mut m = WorktreesModel::new(Some("/demo"));
        assert_eq!(m.cwd(), Some("/demo"));
        let (g, req) = m.fetch().unwrap();
        assert_eq!(
            req,
            OverlayRequest::Worktrees {
                cwd: "/demo".into()
            }
        );
        assert!(m.on_listed(g, &ok(demo_worktrees())));
        assert!(!m.loading() && m.error().is_none() && !m.empty());
        let rows = m.rows();
        assert_eq!(rows.iter().filter(|r| r.current).count(), 1);
        assert!(rows[0].current);
        assert_eq!(m.open("/demo"), None, "the current one is disabled");
        assert_eq!(
            m.open("/tmp/demo-bisect").as_deref(),
            Some("/tmp/demo-bisect")
        );
        assert_eq!(m.open("/elsewhere"), None);
        assert_eq!(m.worktrees().len(), 4);
    }

    #[test]
    fn refresh_aborts_the_fetch_out_and_an_error_keeps_the_list() {
        let mut m = WorktreesModel::new(Some("/demo"));
        let (g1, _) = m.fetch().unwrap();
        assert!(m.on_listed(g1, &ok(demo_worktrees())));
        // Refresh: loading again; the old fetch's late answer is dropped.
        let (g2, _) = m.refresh().unwrap();
        assert!(m.loading());
        let (g3, _) = m.refresh().unwrap();
        assert!(!m.on_listed(g2, &ok(json!({"worktrees": []}))));
        assert!(m.loading());
        assert_eq!(m.worktrees().len(), 4);
        // The error shows over the list it had.
        assert!(m.on_listed(g3, &Err(FAILED_TO_FETCH.into())));
        assert_eq!(m.error(), Some("Failed to fetch"));
        assert_eq!(m.rows().len(), 4);
        assert!(!m.loading() && !m.empty());
        // Refreshing keeps the error showing until a success clears it.
        let (g4, _) = m.refresh().unwrap();
        assert_eq!(m.error(), Some("Failed to fetch"));
        assert!(m.on_listed(g4, &ok(json!({"worktrees": []}))));
        assert_eq!(m.error(), None);
        assert!(m.empty());
    }
}
