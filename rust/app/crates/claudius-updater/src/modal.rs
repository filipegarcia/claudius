//! The update modal as data (U30): `UpdateModal`
//! (components/updater/UpdateModal.tsx) for one [`UpdaterStatus`], the
//! version the banner remembers and the offered zip's size.
//! [`crate::modal_view`] draws it over `claudius_overlays::Overlay`.
//!
//! Three steps that follow the status stream (`available` → `downloading`
//! → `installing` → `downloaded`), the progress bar while downloading, the
//! amber error box, and the footer's buttons: "Not now" / "Download in
//! background" before the download, "Continue in background" while it
//! runs, "Later" / "Restart now" once the bundle is staged. The "What's
//! new" list above the steps is [`crate::changelog`]'s.

use claudius_self_update::UpdaterStatus;

/// `subtitle="Update"`.
pub const SUBTITLE: &str = "Update";
/// The Overlay's `width={560}`.
pub const WIDTH: f32 = 560.;
/// The changelog block's heading, and its muted suffix
/// (`since v{CLAUDIUS_VERSION}`: [`since_label`]).
pub const WHATS_NEW: &str = "What's new";
/// `Changelog`'s loading line.
pub const LOADING: &str = "Loading changes\u{2026}";
/// `Changelog`'s failure line, and its link.
pub const UNAVAILABLE: &str = "Couldn't load the changelog.";
pub const RELEASES_LINK: &str = "See releases on GitHub";
/// The link's `href`.
pub const RELEASES_HREF: &str = "https://github.com/filipegarcia/claudius/releases";
/// A changelog with nothing user-facing.
pub const INTERNAL_ONLY: &str = "Internal changes only \u{2014} no user-facing changes listed.";
/// The compare link.
pub const FULL_DIFF: &str = "Full diff on GitHub";
/// The progress bar's `aria-label`.
pub const PROGRESS_LABEL: &str = "Download progress";

/// A step's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Pending,
    Active,
    Done,
}

/// `stepStates(kind)`: Download, Install, Restart.
pub fn step_states(status: &UpdaterStatus) -> [StepState; 3] {
    use StepState::*;
    match status {
        UpdaterStatus::Downloading { .. } => [Active, Pending, Pending],
        UpdaterStatus::Installing { .. } => [Done, Active, Pending],
        UpdaterStatus::Downloaded { .. } => [Done, Done, Done],
        // `available` (and anything rendered defensively): nothing started.
        _ => [Pending, Pending, Pending],
    }
}

/// `formatBytes(n)`: `{x.x} GB` from 1 GiB (`toFixed(1)`), else whole MB
/// (`Math.round`). Integer arithmetic, so the halves round as JS's do
/// (`toFixed` and `Math.round` both take the larger on a tie; `n / 2^k` is
/// exact in a double).
pub fn format_bytes(n: u64) -> String {
    const GIB: u128 = 1 << 30;
    const MIB: u128 = 1 << 20;
    let n = u128::from(n);
    if n >= GIB {
        let tenths = (n * 10 + GIB / 2) / GIB;
        format!("{}.{} GB", tenths / 10, tenths % 10)
    } else {
        format!("{} MB", (n + MIB / 2) / MIB)
    }
}

/// One step's row: its id (ours), the lucide icon it shows while pending,
/// the label and the muted detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub id: &'static str,
    pub icon: &'static str,
    pub label: &'static str,
    pub detail: String,
    pub state: StepState,
}

/// What a footer button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalAction {
    /// `onDownload`: download, and hand the flow back to the banner strip.
    Download,
    /// `onApply`: restart into the staged build.
    Apply,
    /// `onClose`.
    Close,
}

/// A footer button's colours: `border-[var(--border)]` (hover `panel-2`),
/// emerald ("Restart now") or the accent ("Download in background"), both
/// `bg-…/15` with a `/40` border and a `/25` hover, `font-medium`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Plain,
    Emerald,
    Accent,
}

/// A footer button: its id (the TS's `data-testid` where it has one, else
/// ours), label, icon and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalButton {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: Option<&'static str>,
    pub kind: ButtonKind,
    pub action: ModalAction,
}

/// The close button's id, whichever label it has.
pub const CLOSE_ID: &str = "updater-modal-close";

/// The modal for one status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Modal {
    /// `Claudius {version}`, or "Update Claudius".
    pub title: String,
    /// Downloading or installing: Escape doesn't close (it would look like
    /// a cancel; the download keeps going), and only the footer's
    /// "Continue in background" (or the header's Close) does.
    pub busy: bool,
    pub steps: [Step; 3],
    /// The download's percent: the progress bar under the Download step.
    pub percent: Option<u32>,
    /// The amber box: an `error` or `blocked-app-management` message.
    pub error: Option<String>,
    pub buttons: Vec<ModalButton>,
}

/// `UpdateModal`'s content for `status`, the remembered `version` and the
/// offered zip's `size` (`status.size` in the TS's `available`; the
/// updater's parked update here, its manifest size when positive).
pub fn modal(status: &UpdaterStatus, version: Option<&str>, size: Option<u64>) -> Modal {
    use StepState::*;
    let [dl, inst, ready] = step_states(status);
    let percent = match status {
        UpdaterStatus::Downloading { percent } => Some(*percent),
        _ => None,
    };
    let size = match status {
        UpdaterStatus::Available { .. } => size.filter(|&s| s > 0),
        _ => None,
    };
    let busy = matches!(
        status,
        UpdaterStatus::Downloading { .. } | UpdaterStatus::Installing { .. }
    );
    let error = match status {
        UpdaterStatus::Error { message } | UpdaterStatus::BlockedAppManagement { message } => {
            Some(message.clone())
        }
        _ => None,
    };
    let download_detail = match (percent, dl) {
        (Some(p), _) => format!("{p}%"),
        (None, Done) => "Complete".to_owned(),
        _ => format!(
            "Fetch the new version from GitHub Releases{}",
            size.map_or(String::new(), |s| format!(" ({})", format_bytes(s)))
        ),
    };
    let install_detail = match inst {
        Active => "Unpacking and staging the new app\u{2026}",
        Done => "Staged and ready",
        Pending => "Unpack and stage the new app bundle",
    };
    let restart_detail = match ready {
        // Not the web's "your work is left as is": turns end (GF406).
        Done => "Restart whenever you're ready \u{2014} it stops what Claude is running",
        _ => "Finish the update on your schedule",
    };
    let close = |label| ModalButton {
        id: CLOSE_ID,
        label,
        icon: None,
        kind: ButtonKind::Plain,
        action: ModalAction::Close,
    };
    let buttons = if matches!(status, UpdaterStatus::Downloaded { .. }) {
        vec![
            close("Later"),
            ModalButton {
                id: "updater-restart-now",
                label: "Restart now",
                icon: Some("RefreshCw"),
                kind: ButtonKind::Emerald,
                action: ModalAction::Apply,
            },
        ]
    } else if busy {
        vec![close("Continue in background")]
    } else {
        vec![
            close("Not now"),
            ModalButton {
                id: "updater-start-download",
                label: "Download in background",
                icon: Some("Download"),
                kind: ButtonKind::Accent,
                action: ModalAction::Download,
            },
        ]
    };
    Modal {
        title: version.map_or("Update Claudius".to_owned(), |v| format!("Claudius {v}")),
        busy,
        steps: [
            Step {
                id: "updater-step-download",
                icon: "Download",
                label: "Download",
                detail: download_detail,
                state: dl,
            },
            Step {
                id: "updater-step-install",
                icon: "Package",
                label: "Install",
                detail: install_detail.to_owned(),
                state: inst,
            },
            Step {
                id: "updater-step-restart",
                icon: "RefreshCw",
                label: "Restart",
                detail: restart_detail.to_owned(),
                state: ready,
            },
        ],
        percent,
        error,
        buttons,
    }
}

/// `since v{CLAUDIUS_VERSION}`.
pub fn since_label(current: &str) -> String {
    format!("since v{current}")
}

/// `+{hidden} internal change(s)`, when any commit is hidden.
pub fn hidden_label(hidden: i64) -> Option<String> {
    (hidden > 0).then(|| {
        format!(
            "+{hidden} internal {}",
            if hidden == 1 { "change" } else { "changes" }
        )
    })
}
