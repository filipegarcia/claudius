//! `electron/ipc/self-replace-mac.ts`: the pure helpers of the macOS custom
//! self-replace (download the new build's zip from GitHub Releases, extract
//! it, strip quarantine, and swap the `.app` in place from a detached script
//! that runs after the app quits).

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};

use crate::node_arch;

/// `ReleaseFile` (self-replace-mac.ts L14): one entry of the manifest's
/// `files`, `url` being the bare asset filename.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReleaseFile {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha512: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// The native app's own field (U19g): base64 of the Ed25519 signature
    /// over the zip's bytes; checked only by a build with a key compiled in
    /// ([`crate::signature`]). electron-updater's files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// `pickMacZip` (L16-28): the `.zip` asset for `arch`, matched by its
/// `-<arch>.` or `_<arch>.` token. `None` without one, which makes the
/// update a manual download: the TS takes the first zip then, an app that
/// can't start on this Mac (GF403). `claudius-bundle` always writes the token.
///
/// `arch` is `process.arch`'s name; a Rust target arch (`aarch64`, `x86_64`)
/// is mapped to it first ([`node_arch`]).
pub fn pick_mac_zip<'a>(files: &'a [ReleaseFile], arch: &str) -> Option<&'a ReleaseFile> {
    let arch = node_arch(arch);
    let dash = format!("-{arch}.");
    let under = format!("_{arch}.");
    files
        .iter()
        .filter(|f| f.url.ends_with(".zip"))
        .find(|f| f.url.contains(&dash) || f.url.contains(&under))
}

/// `sameReleaseTag`: whether two tags name one release, a leading `v` or not.
pub fn same_release_tag(a: &str, b: &str) -> bool {
    let strip = |s: &str| {
        let s = crate::js_trim(s);
        s.strip_prefix('v').unwrap_or(s).to_owned()
    };
    strip(a) == strip(b)
}

/// `isMissingAssetError`: a download that failed because the asset isn't at
/// that tag ([`crate::Stager::stage`]'s reason), worth a new check.
pub fn is_missing_asset_error(reason: &str) -> bool {
    matches!(reason, "download HTTP 403" | "download HTTP 404")
}

/// `releaseAssetUrl` (L30-53): the GitHub Releases download URL for an asset.
/// `version_or_tag` must be the real release tag when the caller has it (the
/// four-part `v0.3.268.4`); a bare version gets a `v` prefix. The tag and the
/// filename go through `encodeURIComponent`; `owner` and `repo` don't.
///
/// `None` where the TS throws a `URIError` (a lone surrogate, in
/// `claudius_core::js_string`'s stand-in encoding).
pub fn release_asset_url(
    owner: &str,
    repo: &str,
    version_or_tag: &str,
    filename: &str,
) -> Option<String> {
    let tag = if version_or_tag.starts_with('v') {
        version_or_tag.to_string()
    } else {
        format!("v{version_or_tag}")
    };
    let tag = claudius_core::js_string::encode_uri_component(&tag)?;
    let file = claudius_core::js_string::encode_uri_component(filename)?;
    Some(format!(
        "https://github.com/{owner}/{repo}/releases/download/{tag}/{file}"
    ))
}

/// `appBundleFromExecPath` (L55-65): the `.app` bundle root of an executable
/// path (`/Applications/Claudius.app/Contents/MacOS/Claudius` gives
/// `/Applications/Claudius.app`), up to the first `.app/`; `None` outside a
/// bundle.
pub fn app_bundle_from_exec_path(exec_path: &str) -> Option<&str> {
    let idx = exec_path.find(".app/")?;
    Some(&exec_path[..idx + 4])
}

/// `sha512Base64` (L67-70): the base64 (padded) SHA-512 of the bytes, the
/// digest form electron-updater records in the manifest.
pub fn sha512_base64(buf: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(Sha512::digest(buf))
}

/// `shq` (L72-75): single-quote a string for a `/bin/bash` script.
fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Where the swap script whose log is `log_path` leaves why it failed.
pub fn swap_failure_path(log_path: &str) -> String {
    format!("{log_path}.failed")
}

/// The relaunch command the swap script runs. Tests inject a harmless one
/// ([`SwapScript::open_bin`]) so running the script never opens an app.
pub const OPEN_BIN: &str = "/usr/bin/open";

/// `buildSwapScript`'s `opts` (L88-93), plus the injectable `open` path.
#[derive(Clone, Copy, Debug)]
pub struct SwapScript<'a> {
    /// The old app's pid, waited for before the swap.
    pub pid: u32,
    /// The staged new bundle.
    pub new_app: &'a str,
    /// The installed bundle the new one replaces.
    pub target_app: &'a str,
    /// Where the script appends its output.
    pub log_path: &'a str,
    /// The relaunch command, [`OPEN_BIN`] by default. Written as it is when
    /// it is a plain path (`[A-Za-z0-9/._-]`), so the default script is the
    /// TS's byte for byte; anything else is single-quoted.
    pub open_bin: &'a str,
}

impl<'a> SwapScript<'a> {
    /// The script's inputs, relaunching with [`OPEN_BIN`].
    pub fn new(pid: u32, new_app: &'a str, target_app: &'a str, log_path: &'a str) -> Self {
        Self {
            pid,
            new_app,
            target_app,
            log_path,
            open_bin: OPEN_BIN,
        }
    }

    /// The same inputs, relaunching with `open_bin` instead (tests).
    pub fn with_open_bin(self, open_bin: &'a str) -> Self {
        Self { open_bin, ..self }
    }

    /// `buildSwapScript` (L77-114): the detached helper that performs the
    /// swap after the app quits. It waits (at most 20 s) for the old pid,
    /// stages the new bundle next to the target, strips quarantine, swaps it
    /// in and reopens the app, appending all output to `log_path`.
    ///
    /// Unlike the TS, a copy that fails is removed, and its reason is kept in
    /// [`swap_failure_path`] for the next launch (GF402).
    pub fn build(&self) -> String {
        let open = if !self.open_bin.is_empty()
            && self
                .open_bin
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        {
            self.open_bin.to_string()
        } else {
            shq(self.open_bin)
        };
        [
            "#!/bin/bash".to_string(),
            format!("exec >>{} 2>&1", shq(self.log_path)),
            "echo \"[swap] $(date) starting\"".to_string(),
            format!("PID={}", self.pid),
            format!("NEW={}", shq(self.new_app)),
            format!("TARGET={}", shq(self.target_app)),
            "STAGE=\"$TARGET.new\"".to_string(),
            "# Wait (\u{2264}20s) for the old app to exit so the bundle isn't busy.".to_string(),
            "for i in $(seq 1 100); do kill -0 \"$PID\" 2>/dev/null || break; sleep 0.2; done"
                .to_string(),
            "sleep 0.3".to_string(),
            "rm -rf \"$STAGE\"".to_string(),
            format!(
                "WHY=$(/usr/bin/ditto \"$NEW\" \"$STAGE\" 2>&1) || {{ echo \"[swap] ditto failed\"; echo \"$WHY\"; echo \"$WHY\" | tail -n 1 >{}; rm -rf \"$STAGE\"; {open} \"$TARGET\"; exit 1; }}",
                shq(&swap_failure_path(self.log_path))
            ),
            "/usr/bin/xattr -cr \"$STAGE\" 2>/dev/null || true".to_string(),
            "rm -rf \"$TARGET\"".to_string(),
            "mv \"$STAGE\" \"$TARGET\" || { echo \"[swap] mv failed\"; exit 1; }".to_string(),
            "/usr/bin/xattr -cr \"$TARGET\" 2>/dev/null || true".to_string(),
            "echo \"[swap] swapped; relaunching\"".to_string(),
            format!("{open} \"$TARGET\""),
        ]
        .join("\n")
    }
}
