//! `lib/shared/release-notes.ts`: the release history every build ships
//! with (`public/release-notes.json`, written by `scripts/release-notes.mjs`)
//! as one [`ReleaseNote`] per release, classified by the same
//! `buildReleaseChangelog` the update modal uses (claudius-core's port in
//! `updater::release_changelog`), and the post-update "What's new"
//! decision ([`decide_whats_new`], [`later_version`]).
//!
//! The file is read as `res.json()` gives it (any JSON value), defensively:
//! what the TS's guards drop is dropped here, in the same order.

use claudius_agent::js;
use claudius_core::updater::release_changelog::{self, Commit};
use serde::Deserialize;
use serde_json::{Map, Value};

/// `RELEASE_NOTES_URL`: served from `public/`, generated per build.
pub const RELEASE_NOTES_URL: &str = "/release-notes.json";
/// `GITHUB_RELEASES_URL`.
pub const GITHUB_RELEASES_URL: &str = "https://github.com/filipegarcia/claudius/releases";
/// `COMPARE_BASE`.
pub const COMPARE_BASE: &str = "https://github.com/filipegarcia/claudius/compare/";

/// A `ChangelogEntry`. `sha` is a string here: `toReleaseNote` keeps only
/// commits whose `sha` is one.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ChangelogEntry {
    pub scope: Option<String>,
    pub text: String,
    pub sha: String,
}

/// A `ChangelogGroup`: `feat` "New", `fix` "Fixes", `improve`
/// "Improvements", in that order.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ChangelogGroup {
    pub key: String,
    pub title: String,
    pub entries: Vec<ChangelogEntry>,
}

/// The `ReleaseChangelog` half of a note.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changelog {
    from: String,
    to: String,
    total: usize,
    groups: Vec<ChangelogGroup>,
    compare_url: String,
}

/// A `ReleaseNote`: the changelog of one release, its tag and date, and how
/// many user-facing entries it has (`shown`: 0 is a maintenance-only
/// release).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseNote {
    pub from: String,
    pub to: String,
    /// The commits the release lists (strings only), the hidden ones too.
    pub total: usize,
    pub groups: Vec<ChangelogGroup>,
    pub compare_url: String,
    /// `v`-prefixed release tag (same as `to`).
    pub tag: String,
    /// The tag's ISO timestamp, as the file has it.
    pub date: String,
    pub shown: usize,
}

impl ReleaseNote {
    /// The note as the TS object (`{...changelog, tag, date, shown}`, in
    /// that key order).
    pub fn to_json(&self) -> Value {
        let entry = |e: &ChangelogEntry| {
            let mut m = Map::new();
            m.insert(
                "scope".into(),
                e.scope.clone().map_or(Value::Null, Value::String),
            );
            m.insert("text".into(), Value::String(e.text.clone()));
            m.insert("sha".into(), Value::String(e.sha.clone()));
            Value::Object(m)
        };
        let groups = self
            .groups
            .iter()
            .map(|g| {
                let mut m = Map::new();
                m.insert("key".into(), Value::String(g.key.clone()));
                m.insert("title".into(), Value::String(g.title.clone()));
                m.insert(
                    "entries".into(),
                    Value::Array(g.entries.iter().map(entry).collect()),
                );
                Value::Object(m)
            })
            .collect();
        let mut m = Map::new();
        m.insert("from".into(), Value::String(self.from.clone()));
        m.insert("to".into(), Value::String(self.to.clone()));
        m.insert("total".into(), Value::from(self.total));
        m.insert("groups".into(), Value::Array(groups));
        m.insert("compareUrl".into(), Value::String(self.compare_url.clone()));
        m.insert("tag".into(), Value::String(self.tag.clone()));
        m.insert("date".into(), Value::String(self.date.clone()));
        m.insert("shown".into(), Value::from(self.shown));
        Value::Object(m)
    }

    /// `note.total - note.shown`: the internal commits the note leaves out.
    pub fn hidden(&self) -> usize {
        self.total.saturating_sub(self.shown)
    }
}

/// `VERSION_RE.test(v)` = `/^v?\d{1,6}(?:\.\d{1,6}){2,3}$/`: an optional
/// `v`, then three or four parts of 1 to 6 ASCII digits (`$` is the end of
/// the input: a trailing newline fails).
fn version_re(v: &str) -> bool {
    let rest = v.strip_prefix('v').unwrap_or(v);
    let parts: Vec<&str> = rest.split('.').collect();
    (3..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|p| (1..=6).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `isVersion(v)`: a string that is a bare `0.3.322.2` or tagged
/// `v0.3.322.2` version (`None` is `null`).
pub fn is_version(v: Option<&str>) -> bool {
    v.is_some_and(version_re)
}

/// `Number.parseInt(part ?? "0", 10) || 0`: `NaN` and `-0` are 0.
fn part(p: Option<&&str>) -> f64 {
    let n = js::parse_int(p.copied().unwrap_or("0"));
    if n.is_nan() || n == 0.0 { 0.0 } else { n }
}

/// `compareVersions(a, b)`: numeric, component-wise; one leading `v` is
/// dropped from each, and a missing component counts as 0 (`0.3.322` ===
/// `0.3.322.0`). Like the TS, a difference that is `NaN` (two infinite
/// parts) counts as greater.
pub fn compare_versions(a: &str, b: &str) -> i32 {
    let pa: Vec<&str> = a.strip_prefix('v').unwrap_or(a).split('.').collect();
    let pb: Vec<&str> = b.strip_prefix('v').unwrap_or(b).split('.').collect();
    for i in 0..pa.len().max(pb.len()) {
        let d = part(pa.get(i)) - part(pb.get(i));
        if d != 0.0 {
            return if d < 0.0 { -1 } else { 1 };
        }
    }
    0
}

/// `isBundledRelease(r)`: a truthy object whose `tag` and `previous` are
/// release tags, `date` a string and `commits` an array.
fn bundled(r: &Value) -> Option<(&str, &str, &str, &[Value])> {
    let o = r.as_object()?;
    let tag = o.get("tag")?.as_str()?;
    if !release_changelog::is_release_tag(tag) {
        return None;
    }
    let previous = o.get("previous")?.as_str()?;
    if !release_changelog::is_release_tag(previous) {
        return None;
    }
    let date = o.get("date")?.as_str()?;
    let commits = o.get("commits")?.as_array()?;
    Some((tag, previous, date, commits))
}

/// `toReleaseNote(r)`: the commits whose `sha` and `subject` are strings,
/// classified (the file lists them newest first, which is the order the
/// entries keep), with the compare link from `previous` to `tag`.
pub fn to_release_note(tag: &str, previous: &str, date: &str, commits: &[Value]) -> ReleaseNote {
    // `[...r.commits].filter(...).reverse()`: the builder wants git's
    // oldest → newest.
    let kept: Vec<Commit> = commits
        .iter()
        .rev()
        .filter_map(|c| {
            let o = c.as_object()?;
            let sha = o.get("sha").filter(|v| v.is_string())?;
            let subject = o.get("subject").filter(|v| v.is_string())?;
            Some(Commit {
                sha: Some(sha.clone()),
                message: subject.clone(),
            })
        })
        .collect();
    let compare_url = format!("{COMPARE_BASE}{previous}...{tag}");
    let built = release_changelog::build_release_changelog(
        previous,
        tag,
        &kept,
        &Value::String(compare_url.clone()),
    )
    .ok()
    .and_then(|v| serde_json::from_value::<Changelog>(v).ok())
    // Strings only: `classifyCommit` can't throw, and every member is typed.
    .unwrap_or_else(|| Changelog {
        from: previous.to_owned(),
        to: tag.to_owned(),
        total: kept.len(),
        groups: Vec::new(),
        compare_url,
    });
    let shown = built.groups.iter().map(|g| g.entries.len()).sum();
    ReleaseNote {
        from: built.from,
        to: built.to,
        total: built.total,
        groups: built.groups,
        compare_url: built.compare_url,
        tag: tag.to_owned(),
        date: date.to_owned(),
        shown,
    }
}

/// `parseReleaseNotes(json)`: `json.releases` (none unless it's an array),
/// the well-formed releases as notes, newest first (a stable sort: equal
/// versions keep the file's order).
pub fn parse_release_notes(json: &Value) -> Vec<ReleaseNote> {
    let Some(releases) = json
        .as_object()
        .and_then(|o| o.get("releases"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut notes: Vec<ReleaseNote> = releases
        .iter()
        .filter_map(bundled)
        .map(|(tag, previous, date, commits)| to_release_note(tag, previous, date, commits))
        .collect();
    notes.sort_by(|a, b| compare_versions(&b.tag, &a.tag).cmp(&0));
    notes
}

/// `releasesInRange(notes, after, upTo)`: the notes newer than `after`
/// (exclusive; `None` drops the bound) up to and including `up_to`, in
/// their order.
pub fn releases_in_range<'a>(
    notes: &'a [ReleaseNote],
    after: Option<&str>,
    up_to: &str,
) -> Vec<&'a ReleaseNote> {
    notes
        .iter()
        .filter(|n| {
            compare_versions(&n.tag, up_to) <= 0
                && after.is_none_or(|a| compare_versions(&n.tag, a) > 0)
        })
        .collect()
}

/// `WhatsNewDecision`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhatsNewDecision {
    /// Nothing recorded yet (fresh install / new origin): remember, don't
    /// show.
    FirstRun,
    /// `{kind: "none"}`: already seen this version, or running an older
    /// build than one seen.
    Nothing,
    /// Updated since the last launch: show what changed after `since`.
    Show { since: String },
}

/// `decideWhatsNew(lastSeen, current)`: only an upgrade past the last
/// version seen opens the window.
pub fn decide_whats_new(last_seen: Option<&str>, current: &str) -> WhatsNewDecision {
    if !is_version(Some(current)) {
        return WhatsNewDecision::Nothing;
    }
    let Some(last) = last_seen.filter(|v| is_version(Some(v))) else {
        return WhatsNewDecision::FirstRun;
    };
    if compare_versions(current, last) > 0 {
        WhatsNewDecision::Show {
            since: last.to_owned(),
        }
    } else {
        WhatsNewDecision::Nothing
    }
}

/// `laterVersion(a, b)`: the later of two versions, what to persist as
/// "last seen" (`a` only when it's a version greater than `b`).
pub fn later_version(a: Option<&str>, b: &str) -> String {
    match a {
        Some(a) if is_version(Some(a)) && compare_versions(a, b) > 0 => a.to_owned(),
        _ => b.to_owned(),
    }
}

/// `SeenVersions` (`lib/shared/release-notes.ts:154`): the newest version
/// seen, and the one before it (the baseline for "new since your last update").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeenVersions {
    pub last_seen: Option<String>,
    pub previous_seen: Option<String>,
}

/// Result of [`advance_seen_versions`]: `last_seen` is always present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvancedSeenVersions {
    pub last_seen: String,
    pub previous_seen: Option<String>,
}

/// `advanceSeenVersions(prev, version)` (CC 2.1.345, `lib/shared/release-notes.ts:168`):
/// only a real upgrade (a valid old version, strictly older than `version`)
/// moves `previous_seen`. A first run has nothing to remember, and re-recording
/// the same (or an older) version keeps `previous_seen` intact.
pub fn advance_seen_versions(prev: &SeenVersions, version: &str) -> AdvancedSeenVersions {
    let last_seen = later_version(prev.last_seen.as_deref(), version);
    let upgraded = prev
        .last_seen
        .as_deref()
        .is_some_and(|p| is_version(Some(p)) && compare_versions(&last_seen, p) > 0);
    let previous_seen = if upgraded {
        prev.last_seen.clone()
    } else {
        prev.previous_seen
            .as_deref()
            .filter(|v| is_version(Some(v)))
            .map(str::to_owned)
    };
    AdvancedSeenVersions {
        last_seen,
        previous_seen,
    }
}

/// `sinceLastUpdate(seen, current)` (CC 2.1.345, `lib/shared/release-notes.ts:188`):
/// the baseline "since your last update" is measured from, or `None` when
/// there's none (fresh install, or no update recorded yet).
///
/// If `last_seen` is still behind `current`, `last_seen` itself is the
/// baseline; otherwise `previous_seen` is.
pub fn since_last_update(seen: &SeenVersions, current: &str) -> Option<String> {
    if let Some(last) = seen.last_seen.as_deref()
        && is_version(Some(last))
        && is_version(Some(current))
        && compare_versions(current, last) > 0
    {
        return Some(last.to_owned());
    }
    seen.previous_seen
        .as_deref()
        .filter(|v| is_version(Some(v)))
        .map(str::to_owned)
}

/// `isNewSince(tag, since, current)` (CC 2.1.345, `lib/shared/release-notes.ts:196`):
/// whether `tag` shipped after `since` and is part of the running build
/// (`<= current`).
pub fn is_new_since(tag: &str, since: Option<&str>, current: &str) -> bool {
    let Some(since) = since else {
        return false;
    };
    compare_versions(tag, since) > 0 && compare_versions(tag, current) <= 0
}

/// `filterReleaseNotes(notes, query)` (CC 2.1.345, `lib/shared/release-notes.ts:208`):
/// case-insensitive literal substring over `tag` and each entry's `text` and
/// `scope` (never a RegExp). A blank query returns `notes` unchanged.
pub fn filter_release_notes<'a>(notes: &'a [ReleaseNote], query: &str) -> Vec<&'a ReleaseNote> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return notes.iter().collect();
    }
    notes
        .iter()
        .filter(|n| {
            n.tag.to_lowercase().contains(&q)
                || n.groups.iter().any(|g| {
                    g.entries.iter().any(|e| {
                        e.text.to_lowercase().contains(&q)
                            || e.scope
                                .as_deref()
                                .is_some_and(|s| s.to_lowercase().contains(&q))
                    })
                })
        })
        .collect()
}
