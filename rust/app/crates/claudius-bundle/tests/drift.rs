//! Drift tests keeping `claudius-bundle` aligned with `electron-builder.yml`
//! and `package.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use claudius_bundle::{
    DEFAULT_CATEGORY, DEFAULT_COPYRIGHT, USAGE_DESCRIPTIONS, read_package_metadata,
};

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
