//! Pure model for the post-update "What's new" window
//! (`components/updater/WhatsNewWindow.tsx` and `lib/client/whats-new.ts`,
//! U14e1).
//!
//! Tracks the last-seen version key (`claudius.whatsNew.lastSeen`), builds the
//! auto-open update state (`releasesInRange` filtered to user-facing releases
//! with maintenance releases folded into a count) and the manual-open recent
//! list (capped at [`RECENT_LIMIT`]), and formats the window's labels.

use crate::notes::{
    AdvancedSeenVersions, ReleaseNote, SeenVersions, advance_seen_versions, is_version,
    later_version, releases_in_range,
};

/// `LAST_SEEN_KEY` (`lib/client/whats-new.ts:26`): `localStorage` key storing
/// the latest version the user has already seen.
pub const LAST_SEEN_KEY: &str = "claudius.whatsNew.lastSeen";

/// `PREVIOUS_SEEN_KEY` (CC 2.1.345, `lib/client/whats-new.ts:28`): the
/// last-seen version before the most recent update (see `advance_seen_versions`).
pub const PREVIOUS_SEEN_KEY: &str = "claudius.whatsNew.previousSeen";

/// `RECENT_LIMIT` (`WhatsNewWindow.tsx:42`): how many releases the manually
/// opened window lists before "Full changelog".
pub const RECENT_LIMIT: usize = 8;

/// `readLastSeenVersion` (`lib/client/whats-new.ts:78`): returns the stored
/// value only when it matches `isVersion`, else `None`.
pub fn read_last_seen_version(raw: Option<&str>) -> Option<String> {
    raw.filter(|v| is_version(Some(v))).map(str::to_owned)
}

/// `readPreviousSeenVersion` (CC 2.1.345, `lib/client/whats-new.ts:86`):
/// returns the stored previous-seen version only when it matches `isVersion`.
pub fn read_previous_seen_version(raw: Option<&str>) -> Option<String> {
    raw.filter(|v| is_version(Some(v))).map(str::to_owned)
}

/// What `rememberSeenVersion` (`lib/client/whats-new.ts:94`) writes for
/// `LAST_SEEN_KEY`: never moves backwards (`laterVersion(readLastSeenVersion(), version)`).
pub fn next_last_seen_version(prev_raw: Option<&str>, version: &str) -> String {
    let prev = read_last_seen_version(prev_raw);
    later_version(prev.as_deref(), version)
}

/// What `rememberSeenVersion` (CC 2.1.345, `lib/client/whats-new.ts:94`) writes
/// for both `LAST_SEEN_KEY` and `PREVIOUS_SEEN_KEY`.
pub fn next_seen_versions(
    prev_last_raw: Option<&str>,
    prev_previous_raw: Option<&str>,
    version: &str,
) -> AdvancedSeenVersions {
    advance_seen_versions(
        &SeenVersions {
            last_seen: read_last_seen_version(prev_last_raw),
            previous_seen: read_previous_seen_version(prev_previous_raw),
        },
        version,
    )
}

/// `` `v${CLAUDIUS_VERSION}` ``: ensures a single leading `v` regardless of
/// whether the caller passed `"0.3.327.0"` or `"v0.3.327.0"`.
pub fn current_tag(current: &str) -> String {
    format!("v{}", current.strip_prefix('v').unwrap_or(current))
}

/// `` `Claudius ${CLAUDIUS_VERSION_DISPLAY}` ``: the overlay header's subtitle.
pub fn subtitle(current: &str) -> String {
    format!("Claudius {}", current_tag(current))
}

/// Load status of the "What's new" window (`View["status"]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhatsNewStatus {
    Loading,
    Ready,
    Unavailable,
}

/// State of an open "What's new" window (`View`, `WhatsNewWindow.tsx:44-51`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhatsNewState {
    /// Set when auto-opened after an update: the version updated from.
    pub since: Option<String>,
    pub status: WhatsNewStatus,
    pub releases: Vec<ReleaseNote>,
    /// Maintenance-only releases folded out of `releases`.
    pub maintenance: usize,
}

impl WhatsNewState {
    /// Initial state when manually opened (`WhatsNewWindow.tsx:93`).
    pub fn loading() -> Self {
        WhatsNewState {
            since: None,
            status: WhatsNewStatus::Loading,
            releases: Vec::new(),
            maintenance: 0,
        }
    }

    /// Unavailable state (when release notes could not be loaded or no data
    /// source is configured).
    pub fn unavailable() -> Self {
        WhatsNewState {
            since: None,
            status: WhatsNewStatus::Unavailable,
            releases: Vec::new(),
            maintenance: 0,
        }
    }

    /// Builds the auto-open state for an upgrade from `since` to `current`
    /// (`WhatsNewWindow.tsx:72-82`).
    ///
    /// Returns `None` when none of the missed releases have user-facing
    /// changes (`visible.length === 0`), in which case the window does not
    /// open.
    pub fn for_update(notes: &[ReleaseNote], since: &str, current: &str) -> Option<Self> {
        let missed = releases_in_range(notes, Some(since), current);
        let visible: Vec<ReleaseNote> = missed
            .iter()
            .filter(|n| n.shown > 0)
            .map(|&n| n.clone())
            .collect();
        if visible.is_empty() {
            return None;
        }
        let maintenance = missed.len() - visible.len();
        Some(WhatsNewState {
            since: Some(since.to_owned()),
            status: WhatsNewStatus::Ready,
            releases: visible,
            maintenance,
        })
    }

    /// Settles a manually opened loading window (`WhatsNewWindow.tsx:96-103`).
    ///
    /// No-op if the window is no longer in [`WhatsNewStatus::Loading`].
    pub fn finish_recent(&mut self, notes: Option<&[ReleaseNote]>, current: &str) {
        if self.status != WhatsNewStatus::Loading {
            return;
        }
        match notes {
            Some(notes) => {
                self.releases = releases_in_range(notes, None, current)
                    .into_iter()
                    .filter(|n| n.shown > 0)
                    .take(RECENT_LIMIT)
                    .cloned()
                    .collect();
                self.status = WhatsNewStatus::Ready;
            }
            None => {
                self.status = WhatsNewStatus::Unavailable;
            }
        }
    }

    /// `view.releases.length + view.maintenance` (`WhatsNewWindow.tsx:110`).
    pub fn total_releases(&self) -> usize {
        self.releases.len() + self.maintenance
    }

    /// `Updated from v{since}` (+ ` · {count} releases since` when `count > 1`,
    /// `WhatsNewWindow.tsx:125-130`).
    pub fn since_label(&self) -> Option<String> {
        let since = self.since.as_deref()?;
        let bare = since.strip_prefix('v').unwrap_or(since);
        let count = self.total_releases();
        if count > 1 {
            Some(format!(
                "Updated from v{bare} \u{b7} {count} releases since"
            ))
        } else {
            Some(format!("Updated from v{bare}"))
        }
    }

    /// `+{n} maintenance {release|releases} with internal changes only`
    /// (`WhatsNewWindow.tsx:169-174`).
    pub fn maintenance_note(&self) -> Option<String> {
        (self.maintenance > 0).then(|| {
            format!(
                "+{} maintenance {} with internal changes only",
                self.maintenance,
                if self.maintenance == 1 {
                    "release"
                } else {
                    "releases"
                }
            )
        })
    }
}
