//! The permission modes: `lib/shared/permission-modes.ts`
//! (`PERMISSION_MODE_ORDER`, `nextPermissionMode`) and
//! `components/chat/ModeSelector.tsx` (`PERMISSION_MODE_META`, the menu's
//! `visibleOrder`, the trigger's title and the screen-reader
//! announcement).

use crate::tone::Tone;

/// `PERMISSION_MODE_ORDER` (permission-modes.ts:10): the Shift+Tab cycle
/// and the menu's order.
pub const PERMISSION_MODE_ORDER: [&str; 6] = [
    "default",
    "acceptEdits",
    "auto",
    "plan",
    "dontAsk",
    "bypassPermissions",
];

/// One row of `PERMISSION_MODE_META` (ModeSelector.tsx:12): the label,
/// the description, the lucide icon (its React name) and the tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeMeta {
    pub mode: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub tone: Tone,
}

/// `PERMISSION_MODE_META`, in [`PERMISSION_MODE_ORDER`].
pub const MODE_META: [ModeMeta; 6] = [
    ModeMeta {
        mode: "default",
        label: "Default",
        description: "Prompt for risky tools",
        icon: "Shield",
        tone: Tone::Muted,
    },
    ModeMeta {
        mode: "acceptEdits",
        label: "Accept edits",
        // CC 2.1.336: the engine also auto-approves mkdir / touch / rm /
        // rmdir / mv / cp / sed in the working folders under this mode.
        description: "Auto-approve file edits, deletes and moves; prompt for the rest",
        icon: "ShieldCheck",
        tone: Tone::Emerald400,
    },
    ModeMeta {
        mode: "auto",
        label: "Auto",
        description: "Auto-approve with background safety checks",
        icon: "Wand2",
        tone: Tone::Sky400,
    },
    ModeMeta {
        mode: "plan",
        label: "Plan",
        description: "Plan first \u{2014} file edits wait, but shell commands can still run and change files",
        icon: "ListChecks",
        tone: Tone::Violet400,
    },
    ModeMeta {
        mode: "dontAsk",
        label: "Don't ask",
        description: "Never prompt \u{2014} auto-deny anything not pre-approved",
        icon: "ShieldAlert",
        tone: Tone::Amber400,
    },
    ModeMeta {
        mode: "bypassPermissions",
        label: "Bypass",
        description: "Never prompt \u{2014} auto-allow everything (dangerous)",
        icon: "ShieldOff",
        tone: Tone::Red400,
    },
];

/// A restored tab whose server doesn't say which mode it will resume in:
/// said, rather than shown as `default` (the port's own; the TS shows
/// `default`).
pub const UNKNOWN_MODE: ModeMeta = ModeMeta {
    mode: "unknown",
    label: "Unknown",
    description: "Shown once the conversation resumes",
    icon: "Shield",
    tone: Tone::Muted,
};

/// `PERMISSION_MODE_META[mode]`, `None` for a mode it doesn't list.
pub fn mode_meta(mode: &str) -> Option<&'static ModeMeta> {
    MODE_META.iter().find(|m| m.mode == mode)
}

/// `PERMISSION_MODE_META[mode]` for the trigger. The TS reads `meta.icon`
/// off it, so a mode it doesn't list throws and takes the chat down; the
/// port shows `default`'s row instead (the server only ever sends listed
/// modes).
pub fn trigger_meta(mode: &str) -> &'static ModeMeta {
    if mode == UNKNOWN_MODE.mode {
        return &UNKNOWN_MODE;
    }
    mode_meta(mode).unwrap_or(&MODE_META[0])
}

/// The cycle with `disabled_modes` left out, the current mode kept
/// (permission-modes.ts:31 and ModeSelector.tsx:67, the same filter):
/// `disabledModes?.length ? ORDER.filter((m) => m === mode ||
/// !disabledModes.includes(m)) : ORDER`.
pub fn visible_order(mode: &str, disabled_modes: &[String]) -> Vec<&'static str> {
    PERMISSION_MODE_ORDER
        .into_iter()
        .filter(|m| {
            disabled_modes.is_empty() || *m == mode || !disabled_modes.iter().any(|d| d == m)
        })
        .collect()
}

/// `nextPermissionMode(mode, disabledModes)` (permission-modes.ts:27): the
/// next mode of [`visible_order`], wrapping; `default` for a mode the cycle
/// doesn't hold.
pub fn next_permission_mode(mode: &str, disabled_modes: &[String]) -> &'static str {
    let cycle = visible_order(mode, disabled_modes);
    match cycle.iter().position(|m| *m == mode) {
        Some(i) => cycle[(i + 1) % cycle.len()],
        None => "default",
    }
}

/// The trigger's `title` (ModeSelector.tsx:137): the mode, its
/// description and the shortcut.
pub fn trigger_title(meta: &ModeMeta) -> String {
    format!(
        "Permission mode: {} \u{2014} {}\nShift+Tab to cycle",
        meta.label, meta.description
    )
}

/// The element id of the permission mode's live region: the TS's
/// `data-testid` (ModeSelector.tsx:121).
pub const MODE_LIVE_ID: &str = "mode-selector-announcement";

/// The `aria-live` announcement after a mode change (ModeSelector.tsx:95).
pub fn announcement(meta: &ModeMeta) -> String {
    format!(
        "Permission mode: {} \u{2014} {}",
        meta.label, meta.description
    )
}

/// ModeSelector's `prevModeRef` and `announcement` (ModeSelector.tsx:91-97):
/// nothing is said for the mode the selector mounts with, each later change
/// says the new mode, and the text stays until the next change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModeLive {
    /// `prevModeRef`: the mode last seen (`None`: not mounted).
    seen: Option<String>,
    /// `announcement`.
    said: String,
}

impl ModeLive {
    /// The selector's `mode` prop this render. `say` words a mode's
    /// announcement. `true` when the announcement changed.
    pub fn observe(&mut self, mode: &str, say: impl FnOnce(&str) -> String) -> bool {
        match &self.seen {
            // The first render seeds the ref: the mount is no change.
            None => {
                self.seen = Some(mode.to_owned());
                false
            }
            Some(prev) if prev == mode => false,
            Some(_) => {
                self.seen = Some(mode.to_owned());
                let next = say(mode);
                let changed = next != self.said;
                self.said = next;
                changed
            }
        }
    }

    /// The selector unmounted (zen, the page left): a new mount starts
    /// silent, seeded with the mode it mounts with. `true` when there was
    /// an announcement to drop.
    pub fn unmount(&mut self) -> bool {
        self.seen = None;
        !std::mem::take(&mut self.said).is_empty()
    }

    /// The live region's text (empty until the first change).
    pub fn said(&self) -> &str {
        &self.said
    }

    /// Whether the selector is mounted (a mode was seen).
    pub fn mounted(&self) -> bool {
        self.seen.is_some()
    }
}

/// The menu's header (ModeSelector.tsx:158).
pub const MENU_HEADER: &str = "Permission mode \u{b7} Shift+Tab cycles";

/// One row of the open menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeOption {
    pub meta: &'static ModeMeta,
    /// The session's mode (the row's `●`).
    pub active: bool,
}

/// The open menu's rows: [`visible_order`], the current one marked. A
/// disabled mode has no row, so it can't be picked.
pub fn menu(mode: &str, disabled_modes: &[String]) -> Vec<ModeOption> {
    visible_order(mode, disabled_modes)
        .into_iter()
        .filter_map(mode_meta)
        .map(|meta| ModeOption {
            meta,
            active: meta.mode == mode,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ModeLive, announcement, trigger_meta};

    fn say(mode: &str) -> String {
        format!("Permission mode: {mode}")
    }

    #[test]
    fn a_mode_is_announced_with_its_label_and_description() {
        // ModeSelector.tsx:95 over PERMISSION_MODE_META (:12-49).
        assert_eq!(
            announcement(trigger_meta("acceptEdits")),
            "Permission mode: Accept edits \u{2014} Auto-approve file edits, deletes and moves; prompt for the rest"
        );
        assert_eq!(
            announcement(trigger_meta("plan")),
            "Permission mode: Plan \u{2014} Plan first \u{2014} file edits wait, but shell commands can still run and change files"
        );
        // A mode the table doesn't list shows as `default` does.
        assert_eq!(
            announcement(trigger_meta("nope")),
            "Permission mode: Default \u{2014} Prompt for risky tools"
        );
    }

    #[test]
    fn the_mount_is_silent_and_each_change_says_the_new_mode() {
        let mut live = ModeLive::default();
        assert!(!live.mounted());
        // The first render is not "a change" (ModeSelector.tsx:91-93).
        assert!(!live.observe("default", say));
        assert!(live.mounted());
        assert_eq!(live.said(), "");
        // The same mode again: nothing.
        assert!(!live.observe("default", say));
        assert_eq!(live.said(), "");
        assert!(live.observe("acceptEdits", say));
        assert_eq!(live.said(), "Permission mode: acceptEdits");
        // The text stays until the next change.
        assert!(!live.observe("acceptEdits", say));
        assert_eq!(live.said(), "Permission mode: acceptEdits");
        assert!(live.observe("plan", say));
        assert_eq!(live.said(), "Permission mode: plan");
        // Back to the first mode is a change too.
        assert!(live.observe("default", say));
        assert_eq!(live.said(), "Permission mode: default");
    }

    #[test]
    fn a_new_mount_starts_silent_with_the_mode_it_mounts_with() {
        let mut live = ModeLive::default();
        // Nothing to drop before a change.
        live.observe("default", say);
        assert!(!live.unmount());
        assert!(!live.mounted());
        live.observe("default", say);
        live.observe("plan", say);
        assert!(live.unmount());
        assert_eq!(live.said(), "");
        assert!(!live.mounted());
        // Mounting in `plan` says nothing; leaving it does.
        assert!(!live.observe("plan", say));
        assert_eq!(live.said(), "");
        assert!(live.observe("auto", say));
        assert_eq!(live.said(), "Permission mode: auto");
    }

    #[test]
    fn a_change_whose_words_are_the_same_reports_no_change() {
        let mut live = ModeLive::default();
        live.observe("a", |_| "same".into());
        assert!(live.observe("b", |_| "same".into()));
        assert!(!live.observe("c", |_| "same".into()));
        assert_eq!(live.said(), "same");
    }
}
