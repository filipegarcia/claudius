//! The bookkeeping that outlives a quit (U19e), over a temp HOME: the
//! pending-update marker (updater.ts L383-486), the installed-release
//! record (L546-575), the first check after a launch (L639-664) and
//! clearing earlier stages' bundles. Every path is under the test's temp
//! dir; nothing reads or writes the real `~/.claude`.
#![cfg(unix)]

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use claudius_self_update::{
    InstalledRelease, LaunchCheck, LaunchReport, PendingTarget, PendingUpdate, STALE_MS,
    UpdaterStatus, check_after_launch, clear_staged_bundles, consume_pending_update, marker_dir,
    persist_pending_update, read_installed_release, write_installed_release,
};
use tempfile::TempDir;

const NOW: f64 = 1_765_000_000_000.;

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

/// A temp HOME, its marker directory (not created yet) and a stand-in for
/// the running bundle.
struct Home {
    _tmp: TempDir,
    root: PathBuf,
    markers: String,
    bundle: PathBuf,
}

fn home() -> Home {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().to_path_buf();
    let markers = marker_dir(&s(&root.join("home")));
    let bundle = root.join("Applications/Claudius.app");
    std::fs::create_dir_all(bundle.join("Contents")).unwrap();
    Home {
        _tmp: tmp,
        root,
        markers,
        bundle,
    }
}

impl Home {
    fn marker(&self) -> PathBuf {
        Path::new(&self.markers).join("pending-update.json")
    }

    fn record(&self) -> PathBuf {
        Path::new(&self.markers).join("installed-release.json")
    }

    fn write_marker(&self, text: &str) {
        std::fs::create_dir_all(&self.markers).unwrap();
        std::fs::write(self.marker(), text).unwrap();
    }

    fn ino(&self) -> f64 {
        std::fs::metadata(&self.bundle).unwrap().ino() as f64
    }

    /// The first check after a launch of `version` (counter `release`).
    fn launch(&self, version: &str, release: Option<f64>, now: f64) -> LaunchReport {
        self.launch_on("darwin", version, release, now)
    }

    fn launch_on(
        &self,
        platform: &str,
        version: &str,
        release: Option<f64>,
        now: f64,
    ) -> LaunchReport {
        check_after_launch(&LaunchCheck {
            marker_dir: &self.markers,
            platform,
            current_version: version,
            current_release: release,
            running_bundle: self.bundle.to_str(),
            staging_dir: None,
            now,
        })
    }
}

fn target<'a>(version: &'a str, release: Option<f64>, tag: Option<&'a str>) -> PendingTarget<'a> {
    PendingTarget {
        version,
        release,
        tag,
        bundle_ino: None,
    }
}

const BLOCKED_TAIL: &str =
    ". The most common cause on macOS is App Management blocking the bundle replacement.";

fn blocked(target: &str, current: &str) -> Option<UpdaterStatus> {
    Some(UpdaterStatus::BlockedAppManagement {
        message: format!(
            "Attempted to install Claudius {target} but the running version is still {current}{BLOCKED_TAIL}"
        ),
    })
}

// ---- where the files go ----------------------------------------------------------

#[test]
fn the_marker_directory_is_native_app_under_the_claudius_dir() {
    assert_eq!(
        marker_dir("/Users/u"),
        "/Users/u/.claude/.claudius/native-app"
    );
    assert_eq!(
        marker_dir("/Users/u/"),
        "/Users/u/.claude/.claudius/native-app"
    );
}

// ---- the pending-update marker ---------------------------------------------------

#[test]
fn the_marker_is_the_ts_json_and_its_directory_is_made() {
    let h = home();
    let full = persist_pending_update(
        &h.markers,
        &PendingTarget {
            version: "0.3.330",
            release: Some(1.),
            tag: Some("v0.3.330.1"),
            bundle_ino: Some(123_456.),
        },
        NOW,
    )
    .unwrap();
    let text = std::fs::read_to_string(h.marker()).unwrap();
    assert_eq!(
        text,
        r#"{"targetVersion":"0.3.330","attemptedAt":1765000000000,"targetRelease":1,"targetTag":"v0.3.330.1","bundleIno":123456}"#
    );
    assert_eq!(serde_json::to_string(&full).unwrap(), text);

    // L433-439: absent (or, for the tag, empty) fields are left out.
    for tag in [None, Some("")] {
        persist_pending_update(&h.markers, &target("0.3.331", None, tag), NOW + 0.5).unwrap();
        assert_eq!(
            std::fs::read_to_string(h.marker()).unwrap(),
            r#"{"targetVersion":"0.3.331","attemptedAt":1765000000000.5}"#
        );
    }
}

#[test]
fn a_marker_that_cannot_be_written_says_why_in_nodes_words() {
    let h = home();
    std::fs::create_dir_all(Path::new(&h.markers).parent().unwrap()).unwrap();
    std::fs::write(&h.markers, "").unwrap();
    let err = persist_pending_update(&h.markers, &target("1.0.0", None, None), NOW).unwrap_err();
    assert_eq!(
        err.message,
        format!("EEXIST: file already exists, mkdir '{}'", h.markers)
    );
}

#[test]
fn the_marker_is_read_once_and_deleted() {
    let h = home();
    assert_eq!(consume_pending_update(&h.markers), None);
    let written = persist_pending_update(
        &h.markers,
        &target("0.3.330", Some(1.), Some("v0.3.330.1")),
        NOW,
    )
    .unwrap();
    assert_eq!(consume_pending_update(&h.markers), Some(written));
    assert!(!h.marker().exists());
    assert_eq!(consume_pending_update(&h.markers), None);
}

#[test]
fn a_corrupt_or_mistyped_marker_reads_as_none_and_is_still_deleted() {
    // L456-486: unlink before parsing; JSON.parse failures, a non-object
    // (`null` throws on `.targetVersion`), and the two required fields'
    // types.
    let h = home();
    for text in [
        "",
        "{",
        "{\"targetVersion\":\"1.0.0\",\"attemptedAt\":5",
        "null",
        "[]",
        "\"1.0.0\"",
        "42",
        r#"{"attemptedAt":5}"#,
        r#"{"targetVersion":"1.0.0"}"#,
        r#"{"targetVersion":1,"attemptedAt":5}"#,
        r#"{"targetVersion":"1.0.0","attemptedAt":"5"}"#,
        r#"{"targetVersion":"1.0.0","attemptedAt":null}"#,
        r#"{"targetVersion":null,"attemptedAt":5}"#,
        "\u{feff}{\"targetVersion\":\"1.0.0\",\"attemptedAt\":5}",
    ] {
        h.write_marker(text);
        assert_eq!(consume_pending_update(&h.markers), None, "{text:?}");
        assert!(!h.marker().exists(), "{text:?}");
    }
}

#[test]
fn a_marker_keeps_only_well_typed_optional_fields() {
    let h = home();
    h.write_marker(
        r#" {"targetVersion":"1.0.0","attemptedAt":5,"targetRelease":"2","targetTag":3,"bundleIno":"x","extra":true} "#,
    );
    assert_eq!(
        consume_pending_update(&h.markers),
        Some(PendingUpdate {
            target_version: "1.0.0".into(),
            attempted_at: 5.,
            ..PendingUpdate::default()
        })
    );
    h.write_marker(
        r#"{"targetVersion":"1.0.0","attemptedAt":5.5,"targetRelease":2,"targetTag":"","bundleIno":7}"#,
    );
    assert_eq!(
        consume_pending_update(&h.markers),
        Some(PendingUpdate {
            target_version: "1.0.0".into(),
            attempted_at: 5.5,
            target_release: Some(2.),
            target_tag: Some(String::new()),
            bundle_ino: Some(7.),
        })
    );
}

// ---- the installed-release record ------------------------------------------------

#[test]
fn the_installed_release_record_round_trips_as_the_ts_json() {
    let h = home();
    assert_eq!(read_installed_release(&h.markers), None);
    let rec = InstalledRelease {
        tag: "v0.3.330.1".into(),
        version: "0.3.330".into(),
    };
    write_installed_release(&h.markers, &rec).unwrap();
    assert_eq!(
        std::fs::read_to_string(h.record()).unwrap(),
        r#"{"tag":"v0.3.330.1","version":"0.3.330"}"#
    );
    assert_eq!(read_installed_release(&h.markers), Some(rec.clone()));
    // Reading never deletes it.
    assert_eq!(read_installed_release(&h.markers), Some(rec));
}

#[test]
fn a_corrupt_or_mistyped_record_reads_as_none() {
    let h = home();
    std::fs::create_dir_all(&h.markers).unwrap();
    for text in [
        "",
        "{",
        "null",
        "[]",
        r#"{"tag":"v1.0.0.1"}"#,
        r#"{"version":"1.0.0"}"#,
        r#"{"tag":1,"version":"1.0.0"}"#,
        r#"{"tag":"v1.0.0.1","version":null}"#,
    ] {
        std::fs::write(h.record(), text).unwrap();
        assert_eq!(read_installed_release(&h.markers), None, "{text:?}");
    }
    std::fs::write(h.record(), r#"{"version":"1.0.0","tag":"v1.0.0.1","x":[]}"#).unwrap();
    assert_eq!(
        read_installed_release(&h.markers),
        Some(InstalledRelease {
            tag: "v1.0.0.1".into(),
            version: "1.0.0".into(),
        })
    );
}

// ---- the first check after a launch ----------------------------------------------

#[test]
fn no_marker_is_a_plain_launch() {
    let h = home();
    assert_eq!(h.launch("0.3.330", Some(1.), NOW), LaunchReport::default());
    assert!(!Path::new(&h.markers).exists());
}

#[test]
fn the_same_version_means_the_swap_took_and_its_tag_is_recorded() {
    // L654-663.
    let h = home();
    persist_pending_update(
        &h.markers,
        &target("0.3.330", Some(1.), Some("v0.3.330.1")),
        NOW,
    )
    .unwrap();
    let report = h.launch("0.3.330", Some(1.), NOW + 1.);
    assert_eq!(report.status, None);
    assert!(report.consumed.is_some());
    let rec = InstalledRelease {
        tag: "v0.3.330.1".into(),
        version: "0.3.330".into(),
    };
    assert_eq!(report.recorded, Some(rec.clone()));
    assert_eq!(report.record_error, None);
    assert_eq!(read_installed_release(&h.markers), Some(rec));
    assert!(!h.marker().exists());

    // A later launch has no marker left, and keeps the record.
    assert_eq!(
        h.launch("0.3.330", Some(1.), NOW + 2.),
        LaunchReport::default()
    );
    assert!(read_installed_release(&h.markers).is_some());
}

#[test]
fn a_counter_the_build_does_not_bake_still_records_the_tag() {
    // An ordinary update whose build has no counter: same semver, done.
    let h = home();
    persist_pending_update(
        &h.markers,
        &target("0.3.330", Some(1.), Some("v0.3.330.1")),
        NOW,
    )
    .unwrap();
    let report = h.launch("0.3.330", None, NOW);
    assert_eq!(report.status, None);
    assert!(report.recorded.is_some());
}

#[test]
fn without_a_tag_nothing_is_recorded() {
    for tag in [None, Some("")] {
        let h = home();
        persist_pending_update(&h.markers, &target("0.3.330", None, tag), NOW).unwrap();
        let report = h.launch("0.3.330", None, NOW);
        assert_eq!(report.status, None);
        assert!(report.consumed.is_some());
        assert_eq!(report.recorded, None);
        assert!(!h.record().exists());
    }
}

#[test]
fn a_counter_that_differs_with_the_same_inode_is_blocked() {
    // L525-535: a same-version re-release whose bundle was never replaced.
    let h = home();
    persist_pending_update(
        &h.markers,
        &PendingTarget {
            bundle_ino: Some(h.ino()),
            ..target("0.3.330", Some(1.), Some("v0.3.330.1"))
        },
        NOW,
    )
    .unwrap();
    let report = h.launch("0.3.330", Some(0.), NOW + 1.);
    assert_eq!(report.status, blocked("0.3.330.1", "0.3.330.0"));
    assert_eq!(report.recorded, None);
    assert!(!h.record().exists());
    assert!(!h.marker().exists(), "consumed: shown once");
    assert_eq!(h.launch("0.3.330", Some(0.), NOW + 2.).status, None);
}

#[test]
fn an_empty_tag_in_the_file_records_nothing() {
    // L661: `done?.targetTag` is falsy.
    let h = home();
    h.write_marker(r#"{"targetVersion":"0.3.330","attemptedAt":1765000000000,"targetTag":""}"#);
    let report = h.launch("0.3.330", None, NOW);
    assert_eq!(report.status, None);
    assert!(report.consumed.is_some());
    assert_eq!(report.recorded, None);
    assert!(!h.record().exists());
}

#[test]
fn a_symlinked_bundle_is_followed_to_its_inode() {
    // `fs.statSync` follows the link: the bundle it points at was not
    // replaced, so the re-release is blocked.
    let h = home();
    let link = h.root.join("Claudius-link.app");
    std::os::unix::fs::symlink(&h.bundle, &link).unwrap();
    persist_pending_update(
        &h.markers,
        &PendingTarget {
            bundle_ino: Some(h.ino()),
            ..target("0.3.330", Some(1.), Some("v0.3.330.1"))
        },
        NOW,
    )
    .unwrap();
    let report = check_after_launch(&LaunchCheck {
        marker_dir: &h.markers,
        platform: "darwin",
        current_version: "0.3.330",
        current_release: Some(0.),
        running_bundle: link.to_str(),
        staging_dir: None,
        now: NOW,
    });
    assert_eq!(report.status, blocked("0.3.330.1", "0.3.330.0"));
}

#[test]
fn a_counter_that_differs_with_a_new_inode_took() {
    let h = home();
    persist_pending_update(
        &h.markers,
        &PendingTarget {
            bundle_ino: Some(h.ino() + 1.),
            ..target("0.3.330", Some(1.), Some("v0.3.330.1"))
        },
        NOW,
    )
    .unwrap();
    let report = h.launch("0.3.330", Some(0.), NOW + 1.);
    assert_eq!(report.status, None);
    assert_eq!(
        report.recorded.map(|r| r.tag),
        Some("v0.3.330.1".to_string())
    );
}

#[test]
fn a_counter_that_differs_without_an_inode_is_blocked() {
    // No inode recorded, or none readable now: the counter decides.
    let h = home();
    persist_pending_update(
        &h.markers,
        &target("0.3.330", Some(1.), Some("v0.3.330.1")),
        NOW,
    )
    .unwrap();
    assert_eq!(
        h.launch("0.3.330", Some(0.), NOW).status,
        blocked("0.3.330.1", "0.3.330.0")
    );
    let gone = home();
    persist_pending_update(
        &gone.markers,
        &PendingTarget {
            bundle_ino: Some(gone.ino()),
            ..target("0.3.330", Some(1.), Some("v0.3.330.1"))
        },
        NOW,
    )
    .unwrap();
    std::fs::remove_dir_all(&gone.bundle).unwrap();
    assert_eq!(
        gone.launch("0.3.330", Some(0.), NOW).status,
        blocked("0.3.330.1", "0.3.330.0")
    );
}

#[test]
fn another_version_is_blocked_until_the_marker_is_over_14_days_old() {
    // L537: `now - attemptedAt > STALE_MS` is stale; exactly 14 days is not.
    for (age, want) in [
        (0., true),
        (STALE_MS, true),
        (STALE_MS + 1., false),
        (STALE_MS * 10., false),
        (-STALE_MS * 10., true),
    ] {
        let h = home();
        persist_pending_update(&h.markers, &target("0.3.331", None, Some("v0.3.331")), NOW)
            .unwrap();
        let report = h.launch("0.3.330", Some(4.), NOW + age);
        let expect = if want {
            blocked("0.3.331", "0.3.330")
        } else {
            None
        };
        assert_eq!(report.status, expect, "age {age}");
        assert_eq!(report.recorded, None, "age {age}");
        assert!(!h.marker().exists(), "age {age}");
    }
}

#[test]
fn a_corrupt_marker_is_a_plain_launch_and_is_gone() {
    let h = home();
    h.write_marker("{\"targetVersion\":\"0.3.331\",");
    let report = h.launch("0.3.330", None, NOW);
    assert_eq!(report, LaunchReport::default());
    assert!(!h.marker().exists());
}

#[test]
fn off_macos_the_marker_stays() {
    // L519: the detector is darwin's; the marker isn't consumed.
    let h = home();
    persist_pending_update(&h.markers, &target("0.3.331", None, Some("v0.3.331")), NOW).unwrap();
    for platform in ["linux", "win32"] {
        assert_eq!(
            h.launch_on(platform, "0.3.330", None, NOW),
            LaunchReport::default()
        );
        assert!(h.marker().exists());
    }
}

#[test]
fn a_record_that_cannot_be_written_is_reported() {
    let h = home();
    persist_pending_update(
        &h.markers,
        &target("0.3.330", None, Some("v0.3.330.1")),
        NOW,
    )
    .unwrap();
    std::fs::create_dir_all(h.record()).unwrap();
    let report = h.launch("0.3.330", None, NOW);
    assert_eq!(report.status, None);
    assert_eq!(report.recorded, None);
    assert_eq!(
        report.record_error,
        Some(format!(
            "EISDIR: illegal operation on a directory, open '{}'",
            s(&h.record())
        ))
    );
}

// ---- clearing earlier stages -----------------------------------------------------

/// A staging directory as earlier stages leave it, plus things that are
/// not theirs.
fn staging(root: &Path) -> PathBuf {
    let dir = root.join("staging");
    for bundle in ["claudius-update-0.3.329.0", "claudius-update-0.3.330.1"] {
        std::fs::create_dir_all(dir.join(bundle).join("Claudius.app/Contents")).unwrap();
    }
    std::fs::write(dir.join("claudius-update-0.3.328"), "a file").unwrap();
    std::fs::write(dir.join("Claudius-0.3.330-mac-arm64.zip.part"), "partial").unwrap();
    // Not the stage's: they stay.
    std::fs::write(dir.join("claudius-swap.sh"), "#!/bin/bash\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "keep").unwrap();
    std::fs::write(dir.join("Claudius-0.3.330-mac-arm64.zip"), "zip").unwrap();
    std::fs::create_dir_all(dir.join("other/claudius-update-nested")).unwrap();
    // A link is removed, never followed.
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious.txt"), "keep").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("claudius-update-link")).unwrap();
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

const LEFT: [&str; 4] = [
    "Claudius-0.3.330-mac-arm64.zip",
    "claudius-swap.sh",
    "notes.txt",
    "other",
];

#[test]
fn clearing_removes_every_stage_leftover_but_the_one_kept() {
    let h = home();
    let dir = staging(&h.root);
    let keep = s(&dir.join("claudius-update-0.3.330.1"));
    let cleared = clear_staged_bundles(&s(&dir), Some(&keep));
    assert_eq!(
        cleared,
        vec![
            s(&dir.join("Claudius-0.3.330-mac-arm64.zip.part")),
            s(&dir.join("claudius-update-0.3.328")),
            s(&dir.join("claudius-update-0.3.329.0")),
            s(&dir.join("claudius-update-link")),
        ]
    );
    let mut want: Vec<&str> = LEFT.to_vec();
    want.push("claudius-update-0.3.330.1");
    want.sort();
    assert_eq!(names(&dir), want);
    assert!(h.root.join("outside/precious.txt").is_file());
    assert!(dir.join("other/claudius-update-nested").is_dir());

    // One that can't be removed stays, and isn't reported.
    let locked = dir.join("claudius-update-locked/sub");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("f"), "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let cleared = clear_staged_bundles(&s(&dir), Some(&keep));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(cleared.is_empty(), "{cleared:?}");
    assert!(locked.join("f").is_file());
    std::fs::remove_dir_all(dir.join("claudius-update-locked")).unwrap();

    // Without a bundle to keep, the last one goes too; then nothing is left
    // to clear.
    assert_eq!(clear_staged_bundles(&s(&dir), None), vec![keep]);
    assert_eq!(names(&dir), LEFT.to_vec());
    assert!(clear_staged_bundles(&s(&dir), None).is_empty());
    assert!(clear_staged_bundles(&s(&h.root.join("missing")), None).is_empty());
}

/// GF259: another running app's update stays (its lock is on another open
/// file, as another process's).
#[test]
fn clearing_leaves_what_another_app_staged() {
    use rustix::fs::{FlockOperation, flock};
    let h = home();
    let dir = staging(&h.root);
    let before = names(&dir);
    let other = std::fs::File::open(&dir).unwrap();
    flock(&other, FlockOperation::LockShared).unwrap();
    assert!(clear_staged_bundles(&s(&dir), None).is_empty());
    assert_eq!(names(&dir), before);
    drop(other);
    assert_eq!(clear_staged_bundles(&s(&dir), None).len(), 5);
}

#[test]
fn clearing_resolves_the_directory_as_given() {
    // A relative-looking spelling (`..`, a trailing slash) clears the same
    // directory, and the paths come back resolved.
    let h = home();
    let dir = staging(&h.root);
    let spelled = format!("{}/staging/../staging/", s(&h.root));
    let cleared = clear_staged_bundles(&spelled, None);
    assert_eq!(cleared.len(), 5);
    assert!(
        cleared
            .iter()
            .all(|p| p.starts_with(&format!("{}/", s(&dir))))
    );
    assert_eq!(names(&dir), LEFT.to_vec());
}

#[test]
fn the_launch_clears_earlier_stages_unless_a_swap_is_copying() {
    let h = home();
    let dir = staging(&h.root);
    let launch = |staging_dir: Option<&str>| {
        check_after_launch(&LaunchCheck {
            marker_dir: &h.markers,
            platform: "darwin",
            current_version: "0.3.330",
            current_release: None,
            running_bundle: h.bundle.to_str(),
            staging_dir,
            now: NOW,
        })
    };
    // No staging directory given: left alone.
    assert!(launch(None).cleared.is_empty());
    assert_eq!(names(&dir).len(), LEFT.len() + 5);

    // A swap script still copying into `<bundle>.new`: left alone.
    let copying = PathBuf::from(format!("{}.new", s(&h.bundle)));
    std::fs::create_dir_all(&copying).unwrap();
    assert!(launch(dir.to_str()).cleared.is_empty());
    assert_eq!(names(&dir).len(), LEFT.len() + 5);
    std::fs::remove_dir_all(&copying).unwrap();

    // Otherwise every bundle goes, with or without a marker.
    let report = launch(dir.to_str());
    assert_eq!(report.cleared.len(), 5);
    assert_eq!(report.status, None);
    assert_eq!(names(&dir), LEFT.to_vec());

    // And on a launch that reports a blocked swap too.
    let dir = staging(&h.root.join("again"));
    persist_pending_update(&h.markers, &target("0.3.331", None, None), NOW).unwrap();
    let report = launch(dir.to_str());
    assert_eq!(report.status, blocked("0.3.331", "0.3.330"));
    assert_eq!(report.cleared.len(), 5);
}

/// GF402: what an ended script left goes, and a copy that failed names why.
#[test]
fn a_failed_swap_is_cleared_and_names_its_cause() {
    let h = home();
    let dir = staging(&h.root);
    let copy = PathBuf::from(format!("{}.new", s(&h.bundle)));
    std::fs::create_dir_all(copy.join("Contents")).unwrap();
    // Real time: the folder was made just now.
    let made = copy.symlink_metadata().unwrap().ctime() as f64 * 1000.;
    let launch = |now: f64, why: &str| {
        persist_pending_update(&h.markers, &target("0.3.331", None, None), now).unwrap();
        std::fs::write(Path::new(&h.markers).join("self-replace.log.failed"), why).unwrap();
        check_after_launch(&LaunchCheck {
            marker_dir: &h.markers,
            platform: "darwin",
            current_version: "0.3.330",
            current_release: None,
            running_bundle: h.bundle.to_str(),
            staging_dir: dir.to_str(),
            now,
        })
    };
    let full = launch(made + 60_000., "ditto: x: No space left on device\n");
    let Some(UpdaterStatus::Error { message }) = full.status else {
        panic!("{:?}", full.status);
    };
    assert!(message.ends_with("No space left on device"), "{message}");
    assert!(full.cleared.is_empty() && copy.exists());

    let denied = launch(made + 3_600_000., "ditto: x: Operation not permitted\n");
    assert!(
        matches!(
            denied.status,
            Some(UpdaterStatus::BlockedAppManagement { .. })
        ),
        "{:?}",
        denied.status
    );
    assert_eq!(denied.cleared.len(), 5);
    assert!(!copy.exists());
    assert!(
        !Path::new(&h.markers)
            .join("self-replace.log.failed")
            .exists()
    );
}
