//! `electron/ipc/updater.ts`'s pure exports, with the inputs the TS reads
//! from Electron and `process` (`isPackaged`, `process.platform`,
//! `app.getVersion()`, `Date.now()`) taken as parameters.
//!
//! The classifiers mirror the TS's regexes as JS runs them: the `i` flag
//! folds ASCII letters only (no `u` flag), so the message is ASCII-lowercased
//! and matched case-sensitively against lowercase patterns; `\b` is the
//! ASCII word boundary and `.` is anything but `\n`, `\r`, U+2028, U+2029.
//! The patterns are fixed: nothing from a request is ever compiled.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::release::build_label;
use crate::status::UpdaterStatus;

/// Where macOS users go to download a release by hand (updater.ts L63).
pub const RELEASES_URL: &str = "https://github.com/filipegarcia/claudius/releases/latest";

/// The GitHub Releases feed's owner and repo (updater.ts L66-67), as
/// electron-builder.yml's `publish`. Never Cargo's `repository`.
pub const RELEASE_OWNER: &str = "filipegarcia";
pub const RELEASE_REPO: &str = "claudius";

/// A pending-update marker older than this is ignored (L541): 14 days in ms.
pub const STALE_MS: f64 = 14. * 24. * 60. * 60. * 1000.;

/// `updaterArming`'s result (L163-169).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arming {
    pub arm: bool,
    pub use_fallback_feed: bool,
}

/// `updaterArming` (L144-169): an unpackaged build never arms (the UI
/// settles to `idle`); any packaged one does, synthesizing the GitHub feed
/// when it carries no feed config of its own.
pub fn updater_arming(is_packaged: bool, has_config: bool) -> Arming {
    if !is_packaged {
        return Arming {
            arm: false,
            use_fallback_feed: false,
        };
    }
    Arming {
        arm: true,
        use_fallback_feed: !has_config,
    }
}

/// A JS regex flagged `i` (no `u`), over a message: ASCII case folding, and
/// the pattern is written lowercase.
fn js_i_test(re: &Regex, msg: &str) -> bool {
    re.is_match(&msg.to_ascii_lowercase())
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// `.` without the `s` flag.
const DOT: &str = r"[^\n\r\u{2028}\u{2029}]";

static NET_ERR: LazyLock<Regex> = LazyLock::new(|| {
    re(
        "net::err_(?:network_changed|internet_disconnected|name_not_resolved|name_resolution_failed|connection_(?:reset|refused|timed_out|closed|aborted)|timed_out|address_unreachable|proxy_connection_failed|network_io_suspended)",
    )
});
static SOCKET_ERR: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?-u:\b)(?:enotfound|econnreset|econnrefused|etimedout|eai_again|enetunreach|enetdown|ehostunreach)(?-u:\b)",
    )
});
static SOCKET_TEXT: LazyLock<Regex> =
    LazyLock::new(|| re("getaddrinfo|socket hang up|network timeout|request timed out"));
/// GitHub's edge having a bad moment: a 5xx or a 429.
static GITHUB_BUSY: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?-u:\b)httperror: (?:5[0-9][0-9]|429)(?-u:\b)|(?-u:\b)status (?:5[0-9][0-9]|429):")
});
static PERMISSION: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?-u:\b)eperm(?-u:\b)|(?-u:\b)eacces(?-u:\b)|operation not permitted|not permitted|denied by {DOT}* policy|app management"
    ))
});
static MISSING_MANIFEST: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"cannot find {DOT}* in the latest release|latest-(?:linux|mac|win)\.yml|httperror: 404"
    ))
});
static BENIGN_NO_FEED: LazyLock<Regex> = LazyLock::new(|| re(r"app-update\.yml|enoent"));

/// `isTransientNetworkError` (L1096-1117): a dropped connection (Chromium's
/// `net::ERR_*` family, Node's socket errors) or a 5xx / 429 from GitHub,
/// which say nothing about whether a release exists.
pub fn is_transient_network_error(msg: &str) -> bool {
    js_i_test(&NET_ERR, msg)
        || js_i_test(&SOCKET_ERR, msg)
        || js_i_test(&SOCKET_TEXT, msg)
        || js_i_test(&GITHUB_BUSY, msg)
}

/// `isMissingReleaseManifest` (L1076-1089): the newest release exists but
/// its update manifest (`latest-*.yml`) is missing: a release-pipeline
/// failure, `feed-unavailable`, never "up to date".
pub fn is_missing_release_manifest(msg: &str) -> bool {
    js_i_test(&MISSING_MANIFEST, msg)
}

/// `isBenignNoFeedError` (L1090-1095, L1119-1121): no local feed config at
/// all; settles to `idle`. Consulted after [`is_missing_release_manifest`].
pub fn is_benign_no_feed_error(msg: &str) -> bool {
    js_i_test(&BENIGN_NO_FEED, msg)
}

/// `classifyUpdaterError` (L275-318) on `platform` (`process.platform`'s
/// name, [`crate::node_platform`]): a transient network failure is
/// `offline`; on `darwin`, a permission denial (EPERM, EACCES, "not
/// permitted", a policy denial, App Management) is `blocked-app-management`;
/// anything else is `error`. `message` is kept raw.
pub fn classify_updater_error(message: &str, platform: &str) -> UpdaterStatus {
    let message_owned = || message.to_string();
    if is_transient_network_error(message) {
        return UpdaterStatus::Offline {
            message: message_owned(),
        };
    }
    if platform == "darwin" && js_i_test(&PERMISSION, message) {
        return UpdaterStatus::BlockedAppManagement {
            message: message_owned(),
        };
    }
    UpdaterStatus::Error {
        message: message_owned(),
    }
}

/// `PendingUpdate` (L383-420): "we downloaded version X and asked to install
/// it on quit", read back on the next launch. The JSON keys are the TS's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdate {
    /// The version expected to be running after the next launch.
    pub target_version: String,
    /// When the download finished (epoch ms).
    #[serde(serialize_with = "js_f64")]
    pub attempted_at: f64,
    /// The installed build's release counter, when known.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_opt_f64"
    )]
    pub target_release: Option<f64>,
    /// The installed release tag (`v0.3.289.1`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tag: Option<String>,
    /// The `.app` bundle's inode before the swap script ran.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_opt_f64"
    )]
    pub bundle_ino: Option<f64>,
}

/// A JS number as `JSON.stringify` writes it (`claudius_core::js_num`):
/// `1700000000000`, not `1700000000000.0`.
fn js_f64<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    claudius_core::js_num(*v).serialize(s)
}

fn js_opt_f64<S: serde::Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    v.map(claudius_core::js_num).serialize(s)
}

/// `InstalledRelease` (L546-551): the last same-version re-release this
/// machine verifiably installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRelease {
    pub tag: String,
    pub version: String,
}

/// `detectPostQuitSwapFailure`'s `deps` (L509-517), but `consume`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SwapCheck<'a> {
    /// `process.platform`'s name.
    pub platform: &'a str,
    pub current_version: &'a str,
    /// The running build's release counter, when known.
    pub current_release: Option<f64>,
    /// The running `.app` bundle's inode, when known.
    pub current_bundle_ino: Option<f64>,
    /// `Date.now()`.
    pub now: f64,
}

/// `detectPostQuitSwapFailure` (L488-544): `blocked-app-management` when the
/// previous launch downloaded an update that didn't take effect.
///
/// Off `darwin` it is `None` without calling `consume` (the marker stays).
/// Otherwise the marker is consumed, and the swap counts as done when the
/// version matches and, for a same-version re-release, the counter matches
/// too or the bundle's inode changed. A marker older than [`STALE_MS`] is
/// ignored.
pub fn detect_post_quit_swap_failure(
    deps: &SwapCheck<'_>,
    consume: impl FnOnce() -> Option<PendingUpdate>,
) -> Option<UpdaterStatus> {
    if deps.platform != "darwin" {
        return None;
    }
    let pending = consume()?;
    if pending.target_version == deps.current_version {
        // L525-528: same semver; for a re-release only the counter can tell.
        let release_differs = matches!(
            (pending.target_release, deps.current_release),
            (Some(t), Some(c)) if t != c
        );
        if !release_differs {
            return None;
        }
        // L531-533: the counter disagrees, but a replaced bundle means the
        // swap did happen.
        let bundle_replaced = matches!(
            (pending.bundle_ino, deps.current_bundle_ino),
            (Some(p), Some(c)) if p != c
        );
        if bundle_replaced {
            return None;
        }
    }
    if deps.now - pending.attempted_at > STALE_MS {
        return None;
    }
    let target = build_label(&pending.target_version, pending.target_release);
    let current = build_label(
        deps.current_version,
        pending.target_release.and(deps.current_release),
    );
    Some(UpdaterStatus::BlockedAppManagement {
        message: format!(
            "Attempted to install Claudius {target} but the running version is still {current}. The most common cause on macOS is App Management blocking the bundle replacement."
        ),
    })
}
