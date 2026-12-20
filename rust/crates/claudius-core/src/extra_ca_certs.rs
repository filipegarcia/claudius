//! CC 2.1.307's settings-only `NODE_EXTRA_CA_CERTS`: port of
//! `lib/server/extra-ca-certs.ts`.
//!
//! Node reads `NODE_EXTRA_CA_CERTS` from the real environment once, at
//! startup, into its default trust store. A value set only in the user
//! settings `env` block (`~/.claude/settings.json`, where Claude Code users
//! put it) never reaches that store, so the dictation socket
//! ([`crate::voice_ws`]) is handed the bundle itself:
//!
//! - the variable set (and not blank) in the real environment → `None`: the
//!   socket's default trust already has it (the process's roots,
//!   [`crate::extra_ca_env::process_roots`], read once at boot);
//! - else a non-blank string `env.NODE_EXTRA_CA_CERTS` in **user** settings
//!   (a project's settings must not add trust anchors for a socket that
//!   carries the user's OAuth token) → the file's certificates, one cleaned
//!   PEM each ([`split_pem_certificates`]), when it reads and holds one; the
//!   socket trusts them on top of the default roots (TS passes
//!   `[...rootCertificates, ...certs]` as `ca`; here the OS store stands in
//!   for `rootCertificates`);
//! - else, or on a settings file that doesn't load, a file that doesn't
//!   read (logged) or one without a certificate (logged) → `None`.
//!
//! CC 2.1.335 (1a5acea5, 3a1cb9bd): Node's `ca` trusts none of a bundle
//! handed over as one string when one certificate's body has a blank line,
//! so the bundle is split per certificate, blank lines and the whitespace
//! around each line dropped; `TRUSTED CERTIFICATE` and `X509 CERTIFICATE`
//! blocks are kept with their label ([`certificate_der`] reads them).
//!
//! The path is trimmed (JS `trim`), `~` and `~/…` expand to the home dir,
//! and a relative path resolves against the home dir, where the settings
//! file lives. Replayed against the TS by `tests/voice.rs` (server crate)
//! and `tests/extra_ca_blank_lines.rs`.

use claudius_agent::js;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

use crate::settings::{self, Scope};
use crate::{extra_ca_env, log, node_fs, node_path, paths};

/// `EXTRA_CA_ENV`.
pub const EXTRA_CA_ENV: &str = "NODE_EXTRA_CA_CERTS";

/// `CERT_LABELS`: the certificate PEM labels Node's TLS `ca` accepts (it
/// reads PEM as `X509_AUX`): plain, OpenSSL's trusted form (Fedora / RHEL
/// `ca-bundle.trust.crt`) and the legacy one.
const CERT_LABELS: [&str; 3] = ["CERTIFICATE", "TRUSTED CERTIFICATE", "X509 CERTIFICATE"];

/// `pemLabel(line, kind)`: the label of a `-----BEGIN <label>-----` /
/// `-----END <label>-----` line when it is one of [`CERT_LABELS`].
fn pem_label<'a>(line: &'a str, kind: &str) -> Option<&'a str> {
    let rest = line.strip_prefix("-----")?.strip_prefix(kind)?;
    let label = rest.strip_prefix(' ')?.strip_suffix("-----")?;
    CERT_LABELS.contains(&label).then_some(label)
}

/// `splitPemCertificates(pem)`: each certificate block of the bundle as a
/// clean PEM (`-----BEGIN <label>-----\n<body>\n-----END <label>-----\n`).
/// Lines split at `\r\n`, `\n` or `\r` and are JS-trimmed; blank ones are
/// dropped. Text outside blocks, other labels, an empty block, an END of
/// another label and an unterminated last block yield nothing; a BEGIN
/// inside a block restarts it. A line scan, so no input is quadratic.
pub fn split_pem_certificates(pem: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut body: Option<Vec<&str>> = None;
    let mut label = "";
    for raw in pem.split("\r\n").flat_map(|l| l.split(['\n', '\r'])) {
        let line = js::trim(raw);
        let begin = pem_label(line, "BEGIN");
        let Some(lines) = body.as_mut() else {
            if let Some(b) = begin {
                body = Some(Vec::new());
                label = b;
            }
            continue;
        };
        if pem_label(line, "END") == Some(label) {
            if !lines.is_empty() {
                out.push(format!(
                    "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
                    lines.join("\n")
                ));
            }
            body = None;
        } else if let Some(b) = begin {
            // A BEGIN without an END: restart at the new block.
            lines.clear();
            label = b;
        } else if !line.is_empty() {
            lines.push(line);
        }
    }
    out
}

/// The certificate Node's `ca` reads from one [`split_pem_certificates`]
/// block (`PEM_read_bio_X509_AUX`): the base64 body decoded; for a `TRUSTED
/// CERTIFICATE`, only the certificate's own DER object, since the trust
/// settings OpenSSL appends to it have no counterpart in rustls. `None` for
/// a body that isn't base64.
pub fn certificate_der(pem: &str) -> Option<CertificateDer<'static>> {
    let mut lines = pem.lines();
    let label = pem_label(lines.next()?, "BEGIN")?;
    let body: Vec<&str> = lines
        .take_while(|l| pem_label(l, "END").is_none())
        .collect();
    let plain = format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        body.join("\n")
    );
    let der = CertificateDer::from_pem_slice(plain.as_bytes()).ok()?;
    if label != "TRUSTED CERTIFICATE" {
        return Some(der);
    }
    match extra_ca_env::der_object(der.as_ref()) {
        Some(cert) => Some(CertificateDer::from(cert.to_vec())),
        None => Some(der),
    }
}

/// `expandCaPath(raw, home)`.
pub fn expand_ca_path(raw: &str, home: &str) -> String {
    let t = js::trim(raw);
    if t == "~" {
        return home.to_owned();
    }
    if let Some(rest) = t.strip_prefix("~/") {
        return node_path::resolve(&[home, rest]);
    }
    if node_path::is_absolute(t) {
        node_path::resolve(&[t])
    } else {
        node_path::resolve(&[home, t])
    }
}

/// The real environment's `NODE_EXTRA_CA_CERTS`, as `process.env` holds it.
pub fn env_value() -> Option<String> {
    env_os_value().map(|v| v.to_string_lossy().into_owned())
}

/// The same, as the bytes Node's C++ side opens
/// ([`crate::extra_ca_env`]).
pub fn env_os_value() -> Option<std::ffi::OsString> {
    std::env::var_os(EXTRA_CA_ENV)
}

/// `Boolean(process.env.NODE_EXTRA_CA_CERTS)`: set and not empty (a blank
/// value counts here, though [`resolve_extra_ca_certs`] skips it).
pub fn env_set() -> bool {
    env_value().is_some_and(|v| !v.is_empty())
}

/// `resolveExtraCaCerts()`: the user-settings bundle's certificates (one
/// cleaned PEM each) for the dictation socket to trust besides its default
/// roots, or `None`.
pub fn resolve_extra_ca_certs() -> Option<Vec<String>> {
    let home = paths::home_dir().to_string_lossy().into_owned();
    resolve_with(env_value().as_deref(), &home, &mut |w| {
        tracing::warn!(target: log::API, "{w}");
    })
}

/// [`resolve_extra_ca_certs`] for a given `process.env` value and home dir,
/// handing the warnings TS logs to `warn`. The user settings are read where
/// `readSettings("user", …)` reads them ([`paths::claude_home`]).
pub fn resolve_with(
    process_env: Option<&str>,
    home: &str,
    warn: &mut dyn FnMut(String),
) -> Option<Vec<String>> {
    if process_env.is_some_and(|v| !js::trim(v).is_empty()) {
        return None;
    }
    // `s.env && typeof s.env === "object" ? s.env : undefined`, then
    // `settingsEnv?.[EXTRA_CA_ENV]`; a settings file that throws (doesn't
    // parse, `null`) is default trust.
    let settings = settings::read_settings_value(Scope::User, home).ok()?;
    let raw = settings
        .as_object()?
        .get("env")?
        .as_object()?
        .get(EXTRA_CA_ENV)?;
    let raw = raw.as_str().filter(|r| !js::trim(r).is_empty())?;
    let path = expand_ca_path(raw, home);
    let pem = match node_fs::sys::read_file(std::path::Path::new(&path)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            warn(format!(
                "[extra-ca-certs] {EXTRA_CA_ENV} from user settings could not be read ({path}): {}",
                e.message
            ));
            return None;
        }
    };
    let certs = split_pem_certificates(&pem);
    if certs.is_empty() {
        warn(format!(
            "[extra-ca-certs] {path} has no PEM certificates — ignoring"
        ));
        return None;
    }
    Some(certs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_like_the_ts() {
        let h = "/home/u";
        assert_eq!(expand_ca_path("  ~  ", h), "/home/u");
        assert_eq!(expand_ca_path("~/certs/../ca.pem", h), "/home/u/ca.pem");
        assert_eq!(expand_ca_path("ca.pem", h), "/home/u/ca.pem");
        assert_eq!(expand_ca_path("/etc//ssl/./ca.pem", h), "/etc/ssl/ca.pem");
        assert_eq!(expand_ca_path("~user/ca.pem", h), "/home/u/~user/ca.pem");
    }

    #[test]
    fn a_set_env_wins() {
        let mut warned = Vec::new();
        assert_eq!(
            resolve_with(Some(" /x.pem "), "/nonexistent", &mut |w| warned.push(w)),
            None
        );
        assert!(warned.is_empty());
    }
}
