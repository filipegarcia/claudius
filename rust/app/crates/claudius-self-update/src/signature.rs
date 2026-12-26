//! Update signatures (U19g): an Ed25519 signature over each release zip's
//! bytes, carried as a per-file `signature` field (padded standard base64
//! of the 64-byte signature) in `latest-native-mac.yml`, checked against a
//! public key compiled into the build.
//!
//! Enforced only when a key is compiled in ([`BAKED_PUBKEY`], from
//! `CLAUDIUS_UPDATE_PUBKEY` at build time: base64 of the raw 32-byte
//! Ed25519 public key). Then a missing, unreadable or wrong signature fails
//! the download step ([`crate::stage`]) with the usual `manual-download`,
//! after the sha512 check and before anything is unpacked. Without a key
//! (today's ad-hoc builds, or the variable set empty because the CI secret
//! isn't there) the zip is checked by its sha512 only, as before, and a
//! `signature` in the manifest is ignored. A key that is compiled in but
//! isn't base64 of 32 bytes fails every update ([`UpdateKey::Malformed`]):
//! a build meant to check signatures never installs an unchecked one.
//!
//! The release side is `claudius-bundle sign-update`, which signs a zip with
//! the private key from an environment variable and writes the field.
//! Electron's `latest-mac.yml` has no such field and electron-updater never
//! reads one: this is the native app's alone.

use base64::Engine as _;
use ring::signature::{ED25519, UnparsedPublicKey};

/// The build-time variable holding the public key.
pub const PUBKEY_ENV: &str = "CLAUDIUS_UPDATE_PUBKEY";

/// The public key as the compiler saw [`PUBKEY_ENV`] (`None`: unset).
pub const BAKED_PUBKEY: Option<&str> = option_env!("CLAUDIUS_UPDATE_PUBKEY");

/// The length of an Ed25519 public key.
pub const PUBLIC_KEY_LEN: usize = 32;

/// The key updates are checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateKey {
    /// No key: the sha512 check only.
    None,
    /// An Ed25519 public key: every zip must carry its good signature.
    Ed25519([u8; PUBLIC_KEY_LEN]),
    /// A key was given but isn't base64 of 32 bytes: every update fails.
    Malformed,
}

impl UpdateKey {
    /// The key from its base64 text (surrounding whitespace ignored). Unset
    /// or blank is [`UpdateKey::None`].
    pub fn parse(raw: Option<&str>) -> UpdateKey {
        let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return UpdateKey::None;
        };
        match base64::engine::general_purpose::STANDARD.decode(raw) {
            Ok(bytes) => match <[u8; PUBLIC_KEY_LEN]>::try_from(bytes.as_slice()) {
                Ok(key) => UpdateKey::Ed25519(key),
                Err(_) => UpdateKey::Malformed,
            },
            Err(_) => UpdateKey::Malformed,
        }
    }

    /// The key this build was compiled with ([`BAKED_PUBKEY`]).
    pub fn baked() -> UpdateKey {
        UpdateKey::parse(BAKED_PUBKEY)
    }

    /// Whether updates must be signed.
    pub fn enforced(&self) -> bool {
        !matches!(self, UpdateKey::None)
    }
}

/// Why a zip was refused, as the stage's reason (what the TS would log).
pub const NO_SIGNATURE: &str = "the release has no signature for the update";
pub const BAD_ENCODING: &str = "the update's signature isn't base64";
pub const BAD_SIGNATURE: &str = "downloaded update failed signature verification";
pub const MALFORMED_KEY: &str = "the update key compiled into this build is malformed";

/// Checks `zip` (the whole archive) against the manifest's `signature`
/// under `key`. `Ok` with no key, whatever the field says; with one, the
/// field must be present, non-empty, base64, and Ed25519's signature of
/// exactly these bytes by that key.
pub fn verify(key: &UpdateKey, zip: &[u8], signature: Option<&str>) -> Result<(), String> {
    let public = match key {
        UpdateKey::None => return Ok(()),
        UpdateKey::Malformed => return Err(MALFORMED_KEY.to_string()),
        UpdateKey::Ed25519(public) => public,
    };
    let Some(text) = signature.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(NO_SIGNATURE.to_string());
    };
    let sig = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| BAD_ENCODING.to_string())?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(zip, &sig)
        .map_err(|_| BAD_SIGNATURE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_is_no_key_and_junk_is_malformed() {
        assert_eq!(UpdateKey::parse(None), UpdateKey::None);
        assert_eq!(UpdateKey::parse(Some("")), UpdateKey::None);
        assert_eq!(UpdateKey::parse(Some(" \n")), UpdateKey::None);
        assert_eq!(UpdateKey::parse(Some("not base64!")), UpdateKey::Malformed);
        // Base64 of 31 bytes.
        let short = base64::engine::general_purpose::STANDARD.encode([7u8; 31]);
        assert_eq!(UpdateKey::parse(Some(&short)), UpdateKey::Malformed);
        let good = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        assert_eq!(
            UpdateKey::parse(Some(&format!(" {good}\n"))),
            UpdateKey::Ed25519([7u8; 32])
        );
        assert!(!UpdateKey::None.enforced());
        assert!(UpdateKey::Malformed.enforced());
    }

    #[test]
    fn no_key_accepts_anything() {
        assert_eq!(verify(&UpdateKey::None, b"zip", None), Ok(()));
        assert_eq!(verify(&UpdateKey::None, b"zip", Some("junk")), Ok(()));
    }

    #[test]
    fn a_malformed_key_refuses_everything() {
        assert_eq!(
            verify(&UpdateKey::Malformed, b"zip", Some("AAAA")),
            Err(MALFORMED_KEY.to_string())
        );
    }
}
