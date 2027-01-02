//! The pure rules: the arming gate (the executable's path × the
//! `CLAUDIUS_UPDATER_DISABLED` switch), the baked release counter, the
//! directories, and the card's model for each of the 12 statuses, its
//! strings checked against components/updater/UpdaterSettingsSection.tsx
//! (cited by line).

use claudius_self_update::{RELEASES_URL, UpdaterStatus, updater_arming};
use claudius_updater::Action;
use claudius_updater::arming::{
    BAKED_RELEASE, DISABLED_ENV, arming, arming_on, baked_release, directories, is_packaged,
    release_counter,
};
use claudius_updater::card::{
    self, APP_MANAGEMENT, Button, ButtonKind, CHECK, DOWNLOAD, MANUAL_DOWNLOAD, OPEN_UPDATER,
    OPEN_UPDATER_HREF, RESTART, SUBTITLE, Span, StatusIcon, TITLE, Tone,
};

const BUNDLED: &str = "/Applications/Claudius.app/Contents/MacOS/claudius-app";

#[test]
fn the_disabled_switch_is_the_ts_name() {
    assert_eq!(DISABLED_ENV, "CLAUDIUS_UPDATER_DISABLED");
}

#[test]
fn only_a_bundles_own_executable_is_packaged() {
    for (path, packaged) in [
        (BUNDLED, true),
        (
            "/Users/me/Applications/Claudius Native.app/Contents/MacOS/Claudius",
            true,
        ),
        // A read-only volume still arms; the stage refuses it (U19d).
        (
            "/Volumes/Claudius/Claudius.app/Contents/MacOS/claudius-app",
            true,
        ),
        // `cargo run` / tests / dev.
        (
            "/Users/me/claudius/rust/app/target/debug/claudius-app",
            false,
        ),
        (
            "/Users/me/claudius/rust/app/target/debug/deps/updater-0123abcd",
            false,
        ),
        // A directory merely named `*.app`: the first `.app/` is the
        // bundle root `appBundleFromExecPath` takes, and it isn't one.
        ("/Users/me/src/my.app/target/debug/claudius-app", false),
        (
            "/Users/me/my.app/Claudius.app/Contents/MacOS/claudius-app",
            false,
        ),
        // Elsewhere in a bundle.
        ("/Applications/Claudius.app/Contents/Helpers/claude", false),
        ("/Applications/Claudius.app/Contents/MacOS/", false),
        (
            "/Applications/Claudius.app/Contents/MacOS/sub/claudius-app",
            false,
        ),
        ("/Applications/Claudius.app", false),
        ("/Applications/Claudius.application/Contents/MacOS/x", false),
        ("", false),
    ] {
        assert_eq!(is_packaged(path), packaged, "{path}");
    }
}

#[test]
fn arming_is_packaged_and_not_disabled() {
    // updater.ts L163-169: an unpackaged build never arms.
    assert!(!updater_arming(false, false).arm);
    for (path, disabled, armed) in [
        (BUNDLED, None, true),
        (BUNDLED, Some("1"), false),
        // Exactly "1" (scheduler.ts L35's reading).
        (BUNDLED, Some("0"), true),
        (BUNDLED, Some(""), true),
        (BUNDLED, Some("true"), true),
        (BUNDLED, Some(" 1"), true),
        (BUNDLED, Some("1 "), true),
        (
            "/Users/me/claudius/rust/app/target/debug/claudius-app",
            None,
            false,
        ),
        (
            "/Users/me/claudius/rust/app/target/debug/claudius-app",
            Some("0"),
            false,
        ),
        (
            "/Users/me/claudius/rust/app/target/debug/claudius-app",
            Some("1"),
            false,
        ),
        ("", None, false),
    ] {
        // On macOS, where it arms at all (the next test): `arming` on any
        // other host is `false` whatever the path.
        assert_eq!(
            arming_on("darwin", path, disabled),
            armed,
            "{path} {disabled:?}"
        );
    }
}

#[test]
fn the_updater_arms_on_macos_only() {
    // U19a(6): no Linux or Windows updater, whatever the path looks like.
    assert!(arming_on("darwin", BUNDLED, None));
    assert!(!arming_on("darwin", BUNDLED, Some("1")));
    // `arming` is `arming_on` for the host it runs on.
    assert_eq!(arming(BUNDLED, None), cfg!(target_os = "macos"));
    for platform in ["linux", "win32", "freebsd", ""] {
        assert!(!arming_on(platform, BUNDLED, None), "{platform}");
    }
    assert_eq!(arming(BUNDLED, None), cfg!(target_os = "macos"), "this OS");
}

#[test]
fn the_release_counter_reads_as_release_counter_ts() {
    // releaseCounterFromServerFiles (release-counter.ts L41-50):
    // `/^\d+$/.test(raw.trim())` then `Number(raw.trim())`.
    for (raw, want) in [
        (None, None),
        (Some("7"), Some(7.)),
        (Some("0"), Some(0.)),
        (Some("007"), Some(7.)),
        (Some(" 12 \n"), Some(12.)),
        (Some("\u{feff}3\u{2028}"), Some(3.)),
        (Some("99999999999999999999"), Some(1e20)),
        (Some(""), None),
        (Some("  "), None),
        (Some("1.5"), None),
        (Some("-1"), None),
        (Some("+1"), None),
        (Some("1e3"), None),
        (Some("abc"), None),
        (Some("1 2"), None),
        // `\d` is ASCII; JS `trim` keeps NEL.
        (Some("\u{663}"), None),
        (Some("\u{85}3"), None),
    ] {
        assert_eq!(release_counter(raw), want, "{raw:?}");
    }
    assert_eq!(baked_release(), release_counter(BAKED_RELEASE));
}

#[test]
fn the_directories_are_the_updaters_own() {
    assert_eq!(
        directories("/Users/me"),
        (
            "/Users/me/.claude/.claudius/native-app".to_string(),
            "/Users/me/.claude/.claudius/native-app/update-staging".to_string(),
        )
    );
}

fn icon(name: &'static str, tone: Tone, spin: bool) -> StatusIcon {
    StatusIcon { name, tone, spin }
}

fn plain(t: &str) -> Span {
    Span {
        text: t.into(),
        medium: false,
        tone: Tone::Foreground,
    }
}

fn muted(t: &str) -> Span {
    Span {
        text: t.into(),
        medium: false,
        tone: Tone::Muted,
    }
}

fn medium(t: &str, tone: Tone) -> Span {
    Span {
        text: t.into(),
        medium: true,
        tone,
    }
}

fn s(t: &str) -> String {
    t.to_string()
}

/// A status, its icon, its text's spans, the text's `title`, its buttons.
type Row = (
    UpdaterStatus,
    StatusIcon,
    Vec<Span>,
    Option<&'static str>,
    Vec<Button>,
);

/// Every status, with what the TSX draws for it: the icon (L310-321), the
/// text (L324-397) with its `title`, and the buttons (L255-302).
fn table() -> Vec<Row> {
    use UpdaterStatus as S;
    let emerald = Tone::Step("emerald-400");
    let amber = Tone::Step("amber-400");
    vec![
        // L393-396 (default).
        (
            S::Idle,
            icon("RefreshCw", Tone::Muted, false),
            vec![muted("Not checked yet.")],
            None,
            vec![CHECK],
        ),
        // L326-327.
        (
            S::Checking,
            icon("Loader2", Tone::Accent, true),
            vec![muted("Checking for updates…")],
            None,
            vec![CHECK],
        ),
        // L378-383.
        (
            S::UpToDate {
                version: s("0.3.327.2"),
            },
            icon("CheckCircle2", emerald, false),
            vec![muted("You're on the latest version (0.3.327.2).")],
            None,
            vec![CHECK],
        ),
        // L384-392.
        (
            S::Offline {
                message: s("net::ERR_INTERNET_DISCONNECTED"),
            },
            icon("WifiOff", Tone::Muted, false),
            vec![
                medium("Couldn't reach GitHub.", Tone::Foreground),
                plain(" "),
                muted(
                    "The update check didn't go through — usually a network blip or GitHub having a moment. Try again shortly.",
                ),
            ],
            Some("net::ERR_INTERNET_DISCONNECTED"),
            vec![CHECK],
        ),
        // L328-334, L255-263.
        (
            S::Available {
                version: s("0.3.330.1"),
            },
            icon("Sparkles", emerald, false),
            vec![
                medium("Claudius 0.3.330.1", Tone::Foreground),
                plain(" available — download when you're ready."),
            ],
            None,
            vec![DOWNLOAD, CHECK],
        ),
        // L335-336: no buttons while it downloads (L293).
        (
            S::Downloading { percent: 42 },
            icon("Loader2", Tone::Accent, true),
            vec![medium("Downloading update… 42%", Tone::Foreground)],
            None,
            vec![],
        ),
        // L337-338.
        (
            S::Installing {
                version: s("0.3.330.1"),
            },
            icon("Loader2", Tone::Accent, true),
            vec![medium("Installing Claudius 0.3.330.1…", Tone::Foreground)],
            None,
            vec![],
        ),
        // L339-345, L265-273.
        (
            S::Downloaded {
                version: s("0.3.330.1"),
            },
            icon("Sparkles", emerald, false),
            vec![
                medium(
                    "Update ready: Claudius 0.3.330.1",
                    Tone::Steps("emerald-300", "emerald-800"),
                ),
                muted(" — restart to install."),
            ],
            None,
            vec![RESTART, CHECK],
        ),
        // L362-367.
        (
            S::Error {
                message: s("spawn /bin/bash EACCES"),
            },
            icon("TriangleAlert", Tone::Step("red-400"), false),
            vec![Span {
                text: s("Updater error: spawn /bin/bash EACCES"),
                medium: false,
                tone: Tone::Steps("red-300", "red-800"),
            }],
            Some("spawn /bin/bash EACCES"),
            vec![CHECK],
        ),
        // L353-361, L285-292.
        (
            S::BlockedAppManagement {
                message: s("operation not permitted"),
            },
            icon("ShieldAlert", amber, false),
            vec![
                medium(
                    "macOS blocked the update.",
                    Tone::Steps("amber-200", "amber-800"),
                ),
                plain(" "),
                muted("Allow Claudius in Privacy & Security → App Management."),
            ],
            None,
            vec![APP_MANAGEMENT, CHECK],
        ),
        // L368-377.
        (
            S::FeedUnavailable {
                message: s("HttpError: 404 latest-native-mac.yml"),
            },
            icon("TriangleAlert", amber, false),
            vec![
                medium(
                    "Update check couldn't complete.",
                    Tone::Steps("amber-200", "amber-800"),
                ),
                plain(" "),
                muted(
                    "The latest release is missing its update manifest — a newer version may exist but can't be installed yet.",
                ),
            ],
            Some("HttpError: 404 latest-native-mac.yml"),
            vec![CHECK],
        ),
        // L346-352, L275-283.
        (
            S::ManualDownload {
                version: s("0.3.330.1"),
                url: s(RELEASES_URL),
            },
            icon("Sparkles", emerald, false),
            vec![
                medium("Claudius 0.3.330.1", Tone::Foreground),
                plain(" available — download and drag into Applications to update."),
            ],
            None,
            vec![MANUAL_DOWNLOAD, CHECK],
        ),
    ]
}

#[test]
fn the_table_covers_all_twelve_kinds() {
    let kinds: std::collections::BTreeSet<&str> = table().iter().map(|r| r.0.kind()).collect();
    assert_eq!(kinds.len(), 12, "{kinds:?}");
}

#[test]
fn each_status_draws_the_tsx_icon_text_and_buttons() {
    for (status, want_icon, want_spans, want_title, want_buttons) in table() {
        let model = card::card(&status);
        let kind = status.kind();
        assert_eq!(model.icon, want_icon, "{kind}");
        assert_eq!(model.text.spans, want_spans, "{kind}");
        assert_eq!(model.text.title.as_deref(), want_title, "{kind}");
        assert_eq!(model.buttons, want_buttons, "{kind}");
        assert_eq!(card::status_icon(&status), want_icon, "{kind}");
        assert_eq!(card::buttons(&status), want_buttons, "{kind}");
    }
}

#[test]
fn up_to_date_without_a_version_drops_the_parentheses() {
    // L381: `status.version ? ` (${status.version})` : ""`.
    let text = card::status_text(&UpdaterStatus::UpToDate { version: s("") });
    assert_eq!(text.plain(), "You're on the latest version.");
}

#[test]
fn the_buttons_are_the_tsx_ones() {
    // L255-302: label, icon, test id, look, and the hook's invoker.
    let want = [
        (
            DOWNLOAD,
            "electron-update-start-download",
            "Download",
            "ArrowDownToLine",
            ButtonKind::Emerald,
            Action::Download,
        ),
        (
            RESTART,
            "electron-update-install",
            "Restart & install",
            "RefreshCw",
            ButtonKind::Emerald,
            Action::Apply,
        ),
        (
            MANUAL_DOWNLOAD,
            "electron-update-download",
            "Download",
            "ArrowDownToLine",
            ButtonKind::Emerald,
            Action::Apply,
        ),
        (
            APP_MANAGEMENT,
            "electron-update-app-management",
            "Privacy & Security",
            "ShieldAlert",
            ButtonKind::Amber,
            Action::OpenAppManagementSettings,
        ),
        (
            CHECK,
            "electron-update-check",
            "Check now",
            "RefreshCw",
            ButtonKind::Plain,
            Action::Check,
        ),
    ];
    for (b, id, label, icon, kind, action) in want {
        assert_eq!(b.id, id);
        assert_eq!(b.label, label);
        assert_eq!(b.icon, icon);
        assert_eq!(b.kind, kind, "{label}");
        assert_eq!(b.action, action, "{label}");
    }
}

#[test]
fn the_header_is_the_tsx_one() {
    // L236-246.
    assert_eq!(TITLE, "Self-update");
    assert_eq!(
        SUBTITLE,
        "Desktop app — you choose when to download a new version and when to restart into it."
    );
    assert_eq!(OPEN_UPDATER, "Open updater");
    assert_eq!(OPEN_UPDATER_HREF, "/updater");
}

#[test]
fn the_plain_text_joins_the_spans() {
    let text = card::status_text(&UpdaterStatus::BlockedAppManagement { message: s("x") });
    assert_eq!(
        text.plain(),
        "macOS blocked the update. Allow Claudius in Privacy & Security → App Management."
    );
    assert_eq!(text.title, None);
}
