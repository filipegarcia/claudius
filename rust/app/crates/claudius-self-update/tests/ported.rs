//! The TS unit tests, ported: tests/unit/updater-release-counter.test.ts,
//! updater-self-replace-mac.test.ts and updater-config-gate.test.ts (the
//! parts this crate ports; see the notes on what is left out below).
//!
//! Left out on purpose: `releaseCounterFromServerFiles` (the native build
//! bakes the counter in with `option_env!`), `fallbackFeedConfig` (only the
//! owner / repo constants are kept), `linuxNeedsManualDownload` and
//! `isDeveloperIdSigned` (the native updater is mac-only and always
//! self-replaces: no Linux package branch and no Squirrel.Mac codesign
//! probe, per the U19 research), and the IPC-registration test, whose rule
//! (an unarmed build settles to `idle`) is `updater_arming` plus `Idle`.

use claudius_self_update::{
    OPEN_BIN, PendingUpdate, RELEASE_OWNER, RELEASE_REPO, RELEASES_URL, ReleaseFile, Rerelease,
    RereleaseCheck, SwapCheck, SwapScript, UpdaterStatus, app_bundle_from_exec_path, build_label,
    classify_updater_error, current_arch, detect_post_quit_swap_failure,
    detect_same_version_rerelease, is_benign_no_feed_error, is_missing_release_manifest, node_arch,
    node_platform, parse_release_tag, pick_mac_zip, release_asset_url, release_label,
    sha512_base64, updater_arming,
};

// ---- updater-release-counter.test.ts ---------------------------------------

#[test]
fn parse_release_tag_splits_the_fourth_rebuild_component_off_the_semver() {
    let p = parse_release_tag("v0.3.289.1").unwrap();
    assert_eq!((p.version.as_str(), p.release), ("0.3.289", Some(1.)));
    let p = parse_release_tag("0.3.289.12").unwrap();
    assert_eq!((p.version.as_str(), p.release), ("0.3.289", Some(12.)));
    let p = parse_release_tag("v0.3.290").unwrap();
    assert_eq!((p.version.as_str(), p.release), ("0.3.290", None));
}

#[test]
fn parse_release_tag_rejects_anything_that_isnt_a_release_tag() {
    for t in [
        Some(""),
        Some("latest"),
        Some("v0.3"),
        Some("v0.3.289-beta.1"),
        Some("v0.3.289.1.2"),
        None,
    ] {
        assert_eq!(t.and_then(parse_release_tag), None, "{t:?}");
    }
}

#[test]
fn build_label_joins_the_counter_when_known() {
    assert_eq!(build_label("0.3.289", Some(1.)), "0.3.289.1");
    assert_eq!(build_label("0.3.289", None), "0.3.289");
}

#[test]
fn release_label_shows_the_tags_build_only_when_it_agrees_with_the_feed_semver() {
    assert_eq!(release_label("0.3.290", Some("v0.3.290.0")), "0.3.290.0");
    assert_eq!(release_label("0.3.290", Some("v0.3.289.4")), "0.3.290");
    assert_eq!(release_label("0.3.290", None), "0.3.290");
}

fn rerelease_base() -> RereleaseCheck<'static> {
    RereleaseCheck {
        current_version: "0.3.289",
        current_release: Some(0.),
        latest_version: Some("0.3.289"),
        latest_tag: Some("v0.3.289.1"),
        installed: None,
    }
}

#[test]
fn rerelease_offers_a_higher_counter_of_the_same_version() {
    assert_eq!(
        detect_same_version_rerelease(&rerelease_base()),
        Some(Rerelease {
            tag: "v0.3.289.1".into(),
            version: "0.3.289".into(),
            release: 1.,
            label: "0.3.289.1".into(),
        })
    );
}

#[test]
fn rerelease_nothing_when_already_on_that_build_or_newer() {
    for current in [1., 2.] {
        let deps = RereleaseCheck {
            current_release: Some(current),
            ..rerelease_base()
        };
        assert_eq!(detect_same_version_rerelease(&deps), None);
    }
}

#[test]
fn rerelease_never_offers_when_the_running_counter_is_unknown() {
    let deps = RereleaseCheck {
        current_release: None,
        ..rerelease_base()
    };
    assert_eq!(detect_same_version_rerelease(&deps), None);
}

#[test]
fn rerelease_only_for_the_same_semver() {
    let other = RereleaseCheck {
        latest_version: Some("0.3.290"),
        latest_tag: Some("v0.3.290.0"),
        ..rerelease_base()
    };
    assert_eq!(detect_same_version_rerelease(&other), None);
    let older = RereleaseCheck {
        latest_tag: Some("v0.3.288.5"),
        ..rerelease_base()
    };
    assert_eq!(detect_same_version_rerelease(&older), None);
}

#[test]
fn rerelease_nothing_for_tags_without_a_counter_or_when_the_tag_is_missing() {
    for tag in [Some("v0.3.289"), None, Some("")] {
        let deps = RereleaseCheck {
            latest_tag: tag,
            ..rerelease_base()
        };
        assert_eq!(detect_same_version_rerelease(&deps), None, "{tag:?}");
    }
}

#[test]
fn rerelease_doesnt_re_offer_a_release_this_machine_already_installed() {
    let installed = RereleaseCheck {
        installed: Some(("v0.3.289.1", "0.3.289")),
        ..rerelease_base()
    };
    assert_eq!(detect_same_version_rerelease(&installed), None);
    // A newer rebuild than the installed one is still offered.
    let newer = RereleaseCheck {
        latest_tag: Some("v0.3.289.2"),
        installed: Some(("v0.3.289.1", "0.3.289")),
        ..rerelease_base()
    };
    assert_eq!(
        detect_same_version_rerelease(&newer).map(|r| r.label),
        Some("0.3.289.2".into())
    );
}

// ---- updater-self-replace-mac.test.ts --------------------------------------

fn zip_files() -> Vec<ReleaseFile> {
    [
        ("Claudius-1.2.3-mac-arm64.zip", "a", 1),
        ("Claudius-1.2.3-mac-x64.zip", "b", 2),
        ("Claudius-1.2.3-mac-arm64.dmg", "c", 3),
    ]
    .into_iter()
    .map(|(url, sha, size)| ReleaseFile {
        url: url.into(),
        sha512: Some(sha.into()),
        size: Some(size),
        signature: None,
    })
    .collect()
}

fn picked<'a>(files: &'a [ReleaseFile], arch: &str) -> Option<&'a str> {
    pick_mac_zip(files, arch).map(|f| f.url.as_str())
}

#[test]
fn pick_mac_zip_picks_the_zip_matching_the_running_arch() {
    let files = zip_files();
    assert_eq!(
        picked(&files, "arm64"),
        Some("Claudius-1.2.3-mac-arm64.zip")
    );
    assert_eq!(picked(&files, "x64"), Some("Claudius-1.2.3-mac-x64.zip"));
    // The Rust target names map to Node's.
    assert_eq!(
        picked(&files, "aarch64"),
        Some("Claudius-1.2.3-mac-arm64.zip")
    );
    assert_eq!(picked(&files, "x86_64"), Some("Claudius-1.2.3-mac-x64.zip"));
}

#[test]
fn pick_mac_zip_never_returns_a_dmg() {
    assert!(picked(&zip_files(), "arm64").unwrap().ends_with(".zip"));
}

#[test]
fn pick_mac_zip_takes_no_zip_of_another_arch() {
    // Deliberate difference (GF403): the TS falls back to the first zip.
    assert_eq!(picked(&zip_files(), "ia32"), None);
    assert_eq!(picked(&zip_files()[..1], "x64"), None);
}

#[test]
fn pick_mac_zip_returns_none_when_theres_no_zip_asset() {
    let dmg = [ReleaseFile {
        url: "Claudius.dmg".into(),
        ..Default::default()
    }];
    assert_eq!(picked(&dmg, "arm64"), None);
    assert_eq!(picked(&[], "arm64"), None);
}

#[test]
fn node_names_for_the_running_os_and_cpu() {
    assert_eq!(node_arch("aarch64"), "arm64");
    assert_eq!(node_arch("x86_64"), "x64");
    assert_eq!(node_arch("x86"), "ia32");
    assert_eq!(node_arch("arm64"), "arm64");
    assert_eq!(node_arch("riscv64"), "riscv64");
    assert!(["arm64", "x64"].contains(&current_arch()) || !cfg!(target_os = "macos"));
    if cfg!(target_os = "macos") {
        assert_eq!(node_platform(), "darwin");
    }
}

#[test]
fn release_asset_url_builds_the_github_download_url_with_a_v_prefixed_tag() {
    assert_eq!(
        release_asset_url(
            "filipegarcia",
            "claudius",
            "1.2.3",
            "Claudius-1.2.3-mac-arm64.zip"
        )
        .unwrap(),
        "https://github.com/filipegarcia/claudius/releases/download/v1.2.3/Claudius-1.2.3-mac-arm64.zip"
    );
}

#[test]
fn release_asset_url_doesnt_double_prefix_a_version_that_already_starts_with_v() {
    assert_eq!(
        release_asset_url("o", "r", "v2.0.0", "a.zip").unwrap(),
        "https://github.com/o/r/releases/download/v2.0.0/a.zip"
    );
}

#[test]
fn release_asset_url_uses_the_real_four_part_release_tag_verbatim() {
    assert_eq!(
        release_asset_url(
            RELEASE_OWNER,
            RELEASE_REPO,
            "v0.3.268.4",
            "Claudius-0.3.268-mac-arm64.zip"
        )
        .unwrap(),
        "https://github.com/filipegarcia/claudius/releases/download/v0.3.268.4/Claudius-0.3.268-mac-arm64.zip"
    );
    assert_eq!(
        RELEASES_URL,
        "https://github.com/filipegarcia/claudius/releases/latest"
    );
}

#[test]
fn app_bundle_from_exec_path_derives_the_app_root() {
    assert_eq!(
        app_bundle_from_exec_path("/Applications/Claudius.app/Contents/MacOS/Claudius"),
        Some("/Applications/Claudius.app")
    );
    assert_eq!(
        app_bundle_from_exec_path("/Users/x/Applications/Claudius.app/Contents/MacOS/Claudius"),
        Some("/Users/x/Applications/Claudius.app")
    );
    assert_eq!(app_bundle_from_exec_path("/usr/local/bin/electron"), None);
}

#[test]
fn sha512_base64_matches_nodes_digest() {
    // `createHash("sha512").update(Buffer.from("claudius")).digest("base64")`.
    assert_eq!(
        sha512_base64(b"claudius"),
        "PPpqaHOHwcJx83KX/WEdm+8UYtaOYa8jLl8gvAzkoBDDEdKK1Ti6WmRCdxoZlhJOVEH4RMIeJ7dkoTr3RgDlIg=="
    );
}

fn test_script() -> String {
    SwapScript::new(
        4242,
        "/tmp/claudius-update-1.2.3/Claudius.app",
        "/Applications/Claudius.app",
        "/Users/x/Library/Application Support/Claudius/self-replace.log",
    )
    .build()
}

#[test]
fn swap_script_waits_swaps_atomically_de_quarantines_and_relaunches() {
    let script = test_script();
    for needle in [
        "PID=4242",
        "kill -0 \"$PID\"",
        "/usr/bin/ditto",
        "STAGE=\"$TARGET.new\"",
        "mv \"$STAGE\" \"$TARGET\"",
        "/usr/bin/xattr -cr",
        "/usr/bin/open \"$TARGET\"",
    ] {
        assert!(script.contains(needle), "{needle}");
    }
}

#[test]
fn swap_script_single_quotes_interpolated_paths_and_redirects_output_to_the_log() {
    let script = test_script();
    assert!(script.contains("NEW='/tmp/claudius-update-1.2.3/Claudius.app'"));
    assert!(script.contains("TARGET='/Applications/Claudius.app'"));
    assert!(
        script.contains("exec >>'/Users/x/Library/Application Support/Claudius/self-replace.log'")
    );
}

#[test]
fn swap_script_escapes_embedded_single_quotes_in_paths() {
    let s = SwapScript::new(
        1,
        "/tmp/it's here/Claudius.app",
        "/Applications/Claudius.app",
        "/tmp/log",
    )
    .build();
    assert!(s.contains("NEW='/tmp/it'\\''s here/Claudius.app'"));
}

#[test]
fn swap_script_open_path_is_injectable() {
    let base = SwapScript::new(1, "/n.app", "/t.app", "/tmp/log");
    assert_eq!(base.open_bin, OPEN_BIN);
    let plain = base.with_open_bin("/usr/bin/true").build();
    assert!(!plain.contains("/usr/bin/open"));
    assert_eq!(plain.matches("/usr/bin/true \"$TARGET\"").count(), 2);
    assert!(plain.ends_with("\n/usr/bin/true \"$TARGET\""));
    // A path that isn't a plain word is quoted.
    let spaced = base.with_open_bin("/tmp/my dir/o'pen").build();
    assert_eq!(
        spaced
            .matches("'/tmp/my dir/o'\\''pen' \"$TARGET\"")
            .count(),
        2
    );
    let empty = base.with_open_bin("").build();
    assert!(empty.ends_with("\n'' \"$TARGET\""));
    // Only the relaunch changes.
    let default = base.build();
    assert_eq!(plain.replace("/usr/bin/true", OPEN_BIN), default);
}

// ---- updater-config-gate.test.ts -------------------------------------------

#[test]
fn unpackaged_dev_build_is_not_armed_and_settles_to_idle() {
    let a = updater_arming(false, false);
    assert!(!a.arm && !a.use_fallback_feed);
    // A stray feed config in dev still doesn't arm.
    assert!(!updater_arming(false, true).arm);
    // What the check broadcasts when unarmed (updater.ts's check handler).
    assert_eq!(UpdaterStatus::Idle.to_json(), r#"{"kind":"idle"}"#);
}

#[test]
fn packaged_full_distributable_is_armed_on_the_real_feed() {
    let a = updater_arming(true, true);
    assert!(a.arm && !a.use_fallback_feed);
}

#[test]
fn packaged_sideloaded_build_is_armed_on_the_fallback_feed() {
    let a = updater_arming(true, false);
    assert!(a.arm && a.use_fallback_feed);
}

const REAL_WORLD_NETWORK_CHANGED: &str = "Cannot parse releases feed: Error: Unable to find latest version on GitHub (https://github.com/filipegarcia/claudius/releases/latest), please ensure a production release exists: Error: net::ERR_NETWORK_CHANGED at SimpleURLLoaderWrapper.<anonymous> (node:electron/js2c/browser_init:2:81181)";

fn kind(msg: &str, platform: &str) -> &'static str {
    classify_updater_error(msg, platform).kind()
}

#[test]
fn transient_network_failure_is_offline_not_a_red_error() {
    assert_eq!(kind(REAL_WORLD_NETWORK_CHANGED, "darwin"), "offline");
}

#[test]
fn connectivity_failures_are_offline() {
    for msg in [
        "net::ERR_INTERNET_DISCONNECTED",
        "net::ERR_NAME_NOT_RESOLVED",
        "net::ERR_CONNECTION_RESET",
        "net::ERR_CONNECTION_TIMED_OUT",
        "net::ERR_PROXY_CONNECTION_FAILED",
        "getaddrinfo ENOTFOUND github.com",
        "connect ECONNREFUSED 140.82.121.4:443",
        "socket hang up",
    ] {
        assert_eq!(kind(msg, "darwin"), "offline", "{msg}");
    }
}

#[test]
fn a_genuine_permission_denial_is_still_blocked_app_management() {
    assert_eq!(
        kind(
            "EPERM: operation not permitted, rename '/Applications/Claudius.app'",
            "darwin"
        ),
        "blocked-app-management"
    );
}

#[test]
fn a_non_network_non_permission_error_stays_a_real_error() {
    assert_eq!(kind("update archive is corrupt", "darwin"), "error");
}

#[test]
fn darwin_eperm_is_blocked_app_management_with_the_raw_message() {
    let msg = "EPERM: operation not permitted, rename '/Applications/Claudius.app'";
    assert_eq!(
        classify_updater_error(msg, "darwin"),
        UpdaterStatus::BlockedAppManagement {
            message: msg.into()
        }
    );
}

#[test]
fn darwin_eacces_and_operation_not_permitted_are_blocked_app_management() {
    assert_eq!(
        kind("EACCES: permission denied", "darwin"),
        "blocked-app-management"
    );
    assert_eq!(
        kind(
            "Could not move update bundle: Operation not permitted",
            "darwin"
        ),
        "blocked-app-management"
    );
}

#[test]
fn non_darwin_eperm_stays_a_generic_error() {
    assert_eq!(kind("EPERM: operation not permitted", "linux"), "error");
}

#[test]
fn darwin_network_error_is_never_mistaken_for_a_permission_denial() {
    let k = kind("net::ERR_NAME_NOT_RESOLVED github.com", "darwin");
    assert_ne!(k, "blocked-app-management");
    assert_eq!(k, "offline");
}

#[test]
fn a_missing_remote_manifest_is_not_benign() {
    let msg = "Cannot find latest-mac.yml in the latest release artifacts (https://github.com/filipegarcia/claudius/releases/download/v0.3.268.2/latest-mac.yml): HttpError: 404 ";
    assert!(is_missing_release_manifest(msg));
    assert!(!is_benign_no_feed_error(msg));
    assert!(is_missing_release_manifest("HttpError: 404 Not Found"));
}

#[test]
fn a_missing_local_feed_config_is_benign_not_a_missing_manifest() {
    let msg = "ENOENT: no such file or directory, open '/x/Resources/app-update.yml'";
    assert!(is_benign_no_feed_error(msg));
    assert!(!is_missing_release_manifest(msg));
}

#[test]
fn an_unrelated_network_error_is_neither() {
    let msg = "net::ERR_NAME_NOT_RESOLVED github.com";
    assert!(!is_missing_release_manifest(msg));
    assert!(!is_benign_no_feed_error(msg));
}

const NOW: f64 = 1_700_000_000_000.;
const RECENT: f64 = NOW - 1000.;

fn swap(
    platform: &str,
    current_version: &str,
    current_release: Option<f64>,
    current_bundle_ino: Option<f64>,
    pending: Option<PendingUpdate>,
) -> Option<UpdaterStatus> {
    detect_post_quit_swap_failure(
        &SwapCheck {
            platform,
            current_version,
            current_release,
            current_bundle_ino,
            now: NOW,
        },
        || pending,
    )
}

fn marker(version: &str, at: f64) -> Option<PendingUpdate> {
    Some(PendingUpdate {
        target_version: version.into(),
        attempted_at: at,
        ..Default::default()
    })
}

fn message(s: Option<UpdaterStatus>) -> String {
    match s {
        Some(UpdaterStatus::BlockedAppManagement { message }) => message,
        other => panic!("not blocked-app-management: {other:?}"),
    }
}

#[test]
fn swap_check_version_didnt_advance_is_blocked_app_management() {
    let m = message(swap("darwin", "1.0.0", None, None, marker("1.1.0", RECENT)));
    assert!(m.contains("1.1.0") && m.contains("1.0.0"), "{m}");
}

#[test]
fn swap_check_version_matches_no_marker_stale_or_non_darwin_is_none() {
    assert_eq!(
        swap("darwin", "1.1.0", None, None, marker("1.1.0", RECENT)),
        None
    );
    assert_eq!(swap("darwin", "1.0.0", None, None, None), None);
    let too_old = NOW - 15. * 24. * 60. * 60. * 1000.;
    assert_eq!(
        swap("darwin", "1.0.0", None, None, marker("1.1.0", too_old)),
        None
    );
    assert_eq!(
        swap("win32", "1.0.0", None, None, marker("1.1.0", RECENT)),
        None
    );
}

#[test]
fn swap_check_off_darwin_leaves_the_marker_unconsumed() {
    let mut consumed = false;
    let got = detect_post_quit_swap_failure(
        &SwapCheck {
            platform: "linux",
            current_version: "1.0.0",
            now: NOW,
            ..Default::default()
        },
        || {
            consumed = true;
            marker("1.1.0", RECENT)
        },
    );
    assert_eq!((got, consumed), (None, false));
}

fn rerelease_marker(ino: Option<f64>) -> Option<PendingUpdate> {
    Some(PendingUpdate {
        target_version: "0.3.289".into(),
        target_release: Some(1.),
        target_tag: Some("v0.3.289.1".into()),
        attempted_at: RECENT,
        bundle_ino: ino,
    })
}

#[test]
fn swap_check_same_semver_but_the_old_counter_still_running_is_blocked() {
    let m = message(swap(
        "darwin",
        "0.3.289",
        Some(0.),
        Some(42.),
        rerelease_marker(Some(42.)),
    ));
    let (a, b) = (
        m.find("0.3.289.1").unwrap(),
        m.find("still 0.3.289.0").unwrap(),
    );
    assert!(a < b, "{m}");
}

#[test]
fn swap_check_counter_advanced_bundle_replaced_or_unknown_counter_is_none() {
    assert_eq!(
        swap("darwin", "0.3.289", Some(1.), None, rerelease_marker(None)),
        None
    );
    assert_eq!(
        swap(
            "darwin",
            "0.3.289",
            Some(0.),
            Some(99.),
            rerelease_marker(Some(42.))
        ),
        None
    );
    assert_eq!(
        swap("darwin", "0.3.289", None, None, rerelease_marker(None)),
        None
    );
}

#[test]
fn pending_update_marker_json_is_the_ts_shape() {
    let full = rerelease_marker(Some(42.)).unwrap();
    let json = serde_json::to_string(&full).unwrap();
    assert_eq!(
        json,
        r#"{"targetVersion":"0.3.289","attemptedAt":1699999999000,"targetRelease":1,"targetTag":"v0.3.289.1","bundleIno":42}"#
    );
    let back: PendingUpdate = serde_json::from_str(
        r#"{"targetVersion":"0.3.289","attemptedAt":1699999999000,"targetRelease":1,"targetTag":"v0.3.289.1","bundleIno":42}"#,
    )
    .unwrap();
    assert_eq!(back, full);
    let bare: PendingUpdate =
        serde_json::from_str(r#"{"targetVersion":"1.1.0","attemptedAt":5}"#).unwrap();
    assert_eq!(bare, marker("1.1.0", 5.).unwrap());
}

// ---- ClaudiusUpdaterStatus (lib/shared/electron.d.ts L33-92) ----------------

#[test]
fn every_status_kind_serializes_as_the_ts_union() {
    let v = || "0.3.289.1".to_string();
    let m = || "boom".to_string();
    let cases = [
        (UpdaterStatus::Idle, r#"{"kind":"idle"}"#),
        (UpdaterStatus::Checking, r#"{"kind":"checking"}"#),
        (
            UpdaterStatus::UpToDate { version: v() },
            r#"{"kind":"up-to-date","version":"0.3.289.1"}"#,
        ),
        (
            UpdaterStatus::Offline { message: m() },
            r#"{"kind":"offline","message":"boom"}"#,
        ),
        (
            UpdaterStatus::Available { version: v() },
            r#"{"kind":"available","version":"0.3.289.1"}"#,
        ),
        (
            UpdaterStatus::Downloading { percent: 42 },
            r#"{"kind":"downloading","percent":42}"#,
        ),
        (
            UpdaterStatus::Installing { version: v() },
            r#"{"kind":"installing","version":"0.3.289.1"}"#,
        ),
        (
            UpdaterStatus::Downloaded { version: v() },
            r#"{"kind":"downloaded","version":"0.3.289.1"}"#,
        ),
        (
            UpdaterStatus::Error { message: m() },
            r#"{"kind":"error","message":"boom"}"#,
        ),
        (
            UpdaterStatus::BlockedAppManagement { message: m() },
            r#"{"kind":"blocked-app-management","message":"boom"}"#,
        ),
        (
            UpdaterStatus::FeedUnavailable { message: m() },
            r#"{"kind":"feed-unavailable","message":"boom"}"#,
        ),
        (
            UpdaterStatus::ManualDownload {
                version: v(),
                url: RELEASES_URL.into(),
            },
            r#"{"kind":"manual-download","version":"0.3.289.1","url":"https://github.com/filipegarcia/claudius/releases/latest"}"#,
        ),
    ];
    for (status, want) in &cases {
        assert_eq!(status.to_json(), *want);
        let kind: serde_json::Value = serde_json::from_str(want).unwrap();
        assert_eq!(status.kind(), kind["kind"].as_str().unwrap());
        let back: UpdaterStatus = serde_json::from_str(want).unwrap();
        assert_eq!(&back, status);
    }
    // The union's kinds are distinct.
    let mut kinds: Vec<_> = cases.iter().map(|(s, _)| s.kind()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(kinds.len(), cases.len());
}
