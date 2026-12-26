//! Update signatures, the release side (U19g): signs a release zip with the
//! Ed25519 private key from an environment variable and writes the
//! signature into the single-arch manifest's entry for that zip, which the
//! native app's updater (`claudius_self_update::signature`) verifies against
//! the public key compiled into it (`CLAUDIUS_UPDATE_PUBKEY`).
//!
//! The private key is the owner's (U20a) and never goes in the repo: CI
//! puts it in [`SIGNING_KEY_ENV`] from a secret (U20f) and runs
//! `claudius-bundle sign-update <zip> --manifest <yml>` after `archive`,
//! before the two arches' manifests are merged (the merge keeps each file
//! entry whole). `claudius-bundle update-public-key` prints the matching
//! public key, the value to build the app with.
//!
//! The key's form: base64 of an unencrypted PKCS#8 Ed25519 private key,
//! v1 as `openssl genpkey -algorithm ed25519 -outform DER | base64` writes
//! it, or v2 (with the public key) as ring generates it.

use std::fs;
use std::path::Path;

use anyhow::{Context, bail};
use base64::Engine as _;
use ring::signature::{Ed25519KeyPair, KeyPair as _};

use crate::manifest::{UpdateManifest, sha512_base64_bytes};

/// The variable holding the signing key, unless `--key-env` names another.
pub const SIGNING_KEY_ENV: &str = "CLAUDIUS_UPDATE_SIGNING_KEY";

/// The key pair from its base64 PKCS#8 text (surrounding whitespace
/// ignored). The error never echoes the key.
pub fn signing_key_from_base64(text: &str) -> anyhow::Result<Ed25519KeyPair> {
    let der = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| anyhow::anyhow!("the update signing key isn't base64"))?;
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der)
        .map_err(|e| anyhow::anyhow!("the update signing key isn't a PKCS#8 Ed25519 key ({e})"))
}

/// The key pair from the environment variable `name` (read through
/// `env_get`, so tests pass their own).
pub fn signing_key_from_env(
    name: &str,
    env_get: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Ed25519KeyPair> {
    let Some(text) = env_get(name).filter(|t| !t.trim().is_empty()) else {
        bail!("{name} is not set: no key to sign the update with");
    };
    signing_key_from_base64(&text).with_context(|| format!("reading {name}"))
}

/// Base64 of the raw 32-byte public key: `CLAUDIUS_UPDATE_PUBKEY`'s value.
pub fn public_key_base64(pair: &Ed25519KeyPair) -> String {
    base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref())
}

/// Base64 of the Ed25519 signature over `bytes`.
pub fn sign_bytes(pair: &Ed25519KeyPair, bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(pair.sign(bytes).as_ref())
}

/// Signs `archive` and sets the `signature` of the manifest's entry for it
/// (the entry whose `url` is the archive's file name, or `url` when given).
/// Refuses when there is no such entry, or when the archive isn't the file
/// that entry describes (its sha512 or size differ): the signature must
/// cover exactly what the updater will download and check.
pub fn sign_manifest_entry(
    manifest: &mut UpdateManifest,
    archive: &Path,
    url: Option<&str>,
    pair: &Ed25519KeyPair,
) -> anyhow::Result<()> {
    let name = match url {
        Some(u) => u.to_owned(),
        None => archive
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                anyhow::anyhow!("archive path {} has no UTF-8 file name", archive.display())
            })?,
    };
    let entry = manifest
        .files
        .iter_mut()
        .find(|f| f.url == name)
        .ok_or_else(|| anyhow::anyhow!("the manifest has no entry for {name}"))?;
    let bytes =
        fs::read(archive).with_context(|| format!("failed to read {}", archive.display()))?;
    if sha512_base64_bytes(&bytes) != entry.sha512 || bytes.len() as u64 != entry.size {
        bail!(
            "{} isn't the file the manifest describes for {name} (sha512 or size differ)",
            archive.display()
        );
    }
    entry.signature = Some(sign_bytes(pair, &bytes));
    manifest.validate()
}

/// `claudius-bundle sign-update`: reads `manifest_path` (as `archive
/// --manifest` / `manifest --out` wrote it), signs `archive` with the key
/// in `key_env`, and writes the manifest back with the entry's signature.
pub fn sign_update(
    archive: &Path,
    manifest_path: &Path,
    url: Option<&str>,
    key_env: &str,
    env_get: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<()> {
    let pair = signing_key_from_env(key_env, env_get)?;
    let text = fs::read_to_string(manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let mut manifest = UpdateManifest::parse(&text)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;
    sign_manifest_entry(&mut manifest, archive, url, &pair)?;
    manifest.write_to(manifest_path)
}
