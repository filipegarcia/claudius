//! The `/diff` overlay's rules (`components/overlays/DiffOverlay.tsx` and
//! `lib/shared/diff-overlay.ts`): which diff a changed file opens on
//! (`modeFor`), its badge (`statusChar`, `statusLabel`), its label
//! (`displayPath`), the live-refresh token (`diffRefreshToken`), what the
//! body shows, and `createCoalescedRunner`'s queueing (`lib/client/git-poll.ts`).
//! [`crate::view::diff::DiffOverlayView`] draws it, with claudius-git's
//! `DiffViewer`.

use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::poll::next_git_poll_delay_ms;
use claudius_git::types::{DiffPayload, GitFileChange, GitStatusPayload};
use serde_json::Value;

use crate::data::Reply;

/// `<Overlay … width={880} maxHeightVh={82}>`.
pub const WIDTH: f32 = 880.;
pub const MAX_HEIGHT_VH: f32 = 82.;
pub const TITLE: &str = "Uncommitted changes";
pub const SUBTITLE: &str = "/diff";
pub const UNAVAILABLE: &str = "Diff isn't available in this context.";
pub const LOADING: &str = "Loading changes\u{2026}";
pub const NOT_REPO: &str = "This workspace isn't a git repository.";
pub const EMPTY: &str = "No uncommitted changes.";
pub const LOADING_DIFF: &str = "Loading diff\u{2026}";

/// Mirrors `PublicWorkspaceRepo` / `RepoTab` (`DiffOverlay.tsx:35`, CC 2.1.352).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoTab {
    pub id: String,
    pub label: String,
    pub source: String,
}

impl RepoTab {
    /// Tooltip text: `${r.label} — ${REPO_SOURCE_LABEL[r.source] ?? r.source}`
    /// (`DiffOverlay.tsx:333`).
    pub fn tooltip(&self) -> String {
        format!(
            "{} \u{2014} {}",
            self.label,
            repo_source_label(&self.source)
        )
    }
}

/// `REPO_SOURCE_LABEL` (`DiffOverlay.tsx:43-49`): tooltip wording matching the
/// Files page's root groups.
pub fn repo_source_label(source: &str) -> &str {
    match source {
        "primary" => "Workspace root",
        "chat" => "where this chat works",
        "nested" => "inside the workspace root",
        "workspace" => "defaults",
        "settings" => "settings.json",
        "local-settings" => "settings.local.json",
        other => other,
    }
}

/// Parses `GET /api/workspaces/<ws>/git/repos` (`DiffOverlay.tsx:151-158`).
pub fn parse_repos_reply(reply: &Reply) -> Result<Option<Vec<RepoTab>>, String> {
    if !reply.ok() {
        return Err(format!("HTTP {}", reply.status));
    }
    let val = reply.json()?;
    let Some(arr) = val.get("repos").and_then(Value::as_array) else {
        return Ok(None);
    };
    let tabs = arr
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id").and_then(Value::as_str)?.to_owned();
            let label = obj.get("label").and_then(Value::as_str)?.to_owned();
            let source = obj
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            Some(RepoTab { id, label, source })
        })
        .collect();
    Ok(Some(tabs))
}

fn reply_error_text(reply: &Reply) -> String {
    reply
        .json()
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| format!("HTTP {}", reply.status))
}

/// Parses a `git/status` [`Reply`], preserving the HTTP status code on non-OK
/// replies so stale `?repo=` 404s trigger re-listing.
pub fn parse_git_status_reply(reply: &Reply) -> (Result<GitStatusPayload, String>, Option<u16>) {
    if !reply.ok() {
        return (Err(reply_error_text(reply)), Some(reply.status));
    }
    match reply.json() {
        Ok(v) => (
            serde_json::from_value(v).map_err(|e| e.to_string()),
            Some(reply.status),
        ),
        Err(e) => (Err(e), Some(reply.status)),
    }
}

/// Parses a `git/diff` [`Reply`], preserving the HTTP status code on non-OK
/// replies so stale `?repo=` 404s trigger re-listing.
pub fn parse_git_diff_reply(reply: &Reply) -> (Result<DiffPayload, String>, Option<u16>) {
    if !reply.ok() {
        return (Err(reply_error_text(reply)), Some(reply.status));
    }
    match reply.json() {
        Ok(v) => (
            serde_json::from_value(v).map_err(|e| e.to_string()),
            Some(reply.status),
        ),
        Err(e) => (Err(e), Some(reply.status)),
    }
}

/// `modeFor` (diff-overlay.ts:22): untracked, else worktree-first, else
/// staged.
pub fn mode_for(f: &GitFileChange) -> DiffMode {
    if f.untracked {
        DiffMode::Untracked
    } else if f.worktree != " " {
        DiffMode::Worktree
    } else {
        DiffMode::Staged
    }
}

/// `statusChar` (diff-overlay.ts:38): `?` untracked; a staged rename or
/// copy edited again keeps its `R` / `C`; else worktree-first.
pub fn status_char(f: &GitFileChange) -> &str {
    if f.untracked {
        return "?";
    }
    if (f.index == "R" || f.index == "C") && (f.worktree == "M" || f.worktree == "T") {
        return &f.index;
    }
    if f.worktree != " " {
        &f.worktree
    } else {
        &f.index
    }
}

/// `displayPath` (diff-overlay.ts:50): `old → new` for a rename or copy.
pub fn display_path(f: &GitFileChange) -> String {
    let rc = |c: &str| c == "R" || c == "C";
    match &f.old_path {
        Some(old) if !f.untracked && !old.is_empty() && (rc(&f.index) || rc(&f.worktree)) => {
            format!("{old} \u{2192} {}", f.path)
        }
        _ => f.path.clone(),
    }
}

/// `statusLabel` (diff-overlay.ts:72).
pub fn status_label(code: &str) -> &'static str {
    match code {
        "M" => "Modified",
        "A" => "Added",
        "D" => "Deleted",
        "R" => "Renamed",
        "C" => "Copied",
        "U" => "Unmerged",
        "?" => "Untracked",
        "T" => "Type changed",
        _ => "Changed",
    }
}

/// `diffRefreshToken` (diff-overlay.ts:64): `${edits}:${done}`.
pub fn diff_refresh_token(done: impl IntoIterator<Item = bool>) -> String {
    let (mut n, mut d) = (0usize, 0usize);
    for e in done {
        n += 1;
        if e {
            d += 1;
        }
    }
    format!("{n}:{d}")
}

/// One file-list row.
#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub path: String,
    pub mode: DiffMode,
    /// The badge (`code === " " ? "" : code`).
    pub badge: String,
    pub label: String,
    /// `${label} — ${statusLabel(code)}`.
    pub title: String,
    pub selected: bool,
}

/// What the overlay's body shows, in the TS's order.
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Unavailable,
    Loading,
    Error(String),
    NotRepo,
    Empty,
    Files,
}

/// What the diff pane shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Pane {
    Loading,
    Error(String),
    /// `<DiffViewer diff={diff?.diff ?? ""} binary={diff?.binary ?? false}>`.
    Viewer {
        diff: String,
        binary: bool,
    },
}

/// `createCoalescedRunner`'s state: a run in flight, a queued follow-up,
/// and the generation that drops a superseded run's answer (the abort).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runner {
    pub generation: u64,
    pub in_flight: bool,
    pub dirty: bool,
    /// A follow-up's timer is armed.
    pub armed: bool,
}

impl Runner {
    /// A fresh runner (`createCoalescedRunner` runs at once): the
    /// generation to fetch under.
    pub fn restart(&mut self) -> u64 {
        self.generation += 1;
        self.in_flight = true;
        self.dirty = false;
        self.armed = false;
        self.generation
    }

    /// `request()`: starts now when idle (`Some(generation)`); while one is
    /// in flight or armed, marks one follow-up.
    pub fn request(&mut self) -> Option<u64> {
        if self.in_flight || self.armed {
            self.dirty = true;
            return None;
        }
        Some(self.restart())
    }

    /// The run under `generation` settled after `ms`: whether it was the
    /// current one, and the follow-up's delay when one is queued
    /// (`nextGitPollDelayMs(0, duration)`).
    pub fn settled(&mut self, generation: u64, ms: f64) -> (bool, Option<f64>) {
        if generation != self.generation || !self.in_flight {
            return (false, None);
        }
        self.in_flight = false;
        if !self.dirty {
            return (true, None);
        }
        self.armed = true;
        (true, Some(next_git_poll_delay_ms(0., Some(ms))))
    }

    /// The follow-up's timer fired: the generation to fetch under, unless
    /// it was disposed meanwhile.
    pub fn fire(&mut self, generation: u64) -> Option<u64> {
        if generation != self.generation || !self.armed {
            return None;
        }
        Some(self.restart())
    }

    /// `dispose()`: drops the run in flight and the follow-up.
    pub fn dispose(&mut self) {
        self.generation += 1;
        self.in_flight = false;
        self.dirty = false;
        self.armed = false;
    }
}

/// The overlay's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiffModel {
    pub workspace_id: Option<String>,
    pub status: Option<GitStatusPayload>,
    pub status_error: Option<String>,
    pub loading_status: bool,
    pub selected: Option<DiffSelection>,
    pub diff: Option<DiffPayload>,
    pub diff_loading: bool,
    pub diff_error: Option<String>,
    /// `None` = not loaded yet or the repos call failed (fall back to
    /// `status.is_repo` for the not-a-repo message).
    pub repos: Option<Vec<RepoTab>>,
    /// Whether the repos call has landed (either way). Until it has, a
    /// no-`?repo=` status saying "not a repo" waits rather than flashing.
    pub repos_settled: bool,
    /// Generation for `git/repos` fetches (guards stale answers and bumps on 404).
    pub repos_generation: u64,
    /// User-picked repo id (`None` = server default / primary root).
    pub picked_repo: Option<String>,
    /// The folder of the chat, when that isn't in the workspace: shown first
    /// (GF513).
    pub chat_repo: Option<String>,
    /// The server doesn't know that folder (any more).
    chat_gone: bool,
    pub status_runner: Runner,
    pub diff_runner: Runner,
    /// The refresh token each runner last covered.
    pub status_token: String,
    pub diff_token: String,
}

/// A fetch the model asks the view to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    Repos {
        ws: String,
        generation: u64,
    },
    Status {
        ws: String,
        repo: Option<String>,
        generation: u64,
    },
    Diff {
        ws: String,
        repo: Option<String>,
        sel: DiffSelection,
        generation: u64,
    },
}

impl DiffModel {
    /// The overlay as it opens over `workspace_id` (`null` disables the
    /// fetch), with the refresh token it opens under, and the initial fetches
    /// (`git/repos` + `git/status`) to start.
    pub fn open(workspace_id: Option<String>, token: &str) -> (Self, Vec<Fetch>) {
        let mut m = DiffModel {
            workspace_id: workspace_id.clone(),
            // `useState(true)`.
            loading_status: true,
            status_token: token.to_owned(),
            diff_token: token.to_owned(),
            ..Default::default()
        };
        let mut out = Vec::new();
        if let Some(ws) = workspace_id {
            m.repos_generation = 1;
            out.push(Fetch::Repos {
                ws: ws.clone(),
                generation: m.repos_generation,
            });
            out.push(Fetch::Status {
                ws,
                repo: None,
                generation: m.status_runner.restart(),
            });
        }
        (m, out)
    }

    /// When the workspace folder isn't a repo itself (`!repos.some(r => r.id === "primary")`),
    /// auto-pick the first listed repo (`DiffOverlay.tsx:112-113`).
    pub fn first_repo_when_primary_is_not(&self) -> Option<&str> {
        let repos = self.repos.as_deref()?;
        if repos.is_empty() || repos.iter().any(|r| r.id == "primary") {
            return None;
        }
        Some(repos[0].id.as_str())
    }

    /// The `?repo=` id sent on status/diff fetches (`None` for primary root
    /// default; `DiffOverlay.tsx:114`).
    pub fn query_repo(&self) -> Option<&str> {
        self.picked_repo
            .as_deref()
            .or(self.chat_repo.as_deref())
            .or_else(|| self.first_repo_when_primary_is_not())
    }

    /// The active tab id (`DiffOverlay.tsx:115`).
    pub fn active_repo_id(&self) -> Option<&str> {
        self.query_repo().or_else(|| {
            self.repos
                .as_deref()
                .and_then(|r| r.first())
                .map(|r| r.id.as_str())
        })
    }

    /// Whether no repository exists anywhere (`DiffOverlay.tsx:302`).
    pub fn no_repos(&self) -> bool {
        self.repos.as_deref().is_none_or(|rs| rs.is_empty())
    }

    /// Whether to show the repository tab strip (`DiffOverlay.tsx:306-308`):
    /// more than one repo, OR a single repo that isn't `"primary"`.
    pub fn show_repo_strip(&self) -> bool {
        self.workspace_id.is_some()
            && self.repos.as_deref().is_some_and(|rs| {
                !rs.is_empty() && (rs.len() > 1 || self.active_repo_id() != Some("primary"))
            })
    }

    /// The chat works in `folder`, outside of the workspace.
    pub fn of_chat(&mut self, folder: String) -> Vec<Fetch> {
        self.chat_repo = Some(folder);
        self.reset_for_repo_switch()
    }

    fn reset_for_repo_switch(&mut self) -> Vec<Fetch> {
        self.status = None;
        self.status_error = None;
        self.loading_status = self.workspace_id.is_some();
        self.selected = None;
        self.diff = None;
        self.diff_error = None;
        self.diff_loading = false;
        self.diff_runner.dispose();
        let Some(ws) = self.workspace_id.clone() else {
            return Vec::new();
        };
        let repo = self.query_repo().map(str::to_owned);
        vec![Fetch::Status {
            ws,
            repo,
            generation: self.status_runner.restart(),
        }]
    }

    /// The `git/repos` fetch under `generation` settled (`DiffOverlay.tsx:155-168`).
    pub fn repos_settled(
        &mut self,
        generation: u64,
        r: Result<Option<Vec<RepoTab>>, String>,
    ) -> Vec<Fetch> {
        if generation != self.repos_generation {
            return Vec::new();
        }
        let prev_query = self.query_repo().map(str::to_owned);
        self.repos_settled = true;
        if let Ok(mut list) = r {
            if self.chat_gone {
                self.chat_repo = None;
            }
            if let (Some(chat), Some(list)) = (&self.chat_repo, &mut list) {
                let tab = RepoTab {
                    id: chat.clone(),
                    label: "Worktree".to_owned(),
                    source: "chat".to_owned(),
                };
                list.insert(0, tab);
            }
            self.repos = list;
            // Re-list after a 404: forget a pick that's no longer offered.
            if let Some(cur) = self.picked_repo.as_deref() {
                let still_there = self
                    .repos
                    .as_deref()
                    .is_some_and(|rs| rs.iter().any(|r| r.id == cur));
                if !still_there {
                    self.picked_repo = None;
                }
            }
        }
        let next_query = self.query_repo().map(str::to_owned);
        if prev_query != next_query {
            self.reset_for_repo_switch()
        } else {
            Vec::new()
        }
    }

    /// A repository tab click (`DiffOverlay.tsx:334-336`).
    pub fn pick_repo(&mut self, repo_id: &str) -> Vec<Fetch> {
        if self.active_repo_id() == Some(repo_id) {
            return Vec::new();
        }
        let prev_query = self.query_repo().map(str::to_owned);
        self.picked_repo = Some(repo_id.to_owned());
        let next_query = self.query_repo().map(str::to_owned);
        if prev_query != next_query {
            self.reset_for_repo_switch()
        } else {
            Vec::new()
        }
    }

    fn diff_fetch(&mut self) -> Vec<Fetch> {
        match (&self.workspace_id, &self.selected) {
            (Some(ws), Some(sel)) => vec![Fetch::Diff {
                ws: ws.clone(),
                repo: self.query_repo().map(str::to_owned),
                sel: sel.clone(),
                generation: self.diff_runner.restart(),
            }],
            _ => Vec::new(),
        }
    }

    /// `setSelected`: a new key resets the pane (`setDiff(null)`, loading)
    /// and starts its runner; the same key re-runs the fetch in place.
    pub fn select(&mut self, path: &str, mode: DiffMode) -> Vec<Fetch> {
        let sel = DiffSelection::new(path, mode);
        if self.selected.as_ref() != Some(&sel) {
            self.selected = Some(sel);
            self.diff = None;
            self.diff_error = None;
            self.diff_loading = self.workspace_id.is_some();
        }
        self.diff_token = self.status_token.clone();
        self.diff_fetch()
    }

    /// The status fetch under `generation` settled after `ms`. The first
    /// changed file is selected when nothing is. Returns the fetches to
    /// start, and the follow-up's delay.
    pub fn status_settled(
        &mut self,
        generation: u64,
        ms: f64,
        r: Result<GitStatusPayload, String>,
    ) -> (Vec<Fetch>, Option<f64>) {
        self.status_settled_with_http(generation, ms, r, None)
    }

    /// Like [`Self::status_settled`], also handling a 404 on a `?repo=` fetch
    /// by re-listing `git/repos` (`DiffOverlay.tsx:201`).
    pub fn status_settled_with_http(
        &mut self,
        generation: u64,
        ms: f64,
        r: Result<GitStatusPayload, String>,
        http_status: Option<u16>,
    ) -> (Vec<Fetch>, Option<f64>) {
        let (current, follow) = self.status_runner.settled(generation, ms);
        if !current {
            return (Vec::new(), None);
        }
        let mut out = Vec::new();
        match r {
            Ok(p) => {
                let first = p.files.first().cloned();
                self.status = Some(p);
                if self.selected.is_none()
                    && let Some(f) = first
                {
                    out = self.select(&f.path, mode_for(&f));
                }
            }
            Err(e) => {
                if http_status == Some(404)
                    && self.query_repo().is_some()
                    && let Some(ws) = self.workspace_id.clone()
                {
                    self.chat_gone |= self.query_repo() == self.chat_repo.as_deref();
                    self.repos_generation += 1;
                    out.push(Fetch::Repos {
                        ws,
                        generation: self.repos_generation,
                    });
                }
                self.status_error = Some(e);
            }
        }
        self.loading_status = false;
        (out, follow)
    }

    /// The diff fetch under `generation` settled after `ms`.
    pub fn diff_settled(
        &mut self,
        generation: u64,
        ms: f64,
        r: Result<DiffPayload, String>,
    ) -> Option<f64> {
        self.diff_settled_with_http(generation, ms, r, None).1
    }

    /// Like [`Self::diff_settled`], also handling a 404 on a `?repo=` fetch
    /// by re-listing `git/repos` (`DiffOverlay.tsx:258`).
    pub fn diff_settled_with_http(
        &mut self,
        generation: u64,
        ms: f64,
        r: Result<DiffPayload, String>,
        http_status: Option<u16>,
    ) -> (Vec<Fetch>, Option<f64>) {
        let (current, follow) = self.diff_runner.settled(generation, ms);
        if !current {
            return (Vec::new(), None);
        }
        let mut out = Vec::new();
        match r {
            Ok(p) => self.diff = Some(p),
            Err(e) => {
                if http_status == Some(404)
                    && self.query_repo().is_some()
                    && let Some(ws) = self.workspace_id.clone()
                {
                    self.chat_gone |= self.query_repo() == self.chat_repo.as_deref();
                    self.repos_generation += 1;
                    out.push(Fetch::Repos {
                        ws,
                        generation: self.repos_generation,
                    });
                }
                self.diff_error = Some(e);
            }
        }
        self.diff_loading = false;
        (out, follow)
    }

    /// A follow-up's timer fired.
    pub fn fire_status(&mut self, generation: u64) -> Vec<Fetch> {
        match (&self.workspace_id, self.status_runner.fire(generation)) {
            (Some(ws), Some(generation)) => vec![Fetch::Status {
                ws: ws.clone(),
                repo: self.query_repo().map(str::to_owned),
                generation,
            }],
            _ => Vec::new(),
        }
    }

    pub fn fire_diff(&mut self, generation: u64) -> Vec<Fetch> {
        match (
            &self.workspace_id,
            &self.selected,
            self.diff_runner.fire(generation),
        ) {
            (Some(ws), Some(sel), Some(generation)) => vec![Fetch::Diff {
                ws: ws.clone(),
                repo: self.query_repo().map(str::to_owned),
                sel: sel.clone(),
                generation,
            }],
            _ => Vec::new(),
        }
    }

    /// `refreshToken` changed: each runner whose token it hasn't covered
    /// asks for a refresh (coalesced behind a running fetch).
    pub fn refresh(&mut self, token: &str) -> Vec<Fetch> {
        let mut out = Vec::new();
        let repo = self.query_repo().map(str::to_owned);
        if self.status_token != token {
            self.status_token = token.to_owned();
            if let Some(ws) = &self.workspace_id
                && let Some(generation) = self.status_runner.request()
            {
                out.push(Fetch::Status {
                    ws: ws.clone(),
                    repo: repo.clone(),
                    generation,
                });
            }
        }
        if self.diff_token != token {
            self.diff_token = token.to_owned();
            if let (Some(ws), Some(sel)) = (&self.workspace_id, &self.selected)
                && let Some(generation) = self.diff_runner.request()
            {
                out.push(Fetch::Diff {
                    ws: ws.clone(),
                    repo,
                    sel: sel.clone(),
                    generation,
                });
            }
        }
        out
    }

    /// The body's branch (`DiffOverlay.tsx:352-366`).
    pub fn body(&self) -> Body {
        if self.workspace_id.is_none() {
            return Body::Unavailable;
        }
        if self.loading_status
            || (self.status.as_ref().is_some_and(|s| !s.is_repo) && !self.repos_settled)
        {
            return Body::Loading;
        }
        if let Some(e) = self.status_error.as_ref().filter(|e| !e.is_empty()) {
            return Body::Error(e.clone());
        }
        match &self.status {
            Some(s) if !s.is_repo && self.no_repos() => Body::NotRepo,
            Some(s) if !s.files.is_empty() => Body::Files,
            _ => Body::Empty,
        }
    }

    /// The file list.
    pub fn rows(&self) -> Vec<FileRow> {
        let Some(s) = &self.status else {
            return Vec::new();
        };
        s.files
            .iter()
            .map(|f| {
                let mode = mode_for(f);
                let code = status_char(f).to_owned();
                let label = display_path(f);
                FileRow {
                    path: f.path.clone(),
                    mode,
                    title: format!("{label} \u{2014} {}", status_label(&code)),
                    badge: if code == " " { String::new() } else { code },
                    label,
                    selected: self
                        .selected
                        .as_ref()
                        .is_some_and(|s| s.path == f.path && s.mode == mode),
                }
            })
            .collect()
    }

    /// The diff pane's branch.
    pub fn pane(&self) -> Pane {
        if self.diff_loading {
            return Pane::Loading;
        }
        if let Some(e) = self.diff_error.as_ref().filter(|e| !e.is_empty()) {
            return Pane::Error(e.clone());
        }
        let d = self.diff.clone().unwrap_or_default();
        Pane::Viewer {
            diff: d.diff,
            binary: d.binary,
        }
    }
}
