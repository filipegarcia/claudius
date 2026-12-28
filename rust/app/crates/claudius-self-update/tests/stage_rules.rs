//! The staging step's pure rules (U19d): the TS's progress arithmetic
//! (updater.ts L993-1001), the status it falls back to (L922, L971), the
//! new App Translocation and `/Volumes` checks, and the tool runner.

use std::time::{Duration, Instant};

use claudius_self_update::stage::{
    EXTRACT_PREFIX, PART_SUFFIX, download_total, manual_download, progress_percent, run_tool,
};
use claudius_self_update::{
    DITTO_BIN, DITTO_TIMEOUT, StageOptions, XATTR_BIN, XATTR_TIMEOUT, is_translocated,
    node_platform, on_mounted_volume, volume_is_read_only,
};

#[test]
fn the_total_is_the_manifest_size_else_the_content_length() {
    // `expectedSize || (Number.isFinite(fromHeader) ? fromHeader : 0)`.
    assert_eq!(download_total(Some(100), Some(50)), 100);
    assert_eq!(download_total(Some(100), None), 100);
    // A size of 0 is falsy: the header decides.
    assert_eq!(download_total(Some(0), Some(50)), 50);
    assert_eq!(download_total(None, Some(50)), 50);
    assert_eq!(download_total(None, None), 0);
    assert_eq!(download_total(Some(0), None), 0);
}

#[test]
fn percents_are_the_ts_rounding_capped_at_99() {
    // `if (total > 0) onProgress(Math.min(99, Math.round((received / total) * 100)))`.
    assert_eq!(progress_percent(0, 0), None);
    assert_eq!(progress_percent(5, 0), None);
    let table: &[(u64, u64, u32)] = &[
        (0, 100, 0),
        (1, 1000, 0),
        // Math.round rounds a half up.
        (5, 1000, 1),
        (1, 200, 1),
        (1, 3, 33),
        (2, 3, 67),
        (1, 2, 50),
        (984, 1000, 98),
        (985, 1000, 99),
        (994, 1000, 99),
        (995, 1000, 99),
        (199, 200, 99),
        // Complete, or past the total: never 100.
        (200, 200, 99),
        (300, 200, 99),
        (u64::MAX, 1, 99),
        (388_000_000, 390_000_000, 99),
        (195_000_000, 390_000_000, 50),
    ];
    for &(received, total, want) in table {
        assert_eq!(
            progress_percent(received, total),
            Some(want),
            "{received}/{total}"
        );
    }
}

#[test]
fn every_failure_is_the_ts_manual_download() {
    assert_eq!(
        manual_download("0.3.330.1").to_json(),
        r#"{"kind":"manual-download","version":"0.3.330.1","url":"https://github.com/filipegarcia/claudius/releases/latest"}"#
    );
}

#[test]
fn app_translocation_is_recognised_from_the_path() {
    for yes in [
        "/private/var/folders/ab/cd1234/T/AppTranslocation/1C2D-3E4F/d/Claudius.app",
        "/var/folders/ab/cd1234/T/AppTranslocation/1C2D-3E4F/d/Claudius.app",
        "/private/var/folders/AppTranslocation/x/Claudius.app",
        // `..` resolved first.
        "/Applications/../private/var/folders/ab/T/AppTranslocation/U/d/Claudius.app",
    ] {
        assert!(is_translocated(yes), "{yes}");
    }
    for no in [
        "/Applications/Claudius.app",
        "/Users/me/Applications/Claudius.app",
        "/Users/me/AppTranslocation/Claudius.app",
        "/private/var/tmp/AppTranslocation/x/Claudius.app",
        "/private/var/folders/ab/cd/T/AppTranslocationX/d/Claudius.app",
        "/private/var/folders/ab/cd/T/XAppTranslocation/d/Claudius.app",
        "/private/var/folders/ab/cd/T/AppTranslocation/../Claudius.app",
        "/var/foldersX/AppTranslocation/Claudius.app",
        "/private/var/folders",
        "",
    ] {
        assert!(!is_translocated(no), "{no}");
    }
}

#[test]
fn a_bundle_under_volumes_is_on_a_mounted_volume() {
    for yes in [
        "/Volumes/Claudius/Claudius.app",
        "/Volumes/Claudius 0.3.330/Claudius.app",
        "/Volumes/Claudius.app",
        "/Volumes//Claudius/Claudius.app",
        "/Applications/../Volumes/Claudius/Claudius.app",
    ] {
        assert!(on_mounted_volume(yes), "{yes}");
    }
    for no in [
        "/Applications/Claudius.app",
        "/Volumes",
        "/Volumes/",
        "/VolumesX/Claudius/Claudius.app",
        "/Users/me/Volumes/Claudius/Claudius.app",
        "/Volumes/../Applications/Claudius.app",
        "",
    ] {
        assert!(!on_mounted_volume(no), "{no}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_real_probe_reads_the_mount_flags() {
    // macOS mounts its sealed system volume read-only at `/`; the temp dir
    // is on the writable data volume.
    assert!(volume_is_read_only("/"));
    let tmp = tempfile::tempdir().unwrap();
    assert!(!volume_is_read_only(tmp.path().to_str().unwrap()));
    // Unreadable: the download goes ahead, as in the TS.
    assert!(!volume_is_read_only("/nonexistent/claudius-u19d"));
}

#[test]
fn the_app_options_use_the_macos_tools() {
    let opts = StageOptions::new("/tmp/staging", Some("/Applications/Claudius.app"));
    assert_eq!(opts.staging_dir, "/tmp/staging");
    assert_eq!(opts.running_bundle, Some("/Applications/Claudius.app"));
    assert_eq!(opts.platform, node_platform());
    assert_eq!(opts.ditto, "/usr/bin/ditto");
    assert_eq!(DITTO_BIN, "/usr/bin/ditto");
    assert_eq!(opts.xattr, "/usr/bin/xattr");
    assert_eq!(XATTR_BIN, "/usr/bin/xattr");
    assert_eq!(opts.ditto_timeout, DITTO_TIMEOUT);
    assert_eq!(opts.xattr_timeout, XATTR_TIMEOUT);
    assert_eq!(DITTO_TIMEOUT, Duration::from_secs(600));
    assert_eq!(XATTR_TIMEOUT, Duration::from_secs(120));
    assert_eq!(EXTRACT_PREFIX, "claudius-update-");
    assert_eq!(PART_SUFFIX, ".part");
    // The real probe: `/` is no volume under /Volumes, but the probe answers
    // for any path.
    #[cfg(target_os = "macos")]
    assert!((opts.read_only_volume)("/"));
}

#[tokio::test]
#[cfg_attr(windows, ignore = "runs Unix tools")]
async fn tools_run_by_argv_and_report_as_l952() {
    assert_eq!(
        run_tool("/usr/bin/true", &[], Duration::from_secs(10)).await,
        Ok(())
    );
    // `dit.stderr || dit.status`: the exit code without stderr...
    assert_eq!(
        run_tool("/usr/bin/false", &[], Duration::from_secs(10)).await,
        Err("1".to_string())
    );
    assert_eq!(
        run_tool("/bin/sh", &["-c", "exit 7"], Duration::from_secs(10)).await,
        Err("7".to_string())
    );
    // ...stderr when there is some.
    assert_eq!(
        run_tool(
            "/bin/sh",
            &["-c", "echo boom >&2; exit 3"],
            Duration::from_secs(10)
        )
        .await,
        Err("boom\n".to_string())
    );
    // An argument is one argv entry, never shell text.
    assert_eq!(
        run_tool(
            "/bin/test",
            &["a; exit 0", "=", "a"],
            Duration::from_secs(10)
        )
        .await,
        Err("1".to_string())
    );
    // A tool that can't start says why.
    let missing = run_tool("/nonexistent/ditto", &[], Duration::from_secs(10))
        .await
        .unwrap_err();
    assert!(missing.contains("ENOENT"), "{missing}");
}

#[tokio::test]
#[cfg_attr(windows, ignore = "runs Unix tools")]
async fn a_tool_past_its_timeout_is_killed() {
    let started = Instant::now();
    // A signal: `status` is null.
    assert_eq!(
        run_tool("/bin/sleep", &["30"], Duration::from_millis(200)).await,
        Err("null".to_string())
    );
    // The timeout is in milliseconds: a tool that ends within it is fine.
    assert_eq!(
        run_tool("/bin/sleep", &["0.2"], Duration::from_millis(5000)).await,
        Ok(())
    );
    // A zero timeout is still one (exec_file reads 0 as none).
    assert_eq!(
        run_tool("/bin/sleep", &["30"], Duration::ZERO).await,
        Err("null".to_string())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}
