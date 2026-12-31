//! The page header's controls (U29a, page.tsx:265-326): Refresh, the
//! "Raw JSON" ⇄ "Form" mode toggle and Save, and the re-seed rule a
//! Refresh leans on (page.tsx:115).
//!
//! Refresh re-reads every scope and asks for a re-seed "even over an
//! unsaved edit" (`forceReseed`, page.tsx:82); the re-seed itself only
//! happens when a read differs from what the page shows, so a Refresh
//! over an unchanged file keeps the draft. A fresh edit cancels the
//! pending request (page.tsx:174). Raw JSON mode shows the active scope's
//! file as one text box (seeded with `JSON.stringify(settings, null, 2)`)
//! in place of the form sections, hides the search box and ignores the
//! query; Save then writes the parsed text (`save::parse_raw`).

use serde_json::Value;

/// The mode toggle's text: "Form" while Raw JSON shows, else "Raw JSON"
/// (page.tsx:316).
pub fn mode_toggle_label(show_raw: bool) -> &'static str {
    if show_raw { "Form" } else { "Raw JSON" }
}

/// Save's text (page.tsx:324).
pub fn save_label(saving: bool) -> &'static str {
    if saving { "Saving…" } else { "Save" }
}

/// Save is enabled with an unsaved edit and no save in flight
/// (`disabled={!dirty || saving}`, page.tsx:321).
pub fn save_enabled(dirty: bool, saving: bool) -> bool {
    dirty && !saving
}

/// What a scope's Raw JSON text starts as: `JSON.stringify(settings, null,
/// 2)` (page.tsx:121), JS key order and number text included.
pub fn raw_text(settings: &Value) -> String {
    claudius_core::js_string::stringify_pretty(settings)
}

/// Whether a read of a scope re-seeds its draft, baseline and Raw JSON text
/// (page.tsx:115): only when the read differs from what the page shows (the
/// `JSON.stringify` key, so a reorder counts), and then unless an edit is
/// in progress that no Refresh asked to drop. `shown` is `None` before the
/// scope's first read.
pub fn reseeds(shown: Option<&Value>, read: &Value, dirty: bool, forced: bool) -> bool {
    let changed =
        shown.map(claudius_agent::js::stringify) != Some(claudius_agent::js::stringify(read));
    changed && (forced || !dirty)
}
