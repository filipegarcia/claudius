use std::fs;
use std::path::Path;
use std::process::Command;

use claudius_bundle::{
    BundleConfig, DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, PKG_INFO, PlistConfig, USAGE_DESCRIPTIONS, assemble,
    read_package_metadata, render_info_plist,
};
use tempfile::TempDir;

#[cfg(unix)]
fn file_mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(target_os = "macos")]
fn assert_plutil_lint(plist_path: &Path) {
    let out = Command::new("/usr/bin/plutil")
        .arg("-lint")
        .arg(plist_path)
        .output()
        .expect("run plutil -lint");
    assert!(
        out.status.success(),
        "plutil -lint failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_os = "macos")]
fn parse_plist_via_plutil(plist_path: &Path) -> serde_json::Value {
    let out = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(plist_path)
        .output()
        .expect("run plutil -convert json");
    assert!(
        out.status.success(),
        "plutil -convert json failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse plutil JSON output")
}

#[test]
fn assemble_full_bundle_layout_permissions_and_plist() {
    let tmp = TempDir::new().unwrap();
    let inputs = tmp.path().join("inputs");
    let out_dir = tmp.path().join("dist");
    fs::create_dir_all(&inputs).unwrap();

    let app_bin = inputs.join("claudius-app");
    let claude_bin = inputs.join("claude");
    let icon = inputs.join("icon.icns");
    let license = inputs.join("LICENSE");
    let notices = inputs.join("THIRD-PARTY-NOTICES.txt");
    let release_notes = inputs.join("release-notes.json");

    fs::write(&app_bin, b"#!/bin/sh\necho app\n").unwrap();
    fs::write(&claude_bin, b"#!/bin/sh\necho claude\n").unwrap();
    fs::write(&icon, b"icns-fake-bytes").unwrap();
    fs::write(&license, b"MIT License\n").unwrap();
    fs::write(&notices, b"Third-party notices\n").unwrap();
    fs::write(&release_notes, b"[]").unwrap();

    let mut cfg = BundleConfig::new(&out_dir, &app_bin, "0.3.327");
    cfg.release_counter = Some("4".to_owned());
    cfg.claude_bin = Some(claude_bin);
    cfg.icon = Some(icon);
    cfg.licenses = vec![license, notices];
    cfg.extra_resources = vec![release_notes];

    let out = assemble(&cfg).expect("assemble bundle");

    let expected_bundle = out_dir.join(format!("{DEFAULT_APP_NAME}.app"));
    assert_eq!(out.bundle_dir, expected_bundle);
    assert_eq!(
        out.executable,
        expected_bundle
            .join("Contents/MacOS")
            .join(DEFAULT_APP_NAME)
    );
    assert_eq!(
        out.claude_helper,
        Some(expected_bundle.join("Contents/Helpers/claude"))
    );
    assert_eq!(
        out.icon,
        Some(expected_bundle.join("Contents/Resources/icon.icns"))
    );
    assert_eq!(out.info_plist, expected_bundle.join("Contents/Info.plist"));
    assert_eq!(out.pkg_info, expected_bundle.join("Contents/PkgInfo"));

    // Contents match inputs
    assert_eq!(fs::read(&out.executable).unwrap(), b"#!/bin/sh\necho app\n");
    assert_eq!(
        fs::read(out.claude_helper.as_ref().unwrap()).unwrap(),
        b"#!/bin/sh\necho claude\n"
    );
    assert_eq!(
        fs::read(out.icon.as_ref().unwrap()).unwrap(),
        b"icns-fake-bytes"
    );
    assert_eq!(
        fs::read(expected_bundle.join("Contents/Resources/LICENSE")).unwrap(),
        b"MIT License\n"
    );
    assert_eq!(
        fs::read(expected_bundle.join("Contents/Resources/THIRD-PARTY-NOTICES.txt")).unwrap(),
        b"Third-party notices\n"
    );
    assert_eq!(
        fs::read(expected_bundle.join("Contents/Resources/release-notes.json")).unwrap(),
        b"[]"
    );
    assert_eq!(fs::read(&out.pkg_info).unwrap(), PKG_INFO);

    // Permissions on Unix
    #[cfg(unix)]
    {
        assert_eq!(file_mode(&out.executable), 0o755);
        assert_eq!(file_mode(out.claude_helper.as_ref().unwrap()), 0o755);
        assert_eq!(file_mode(&out.info_plist), 0o644);
        assert_eq!(file_mode(&out.pkg_info), 0o644);
        assert_eq!(file_mode(out.icon.as_ref().unwrap()), 0o644);
    }

    // Validate Info.plist with Apple's plutil on macOS
    #[cfg(target_os = "macos")]
    {
        assert_plutil_lint(&out.info_plist);
        let parsed = parse_plist_via_plutil(&out.info_plist);
        assert_eq!(parsed["CFBundleDevelopmentRegion"], "en");
        assert_eq!(parsed["CFBundleDisplayName"], DEFAULT_APP_NAME);
        assert_eq!(parsed["CFBundleExecutable"], DEFAULT_APP_NAME);
        assert_eq!(parsed["CFBundleIconFile"], "icon.icns");
        assert_eq!(parsed["CFBundleIdentifier"], DEFAULT_BUNDLE_ID);
        assert_eq!(parsed["CFBundleInfoDictionaryVersion"], "6.0");
        assert_eq!(parsed["CFBundleName"], DEFAULT_APP_NAME);
        assert_eq!(parsed["CFBundlePackageType"], "APPL");
        assert_eq!(parsed["CFBundleShortVersionString"], "0.3.327");
        assert_eq!(parsed["CFBundleVersion"], "0.3.327.4");
        assert_eq!(parsed["LSApplicationCategoryType"], DEFAULT_CATEGORY);
        assert_eq!(parsed["LSMinimumSystemVersion"], DEFAULT_MIN_SYSTEM_VERSION);
        assert_eq!(parsed["NSHighResolutionCapable"], true);
        assert_eq!(parsed["NSHumanReadableCopyright"], DEFAULT_COPYRIGHT);
        assert_eq!(parsed["NSRequiresAquaSystemAppearance"], false);
        assert_eq!(parsed["NSSupportsAutomaticGraphicsSwitching"], true);

        let url_types = parsed["CFBundleURLTypes"].as_array().unwrap();
        assert_eq!(url_types.len(), 1);
        assert_eq!(url_types[0]["CFBundleTypeRole"], "Viewer");
        assert_eq!(url_types[0]["CFBundleURLName"], DEFAULT_BUNDLE_ID);
        assert_eq!(
            url_types[0]["CFBundleURLSchemes"],
            serde_json::json!(["claudius"])
        );

        for (key, expected) in USAGE_DESCRIPTIONS {
            assert_eq!(parsed[*key], *expected, "mismatch for plist key {key}");
        }
    }
}

#[test]
fn plist_golden_snapshot() {
    let mut cfg = PlistConfig::with_defaults(
        "Claudius Native",
        "Claudius Native",
        "network.claudius.native",
        "0.3.327",
        "0.3.327.0",
    );
    cfg.icon_file = Some("icon.icns".to_owned());

    let actual = render_info_plist(&cfg);
    let expected = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n",
        "<dict>\n",
        "    <key>CFBundleDevelopmentRegion</key>\n",
        "    <string>en</string>\n",
        "    <key>CFBundleDisplayName</key>\n",
        "    <string>Claudius Native</string>\n",
        "    <key>CFBundleExecutable</key>\n",
        "    <string>Claudius Native</string>\n",
        "    <key>CFBundleIconFile</key>\n",
        "    <string>icon.icns</string>\n",
        "    <key>CFBundleIdentifier</key>\n",
        "    <string>network.claudius.native</string>\n",
        "    <key>CFBundleInfoDictionaryVersion</key>\n",
        "    <string>6.0</string>\n",
        "    <key>CFBundleName</key>\n",
        "    <string>Claudius Native</string>\n",
        "    <key>CFBundlePackageType</key>\n",
        "    <string>APPL</string>\n",
        "    <key>CFBundleShortVersionString</key>\n",
        "    <string>0.3.327</string>\n",
        "    <key>CFBundleURLTypes</key>\n",
        "    <array>\n",
        "        <dict>\n",
        "            <key>CFBundleTypeRole</key>\n",
        "            <string>Viewer</string>\n",
        "            <key>CFBundleURLName</key>\n",
        "            <string>network.claudius.native</string>\n",
        "            <key>CFBundleURLSchemes</key>\n",
        "            <array>\n",
        "                <string>claudius</string>\n",
        "            </array>\n",
        "        </dict>\n",
        "    </array>\n",
        "    <key>CFBundleVersion</key>\n",
        "    <string>0.3.327.0</string>\n",
        "    <key>LSApplicationCategoryType</key>\n",
        "    <string>public.app-category.developer-tools</string>\n",
        "    <key>LSMinimumSystemVersion</key>\n",
        "    <string>12.0</string>\n",
        "    <key>NSHighResolutionCapable</key>\n",
        "    <true/>\n",
        "    <key>NSHumanReadableCopyright</key>\n",
        "    <string>Copyright (c) Claudius Network</string>\n",
        "    <key>NSRequiresAquaSystemAppearance</key>\n",
        "    <false/>\n",
        "    <key>NSSupportsAutomaticGraphicsSwitching</key>\n",
        "    <true/>\n",
        "    <key>NSDesktopFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Desktop folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSDocumentsFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Documents folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSDownloadsFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Downloads folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSPicturesFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Pictures folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSMusicFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Music folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSMoviesFolderUsageDescription</key>\n",
        "    <string>Claudius needs access to your Movies folder only when you pick a project from there. Files stay on your machine.</string>\n",
        "    <key>NSRemovableVolumesUsageDescription</key>\n",
        "    <string>Claudius needs access to removable volumes only when you pick a project from one. Files stay on your machine.</string>\n",
        "    <key>NSNetworkVolumesUsageDescription</key>\n",
        "    <string>Claudius needs access to network volumes only when you pick a project from one. Files stay on your machine.</string>\n",
        "    <key>NSMicrophoneUsageDescription</key>\n",
        "    <string>Claudius captures audio from your microphone only while voice dictation is active (when you click the mic button in the composer). Audio is streamed to Anthropic for live transcription and is not stored on your machine.</string>\n",
        "</dict>\n",
        "</plist>\n",
    );
    assert_eq!(actual, expected);
}

#[test]
fn assemble_minimal_bundle_without_optional_inputs() {
    let tmp = TempDir::new().unwrap();
    let app_bin = tmp.path().join("claudius-app");
    fs::write(&app_bin, b"bin").unwrap();

    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.app_name = "Claudius".to_owned();
    cfg.executable_name = Some("claudius-app".to_owned());
    cfg.bundle_id = "network.claudius.desktop".to_owned();

    let out = assemble(&cfg).unwrap();
    assert_eq!(out.bundle_dir, tmp.path().join("out/Claudius.app"));
    assert_eq!(
        out.executable,
        out.bundle_dir.join("Contents/MacOS/claudius-app")
    );
    assert!(out.claude_helper.is_none());
    assert!(!out.bundle_dir.join("Contents/Helpers").exists());
    assert!(out.icon.is_none());
    assert!(out.resources.is_empty());

    let xml = fs::read_to_string(&out.info_plist).unwrap();
    assert!(!xml.contains("CFBundleIconFile"));
    assert!(xml.contains("<string>claudius-app</string>"));
    assert!(xml.contains("<string>network.claudius.desktop</string>"));

    #[cfg(target_os = "macos")]
    assert_plutil_lint(&out.info_plist);
}

#[test]
fn overwrite_flag_controls_existing_bundle_replacement() {
    let tmp = TempDir::new().unwrap();
    let app_bin = tmp.path().join("claudius-app");
    fs::write(&app_bin, b"v1").unwrap();

    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    let first = assemble(&cfg).unwrap();
    let stale = first.bundle_dir.join("Contents/Resources/stale.txt");
    fs::write(&stale, b"old").unwrap();

    // Without overwrite -> error
    let err = assemble(&cfg).unwrap_err();
    assert!(err.to_string().contains("already exists"), "{err:#}");
    assert!(stale.exists());

    // With overwrite -> replaces bundle cleanly and removes stale files
    fs::write(&app_bin, b"v2").unwrap();
    cfg.overwrite = true;
    let second = assemble(&cfg).unwrap();
    assert!(!stale.exists());
    assert_eq!(fs::read(&second.executable).unwrap(), b"v2");
}

#[test]
fn error_handling_on_missing_or_invalid_inputs() {
    let tmp = TempDir::new().unwrap();
    let app_bin = tmp.path().join("claudius-app");
    fs::write(&app_bin, b"bin").unwrap();

    // Missing app_bin
    let cfg = BundleConfig::new(tmp.path().join("out"), tmp.path().join("nope"), "0.3.327");
    assert!(assemble(&cfg).is_err());

    // Directory passed as app_bin
    let dir_bin = tmp.path().join("a-dir");
    fs::create_dir(&dir_bin).unwrap();
    let cfg = BundleConfig::new(tmp.path().join("out"), &dir_bin, "0.3.327");
    assert!(assemble(&cfg).is_err());

    // Missing claude_bin
    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.claude_bin = Some(tmp.path().join("missing-claude"));
    assert!(assemble(&cfg).is_err());

    // Missing icon
    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.icon = Some(tmp.path().join("missing.icns"));
    assert!(assemble(&cfg).is_err());

    // Missing license
    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.licenses = vec![tmp.path().join("missing-LICENSE")];
    assert!(assemble(&cfg).is_err());

    // Missing extra resource
    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.extra_resources = vec![tmp.path().join("missing.json")];
    assert!(assemble(&cfg).is_err());

    // Duplicate resource filename collision (license vs extra_resource)
    let d1 = tmp.path().join("d1");
    let d2 = tmp.path().join("d2");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();
    fs::write(d1.join("NOTICE"), b"a").unwrap();
    fs::write(d2.join("NOTICE"), b"b").unwrap();
    let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
    cfg.licenses = vec![d1.join("NOTICE")];
    cfg.extra_resources = vec![d2.join("NOTICE")];
    let err = assemble(&cfg).unwrap_err();
    assert!(err.to_string().contains("duplicate resource"), "{err:#}");

    // Path traversal / separator in app_name or executable_name
    for bad in ["", "   ", "a/b", "..", "a\\b"] {
        let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
        cfg.app_name = bad.to_owned();
        assert!(
            assemble(&cfg).is_err(),
            "expected error for app_name={bad:?}"
        );

        let mut cfg = BundleConfig::new(tmp.path().join("out"), &app_bin, "0.3.327");
        cfg.executable_name = Some(bad.to_owned());
        assert!(
            assemble(&cfg).is_err(),
            "expected error for executable_name={bad:?}"
        );
    }

    // Nothing partial was created under out/
    assert!(!tmp.path().join("out").exists());
}

#[test]
fn read_package_metadata_parses_and_validates() {
    let tmp = TempDir::new().unwrap();
    let pkg = tmp.path().join("package.json");
    fs::write(
        &pkg,
        r#"{"name":"claudius","version":"0.3.327","author":"Claudius Network"}"#,
    )
    .unwrap();
    let meta = read_package_metadata(&pkg).unwrap();
    assert_eq!(meta.version, "0.3.327");
    assert_eq!(meta.author.as_deref(), Some("Claudius Network"));

    // Missing version fails
    let bad = tmp.path().join("bad.json");
    fs::write(&bad, r#"{"name":"claudius"}"#).unwrap();
    assert!(read_package_metadata(&bad).is_err());

    // Invalid JSON fails
    let broken = tmp.path().join("broken.json");
    fs::write(&broken, b"{not json").unwrap();
    assert!(read_package_metadata(&broken).is_err());
}

#[test]
fn cli_binary_assembles_bundle_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_claudius-bundle");
    let tmp = TempDir::new().unwrap();
    let app_bin = tmp.path().join("claudius-app");
    let claude_bin = tmp.path().join("claude");
    let icon = tmp.path().join("icon.icns");
    let pkg = tmp.path().join("package.json");
    let out_dir = tmp.path().join("out");

    fs::write(&app_bin, b"fake-app").unwrap();
    fs::write(&claude_bin, b"fake-claude").unwrap();
    fs::write(&icon, b"fake-icns").unwrap();
    fs::write(&pkg, r#"{"version":"0.3.327","author":"Claudius Network"}"#).unwrap();

    // --help exits 0
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: claudius-bundle"));

    // Missing args exits non-zero
    let fail = Command::new(bin).output().unwrap();
    assert!(!fail.status.success());

    // Full assembly via CLI
    let run = Command::new(bin)
        .args(["--app-bin"])
        .arg(&app_bin)
        .args(["--out-dir"])
        .arg(&out_dir)
        .args(["--package-json"])
        .arg(&pkg)
        .args(["--release-counter", "2"])
        .args(["--claude-bin"])
        .arg(&claude_bin)
        .args(["--icon"])
        .arg(&icon)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "cli failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let printed = String::from_utf8_lossy(&run.stdout).trim().to_owned();
    let expected = out_dir.join("Claudius Native.app");
    assert_eq!(printed, expected.display().to_string());
    assert!(expected.join("Contents/Info.plist").is_file());
    assert!(expected.join("Contents/PkgInfo").is_file());
    assert!(expected.join("Contents/MacOS/Claudius Native").is_file());
    assert!(expected.join("Contents/Helpers/claude").is_file());
    assert!(expected.join("Contents/Resources/icon.icns").is_file());
}
