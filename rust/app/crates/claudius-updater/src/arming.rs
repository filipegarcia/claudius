//! Whether the updater arms (`registerUpdaterHandlers`' `canUpdate`,
//! updater.ts L619-627), and what the real one runs as: its release counter
//! and its directories. Pure: the process's executable path, environment
//! and home come in as parameters.

use claudius_core::node_path;
use claudius_self_update::{app_bundle_from_exec_path, marker_dir, node_platform, updater_arming};

/// The switch the packaged desktop app sets (electron/main.ts L768,
/// rust-server.ts L227) and `rust/scripts/clean-env.sh` exports: exactly
/// `"1"` turns the updater off (as `lib/server/updater/scheduler.ts` L35
/// reads it).
pub const DISABLED_ENV: &str = "CLAUDIUS_UPDATER_DISABLED";

/// The staging directory's name in the marker directory.
pub const STAGING_DIR: &str = "update-staging";

/// Electron's `app.isPackaged` for the native app: the executable is a
/// bundle's own, `<…>.app/Contents/MacOS/<name>`, where the bundle root is
/// the one [`app_bundle_from_exec_path`] finds (the first `.app/`). A build
/// under a directory that merely ends in `.app` (`~/src/my.app/target/…`)
/// is not packaged, so it never arms, and the swap can never take that
/// directory for the bundle.
pub fn is_packaged(exec_path: &str) -> bool {
    let Some(bundle) = app_bundle_from_exec_path(exec_path) else {
        return false;
    };
    exec_path[bundle.len()..]
        .strip_prefix("/Contents/MacOS/")
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

/// Whether the updater arms: `updaterArming({isPackaged, hasConfig}).arm`
/// (L163-169; the native app carries no `app-update.yml`, so it always
/// takes the fallback feed, U19c's fixed GitHub one) for the executable at
/// `exec_path`, unless [`DISABLED_ENV`] is `"1"`, on this OS
/// ([`arming_on`]). Unarmed, a check settles to `idle` without touching the
/// feed (L630-638), and download and apply do nothing.
pub fn arming(exec_path: &str, disabled: Option<&str>) -> bool {
    arming_on(node_platform(), exec_path, disabled)
}

/// [`arming`] on `platform` (Node's name): macOS (`darwin`) only. The
/// native app has no Linux or Windows updater (U19a(6): no Squirrel, no
/// AppImage / deb / rpm / NSIS branch), so off macOS it never arms, even
/// from a path shaped like a bundle's.
pub fn arming_on(platform: &str, exec_path: &str, disabled: Option<&str>) -> bool {
    platform == "darwin"
        && updater_arming(is_packaged(exec_path), false).arm
        && disabled != Some("1")
}

/// `releaseCounterFromServerFiles`' reading of `NEXT_PUBLIC_CLAUDIUS_RELEASE`
/// (release-counter.ts L41-50): the counter when the trimmed value is all
/// ASCII digits, as a JS number; `None` when it is unset or anything else.
/// The native build bakes it in at compile time ([`BAKED_RELEASE`]), as the
/// TS reads it from the bundled Next config.
pub fn release_counter(raw: Option<&str>) -> Option<f64> {
    let trimmed = raw?.trim_matches(is_js_whitespace);
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<f64>().ok()
}

/// What `String.prototype.trim` strips: Unicode `White_Space` without
/// U+0085, plus U+FEFF.
fn is_js_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// The counter this build was released with (`runningRelease()`, L102-113):
/// `NEXT_PUBLIC_CLAUDIUS_RELEASE` as the compiler saw it, `None` for dev and
/// local builds. Not `claudius_version()`'s counter, which falls back to the
/// git tags (`0` for an installed app: every `.N>0` re-release of the same
/// semver would be offered, U19c).
pub const BAKED_RELEASE: Option<&str> = option_env!("NEXT_PUBLIC_CLAUDIUS_RELEASE");

/// [`release_counter`] of [`BAKED_RELEASE`].
pub fn baked_release() -> Option<f64> {
    release_counter(BAKED_RELEASE)
}

/// The real updater's directories under `home`: the markers (U19e's
/// `~/.claude/.claudius/native-app`) and its own staging directory inside
/// it, `…/native-app/update-staging`. The stage and the launch check clear
/// `claudius-update-*` and `*.part` there, so it holds nothing else.
pub fn directories(home: &str) -> (String, String) {
    let markers = marker_dir(home);
    let staging = node_path::join(&[&markers, STAGING_DIR]);
    (markers, staging)
}
