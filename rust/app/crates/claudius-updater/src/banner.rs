//! The top-of-app update banner as data: `ElectronUpdaterBanner`
//! (components/updater/UpdaterBanner.tsx L405-698, the packaged app's
//! branch of `UpdaterBanner`) for one [`UpdaterStatus`] and what the banner
//! remembers ([`Memory`]). [`crate::banner_view`] draws it; the tests read
//! it.
//!
//! Only the packaged half is ported (U30): the native app is never a git
//! checkout, so `WebUpdaterBanner` (the git modes' pending / conflicts /
//! recovery / error strips, "Resolve with Claude") has no native
//! counterpart.

use claudius_self_update::{UpdaterStatus, is_before_native_releases};

/// `UPDATE_DISMISS_KEY` (L73): the `manual-download` version the user
/// closed, persisted (`localStorage` in the TS, the app's local store
/// here), so a relaunch doesn't bring it back and a newer version does.
pub const UPDATE_DISMISS_KEY: &str = "claudius.updater.availableVersion.dismissed";

/// The strip's colour family: `emerald` (an update), `amber` (needs the
/// user, not a bug) or `red` (an error).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Emerald,
    Amber,
    Red,
}

impl Tone {
    /// The Tailwind family name (`emerald-500/40`, …).
    pub fn family(self) -> &'static str {
        match self {
            Tone::Emerald => "emerald",
            Tone::Amber => "amber",
            Tone::Red => "red",
        }
    }
}

/// What a banner button does: the hook's invokers, or the modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerAction {
    /// `setModalOpen(true)`: the update modal ([`crate::modal`]).
    OpenModal,
    /// `apply` (`updater:apply`): restart into the staged build, or the
    /// Releases page for `manual-download`.
    Apply,
    /// `check` (`updater:check`).
    Check,
    /// `openAppManagementSettings`.
    OpenAppManagementSettings,
}

/// One button: its element id (the TS's `data-testid` where it has one,
/// else ours), label, lucide icon, whether it is filled
/// (`bg-<tone>-500/15`) and `font-medium`, and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BannerButton {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: Option<&'static str>,
    pub filled: bool,
    pub medium: bool,
    pub action: BannerAction,
}

/// What a close button hides: the `manual-download` version (persisted),
/// or an error message (this launch only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dismissal {
    Version(String),
    Error(String),
}

/// The `X` button: its id (ours), `aria-label`, `title` (a tooltip) and
/// what it hides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DismissButton {
    pub id: &'static str,
    pub label: &'static str,
    pub title: &'static str,
    pub dismissal: Dismissal,
}

/// The progress fill behind the strip (L487-500): its width in percent,
/// and whether it pulses (`animate-pulse`, while installing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub percent: u32,
    pub pulse: bool,
}

/// How the items sit: the update strip groups them (icon and text on the
/// left, `gap-2`; the buttons on the right, `gap-1.5`, over the fill), the
/// other banners are one flat row (`gap-2`, the first button `ml-auto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Strip,
    Flat,
}

/// The banner for one status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    /// `data-pane-name`.
    pub pane: &'static str,
    /// `data-update-state` (the update strip only).
    pub state: Option<&'static str>,
    pub tone: Tone,
    pub layout: Layout,
    /// The lucide icon (`text-<tone>-400`) and whether it turns.
    pub icon: &'static str,
    pub spin: bool,
    /// The `font-medium` text.
    pub label: String,
    /// The muted text after it (`hidden sm:inline`: always shown, the
    /// window is never narrower than `sm`'s 640 px).
    pub detail: Option<String>,
    /// The detail's `title` (a tooltip).
    pub detail_title: Option<String>,
    /// The detail is `truncate`d (one line, an ellipsis).
    pub truncate: bool,
    pub fill: Option<Fill>,
    pub buttons: Vec<BannerButton>,
    pub dismiss: Option<DismissButton>,
}

/// What the banner keeps between statuses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// `version` (L424-428): the last non-empty version a status named, so
    /// `downloading` (which names none) keeps the header.
    pub version: Option<String>,
    /// `dismissedError` (L429): the closed error message, this launch only.
    pub dismissed_error: Option<String>,
    /// `dismissedVersion` (L433-435): the closed `manual-download` version,
    /// read once from [`UPDATE_DISMISS_KEY`] when the banner is made.
    pub dismissed_version: Option<String>,
}

impl Memory {
    /// A banner's memory, with the stored dismissed version.
    pub fn new(dismissed_version: Option<String>) -> Memory {
        Memory {
            dismissed_version,
            ..Memory::default()
        }
    }

    /// L428's adjust-during-render: a status naming a (non-empty) version
    /// is remembered. Whether it changed.
    pub fn observe(&mut self, status: &UpdaterStatus) -> bool {
        match status_version(status) {
            Some(v) if !v.is_empty() && self.version.as_deref() != Some(v) => {
                self.version = Some(v.to_owned());
                true
            }
            _ => false,
        }
    }

    /// A close button's click.
    pub fn dismiss(&mut self, dismissal: &Dismissal) {
        match dismissal {
            Dismissal::Version(v) => self.dismissed_version = Some(v.clone()),
            Dismissal::Error(m) => self.dismissed_error = Some(m.clone()),
        }
    }
}

/// `"version" in status ? status.version : null` (L425).
pub fn status_version(status: &UpdaterStatus) -> Option<&str> {
    use UpdaterStatus as S;
    match status {
        S::UpToDate { version }
        | S::Available { version }
        | S::Installing { version }
        | S::Downloaded { version }
        | S::ManualDownload { version, .. } => Some(version),
        _ => None,
    }
}

/// Whether the status is the update strip's (`available` … `downloaded`),
/// the only ones the update modal shows over (L454-458, L537).
pub fn is_strip(status: &UpdaterStatus) -> bool {
    matches!(
        status,
        UpdaterStatus::Available { .. }
            | UpdaterStatus::Downloading { .. }
            | UpdaterStatus::Installing { .. }
            | UpdaterStatus::Downloaded { .. }
    )
}

/// "Retry check" / "Retry update" / "Retry".
fn check_button(id: &'static str, label: &'static str) -> BannerButton {
    BannerButton {
        id,
        label,
        icon: Some("RefreshCw"),
        filled: true,
        medium: false,
        action: BannerAction::Check,
    }
}

/// The `title` every error banner's `X` has.
pub const DISMISS_UNTIL_CHANGED: &str = "Dismiss until the error changes";

/// `ElectronUpdaterBanner`'s output for `status` once `mem` has observed it
/// ([`Memory::observe`]): `None` where it renders nothing.
pub fn banner(status: &UpdaterStatus, mem: &Memory) -> Option<Banner> {
    use UpdaterStatus as S;
    let version = mem.version.as_deref();
    match status {
        // L441-447: nothing to announce (`offline` shows in Settings only).
        S::Idle | S::Checking | S::UpToDate { .. } | S::Offline { .. } => None,
        S::Available { .. }
        | S::Downloading { .. }
        | S::Installing { .. }
        | S::Downloaded { .. } => {
            let ready = matches!(status, S::Downloaded { .. });
            let name = version.map_or("the update".to_owned(), |v| format!("Claudius {v}"));
            let label = match status {
                S::Downloaded { .. } => {
                    format!(
                        "{} is ready",
                        version.map_or("Update".to_owned(), |v| format!("Claudius {v}"))
                    )
                }
                S::Downloading { percent } => format!("Downloading {name}\u{2026} {percent}%"),
                S::Installing { .. } => format!("Installing {name}\u{2026}"),
                _ => format!(
                    "{} is available",
                    version.map_or("An update".to_owned(), |v| format!("Claudius {v}"))
                ),
            };
            let fill = match status {
                S::Downloading { percent } => Some(Fill {
                    percent: *percent,
                    pulse: false,
                }),
                S::Installing { .. } => Some(Fill {
                    percent: 100,
                    pulse: true,
                }),
                S::Downloaded { .. } => Some(Fill {
                    percent: 100,
                    pulse: false,
                }),
                _ => None,
            };
            let (icon, spin) = match status {
                S::Downloading { .. } | S::Installing { .. } => ("Loader2", true),
                S::Downloaded { .. } => ("RefreshCw", false),
                _ => ("Sparkles", false),
            };
            let mut buttons = vec![BannerButton {
                id: "updater-open-modal",
                label: if ready {
                    "Details"
                } else if matches!(status, S::Available { .. }) {
                    "View update"
                } else {
                    "View progress"
                },
                icon: (!ready).then_some("ArrowDownToLine"),
                filled: !ready,
                medium: false,
                action: BannerAction::OpenModal,
            }];
            if ready {
                buttons.push(BannerButton {
                    id: "updater-banner-restart",
                    label: "Restart now",
                    icon: Some("RefreshCw"),
                    filled: true,
                    medium: true,
                    action: BannerAction::Apply,
                });
            }
            Some(Banner {
                pane: "updater-banner-electron",
                state: Some(status.kind()),
                tone: Tone::Emerald,
                layout: Layout::Strip,
                icon,
                spin,
                label,
                detail: ready.then(|| {
                    // Not the web's "your work is left as is": turns end (GF406).
                    "restart when you're ready \u{2014} it stops what Claude is running".to_owned()
                }),
                detail_title: None,
                truncate: false,
                fill,
                buttons,
                dismiss: None,
            })
        }
        // L558-587: this build can't install it in place; per-version close.
        S::ManualDownload { version: v, .. } => {
            if mem.dismissed_version.as_deref() == Some(v.as_str()) {
                return None;
            }
            Some(Banner {
                pane: "updater-banner-electron-manual",
                state: None,
                tone: Tone::Emerald,
                layout: Layout::Flat,
                icon: "Sparkles",
                spin: false,
                label: format!("Claudius {v} is available"),
                detail: Some(
                    "download the new version and drag it into Applications to update".to_owned(),
                ),
                detail_title: None,
                truncate: false,
                fill: None,
                buttons: vec![BannerButton {
                    id: "updater-banner-download",
                    label: "Download update",
                    icon: Some("ArrowDownToLine"),
                    filled: true,
                    medium: false,
                    action: BannerAction::Apply,
                }],
                dismiss: Some(DismissButton {
                    id: "updater-banner-dismiss",
                    label: "Dismiss until a newer version is available",
                    title: "Dismiss until a newer version is available",
                    dismissal: Dismissal::Version(v.clone()),
                }),
            })
        }
        // L594-624: the release has no manifest; muted amber, Retry.
        // Expected until the releases carry the native app (N20).
        S::FeedUnavailable { message } if is_before_native_releases(message) => None,
        S::FeedUnavailable { message } => {
            if mem.dismissed_error.as_deref() == Some(message.as_str()) {
                return None;
            }
            Some(Banner {
                pane: "updater-banner-electron-feed",
                state: None,
                tone: Tone::Amber,
                layout: Layout::Flat,
                icon: "TriangleAlert",
                spin: false,
                label: "Update check couldn't complete".to_owned(),
                // JSX folds the line break inside the text into one space.
                detail: Some(
                    "the latest release is missing its update manifest \u{2014} a newer version \
                     may exist but can't be installed yet."
                        .to_owned(),
                ),
                detail_title: Some(message.clone()),
                truncate: false,
                fill: None,
                buttons: vec![check_button("updater-banner-retry", "Retry")],
                dismiss: Some(DismissButton {
                    id: "updater-banner-dismiss",
                    label: "Dismiss update-feed notice",
                    title: DISMISS_UNTIL_CHANGED,
                    dismissal: Dismissal::Error(message.clone()),
                }),
            })
        }
        // L631-667: macOS's App Management gate; amber, actionable.
        S::BlockedAppManagement { message } => {
            if mem.dismissed_error.as_deref() == Some(message.as_str()) {
                return None;
            }
            Some(Banner {
                pane: "updater-banner-electron-blocked",
                state: None,
                tone: Tone::Amber,
                layout: Layout::Flat,
                icon: "ShieldAlert",
                spin: false,
                label: "macOS blocked the update".to_owned(),
                detail: Some(
                    "Allow Claudius in Privacy & Security \u{2192} App Management to update \
                     automatically."
                        .to_owned(),
                ),
                detail_title: None,
                truncate: false,
                fill: None,
                buttons: vec![
                    BannerButton {
                        id: "updater-banner-app-management",
                        label: "Open Privacy & Security",
                        icon: Some("ShieldAlert"),
                        filled: true,
                        medium: false,
                        action: BannerAction::OpenAppManagementSettings,
                    },
                    check_button("updater-banner-retry", "Retry update"),
                ],
                dismiss: Some(DismissButton {
                    id: "updater-banner-dismiss",
                    label: "Dismiss App Management notice",
                    title: DISMISS_UNTIL_CHANGED,
                    dismissal: Dismissal::Error(message.clone()),
                }),
            })
        }
        // L669-697: any other failure; red, the message truncated.
        S::Error { message } => {
            if mem.dismissed_error.as_deref() == Some(message.as_str()) {
                return None;
            }
            Some(Banner {
                pane: "updater-banner-electron",
                state: None,
                tone: Tone::Red,
                layout: Layout::Flat,
                icon: "TriangleAlert",
                spin: false,
                label: "Updater error".to_owned(),
                detail: Some(message.clone()),
                detail_title: Some(message.clone()),
                truncate: true,
                fill: None,
                buttons: vec![check_button("updater-banner-retry", "Retry check")],
                dismiss: Some(DismissButton {
                    id: "updater-banner-dismiss",
                    label: "Dismiss updater error",
                    title: DISMISS_UNTIL_CHANGED,
                    dismissal: Dismissal::Error(message.clone()),
                }),
            })
        }
    }
}
