//! The page's rules, pure: `ClaudiusReleases` (app/release-notes/page.tsx)
//! over `useReleaseNotes` (lib/client/whats-new.ts), and what
//! `ReleaseNoteSection` (components/updater/ReleaseNoteSection.tsx) prints
//! for one release.

use chrono::{Datelike as _, Local};

use crate::notes::{ReleaseNote, compare_versions, filter_release_notes, is_new_since};

/// `PAGE_SIZE`: releases per "Show older releases" step.
pub const PAGE_SIZE: usize = 25;

/// `ReleaseNotesState`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notes {
    Loading,
    Ready(Vec<ReleaseNote>),
    /// The file couldn't be read: a non-ok answer (404: the build shipped
    /// without notes), a failed request, or a body that isn't JSON.
    Unavailable,
}

/// One mount of `ClaudiusReleases`: the notes and the three `useState`s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasesPage {
    pub notes: Notes,
    /// `limit`: how many listed releases show.
    pub limit: usize,
    /// `showMaintenance`.
    pub show_maintenance: bool,
    /// `query`: search filter (CC 2.1.345).
    pub query: String,
}

impl Default for ReleasesPage {
    fn default() -> Self {
        ReleasesPage {
            notes: Notes::Loading,
            limit: PAGE_SIZE,
            show_maintenance: false,
            query: String::new(),
        }
    }
}

impl ReleasesPage {
    /// A new mount: loading, the first page, maintenance releases hidden.
    pub fn new() -> Self {
        Self::default()
    }

    /// `loadReleaseNotes()` settled: the notes, or `None` for a rejection.
    pub fn loaded(&mut self, notes: Option<Vec<ReleaseNote>>) {
        self.notes = match notes {
            Some(n) => Notes::Ready(n),
            None => Notes::Unavailable,
        };
    }

    /// `state.notes` (`all`), when ready.
    pub fn all(&self) -> &[ReleaseNote] {
        match &self.notes {
            Notes::Ready(n) => n,
            _ => &[],
        }
    }

    /// `all.filter((n) => n.shown === 0).length`.
    pub fn maintenance(&self) -> usize {
        self.all().iter().filter(|n| n.shown == 0).count()
    }

    /// `searching = query.trim() !== ""`.
    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// `listed`: when searching, literal-substring matches across all
    /// releases (including maintenance); otherwise every release with "Show
    /// maintenance" on, else the ones with user-facing changes.
    pub fn listed(&self) -> Vec<&ReleaseNote> {
        if self.searching() {
            filter_release_notes(self.all(), &self.query)
        } else if self.show_maintenance {
            self.all().iter().collect()
        } else {
            self.all().iter().filter(|n| n.shown > 0).collect()
        }
    }

    /// `all.filter((n) => n.shown > 0 && isNewSince(n.tag, since, current)).length`.
    pub fn new_count(&self, since: Option<&str>, current: &str) -> usize {
        self.all()
            .iter()
            .filter(|n| n.shown > 0 && is_new_since(&n.tag, since, current))
            .count()
    }

    /// `visible = listed.slice(0, limit)`.
    pub fn visible(&self) -> Vec<&ReleaseNote> {
        let mut v = self.listed();
        v.truncate(self.limit);
        v
    }

    /// `listed.length - visible.length`: what "Show older releases" adds up
    /// to (0: no button).
    pub fn more(&self) -> usize {
        self.listed().len().saturating_sub(self.limit)
    }

    /// "Show older releases": `setLimit((n) => n + PAGE_SIZE)`.
    pub fn show_more(&mut self) {
        self.limit += PAGE_SIZE;
    }

    /// The maintenance checkbox (`limit` stays).
    pub fn set_show_maintenance(&mut self, on: bool) {
        self.show_maintenance = on;
    }

    /// Search input `onChange`: updates `query` and resets `limit` to `PAGE_SIZE`.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.limit = PAGE_SIZE;
    }
}

/// `n === 1 ? one : many`.
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `{all.length} {release|releases} bundled with this build`.
pub fn summary(all: usize) -> String {
    format!(
        "{} bundled with this build",
        plural(all, "release", "releases")
    )
}

/// `{listed.length} of {all.length} {release|releases} match` (CC 2.1.345).
pub fn search_summary(matched: usize, all: usize) -> String {
    format!("{matched} of {} match", plural(all, "release", "releases"))
}

/// `{newCount} new since your last update (v{since})` (CC 2.1.345).
pub fn new_since_summary(new_count: usize, since: &str) -> String {
    format!(
        "{new_count} new since your last update (v{})",
        since.strip_prefix('v').unwrap_or(since)
    )
}

/// `No releases match “{query.trim()}”.` (CC 2.1.345).
pub fn no_matches_label(query: &str) -> String {
    format!("No releases match \u{201c}{}\u{201d}.", query.trim())
}

/// `Show {maintenance} maintenance {release|releases}`.
pub fn maintenance_label(n: usize) -> String {
    format!(
        "Show {n} maintenance {}",
        if n == 1 { "release" } else { "releases" }
    )
}

/// `Show older releases ({n} more)`.
pub fn more_label(n: usize) -> String {
    format!("Show older releases ({n} more)")
}

/// `+{hidden} internal {change|changes}`, shown under a release with
/// user-facing changes when some were left out.
pub fn hidden_label(note: &ReleaseNote) -> Option<String> {
    let hidden = note.hidden();
    (note.shown > 0 && hidden > 0).then(|| {
        format!(
            "+{hidden} internal {}",
            if hidden == 1 { "change" } else { "changes" }
        )
    })
}

/// `` `v${CLAUDIUS_VERSION}` ``'s release is the "this version" one.
pub fn is_current(note: &ReleaseNote, current_tag: &str) -> bool {
    compare_versions(&note.tag, current_tag) == 0
}

/// `Every commit in ${tag} on GitHub`: the Diff link's title.
pub fn diff_title(note: &ReleaseNote) -> String {
    format!("Every commit in {} on GitHub", note.tag)
}

/// `formatReleaseDate(iso)`: `new Date(iso)` in local time as
/// `toLocaleDateString(undefined, {year: "numeric", month: "short", day:
/// "numeric"})` (en-US: `Nov 18, 2026`), or `""` for an invalid date.
pub fn format_release_date(iso: &str) -> String {
    format_release_date_in(iso, &Local)
}

/// [`format_release_date`] in `tz` (tests pin one).
pub fn format_release_date_in<Tz: chrono::TimeZone>(iso: &str, tz: &Tz) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let Some(ms) = claudius_core::js_date::date_parse(iso) else {
        return String::new();
    };
    match tz.timestamp_millis_opt(ms).single() {
        Some(t) => format!("{} {}", t.format("%b %-d,"), era_year(t.year())),
        None => String::new(),
    }
}

/// The year as en-US prints it: unpadded, and before year 1 the era's
/// year with no era (proleptic year 0 prints `1`, -1 prints `2`).
fn era_year(y: i32) -> i64 {
    if y > 0 {
        i64::from(y)
    } else {
        1 - i64::from(y)
    }
}

/// [`format_release_date_in`] at a fixed offset from UTC, in seconds east.
pub fn format_release_date_at(iso: &str, east_secs: i32) -> String {
    match chrono::FixedOffset::east_opt(east_secs) {
        Some(tz) => format_release_date_in(iso, &tz),
        None => String::new(),
    }
}
