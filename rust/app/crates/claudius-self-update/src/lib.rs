//! The native app's self-updater (U19). This crate holds its pure halves
//! (U19b), ported from the Electron main process:
//!
//! - [`release`]: `electron/ipc/release-counter.ts`, the `vX.Y.Z.N` release
//!   tags, their labels and the same-version re-release check;
//! - [`mac`]: `electron/ipc/self-replace-mac.ts`, the zip pick, the asset
//!   URL, the bundle root, the sha512 digest and the swap script;
//! - [`updater`]: `electron/ipc/updater.ts`'s pure exports, the error
//!   classifiers, the post-quit swap check and the arming decision;
//! - [`status`]: `ClaudiusUpdaterStatus` (`lib/shared/electron.d.ts`);
//! - [`feed`] (U19c): the update check against the GitHub Releases feed,
//!   electron-updater's `GitHubProvider` as updater.ts drives it;
//! - [`stage`] (U19d): the download and staging step, updater.ts's
//!   `startMacSelfReplace` and `downloadFile`: the zip downloaded, verified
//!   and unpacked with `ditto` into a staging directory;
//! - [`apply`] (U19e): `applyCustomStaged`, the swap script written and
//!   started detached (the caller quits), and `openAppManagementSettings`;
//! - [`markers`] (U19e): the pending-update marker, the installed-release
//!   record and the first check after a launch that reads them, in the
//!   caller's marker directory (`~/.claude/.claudius/native-app`), and
//!   clearing earlier stages' bundles;
//! - [`signature`] (U19g): the zips' Ed25519 signatures, checked against a
//!   public key compiled in (`CLAUDIUS_UPDATE_PUBKEY`) when there is one.
//!
//! Each takes its inputs as parameters (the TS reads `process.platform`,
//! `process.arch` or Electron's `app`); [`node_platform`] and [`node_arch`]
//! name the running OS and CPU as Node does. The feed client and the
//! download are the only network here. Files are written only inside the
//! caller's staging and marker directories; processes are `ditto` and
//! `xattr` (the stage), the detached swap script and `open` (both with the
//! `open` command as a parameter), all by argv. Nothing here quits the app.
//!
//! JS numbers stay `f64` where the TS does arithmetic or comparisons on them
//! (release counters, epoch milliseconds, inodes), so a counter past 2^53 or
//! `Infinity` behaves as it does in the TS; [`js_number`] prints them as
//! `String(n)` does.

pub mod apply;
pub mod feed;
pub mod mac;
pub mod markers;
pub mod release;
pub mod signature;
pub mod stage;
mod staging_lock;
pub mod status;
pub mod updater;

pub use apply::{
    APP_MANAGEMENT_URL, Applied, ApplyFailure, ApplyOptions, BASH_BIN, PRIVACY_SECURITY_URL,
    QUIT_DELAY, SWAP_SCRIPT_FILE, apply, open_app_management_settings,
};
pub use feed::{
    CheckResult, DEFAULT_MANIFEST, DEV_ENV, FEED_BASE_ENV, FeedClient, GITHUB_BASE,
    RELEASES_CARRY_NATIVE, REQUEST_TIMEOUT, Running, USER_AGENT, UpdateTarget,
    classify_check_error, feed_base, is_before_native_releases,
};
pub use mac::{
    OPEN_BIN, ReleaseFile, SwapScript, app_bundle_from_exec_path, is_missing_asset_error,
    pick_mac_zip, release_asset_url, same_release_tag, sha512_base64,
};
pub use markers::{
    INSTALLED_RELEASE_FILE, LaunchCheck, LaunchReport, PENDING_UPDATE_FILE, PendingTarget,
    SELF_REPLACE_LOG, check_after_launch, clear_staged_bundles, consume_pending_update, marker_dir,
    persist_pending_update, read_installed_release, write_installed_release,
};
pub use release::{
    ParsedReleaseTag, Rerelease, RereleaseCheck, build_label, detect_same_version_rerelease,
    parse_release_tag, release_label,
};
pub use signature::{BAKED_PUBKEY, PUBKEY_ENV, UpdateKey};
pub use stage::{
    DITTO_BIN, DITTO_TIMEOUT, StageFailure, StageOptions, Staged, Stager, XATTR_BIN, XATTR_TIMEOUT,
    is_translocated, on_mounted_volume, volume_is_read_only,
};
pub use status::UpdaterStatus;
pub use updater::{
    Arming, InstalledRelease, PendingUpdate, RELEASE_OWNER, RELEASE_REPO, RELEASES_URL, STALE_MS,
    SwapCheck, classify_updater_error, detect_post_quit_swap_failure, is_benign_no_feed_error,
    is_missing_release_manifest, is_transient_network_error, updater_arming,
};

/// `process.platform` for the running OS: Rust's `macos` / `windows` are
/// Node's `darwin` / `win32`; the rest share their names.
pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// `process.arch` for a Rust target arch (`std::env::consts::ARCH`):
/// `aarch64` is `arm64`, `x86_64` is `x64`, `x86` is `ia32`, and so on. A
/// name that is already Node's (or unknown to both) comes back unchanged, so
/// mapping twice is harmless.
pub fn node_arch(arch: &str) -> &str {
    match arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "ia32",
        "powerpc" => "ppc",
        "powerpc64" => "ppc64",
        "loongarch64" => "loong64",
        other => other,
    }
}

/// `process.arch` of this build.
pub fn current_arch() -> &'static str {
    node_arch(std::env::consts::ARCH)
}

/// `String(n)` for a JS number: integers below 1e21 in full, larger ones
/// with an exponent (`1e+21`), `Infinity`, `NaN`.
pub fn js_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0. { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0. {
        return "0".into();
    }
    if n.abs() >= 1e21 || n.abs() < 1e-6 {
        let s = format!("{n:e}");
        return match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => s,
        };
    }
    format!("{n}")
}

/// JS whitespace (what `String.prototype.trim` strips): Unicode
/// `White_Space` minus U+0085, plus U+FEFF.
pub(crate) fn is_js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}
