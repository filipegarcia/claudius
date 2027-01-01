//! The banner, the update modal and its changelog as data (U30): what
//! `ElectronUpdaterBanner` (UpdaterBanner.tsx L405-698) and `UpdateModal`
//! (UpdateModal.tsx) render for each status, the banner's memory (the
//! version `downloading` keeps, the dismissals), `formatBytes` as JS
//! rounds, and the changelog request.

use claudius_self_update::UpdaterStatus;
use claudius_transport::Response;
use claudius_updater::banner::{
    BannerAction, DISMISS_UNTIL_CHANGED, Dismissal, Fill, Layout, Memory, Tone, UPDATE_DISMISS_KEY,
    banner, is_strip,
};
use claudius_updater::changelog::{self, ChangelogData as _, FixtureChangelogData, demo};
use claudius_updater::modal::{
    self, ButtonKind, CLOSE_ID, ModalAction, StepState, format_bytes, hidden_label, modal,
    since_label, step_states,
};

const V: &str = "0.3.330.1";

fn available(v: &str) -> UpdaterStatus {
    UpdaterStatus::Available { version: v.into() }
}

fn seen(statuses: &[UpdaterStatus]) -> Memory {
    let mut m = Memory::default();
    for s in statuses {
        m.observe(s);
    }
    m
}

fn ids(b: &claudius_updater::banner::Banner) -> Vec<&'static str> {
    b.buttons.iter().map(|b| b.id).collect()
}

#[test]
fn the_dismiss_key_is_the_tsx_one() {
    assert_eq!(
        UPDATE_DISMISS_KEY,
        "claudius.updater.availableVersion.dismissed"
    );
}

#[test]
fn quiet_statuses_draw_nothing() {
    for s in [
        UpdaterStatus::Idle,
        UpdaterStatus::Checking,
        UpdaterStatus::UpToDate {
            version: "0.3.327.0".into(),
        },
        UpdaterStatus::Offline {
            message: "net::ERR_INTERNET_DISCONNECTED".into(),
        },
    ] {
        assert_eq!(banner(&s, &seen(std::slice::from_ref(&s))), None, "{s:?}");
        assert!(!is_strip(&s));
    }
}

#[test]
fn available_is_the_green_strip_with_view_update() {
    let s = available(V);
    let b = banner(&s, &seen(std::slice::from_ref(&s))).unwrap();
    assert_eq!(b.pane, "updater-banner-electron");
    assert_eq!(b.state, Some("available"));
    assert_eq!((b.tone, b.layout), (Tone::Emerald, Layout::Strip));
    assert_eq!((b.icon, b.spin), ("Sparkles", false));
    assert_eq!(b.label, "Claudius 0.3.330.1 is available");
    assert_eq!(b.detail, None);
    assert_eq!(b.fill, None);
    assert_eq!(ids(&b), ["updater-open-modal"]);
    let open = b.buttons[0];
    assert_eq!(open.label, "View update");
    assert_eq!(open.icon, Some("ArrowDownToLine"));
    assert!(open.filled && !open.medium);
    assert_eq!(open.action, BannerAction::OpenModal);
    assert_eq!(b.dismiss, None);
    // Without a remembered version (an empty one isn't remembered).
    let blank = available("");
    let b = banner(&blank, &seen(std::slice::from_ref(&blank))).unwrap();
    assert_eq!(b.label, "An update is available");
}

#[test]
fn downloading_keeps_the_version_an_earlier_status_named() {
    let d = UpdaterStatus::Downloading { percent: 42 };
    let b = banner(&d, &seen(&[available(V), d.clone()])).unwrap();
    assert_eq!(b.label, "Downloading Claudius 0.3.330.1\u{2026} 42%");
    assert_eq!(b.state, Some("downloading"));
    assert_eq!((b.icon, b.spin), ("Loader2", true));
    assert_eq!(
        b.fill,
        Some(Fill {
            percent: 42,
            pulse: false
        })
    );
    assert_eq!(b.buttons[0].label, "View progress");
    assert!(b.buttons[0].filled);
    // Never told a version: "the update".
    let b = banner(&d, &seen(std::slice::from_ref(&d))).unwrap();
    assert_eq!(b.label, "Downloading the update\u{2026} 42%");
}

#[test]
fn installing_pulses_full_and_downloaded_offers_restart() {
    let i = UpdaterStatus::Installing { version: V.into() };
    let b = banner(&i, &seen(std::slice::from_ref(&i))).unwrap();
    assert_eq!(b.label, "Installing Claudius 0.3.330.1\u{2026}");
    assert_eq!(
        b.fill,
        Some(Fill {
            percent: 100,
            pulse: true
        })
    );
    assert_eq!(b.buttons[0].label, "View progress");

    let d = UpdaterStatus::Downloaded { version: V.into() };
    let b = banner(&d, &seen(std::slice::from_ref(&d))).unwrap();
    assert_eq!(b.label, "Claudius 0.3.330.1 is ready");
    assert_eq!(
        b.detail.as_deref(),
        Some("restart when you're ready \u{2014} it stops what Claude is running")
    );
    assert_eq!((b.icon, b.spin), ("RefreshCw", false));
    assert_eq!(
        b.fill,
        Some(Fill {
            percent: 100,
            pulse: false
        })
    );
    assert_eq!(ids(&b), ["updater-open-modal", "updater-banner-restart"]);
    let (details, restart) = (b.buttons[0], b.buttons[1]);
    assert_eq!(details.label, "Details");
    assert_eq!(details.icon, None);
    assert!(!details.filled);
    assert_eq!(restart.label, "Restart now");
    assert_eq!(restart.icon, Some("RefreshCw"));
    assert!(restart.filled && restart.medium);
    assert_eq!(restart.action, BannerAction::Apply);
    assert!(is_strip(&d));
}

#[test]
fn manual_download_closes_per_version() {
    let s = UpdaterStatus::ManualDownload {
        version: V.into(),
        url: "https://github.com/filipegarcia/claudius/releases".into(),
    };
    let mut mem = seen(std::slice::from_ref(&s));
    let b = banner(&s, &mem).unwrap();
    assert_eq!(b.pane, "updater-banner-electron-manual");
    assert_eq!(
        (b.tone, b.layout, b.state),
        (Tone::Emerald, Layout::Flat, None)
    );
    assert_eq!(b.label, "Claudius 0.3.330.1 is available");
    assert_eq!(
        b.detail.as_deref(),
        Some("download the new version and drag it into Applications to update")
    );
    assert_eq!(b.buttons[0].label, "Download update");
    assert_eq!(b.buttons[0].action, BannerAction::Apply);
    let x = b.dismiss.unwrap();
    assert_eq!(x.label, "Dismiss until a newer version is available");
    assert_eq!(x.title, "Dismiss until a newer version is available");
    assert_eq!(x.dismissal, Dismissal::Version(V.into()));
    mem.dismiss(&x.dismissal);
    assert_eq!(banner(&s, &mem), None);
    // A newer version has another key.
    let newer = UpdaterStatus::ManualDownload {
        version: "0.3.331.0".into(),
        url: String::new(),
    };
    assert!(banner(&newer, &mem).is_some());
    // The stored version, read when the banner is made.
    assert_eq!(banner(&s, &Memory::new(Some(V.into()))), None);
    assert!(banner(&newer, &Memory::new(Some(V.into()))).is_some());
}

#[test]
fn the_error_banners_close_per_message() {
    let cases = [
        (
            UpdaterStatus::FeedUnavailable {
                message: "HttpError: 404".into(),
            },
            "updater-banner-electron-feed",
            Tone::Amber,
            "TriangleAlert",
            "Update check couldn't complete",
            vec![("updater-banner-retry", "Retry", BannerAction::Check)],
            "Dismiss update-feed notice",
        ),
        (
            UpdaterStatus::BlockedAppManagement {
                message: "the swap didn't take".into(),
            },
            "updater-banner-electron-blocked",
            Tone::Amber,
            "ShieldAlert",
            "macOS blocked the update",
            vec![
                (
                    "updater-banner-app-management",
                    "Open Privacy & Security",
                    BannerAction::OpenAppManagementSettings,
                ),
                ("updater-banner-retry", "Retry update", BannerAction::Check),
            ],
            "Dismiss App Management notice",
        ),
        (
            UpdaterStatus::Error {
                message: "spawn /bin/bash EACCES".into(),
            },
            "updater-banner-electron",
            Tone::Red,
            "TriangleAlert",
            "Updater error",
            vec![("updater-banner-retry", "Retry check", BannerAction::Check)],
            "Dismiss updater error",
        ),
    ];
    for (s, pane, tone, icon, label, buttons, close) in cases {
        let mut mem = seen(std::slice::from_ref(&s));
        let b = banner(&s, &mem).unwrap();
        assert_eq!((b.pane, b.tone, b.layout), (pane, tone, Layout::Flat));
        assert_eq!((b.icon, b.label.as_str()), (icon, label));
        let got: Vec<_> = b
            .buttons
            .iter()
            .map(|b| (b.id, b.label, b.action))
            .collect();
        assert_eq!(got, buttons);
        let x = b.dismiss.unwrap();
        assert_eq!((x.label, x.title), (close, DISMISS_UNTIL_CHANGED));
        mem.dismiss(&x.dismissal);
        assert_eq!(banner(&s, &mem), None, "{pane}");
        // Another message shows again (this launch's memory only).
        let other = match &s {
            UpdaterStatus::FeedUnavailable { .. } => UpdaterStatus::FeedUnavailable {
                message: "other".into(),
            },
            UpdaterStatus::BlockedAppManagement { .. } => UpdaterStatus::BlockedAppManagement {
                message: "other".into(),
            },
            _ => UpdaterStatus::Error {
                message: "other".into(),
            },
        };
        assert!(banner(&other, &mem).is_some(), "{pane}");
    }
    // The feed notice's detail carries the raw message as its title; the
    // error's detail is the message, truncated.
    let feed = UpdaterStatus::FeedUnavailable {
        message: "HttpError: 404".into(),
    };
    let b = banner(&feed, &Memory::default()).unwrap();
    assert_eq!(b.detail_title.as_deref(), Some("HttpError: 404"));
    assert!(b.detail.unwrap().starts_with(
        "the latest release is missing its update manifest \u{2014} a newer version may exist"
    ));
    let err = UpdaterStatus::Error {
        message: "boom".into(),
    };
    let b = banner(&err, &Memory::default()).unwrap();
    assert_eq!(
        (b.detail.as_deref(), b.detail_title.as_deref(), b.truncate),
        (Some("boom"), Some("boom"), true)
    );
}

#[test]
fn memory_remembers_only_named_versions() {
    let mut m = Memory::default();
    assert!(m.observe(&available(V)));
    assert!(!m.observe(&available(V)));
    assert!(!m.observe(&UpdaterStatus::Downloading { percent: 5 }));
    assert!(!m.observe(&available("")));
    assert_eq!(m.version.as_deref(), Some(V));
    assert!(m.observe(&UpdaterStatus::UpToDate {
        version: "0.3.327.0".into()
    }));
    assert_eq!(m.version.as_deref(), Some("0.3.327.0"));
}

// ---- the modal ------------------------------------------------------------

#[test]
fn step_states_follow_the_status_stream() {
    use StepState::*;
    assert_eq!(step_states(&available(V)), [Pending, Pending, Pending]);
    assert_eq!(
        step_states(&UpdaterStatus::Downloading { percent: 1 }),
        [Active, Pending, Pending]
    );
    assert_eq!(
        step_states(&UpdaterStatus::Installing { version: V.into() }),
        [Done, Active, Pending]
    );
    assert_eq!(
        step_states(&UpdaterStatus::Downloaded { version: V.into() }),
        [Done, Done, Done]
    );
    assert_eq!(
        step_states(&UpdaterStatus::Error {
            message: "x".into()
        }),
        [Pending, Pending, Pending]
    );
}

#[test]
fn format_bytes_rounds_as_js() {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    assert_eq!(format_bytes(0), "0 MB");
    // `Math.round`: a half goes up.
    assert_eq!(format_bytes(MIB / 2 - 1), "0 MB");
    assert_eq!(format_bytes(MIB / 2), "1 MB");
    assert_eq!(format_bytes(370 * MIB), "370 MB");
    assert_eq!(format_bytes(GIB - 1), "1024 MB");
    assert_eq!(format_bytes(GIB), "1.0 GB");
    // `(1.25).toFixed(1)` is "1.3" (an exact tie takes the larger), and
    // 1.24999… stays "1.2".
    assert_eq!(format_bytes(GIB + GIB / 4), "1.3 GB");
    assert_eq!(format_bytes(GIB + GIB / 4 - 1), "1.2 GB");
    assert_eq!(format_bytes(10 * GIB), "10.0 GB");
}

#[test]
fn available_offers_download_with_the_zip_size() {
    let m = modal(&available(V), Some(V), Some(370 << 20));
    assert_eq!(m.title, "Claudius 0.3.330.1");
    assert!(!m.busy);
    assert_eq!(m.percent, None);
    assert_eq!(m.error, None);
    let details: Vec<_> = m
        .steps
        .iter()
        .map(|s| (s.label, s.detail.as_str()))
        .collect();
    assert_eq!(
        details,
        [
            (
                "Download",
                "Fetch the new version from GitHub Releases (370 MB)"
            ),
            ("Install", "Unpack and stage the new app bundle"),
            ("Restart", "Finish the update on your schedule"),
        ]
    );
    let buttons: Vec<_> = m
        .buttons
        .iter()
        .map(|b| (b.id, b.label, b.kind, b.action))
        .collect();
    assert_eq!(
        buttons,
        [
            (CLOSE_ID, "Not now", ButtonKind::Plain, ModalAction::Close),
            (
                "updater-start-download",
                "Download in background",
                ButtonKind::Accent,
                ModalAction::Download
            ),
        ]
    );
    // No version, no size (or a zero one): the generic title and detail.
    for size in [None, Some(0)] {
        let m = modal(&available(V), None, size);
        assert_eq!(m.title, "Update Claudius");
        assert_eq!(
            m.steps[0].detail,
            "Fetch the new version from GitHub Releases"
        );
    }
}

#[test]
fn a_running_update_can_only_go_to_the_background() {
    let m = modal(
        &UpdaterStatus::Downloading { percent: 42 },
        Some(V),
        Some(1),
    );
    assert!(m.busy);
    assert_eq!(m.percent, Some(42));
    assert_eq!(m.steps[0].detail, "42%");
    let labels: Vec<_> = m.buttons.iter().map(|b| (b.id, b.label)).collect();
    assert_eq!(labels, [(CLOSE_ID, "Continue in background")]);

    let m = modal(
        &UpdaterStatus::Installing { version: V.into() },
        Some(V),
        None,
    );
    assert!(m.busy);
    assert_eq!(m.percent, None);
    assert_eq!(m.steps[0].detail, "Complete");
    assert_eq!(
        m.steps[1].detail,
        "Unpacking and staging the new app\u{2026}"
    );
    assert_eq!(m.buttons.len(), 1);
}

#[test]
fn a_staged_update_offers_later_and_restart() {
    let m = modal(
        &UpdaterStatus::Downloaded { version: V.into() },
        Some(V),
        None,
    );
    assert!(!m.busy);
    assert_eq!(m.steps[1].detail, "Staged and ready");
    assert_eq!(
        m.steps[2].detail,
        "Restart whenever you're ready \u{2014} it stops what Claude is running"
    );
    let buttons: Vec<_> = m
        .buttons
        .iter()
        .map(|b| (b.id, b.label, b.kind, b.action))
        .collect();
    assert_eq!(
        buttons,
        [
            (CLOSE_ID, "Later", ButtonKind::Plain, ModalAction::Close),
            (
                "updater-restart-now",
                "Restart now",
                ButtonKind::Emerald,
                ModalAction::Apply
            ),
        ]
    );
    // The error box, for the statuses that carry one.
    for s in [
        UpdaterStatus::Error {
            message: "boom".into(),
        },
        UpdaterStatus::BlockedAppManagement {
            message: "boom".into(),
        },
    ] {
        assert_eq!(modal(&s, None, None).error.as_deref(), Some("boom"));
    }
}

#[test]
fn the_changelog_labels() {
    assert_eq!(since_label("0.3.352.0"), "since v0.3.352.0");
    assert_eq!(hidden_label(0), None);
    assert_eq!(hidden_label(-1), None);
    assert_eq!(hidden_label(1).as_deref(), Some("+1 internal change"));
    assert_eq!(hidden_label(2).as_deref(), Some("+2 internal changes"));
    assert_eq!(modal::LOADING, "Loading changes\u{2026}");
    let log = demo("0.3.352.0", V);
    assert_eq!((log.shown(), log.hidden()), (3, 2));
}

// ---- the changelog request --------------------------------------------------

#[test]
fn the_target_is_the_offered_version_unless_it_is_running() {
    assert_eq!(changelog::target(Some(V), "0.3.352.0"), Some(V));
    assert_eq!(changelog::target(Some(V), V), None);
    assert_eq!(changelog::target(Some(""), V), None);
    assert_eq!(changelog::target(None, V), None);
}

#[test]
fn the_request_is_the_routes_with_url_search_params() {
    let req = changelog::request("0.3.352.0", V);
    assert_eq!(req.method, "GET");
    assert_eq!(
        req.url,
        "/api/updater/changelog?from=0.3.352.0&to=0.3.330.1"
    );
    assert_eq!(
        changelog::search_params(&[("a b", "x+y/é~")]),
        "a+b=x%2By%2F%C3%A9%7E"
    );
}

fn response(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: Default::default(),
        body: body.to_owned().into_bytes().into(),
    }
}

#[test]
fn any_failure_is_unavailable() {
    let log = demo("0.3.352.0", V);
    let json = serde_json::json!({
        "from": log.from,
        "to": log.to,
        "total": log.total,
        "groups": [
            {"key": "feat", "title": "New", "entries": [
                {"scope": "chat", "text": "Pin a message to the top of the transcript", "sha": "1a2b3c4d"},
                {"scope": null, "text": "Workspaces remember their last page", "sha": "5e6f7a8b"}
            ]},
            {"key": "fix", "title": "Fixes", "entries": [
                {"scope": "updater", "text": "The banner keeps the version while downloading", "sha": "9c0d1e2f"}
            ]}
        ],
        "compareUrl": log.compare_url,
    });
    assert_eq!(changelog::read(&response(200, &json.to_string())), Ok(log));
    assert_eq!(
        changelog::read(&response(502, r#"{"error":"x"}"#)),
        Err("502".into())
    );
    assert!(changelog::read(&response(400, r#"{"error":"same version"}"#)).is_err());
    assert!(changelog::read(&response(200, "<html>")).is_err());
    assert!(changelog::read(&response(200, r#"{"from":"v1"}"#)).is_err());
}

#[test]
fn the_fixture_records_and_defers() {
    let data = FixtureChangelogData::demo();
    let tx = data.defer();
    let mut held = data.changelog("0.3.352.0", V);
    assert!(futures::FutureExt::now_or_never(&mut held).is_none());
    tx.send(Err("x".into())).unwrap();
    assert_eq!(futures::executor::block_on(held), Err("x".into()));
    assert!(futures::executor::block_on(data.changelog("a", "b")).is_ok());
    assert_eq!(
        data.calls(),
        [("0.3.352.0".into(), V.into()), ("a".into(), "b".into())]
    );
}

/// N20: until the releases carry the native app, its missing manifest is
/// expected: no banner, and the Settings card says so.
#[test]
fn a_release_without_the_native_app_shows_no_banner() {
    let s = UpdaterStatus::FeedUnavailable {
        message: "Cannot find latest-native-mac.yml in the latest release artifacts \
                  (https://github.com/x): HttpError: 404 Not Found"
            .into(),
    };
    assert_eq!(banner(&s, &Memory::default()), None);
    let text = format!("{:?}", claudius_updater::card::status_text(&s));
    assert!(text.contains("No native release yet."), "{text}");
    assert!(!text.contains("couldn't complete"), "{text}");
}

/// GF355: a commit subject cut in the middle of an emoji.
#[test]
fn half_an_emoji_in_the_changelog_is_read() {
    let body = r#"{"from":"a","to":"b","total":1,"compareUrl":"u","groups":[
        {"key":"feat","title":"New","entries":[{"scope":null,"text":"Launch \ud83d","sha":"1a2b"}]}]}"#;
    let log = changelog::read(&response(200, body)).unwrap();
    assert_eq!(log.groups[0].entries[0].text, "Launch \u{fffd}");
}
