//! `components/onboarding/FilePermissionsModal.tsx`'s state and copy, and
//! `components/chrome/FilePermissionsGate.tsx`'s rule.
//!
//! The modal: an intro (why macOS asks, what "Allow & set up" does), then
//! "Allow & set up" scans (the button spins, "Not now" is disabled) and the
//! result list replaces the choice with "Done". Without the bridge (the
//! browser build; a native host that gave no [`Priming`]) a note says it
//! only applies to the desktop app and "Allow & set up" is disabled.
//!
//! The gate: on macOS, the first launch whose marker isn't done marks it
//! seen at once and opens the modal, so any dismissal is final; Settings
//! re-opens it.

use std::sync::Arc;

use crate::priming::{Priming, ScanResult};

/// The overlay's title and subtitle, and its `width={520}`.
pub const TITLE: &str = "File access for Claude Code";
pub const SUBTITLE: &str = "Permissions";
pub const WIDTH: f32 = 520.;

/// A run of the intro's text: `true` is the `text-[var(--foreground)]` span
/// inside the `text-[var(--muted)]` paragraph.
pub type Run = (&'static str, bool);

/// The intro's first paragraph (FilePermissionsModal.tsx:55-62), as JSX
/// joins its lines.
pub const INTRO_1: [Run; 7] = [
    ("Claudius runs ", false),
    ("Claude Code", true),
    (
        ", which reads and writes files in whatever project folder you open. On macOS, the system asks permission the first time anything touches your ",
        false,
    ),
    ("Desktop, Documents, Downloads, Pictures, Music,", true),
    (" or ", false),
    ("Movies", true),
    (" folders.", false),
];

/// The intro's second paragraph (FilePermissionsModal.tsx:63-68).
pub const INTRO_2: [Run; 3] = [
    (
        "Those prompts normally appear at random, mid-task. Click ",
        false,
    ),
    ("Allow & set up", true),
    (
        " and Claudius will touch each folder once now, so you can answer all the macOS prompts up front instead of being surprised later. Your files stay on your machine.",
        false,
    ),
];

/// An empty scan (off macOS), FilePermissionsModal.tsx:74-77.
pub const EMPTY_NOTE: &str = "Nothing to set up \u{2014} this isn't macOS, so there are no Files & Folders prompts to front-load.";

/// After the scan, FilePermissionsModal.tsx:95-98.
pub const SETTINGS_HINT: &str = "You can change these anytime in System Settings \u{2192} Privacy & Security \u{2192} Files and Folders.";

/// Without the bridge, FilePermissionsModal.tsx:101-105.
pub const BRIDGE_NOTE: &str = "File-permission setup only applies to the Claudius desktop app.";

pub const DONE: &str = "Done";
pub const NOT_NOW: &str = "Not now";
pub const ALLOW: &str = "Allow & set up";

/// The plain text of a paragraph's runs.
pub fn runs_text(runs: &[Run]) -> String {
    runs.iter().map(|(t, _)| *t).collect()
}

/// `Phase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Intro,
    Scanning,
    Done,
}

/// The modal's state (`phase`, `results`) and whether it has the bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModalModel {
    phase: Phase,
    results: Option<Vec<ScanResult>>,
    bridge: bool,
}

impl ModalModel {
    /// A fresh modal: every open starts at the intro.
    pub fn new(bridge: bool) -> Self {
        ModalModel {
            phase: Phase::Intro,
            results: None,
            bridge,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn bridge(&self) -> bool {
        self.bridge
    }

    /// `handleAllow`'s start (FilePermissionsModal.tsx:37-40): `true` when
    /// the scan is due. The button is drawn only before the scan is done
    /// and disabled without the bridge or while scanning (:122-125).
    pub fn allow(&mut self) -> bool {
        if self.phase == Phase::Done || self.allow_disabled() {
            return false;
        }
        self.phase = Phase::Scanning;
        true
    }

    /// The scan answered (FilePermissionsModal.tsx:41-43).
    pub fn scanned(&mut self, results: Vec<ScanResult>) {
        self.results = Some(results);
        self.phase = Phase::Done;
    }

    /// The result list (`phase === "done" && results`).
    pub fn list(&self) -> Option<&[ScanResult]> {
        match self.phase {
            Phase::Done => self.results.as_deref(),
            _ => None,
        }
    }

    /// The System Settings hint shows once the scan is done.
    pub fn shows_hint(&self) -> bool {
        self.phase == Phase::Done
    }

    /// `!bridge`: the desktop-only note.
    pub fn shows_bridge_note(&self) -> bool {
        !self.bridge
    }

    /// Done replaces Not now / Allow once the scan is done.
    pub fn shows_done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// "Not now" is `disabled={phase === "scanning"}`.
    pub fn not_now_disabled(&self) -> bool {
        self.phase == Phase::Scanning
    }

    /// "Allow & set up" is `disabled={!bridge || phase === "scanning"}`.
    pub fn allow_disabled(&self) -> bool {
        !self.bridge || self.phase == Phase::Scanning
    }

    /// The `Loader2` spinner inside "Allow & set up".
    pub fn spinner(&self) -> bool {
        self.phase == Phase::Scanning
    }
}

/// A refused folder's note after its name (FilePermissionsModal.tsx:86-90):
/// `— not granted`, and ` (error)` when the error is a non-empty string.
pub fn row_detail(r: &ScanResult) -> Option<String> {
    if r.ok {
        return None;
    }
    Some(match r.error.as_deref() {
        Some(e) if !e.is_empty() => format!("\u{2014} not granted ({e})"),
        _ => "\u{2014} not granted".to_owned(),
    })
}

/// `FilePermissionsGate`'s mount effect (FilePermissionsGate.tsx:28-46),
/// run off the UI thread: off macOS nothing is asked; a done marker stays
/// quiet; otherwise the marker is written now (a strict show-once, whatever
/// the user does next) and `true` opens the modal.
pub async fn gate(priming: Arc<dyn Priming>) -> bool {
    if priming.platform() != "darwin" {
        return false;
    }
    if priming.status().await.completed {
        return false;
    }
    priming.mark_seen().await;
    true
}
