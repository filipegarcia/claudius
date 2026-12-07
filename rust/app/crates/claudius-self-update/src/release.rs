//! `electron/ipc/release-counter.ts`: same-version re-releases and the
//! release counter.
//!
//! Release tags carry a fourth component (`v0.3.289.1`) minted per push to
//! main by auto-tag.yml, while the app's semver (package.json, and the
//! `version:` in the manifest) stays `0.3.289` across all of them. The
//! running build's counter is `NEXT_PUBLIC_CLAUDIUS_RELEASE`, baked in at
//! build time (`claudius_core::community::claudius_version`), so the TS's
//! `releaseCounterFromServerFiles` (reading it back out of Next's
//! `required-server-files.json`) has no native counterpart.

use crate::{js_number, js_trim};

/// `ParsedReleaseTag` (release-counter.ts L21-26).
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedReleaseTag {
    /// The semver part, e.g. `0.3.289`, verbatim from the tag.
    pub version: String,
    /// The fourth component as `Number(..)` reads it, or `None` for a plain
    /// `v0.3.289` tag.
    pub release: Option<f64>,
}

/// `parseReleaseTag` (L28-34): `v0.3.289.1` gives `{ version: "0.3.289",
/// release: 1 }`; anything that isn't `/^v?(\d+\.\d+\.\d+)(?:\.(\d+))?$/`
/// once JS-trimmed gives `None`. `\d` is ASCII here, as in a JS regex
/// without the `u` flag. The TS's `null` / `undefined` input is the caller's
/// `Option` (`tag.and_then(parse_release_tag)`).
pub fn parse_release_tag(tag: &str) -> Option<ParsedReleaseTag> {
    let t = js_trim(tag);
    let t = t.strip_prefix('v').unwrap_or(t);
    let mut parts = t.split('.');
    let (major, minor, patch) = (parts.next()?, parts.next()?, parts.next()?);
    let release = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(major) && digits(minor) && digits(patch)) {
        return None;
    }
    let release = match release {
        None => None,
        // `Number("007")` is 7; a run past f64's range is `Infinity`, which
        // is what Rust's float parse gives too.
        Some(r) if digits(r) => Some(r.parse::<f64>().ok()?),
        Some(_) => return None,
    };
    Some(ParsedReleaseTag {
        version: format!("{major}.{minor}.{patch}"),
        release,
    })
}

/// `buildLabel` (L52-55): `"0.3.289"` and 1 give `"0.3.289.1"`; the counter
/// is dropped when unknown.
pub fn build_label(version: &str, release: Option<f64>) -> String {
    match release {
        None => version.to_string(),
        Some(r) => format!("{version}.{}", js_number(r)),
    }
}

/// `releaseLabel` (L57-64): the label for a release the feed found, the
/// tag's full `x.y.z.n` when it agrees with the feed's semver, else the
/// semver alone.
pub fn release_label(version: &str, tag: Option<&str>) -> String {
    match tag.and_then(parse_release_tag) {
        Some(p) if p.version == version => build_label(&p.version, p.release),
        _ => version.to_string(),
    }
}

/// `Rerelease` (L66-73).
#[derive(Clone, Debug, PartialEq)]
pub struct Rerelease {
    pub tag: String,
    /// The semver, equal to the running app's.
    pub version: String,
    pub release: f64,
    /// `0.3.289.1`, what the UI shows.
    pub label: String,
}

/// `detectSameVersionRerelease`'s `deps` (L87-93).
#[derive(Clone, Copy, Debug, Default)]
pub struct RereleaseCheck<'a> {
    pub current_version: &'a str,
    pub current_release: Option<f64>,
    pub latest_version: Option<&'a str>,
    pub latest_tag: Option<&'a str>,
    /// The last re-release this machine verifiably swapped to, as
    /// `(tag, version)`.
    pub installed: Option<(&'a str, &'a str)>,
}

/// `detectSameVersionRerelease` (L75-106): a newer build of the SAME semver
/// to offer after the feed said "not available", or `None`.
///
/// Offered only when the latest tag's semver equals both the feed's and the
/// running app's, and its counter is strictly greater than the running
/// build's. An unknown running counter never offers anything, and neither
/// does the re-release this machine already installed (the loop guard).
pub fn detect_same_version_rerelease(deps: &RereleaseCheck<'_>) -> Option<Rerelease> {
    // L95: `currentRelease == null || !latestTag || latestVersion !== currentVersion`.
    let current_release = deps.current_release?;
    let latest_tag = deps.latest_tag.filter(|t| !t.is_empty())?;
    if deps.latest_version != Some(deps.current_version) {
        return None;
    }
    // L96-97.
    let parsed = parse_release_tag(latest_tag)?;
    let release = parsed.release?;
    if parsed.version != deps.current_version {
        return None;
    }
    // L98.
    if release <= current_release {
        return None;
    }
    // L99.
    if deps
        .installed
        .is_some_and(|(tag, version)| tag == latest_tag && version == deps.current_version)
    {
        return None;
    }
    Some(Rerelease {
        tag: latest_tag.to_string(),
        label: build_label(&parsed.version, Some(release)),
        version: parsed.version,
        release,
    })
}
