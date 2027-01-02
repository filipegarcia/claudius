//! The desktop "Self-update" card as data: `ElectronUpdaterSettings`,
//! `ElectronStatusIcon` and `ElectronStatusText`
//! (components/updater/UpdaterSettingsSection.tsx L230-398) for one
//! [`UpdaterStatus`]. [`crate::view`] draws it; the tests read it.

use claudius_gpui_theme::ThemeName;
use claudius_self_update::{UpdaterStatus, is_before_native_releases};

/// The card's title (L236).
pub const TITLE: &str = "Self-update";

/// Its subtitle (L237-239).
pub const SUBTITLE: &str =
    "Desktop app — you choose when to download a new version and when to restart into it.";

/// The header's link (L241-246) and where it goes.
pub const OPEN_UPDATER: &str = "Open updater";
pub const OPEN_UPDATER_HREF: &str = "/updater";

/// What a button does: the hook's invokers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `download` (`updater:download`).
    Download,
    /// `apply` (`updater:apply`).
    Apply,
    /// `openAppManagementSettings`.
    OpenAppManagementSettings,
    /// `check` (`updater:check`).
    Check,
}

/// A colour the card uses: the palette's, or a Tailwind step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The inherited text colour (`--foreground`).
    Foreground,
    /// `text-[var(--muted)]`.
    Muted,
    /// `text-[var(--accent)]`.
    Accent,
    /// A Tailwind colour step (`emerald-400`, …).
    Step(&'static str),
    /// A Tailwind step and its `light-theme:` step (`text-emerald-300
    /// light-theme:text-emerald-800`): the second on the light themes.
    Steps(&'static str, &'static str),
}

/// The Tailwind step a tone names in `theme` (a [`Tone::Steps`] pair
/// resolved); `None` for the palette's colours.
pub fn tone_step(tone: Tone, theme: ThemeName) -> Option<&'static str> {
    match tone {
        Tone::Step(name) => Some(name),
        Tone::Steps(base, light) => Some(theme.light_theme(base, light)),
        Tone::Foreground | Tone::Muted | Tone::Accent => None,
    }
}

/// A tinted button's colours in `theme`, each a Tailwind step at an
/// opacity (%): its border, background, hovered background and text.
/// `None` for the plain button, which takes the palette's.
///
/// On the light themes (U19f1) both labels take their hue's 800 step, and
/// the emerald border goes solid: the focus ring is inset, under the 1 px
/// border, and a 40% border tinted its outer pixel olive.
pub fn tinted_look(kind: ButtonKind, theme: ThemeName) -> Option<[(&'static str, f64); 4]> {
    match kind {
        ButtonKind::Emerald => Some([
            ("emerald-500", theme.light_theme(40., 100.)),
            ("emerald-500", 15.),
            ("emerald-500", 25.),
            (theme.light_theme("emerald-100", "emerald-800"), 100.),
        ]),
        ButtonKind::Amber => Some([
            ("amber-500", 40.),
            ("amber-500", 15.),
            ("amber-500", 25.),
            (theme.light_theme("amber-100", "amber-800"), 100.),
        ]),
        ButtonKind::Plain => None,
    }
}

/// The status's icon (`ElectronStatusIcon`, L310-322): a lucide-react name,
/// its colour, and whether it turns (`animate-spin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusIcon {
    pub name: &'static str,
    pub tone: Tone,
    pub spin: bool,
}

/// One `<span>` of the status text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    /// `font-medium`.
    pub medium: bool,
    pub tone: Tone,
}

/// The status text (`ElectronStatusText`, L324-398): its spans in order
/// and the `title` (a hover tooltip) some of them carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusText {
    pub spans: Vec<Span>,
    pub title: Option<String>,
}

impl StatusText {
    /// The text as read: the spans joined.
    pub fn plain(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A button's look: the emerald and amber "call to action" pills, or the
/// plain bordered one (L258-302).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// `border-emerald-500/40 bg-emerald-500/15 text-emerald-100
    /// hover:bg-emerald-500/25 light-theme:border-emerald-500
    /// light-theme:text-emerald-800`.
    Emerald,
    /// The same in amber, with only `light-theme:text-amber-800`.
    Amber,
    /// `border-[var(--border)] bg-[var(--panel-2)] hover:bg-[var(--panel)]`.
    Plain,
}

/// One button: its element id (the TS's `data-testid` where it has one),
/// label, lucide icon, look and action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub kind: ButtonKind,
    pub action: Action,
}

/// The card for one status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub icon: StatusIcon,
    pub text: StatusText,
    pub buttons: Vec<Button>,
}

/// `ElectronStatusIcon` (L310-322).
pub fn status_icon(status: &UpdaterStatus) -> StatusIcon {
    use UpdaterStatus as S;
    let (name, tone, spin) = match status {
        S::Checking | S::Downloading { .. } | S::Installing { .. } => {
            ("Loader2", Tone::Accent, true)
        }
        S::Available { .. } | S::Downloaded { .. } | S::ManualDownload { .. } => {
            ("Sparkles", Tone::Step("emerald-400"), false)
        }
        S::Offline { .. } => ("WifiOff", Tone::Muted, false),
        S::Idle => ("RefreshCw", Tone::Muted, false),
        S::BlockedAppManagement { .. } => ("ShieldAlert", Tone::Step("amber-400"), false),
        S::Error { .. } => ("TriangleAlert", Tone::Step("red-400"), false),
        S::FeedUnavailable { message } if is_before_native_releases(message) => {
            ("RefreshCw", Tone::Muted, false)
        }
        S::FeedUnavailable { .. } => ("TriangleAlert", Tone::Step("amber-400"), false),
        S::UpToDate { .. } => ("CheckCircle2", Tone::Step("emerald-400"), false),
    };
    StatusIcon { name, tone, spin }
}

fn span(text: impl Into<String>, medium: bool, tone: Tone) -> Span {
    Span {
        text: text.into(),
        medium,
        tone,
    }
}

fn plain(text: impl Into<String>) -> Span {
    span(text, false, Tone::Foreground)
}

fn muted(text: impl Into<String>) -> Span {
    span(text, false, Tone::Muted)
}

fn medium(text: impl Into<String>) -> Span {
    span(text, true, Tone::Foreground)
}

/// `ElectronStatusText` (L324-398). JSX's line breaks inside a text run
/// read as one space; `{" "}` is a space of its own.
pub fn status_text(status: &UpdaterStatus) -> StatusText {
    use UpdaterStatus as S;
    let mut title = None;
    let spans = match status {
        S::Checking => vec![muted("Checking for updates…")],
        S::Available { version } => vec![
            medium(format!("Claudius {version}")),
            plain(" available — download when you're ready."),
        ],
        S::Downloading { percent } => vec![medium(format!("Downloading update… {percent}%"))],
        S::Installing { version } => vec![medium(format!("Installing Claudius {version}…"))],
        S::Downloaded { version } => vec![
            span(
                format!("Update ready: Claudius {version}"),
                true,
                Tone::Steps("emerald-300", "emerald-800"),
            ),
            muted(" — restart to install."),
        ],
        S::ManualDownload { version, .. } => vec![
            medium(format!("Claudius {version}")),
            plain(" available — download and drag into Applications to update."),
        ],
        S::BlockedAppManagement { .. } => vec![
            span(
                "macOS blocked the update.",
                true,
                Tone::Steps("amber-200", "amber-800"),
            ),
            plain(" "),
            muted("Allow Claudius in Privacy & Security → App Management."),
        ],
        S::Error { message } => {
            title = Some(message.clone());
            vec![span(
                format!("Updater error: {message}"),
                false,
                Tone::Steps("red-300", "red-800"),
            )]
        }
        S::FeedUnavailable { message } if is_before_native_releases(message) => {
            title = Some(message.clone());
            vec![
                medium("No native release yet."),
                plain(" "),
                muted(
                    "Claudius's releases don't include the native app so far, so there is nothing to update to.",
                ),
            ]
        }
        S::FeedUnavailable { message } => {
            title = Some(message.clone());
            vec![
                span(
                    "Update check couldn't complete.",
                    true,
                    Tone::Steps("amber-200", "amber-800"),
                ),
                plain(" "),
                muted(
                    "The latest release is missing its update manifest — a newer version may \
                     exist but can't be installed yet.",
                ),
            ]
        }
        S::UpToDate { version } => {
            // `status.version ? ` (${status.version})` : ""`: an empty
            // version is falsy.
            let suffix = if version.is_empty() {
                String::new()
            } else {
                format!(" ({version})")
            };
            vec![muted(format!("You're on the latest version{suffix}."))]
        }
        S::Offline { message } => {
            title = Some(message.clone());
            vec![
                medium("Couldn't reach GitHub."),
                plain(" "),
                muted(
                    "The update check didn't go through — usually a network blip or GitHub having a moment. Try again shortly.",
                ),
            ]
        }
        // `default` (`idle`): no claim about being current.
        S::Idle => vec![muted("Not checked yet.")],
    };
    StatusText { spans, title }
}

/// "Download" on `available` (L254-263).
pub const DOWNLOAD: Button = Button {
    id: "electron-update-start-download",
    label: "Download",
    icon: "ArrowDownToLine",
    kind: ButtonKind::Emerald,
    action: Action::Download,
};

/// "Restart & install" on `downloaded` (L264-273).
pub const RESTART: Button = Button {
    id: "electron-update-install",
    label: "Restart & install",
    icon: "RefreshCw",
    kind: ButtonKind::Emerald,
    action: Action::Apply,
};

/// "Download" on `manual-download` (L274-283): `apply`, which opens the
/// Releases page.
pub const MANUAL_DOWNLOAD: Button = Button {
    id: "electron-update-download",
    label: "Download",
    icon: "ArrowDownToLine",
    kind: ButtonKind::Emerald,
    action: Action::Apply,
};

/// "Privacy & Security" on `blocked-app-management` (L284-292; the TS has
/// no `data-testid`, so the id is ours).
pub const APP_MANAGEMENT: Button = Button {
    id: "electron-update-app-management",
    label: "Privacy & Security",
    icon: "ShieldAlert",
    kind: ButtonKind::Amber,
    action: Action::OpenAppManagementSettings,
};

/// "Check now" in every state but `downloading` and `installing`
/// (L293-302).
pub const CHECK: Button = Button {
    id: "electron-update-check",
    label: "Check now",
    icon: "RefreshCw",
    kind: ButtonKind::Plain,
    action: Action::Check,
};

/// The buttons for a status, in the TS's order (L254-302).
pub fn buttons(status: &UpdaterStatus) -> Vec<Button> {
    use UpdaterStatus as S;
    let mut out = Vec::new();
    match status {
        S::Available { .. } => out.push(DOWNLOAD),
        S::Downloaded { .. } => out.push(RESTART),
        S::ManualDownload { .. } => out.push(MANUAL_DOWNLOAD),
        S::BlockedAppManagement { .. } => out.push(APP_MANAGEMENT),
        _ => {}
    }
    if !matches!(status, S::Downloading { .. } | S::Installing { .. }) {
        out.push(CHECK);
    }
    out
}

/// The whole card for `status`.
pub fn card(status: &UpdaterStatus) -> Card {
    Card {
        icon: status_icon(status),
        text: status_text(status),
        buttons: buttons(status),
    }
}
