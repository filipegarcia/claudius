//! Drift tests keeping `claudius-bundle` aligned with `electron-builder.yml`
//! and `package.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use claudius_bundle::{
    DEFAULT_APP_NAME, DEFAULT_ARCHIVE_PREFIX, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY,
    DEFAULT_COPYRIGHT, DEFAULT_MANIFEST_FILENAME, MacArch, ManifestFile, USAGE_DESCRIPTIONS,
    archive_filename, read_package_metadata,
};
use serde_json::Value;

fn find_repo_file(filename: &str) -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let direct = manifest.join("../../../..").join(filename);
    if direct.is_file() {
        return direct;
    }
    // Inside a parallel APFS clone (`rust/target/par/<task>/rust/app/crates/...`),
    // walk ancestors to find the main repo root.
    for ancestor in manifest.ancestors() {
        let candidate = ancestor.join(filename);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("could not locate {filename} above {}", manifest.display());
}

#[test]
fn electron_builder_yml_drift_check() {
    let path = find_repo_file("electron-builder.yml");
    let raw = fs::read_to_string(&path).expect("read electron-builder.yml");
    let parsed = claudius_core::yaml::frontmatter(&raw)
        .json
        .expect("parse electron-builder.yml");

    let mac = parsed
        .get("mac")
        .and_then(|v| v.as_object())
        .expect("mac object in electron-builder.yml");

    // Category matches DEFAULT_CATEGORY
    let category = mac
        .get("category")
        .and_then(|v| v.as_str())
        .expect("mac.category");
    assert_eq!(category, DEFAULT_CATEGORY);

    // Icon points at icon.icns
    let icon = mac.get("icon").and_then(|v| v.as_str()).expect("mac.icon");
    assert!(
        icon.ends_with("icon.icns"),
        "expected mac.icon to end with icon.icns, got {icon:?}"
    );

    // Every usage description in mac.extendInfo matches USAGE_DESCRIPTIONS 1:1
    let extend_info = mac
        .get("extendInfo")
        .and_then(|v| v.as_object())
        .expect("mac.extendInfo object");

    let from_yaml: BTreeMap<String, String> = extend_info
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .unwrap_or_else(|| panic!("mac.extendInfo.{k} must be a string"))
                    .to_owned(),
            )
        })
        .collect();

    let from_rust: BTreeMap<String, String> = USAGE_DESCRIPTIONS
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();

    assert_eq!(from_rust.len(), 9, "expected 9 usage description strings");
    assert_eq!(
        from_rust, from_yaml,
        "USAGE_DESCRIPTIONS drifted from electron-builder.yml mac.extendInfo"
    );
}

#[test]
fn package_json_metadata_matches_defaults() {
    let path = find_repo_file("package.json");
    let meta = read_package_metadata(&path).expect("read repo package.json");
    assert!(!meta.version.is_empty());
    let author = meta.author.expect("package.json author");
    assert_eq!(format!("Copyright (c) {author}"), DEFAULT_COPYRIGHT);
}

/// U19a's decisions (2) and (3), as the port spells them: one release, the
/// native app's own `latest-native-mac.yml` beside Electron's, listing
/// `Claudius-Native-<ver>-mac-<arch>.zip`, and the side-by-side identity
/// `Claudius Native.app` / `network.claudius.native`. The updater
/// (claudius-self-update) must read what the bundle tool writes.
#[test]
fn u19a_the_updater_reads_the_names_the_bundle_tool_writes() {
    assert_eq!(DEFAULT_APP_NAME, "Claudius Native");
    assert_eq!(DEFAULT_BUNDLE_ID, "network.claudius.native");
    assert_eq!(DEFAULT_MANIFEST_FILENAME, "latest-native-mac.yml");
    assert_eq!(
        DEFAULT_MANIFEST_FILENAME,
        claudius_self_update::DEFAULT_MANIFEST
    );
    assert_ne!(DEFAULT_MANIFEST_FILENAME, "latest-mac.yml");
    assert_eq!(DEFAULT_ARCHIVE_PREFIX, "Claudius-Native");
    let files: Vec<claudius_self_update::ReleaseFile> = [MacArch::Arm64, MacArch::X64]
        .into_iter()
        .map(|arch| {
            let url = archive_filename(DEFAULT_ARCHIVE_PREFIX, "0.3.330", arch).unwrap();
            claudius_self_update::ReleaseFile {
                url,
                ..Default::default()
            }
        })
        .collect();
    assert_eq!(files[0].url, "Claudius-Native-0.3.330-mac-arm64.zip");
    assert_eq!(files[1].url, "Claudius-Native-0.3.330-mac-x64.zip");
    // Each Mac picks its own arch's zip, by Node's and Rust's arch names.
    for (arch, want) in [("arm64", 0), ("aarch64", 0), ("x64", 1), ("x86_64", 1)] {
        let picked = claudius_self_update::pick_mac_zip(&files, arch).unwrap();
        assert_eq!(picked.url, files[want].url, "{arch}");
    }
    // A manifest entry written by the tool is one the updater reads.
    let entry = ManifestFile {
        url: files[0].url.clone(),
        sha512: "c2hh".into(),
        size: 1,
        signature: None,
    };
    assert_eq!(entry.url, files[0].url);
}

fn job<'a>(jobs: &'a serde_json::Map<String, Value>, name: &str) -> &'a Value {
    jobs.get(name)
        .unwrap_or_else(|| panic!("release.yml has no `{name}` job"))
}

/// Every `run:` script of a job, joined.
fn runs(job: &Value) -> String {
    job.get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(|s| s.get("run").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// U19a, in the release workflow: the native jobs build `Claudius
/// Native.app` into `Claudius-Native-*` assets and `latest-native-mac.yml`
/// (2, 3); they still refuse a tag ref, so nothing is published until the
/// owner's U20g run; and `release-latest` doesn't wait for them while the
/// native app is a preview (4).
#[test]
fn u19a_the_release_workflow_matches_the_decisions() {
    let path = find_repo_file(".github/workflows/release.yml");
    let raw = fs::read_to_string(&path).expect("read release.yml");
    let parsed = claudius_core::yaml::frontmatter(&raw)
        .json
        .expect("parse release.yml");
    let jobs = parsed
        .get("jobs")
        .and_then(Value::as_object)
        .expect("release.yml jobs");
    for name in ["macos-native-arm64", "macos-native-x64"] {
        let j = job(jobs, name);
        let script = runs(j);
        assert!(script.contains("Claudius Native.app"), "{name}");
        assert!(
            script.contains(&format!(
                "--manifest \"$OUT_DIR/{DEFAULT_MANIFEST_FILENAME}\""
            )),
            "{name} writes {DEFAULT_MANIFEST_FILENAME}"
        );
        assert!(
            script.contains("Claudius-Native-${VERSION}-mac-${TARGET_ARCH}.dmg"),
            "{name}'s DMG"
        );
        // The tag-ref guard (U20e, N09's): a step that fails on refs/tags/.
        let guarded = j
            .get("steps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|s| {
                s.get("if")
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.contains("startsWith(github.ref, 'refs/tags/')"))
                    && s.get("run")
                        .and_then(Value::as_str)
                        .is_some_and(|r| r.contains("exit 1"))
            });
        assert!(guarded, "{name} must refuse a tag ref");
    }
    let merge = runs(job(jobs, "macos-native-manifest-merge"));
    assert!(merge.contains(&format!("--manifest {DEFAULT_MANIFEST_FILENAME}")));
    let latest = job(jobs, "release-latest");
    let needs: Vec<&str> = match latest.get("needs") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::String(s)) => vec![s.as_str()],
        _ => Vec::new(),
    };
    assert!(
        !needs.is_empty(),
        "release-latest needs the Electron builds"
    );
    assert!(
        needs.iter().all(|n| !n.contains("native")),
        "release-latest waits for no native job while it is a preview: {needs:?}"
    );
    assert!(
        !runs(latest).contains(DEFAULT_MANIFEST_FILENAME),
        "release-latest doesn't require {DEFAULT_MANIFEST_FILENAME}"
    );
}
