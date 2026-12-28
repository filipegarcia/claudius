use std::fs;
use std::process::Command;

use claudius_bundle::{
    ArchiveConfig, BundleConfig, MacArch, ManifestFile, UpdateManifest, assemble,
    build_ditto_command, sha512_base64_and_size_file, sha512_base64_bytes,
};
use claudius_self_update::feed::{manifest_files, parse_manifest};
use claudius_self_update::mac::{ReleaseFile, pick_mac_zip, sha512_base64 as updater_sha512};
use tempfile::TempDir;

#[cfg_attr(windows, ignore = "macOS tool arguments, with Unix paths")]
#[test]
fn golden_ditto_argv_arm64_and_x64() {
    let arm64_cfg = ArchiveConfig::new(
        "/dist/Claudius Native.app",
        "/dist/release",
        "0.3.330",
        MacArch::Arm64,
    );
    let arm64_cmd = build_ditto_command(&arm64_cfg).expect("build arm64 ditto cmd");
    assert_eq!(
        arm64_cmd.argv_lossy(),
        vec![
            "ditto",
            "-c",
            "-k",
            "--keepParent",
            "/dist/Claudius Native.app",
            "/dist/release/Claudius-Native-0.3.330-mac-arm64.zip",
        ]
    );

    let x64_cfg = ArchiveConfig::new(
        "/dist/Claudius Native.app",
        "/dist/release",
        "0.3.330",
        MacArch::X64,
    );
    let x64_cmd = build_ditto_command(&x64_cfg).expect("build x64 ditto cmd");
    assert_eq!(
        x64_cmd.argv_lossy(),
        vec![
            "ditto",
            "-c",
            "-k",
            "--keepParent",
            "/dist/Claudius Native.app",
            "/dist/release/Claudius-Native-0.3.330-mac-x64.zip",
        ]
    );
}

#[test]
fn golden_single_arch_manifest_yaml_matches_electron_builder_shape() {
    let payload = b"Claudius Native U20d archive payload\n";
    let sha = sha512_base64_bytes(payload);
    // Cross-checked with Node:
    // node -e "console.log(require('crypto').createHash('sha512').update('Claudius Native U20d archive payload\n').digest('base64'))"
    assert_eq!(
        sha,
        "bN9YLCvRqkXENl3eMP9iY1iQumiAg+YYDAbf5ITpG5FOIUoR+Jh+DTIz1wZkYfXgIBb3weKDkuYOR1kSff9pIw=="
    );
    // Also matches claudius-self-update's own sha512 helper.
    assert_eq!(sha, updater_sha512(payload));

    let manifest = UpdateManifest::single(
        "0.3.330",
        ManifestFile {
            url: "Claudius-Native-0.3.330-mac-arm64.zip".to_owned(),
            sha512: sha.clone(),
            size: payload.len() as u64,
            signature: None,
        },
        "2026-12-07T04:00:00.000Z",
    )
    .expect("build manifest");

    let rendered = manifest.render_yaml().expect("render yaml");
    let expected = "\
version: 0.3.330
files:
  - url: Claudius-Native-0.3.330-mac-arm64.zip
    sha512: bN9YLCvRqkXENl3eMP9iY1iQumiAg+YYDAbf5ITpG5FOIUoR+Jh+DTIz1wZkYfXgIBb3weKDkuYOR1kSff9pIw==
    size: 37
path: Claudius-Native-0.3.330-mac-arm64.zip
sha512: bN9YLCvRqkXENl3eMP9iY1iQumiAg+YYDAbf5ITpG5FOIUoR+Jh+DTIz1wZkYfXgIBb3weKDkuYOR1kSff9pIw==
releaseDate: '2026-12-07T04:00:00.000Z'
";
    assert_eq!(rendered, expected);

    // Verify claudius-self-update's manifest parser accepts our YAML cleanly.
    let parsed = parse_manifest(&rendered).expect("claudius-self-update parses manifest");
    assert_eq!(
        parsed.get("version").and_then(|v| v.as_str()),
        Some("0.3.330")
    );
    assert_eq!(
        parsed.get("path").and_then(|v| v.as_str()),
        Some("Claudius-Native-0.3.330-mac-arm64.zip")
    );
    assert_eq!(
        parsed.get("sha512").and_then(|v| v.as_str()),
        Some(sha.as_str())
    );
    assert_eq!(
        parsed.get("releaseDate").and_then(|v| v.as_str()),
        Some("2026-12-07T04:00:00.000Z")
    );

    let files = manifest_files(&parsed);
    assert_eq!(
        files,
        vec![ReleaseFile {
            url: "Claudius-Native-0.3.330-mac-arm64.zip".to_owned(),
            sha512: Some(sha),
            size: Some(37),
            signature: None,
        }]
    );
    assert_eq!(
        pick_mac_zip(&files, "arm64").map(|f| f.url.as_str()),
        Some("Claudius-Native-0.3.330-mac-arm64.zip")
    );
}

#[test]
fn manifest_from_archive_file_matches_node_sha512_for_multichunk_binary() {
    let dir = TempDir::new().unwrap();
    let archive_path = dir.path().join("Claudius-Native-0.3.330-mac-x64.zip");

    // 150 KiB deterministic binary payload (> 64 KiB streaming buffer size).
    let mut bytes = Vec::with_capacity(150 * 1024);
    for i in 0..(150 * 1024) {
        bytes.push(((i * 31 + 17) & 0xff) as u8);
    }
    fs::write(&archive_path, &bytes).unwrap();

    let (file_sha, file_size) = sha512_base64_and_size_file(&archive_path).unwrap();
    assert_eq!(file_size, bytes.len() as u64);
    assert_eq!(file_sha, sha512_base64_bytes(&bytes));
    assert_eq!(file_sha, updater_sha512(&bytes));

    // Cross-check directly against Node's `crypto.createHash('sha512').digest('base64')`
    // whenever `node` is available on PATH.
    if let Ok(output) = Command::new("node")
        .args([
            "-e",
            "const fs = require('node:fs'); const crypto = require('node:crypto'); \
             const buf = fs.readFileSync(process.argv[1]); \
             process.stdout.write(crypto.createHash('sha512').update(buf).digest('base64'));",
        ])
        .arg(&archive_path)
        .output()
    {
        assert!(
            output.status.success(),
            "node sha512 check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let node_sha = String::from_utf8(output.stdout).unwrap();
        assert_eq!(file_sha, node_sha, "Rust sha512 base64 must match Node's");
    }

    let manifest_path = dir.path().join("latest-native-mac.yml");
    let manifest = UpdateManifest::from_archive_file(
        "0.3.330",
        &archive_path,
        None,
        Some("2026-12-07T04:00:00.000Z".to_owned()),
    )
    .unwrap();
    manifest.write_to(&manifest_path).unwrap();

    let raw = fs::read_to_string(&manifest_path).unwrap();
    let parsed = parse_manifest(&raw).expect("updater parses written manifest");
    let files = manifest_files(&parsed);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].url, "Claudius-Native-0.3.330-mac-x64.zip");
    assert_eq!(files[0].sha512.as_deref(), Some(file_sha.as_str()));
    assert_eq!(files[0].size, Some(bytes.len() as u64));
    assert_eq!(
        pick_mac_zip(&files, "x64").map(|f| f.url.as_str()),
        Some("Claudius-Native-0.3.330-mac-x64.zip")
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_ditto_archive_and_manifest_end_to_end() {
    let dir = TempDir::new().unwrap();
    let app_bin = dir.path().join("claudius-app");
    fs::write(&app_bin, b"#!/bin/sh\necho ok\n").unwrap();

    let stage_dir = dir.path().join("stage");
    let bundle_cfg = BundleConfig::new(&stage_dir, &app_bin, "0.3.330");
    let bundle_out = assemble(&bundle_cfg).expect("assemble minimal bundle");

    let release_dir = dir.path().join("release");
    let manifest_path = release_dir.join("latest-native-mac.yml");

    claudius_bundle::cli::run([
        "claudius-bundle",
        "archive",
        bundle_out.bundle_dir.to_str().unwrap(),
        "--out-dir",
        release_dir.to_str().unwrap(),
        "--version",
        "0.3.330",
        "--arch",
        "arm64",
        "--manifest",
        manifest_path.to_str().unwrap(),
        "--release-date",
        "2026-12-07T04:00:00.000Z",
    ])
    .expect("cli archive + manifest");

    let zip_path = release_dir.join("Claudius-Native-0.3.330-mac-arm64.zip");
    assert!(
        zip_path.is_file(),
        "zip should exist at {}",
        zip_path.display()
    );

    // Unpack with ditto -x -k and verify --keepParent preserved `Claudius Native.app/`.
    let unpack_dir = dir.path().join("unpack");
    fs::create_dir_all(&unpack_dir).unwrap();
    let unpack_status = Command::new("ditto")
        .args(["-x", "-k"])
        .arg(&zip_path)
        .arg(&unpack_dir)
        .status()
        .expect("run ditto -x -k");
    assert!(unpack_status.success(), "ditto -x -k must succeed");
    assert!(
        unpack_dir
            .join("Claudius Native.app/Contents/Info.plist")
            .is_file(),
        "unpacked zip must contain Claudius Native.app/Contents/Info.plist"
    );

    // Verify manifest matches the zip on disk and parses in claudius-self-update.
    let (actual_sha, actual_size) = sha512_base64_and_size_file(&zip_path).unwrap();
    let yaml = fs::read_to_string(&manifest_path).unwrap();
    let parsed = parse_manifest(&yaml).expect("parse written manifest");
    let files = manifest_files(&parsed);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].url, "Claudius-Native-0.3.330-mac-arm64.zip");
    assert_eq!(files[0].sha512.as_deref(), Some(actual_sha.as_str()));
    assert_eq!(files[0].size, Some(actual_size));
}
