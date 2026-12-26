//! `claudius-bundle sign-update` and `update-public-key` (U19g): a key pair
//! generated in the test (ring), a single-arch manifest written as `archive
//! --manifest` writes it, the signature written into its entry, and the
//! native updater's own reading of the result: claudius-self-update's
//! manifest parse and `signature::verify` against the printed public key.
//! No network, no real key.

use std::fs;
use std::path::Path;

use base64::Engine as _;
use claudius_bundle::{
    ManifestFile, SIGNING_KEY_ENV, UpdateManifest, public_key_base64, sign_manifest_entry,
    sign_update, signing_key_from_base64, signing_key_from_env,
};
use claudius_self_update::feed::{manifest_files, parse_manifest};
use claudius_self_update::signature::{self, BAD_SIGNATURE, NO_SIGNATURE};
use claudius_self_update::{UpdateKey, pick_mac_zip};
use tempfile::TempDir;

const ZIP: &str = "Claudius-Native-0.3.330-mac-arm64.zip";
const DATE: &str = "2026-12-07T04:00:00.000Z";

/// A fresh key as CI would hold it: base64 of a PKCS#8 (v2) document.
fn key_text() -> String {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    base64::engine::general_purpose::STANDARD.encode(pkcs8.as_ref())
}

/// A release dir with a "zip" and its single-arch manifest, unsigned.
fn release(dir: &Path, bytes: &[u8]) -> (std::path::PathBuf, std::path::PathBuf) {
    let zip = dir.join(ZIP);
    fs::write(&zip, bytes).unwrap();
    let manifest = dir.join("latest-native-mac.yml");
    UpdateManifest::from_archive_file("0.3.330", &zip, None, Some(DATE.into()))
        .unwrap()
        .write_to(&manifest)
        .unwrap();
    (zip, manifest)
}

fn env(key: &str) -> impl Fn(&str) -> Option<String> + '_ {
    move |name| (name == SIGNING_KEY_ENV).then(|| key.to_owned())
}

/// What the updater reads from the manifest file: the picked zip's entry.
fn updater_entry(manifest: &Path) -> claudius_self_update::ReleaseFile {
    let parsed = parse_manifest(&fs::read_to_string(manifest).unwrap()).unwrap();
    let files = manifest_files(&parsed);
    pick_mac_zip(&files, "arm64").unwrap().clone()
}

#[test]
fn a_signed_manifest_verifies_in_the_updater_under_the_printed_key() {
    let dir = TempDir::new().unwrap();
    let bytes = b"the release zip's bytes".repeat(1000);
    let (zip, manifest) = release(dir.path(), &bytes);
    let key = key_text();
    sign_update(&zip, &manifest, None, SIGNING_KEY_ENV, env(&key)).unwrap();

    // The field sits after `size`, and nothing else in the file changed.
    let text = fs::read_to_string(&manifest).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[5].starts_with("    signature: "), "{text}");
    let unsigned = UpdateManifest::from_archive_file("0.3.330", &zip, None, Some(DATE.into()))
        .unwrap()
        .render_yaml()
        .unwrap();
    let mut without: Vec<&str> = lines.clone();
    without.remove(5);
    assert_eq!(without.join("\n") + "\n", unsigned);

    // The updater reads it and, built with the printed key, accepts it.
    let entry = updater_entry(&manifest);
    let pair = signing_key_from_base64(&key).unwrap();
    let compiled_in = UpdateKey::parse(Some(&public_key_base64(&pair)));
    assert!(matches!(compiled_in, UpdateKey::Ed25519(_)));
    assert_eq!(
        signature::verify(&compiled_in, &bytes, entry.signature.as_deref()),
        Ok(())
    );
    // A tampered zip doesn't verify, nor another key's build.
    let mut tampered = bytes.clone();
    tampered[0] ^= 1;
    assert_eq!(
        signature::verify(&compiled_in, &tampered, entry.signature.as_deref()),
        Err(BAD_SIGNATURE.to_string())
    );
    let other = signing_key_from_base64(&key_text()).unwrap();
    let wrong = UpdateKey::parse(Some(&public_key_base64(&other)));
    assert_eq!(
        signature::verify(&wrong, &bytes, entry.signature.as_deref()),
        Err(BAD_SIGNATURE.to_string())
    );
}

#[test]
fn an_unsigned_manifest_is_refused_only_by_a_build_with_a_key() {
    let dir = TempDir::new().unwrap();
    let bytes = b"zip".to_vec();
    let (_, manifest) = release(dir.path(), &bytes);
    let entry = updater_entry(&manifest);
    assert_eq!(entry.signature, None);
    assert_eq!(signature::verify(&UpdateKey::None, &bytes, None), Ok(()));
    let pair = signing_key_from_base64(&key_text()).unwrap();
    let key = UpdateKey::parse(Some(&public_key_base64(&pair)));
    assert_eq!(
        signature::verify(&key, &bytes, entry.signature.as_deref()),
        Err(NO_SIGNATURE.to_string())
    );
}

#[test]
fn signing_refuses_a_zip_the_manifest_does_not_describe() {
    let dir = TempDir::new().unwrap();
    let (zip, manifest) = release(dir.path(), b"built zip");
    let key = key_text();
    // Rebuilt after the manifest was written: sha512 and size differ.
    fs::write(&zip, b"another build").unwrap();
    let err = sign_update(&zip, &manifest, None, SIGNING_KEY_ENV, env(&key)).unwrap_err();
    assert!(
        format!("{err:#}").contains("isn't the file the manifest describes"),
        "{err:#}"
    );
    // No entry for that name.
    let other = dir.path().join("Claudius-Native-0.3.330-mac-x64.zip");
    fs::write(&other, b"built zip").unwrap();
    let err = sign_update(&other, &manifest, None, SIGNING_KEY_ENV, env(&key)).unwrap_err();
    assert!(format!("{err:#}").contains("no entry for"), "{err:#}");
    // The manifest is left as it was.
    assert!(!fs::read_to_string(&manifest).unwrap().contains("signature"));
}

#[test]
fn the_key_comes_from_the_environment_and_is_never_echoed() {
    let missing = signing_key_from_env(SIGNING_KEY_ENV, |_| None).unwrap_err();
    assert!(format!("{missing:#}").contains("is not set"), "{missing:#}");
    let blank = signing_key_from_env(SIGNING_KEY_ENV, |_| Some("  ".into())).unwrap_err();
    assert!(format!("{blank:#}").contains("is not set"), "{blank:#}");
    let secret = "c2VjcmV0LWJ1dC1ub3QtYS1rZXk="; // gitleaks:allow
    let junk = signing_key_from_env(SIGNING_KEY_ENV, |_| Some(secret.into())).unwrap_err();
    let text = format!("{junk:#}");
    assert!(text.contains("isn't a PKCS#8 Ed25519 key"), "{text}");
    assert!(!text.contains(secret), "{text}");
    let not_b64 = signing_key_from_base64("not base64!").unwrap_err();
    assert!(format!("{not_b64:#}").contains("isn't base64"));
    // `--key-env` names another variable.
    let key = key_text();
    let pair = signing_key_from_env("OTHER", |n| (n == "OTHER").then(|| key.clone())).unwrap();
    assert_eq!(
        public_key_base64(&pair),
        public_key_base64(&signing_key_from_base64(&key).unwrap())
    );
}

#[test]
fn an_openssl_pkcs8_v1_key_signs_too() {
    // `openssl genpkey -algorithm ed25519 -outform DER`: the RFC 8410 v1
    // document around a 32-byte seed (no public key inside).
    let seed = [0x42u8; 32];
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&seed);
    let text = base64::engine::general_purpose::STANDARD.encode(&der);
    let pair = signing_key_from_base64(&text).unwrap();
    let key = UpdateKey::parse(Some(&public_key_base64(&pair)));
    let sig = claudius_bundle::sign_bytes(&pair, b"zip");
    assert_eq!(signature::verify(&key, b"zip", Some(&sig)), Ok(()));
}

#[test]
fn the_manifest_reads_back_as_written() {
    let manifest = UpdateManifest {
        version: "0.3.330".into(),
        files: vec![
            ManifestFile {
                url: ZIP.into(),
                sha512: "c2hh".into(),
                size: 12,
                signature: Some("c2ln".into()),
            },
            ManifestFile {
                url: "Claudius Native-0.3.330-mac-x64.zip".into(),
                sha512: "c2hh".into(),
                size: 0,
                signature: None,
            },
        ],
        path: ZIP.into(),
        sha512: "c2hh".into(),
        release_date: "it's a date".into(),
    };
    let yaml = manifest.render_yaml().unwrap();
    assert_eq!(UpdateManifest::parse(&yaml).unwrap(), manifest);
    // Not this module's shape: refused rather than guessed.
    for bad in [
        "",
        "version: 1\nfiles: []\n",
        &yaml.replace("path: ", "path:  extra\nfoo: "),
        &format!("{yaml}extra: 1\n"),
        &yaml.replace("size: 12", "size: twelve"),
        &yaml.replace("'it''s a date'", "'it's a date'"),
    ] {
        assert!(UpdateManifest::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn sign_manifest_entry_takes_an_explicit_url() {
    let dir = TempDir::new().unwrap();
    let bytes = b"zip bytes".to_vec();
    let zip = dir.path().join("renamed.zip");
    fs::write(&zip, &bytes).unwrap();
    let mut manifest =
        UpdateManifest::from_archive_file("0.3.330", &zip, Some(ZIP.into()), Some(DATE.into()))
            .unwrap();
    let pair = signing_key_from_base64(&key_text()).unwrap();
    assert!(sign_manifest_entry(&mut manifest, &zip, None, &pair).is_err());
    sign_manifest_entry(&mut manifest, &zip, Some(ZIP), &pair).unwrap();
    let key = UpdateKey::parse(Some(&public_key_base64(&pair)));
    assert_eq!(
        signature::verify(&key, &bytes, manifest.files[0].signature.as_deref()),
        Ok(())
    );
}
