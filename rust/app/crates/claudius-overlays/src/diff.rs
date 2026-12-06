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
    pub status_runner: Runner,
    pub diff_runner: Runner,
    /// The refresh token each runner last covered.
    pub status_token: String,
    pub diff_token: String,
}

/// A fetch the model asks the view to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    Status {
        ws: String,
        generation: u64,
    },
    Diff {
        ws: String,
        sel: DiffSelection,
        generation: u64,
    },
}

impl DiffModel {
    /// The overlay as it opens over `workspace_id` (`null` disables the
    /// fetch), with the refresh token it opens under, and the status fetch
    /// to start.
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
            out.push(Fetch::Status {
                ws,
                generation: m.status_runner.restart(),
            });
        }
        (m, out)
    }

    fn diff_fetch(&mut self) -> Vec<Fetch> {
        match (&self.workspace_id, &self.selected) {
            (Some(ws), Some(sel)) => vec![Fetch::Diff {
                ws: ws.clone(),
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
            Err(e) => self.status_error = Some(e),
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
        let (current, follow) = self.diff_runner.settled(generation, ms);
        if !current {
            return None;
        }
        match r {
            Ok(p) => self.diff = Some(p),
            Err(e) => self.diff_error = Some(e),
        }
        self.diff_loading = false;
        follow
    }

    /// A follow-up's timer fired.
    pub fn fire_status(&mut self, generation: u64) -> Vec<Fetch> {
        match (&self.workspace_id, self.status_runner.fire(generation)) {
            (Some(ws), Some(generation)) => vec![Fetch::Status {
                ws: ws.clone(),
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
        if self.status_token != token {
            self.status_token = token.to_owned();
            if let Some(ws) = &self.workspace_id
                && let Some(generation) = self.status_runner.request()
            {
                out.push(Fetch::Status {
                    ws: ws.clone(),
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
                    sel: sel.clone(),
                    generation,
                });
            }
        }
        out
    }

    /// The body's branch.
    pub fn body(&self) -> Body {
        if self.workspace_id.is_none() {
            return Body::Unavailable;
        }
        if self.loading_status {
            return Body::Loading;
        }
        if let Some(e) = self.status_error.as_ref().filter(|e| !e.is_empty()) {
            return Body::Error(e.clone());
        }
        match &self.status {
            Some(s) if !s.is_repo => Body::NotRepo,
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
