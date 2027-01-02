//! The update feed client (U19c): the check electron-updater's
//! `GitHubProvider` runs for `electron/ipc/updater.ts` (`checkForUpdates`,
//! then its `update-available` / `update-not-available` / `error` handlers),
//! answered as an [`UpdaterStatus`] plus, when there is something to install,
//! the [`UpdateTarget`] the download step (U19d) needs.
//!
//! The steps (electron-updater 6.x `GitHubProvider.getLatestVersion` and
//! `AppUpdater.isUpdateAvailable`):
//!
//! 1. `GET {base}/filipegarcia/claudius/releases/latest` with `Accept:
//!    application/json` (GitHub's web endpoint, not the rate-limited API),
//!    whose `tag_name` is the newest release's tag (`v0.3.330.1`);
//! 2. `GET {base}/filipegarcia/claudius/releases/download/{tag}/{manifest}`,
//!    the manifest parsed as YAML (`claudius_core::yaml`, the npm `yaml`
//!    package's parse);
//! 3. an update when the manifest's `version` is semver-greater than the
//!    running version (build metadata ignored, as `semver.gt`); otherwise the
//!    same-version re-release check against the running build's counter
//!    ([`detect_same_version_rerelease`], updater.ts L839-854), else
//!    `up-to-date`;
//! 4. a failure is classified as `classifyCheckFailure` does: a dropped
//!    connection, a 5xx or a 429 is `offline`, a missing manifest
//!    `feed-unavailable`, no local feed `idle`, the rest
//!    [`classify_updater_error`].
//!
//! **The manifest** (decided by U19a): `latest-native-mac.yml`, a sibling
//! of Electron's `latest-mac.yml` in the same GitHub release, listing the
//! `Claudius-Native-<ver>-mac-<arch>.zip` assets (`claudius-bundle`'s
//! archive names). Electron's manifest stays Electron's. The name is still a
//! parameter of the client ([`FeedClient::with_manifest`]), for tests;
//! [`DEFAULT_MANIFEST`] by default.
//!
//! **Where the feed lives.** The owner and repo are fixed
//! ([`RELEASE_OWNER`] / [`RELEASE_REPO`], updater.ts L66-67; never Cargo's
//! `repository`). The host is `https://github.com`, except that a process
//! started with `CLAUDIUS_DEV` on (any non-empty value but `0` / `false`, as
//! `claudius_server::dev`) may point it elsewhere with
//! [`FEED_BASE_ENV`] (a local fixture feed). Both are read once, from the
//! process environment, when the client is built
//! ([`FeedClient::from_process_env`]); nothing a web page, a workspace file
//! or a setting can reach changes it afterwards. Tests build the client
//! through the same gate ([`FeedClient::from_env`] with their own lookup).
//!
//! **What is not mirrored**, deliberately:
//!
//! - `releases.atom`. electron-updater fetches it first, but only for the
//!   release name and notes (the UI reads its changelog from
//!   `/api/updater/changelog` instead) and, with prereleases on, for the
//!   channel walk. Its only effect on the status is in failure modes: a
//!   transport failure fails the atom request first, so the TS reports the
//!   bare network error (`net::ERR_CONNECTION_REFUSED`), which is what this
//!   client reports for a transport failure on either request; and a repo
//!   with no release at all is `error` ("No published versions on GitHub")
//!   there, where the 404 from `/releases/latest` makes it `feed-unavailable`
//!   here (the TS's own outcome when the atom lists only prereleases). One
//!   request fewer, and an atom outage no longer fails the check.
//! - Prerelease channels (`allowPrerelease`, on only for a running version
//!   with a prerelease part; package.json's never has one), `allowDowngrade`,
//!   `minimumSystemVersion` and `stagingPercentage` (our manifests carry
//!   neither), and the `x-user-staging-id` header.
//! - Off macOS, an update (or re-release) is `manual-download`, as the TS's
//!   Linux deb/rpm branch: the native app self-replaces on macOS only.
//!
//! **Error messages.** A transport failure is named as Electron's `net`
//! (Chromium) names it, so U19b's classifiers sort it as the TS does:
//! `net::ERR_CONNECTION_REFUSED`, `net::ERR_NAME_NOT_RESOLVED`, ...; a
//! timeout (60 s without progress, builder-util-runtime's socket timeout) is
//! `Request timed out`. The rest keep electron-updater's wording up to where
//! it appends a JS stack trace, response headers or the raw body, which are
//! left out. The words the classifiers look for (`HttpError: 404`, `Cannot
//! find ... in the latest release`, the manifest's file name in its URL) are
//! where the TS has them, so a manifest named `latest-mac.yml` makes an
//! unreadable manifest `feed-unavailable`, as in the TS, and one named
//! `latest-native-mac.yml` doesn't.

use std::io;
use std::sync::OnceLock;
use std::time::Duration;

use claudius_core::js_string::encode_uri_component;
use serde_json::{Map, Value};

use crate::mac::{ReleaseFile, pick_mac_zip, release_asset_url};
use crate::release::{
    RereleaseCheck, build_label, detect_same_version_rerelease, parse_release_tag, release_label,
};
use crate::status::UpdaterStatus;
use crate::updater::{
    InstalledRelease, RELEASE_OWNER, RELEASE_REPO, RELEASES_URL, classify_updater_error,
    is_benign_no_feed_error, is_missing_release_manifest, is_transient_network_error,
};
use crate::{js_number, js_trim};

/// The manifest the native app reads: a sibling of Electron's
/// `latest-mac.yml` in the same release (U19a's decision; the release job
/// attaches it, and `claudius-bundle` writes it as
/// `DEFAULT_MANIFEST_FILENAME`).
pub const DEFAULT_MANIFEST: &str = "latest-native-mac.yml";

/// The feed host in every build that isn't a dev or test one.
pub const GITHUB_BASE: &str = "https://github.com";

/// The dev switch (`claudius_server::dev::ENV_OVERRIDE`).
pub const DEV_ENV: &str = "CLAUDIUS_DEV";

/// With [`DEV_ENV`] on: the feed host to use instead of [`GITHUB_BASE`]
/// (`http(s)://host[:port]`, e.g. a local fixture feed). Ignored otherwise.
pub const FEED_BASE_ENV: &str = "CLAUDIUS_DEV_UPDATE_FEED_BASE";

/// How long a request may go without progress (connecting, or between two
/// reads) before it fails as `Request timed out`: builder-util-runtime's
/// socket timeout.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The `User-Agent` the requests carry (electron-updater sends
/// `electron-builder`).
pub const USER_AGENT: &str = "claudius-native-updater";

/// electron-updater's `HttpExecutor.maxRedirects`, reqwest's default too.
const MAX_REDIRECTS: usize = 10;

/// What the check compares the feed against: the running build, and the
/// machine's record of the last re-release it installed.
#[derive(Clone, Copy, Debug)]
pub struct Running<'a> {
    /// `app.getVersion()`: package.json's version
    /// (`claudius_core::community::package_version`).
    pub version: &'a str,
    /// `runningRelease()`: the build's baked release counter (the `.N` of
    /// its `vX.Y.Z.N` tag), `None` for dev and local builds.
    pub release: Option<f64>,
    /// `readInstalledRelease()` (U19e's record).
    pub installed: Option<&'a InstalledRelease>,
    /// `process.platform`'s name ([`crate::node_platform`]).
    pub platform: &'a str,
    /// `process.arch`'s name ([`crate::current_arch`]); Rust's arch names
    /// work too.
    pub arch: &'a str,
}

/// What an `available` status offers: updater.ts's `pendingMacUpdate`
/// (`MacUpdateTarget & { files }`, L81-94), plus the zip the download
/// takes (`pickMacZip`, L920).
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateTarget {
    /// What the UI shows: `0.3.330.1`.
    pub label: String,
    /// The release tag, verbatim from the feed (`v0.3.330.1`).
    pub tag: String,
    /// The manifest's version, the semver the new build runs.
    pub target_version: String,
    /// The tag's release counter when the tag's semver is the manifest's.
    pub target_release: Option<f64>,
    /// The manifest's `files` (each entry with a string `url`).
    pub files: Vec<ReleaseFile>,
    /// `pickMacZip(files, arch)`; `None` (no zip for this Mac) makes the download
    /// step `manual-download`, as L920-924.
    pub zip: Option<ReleaseFile>,
}

/// A check's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckResult {
    /// What updater.ts broadcasts when the check settles. `checking`, which
    /// it broadcasts first, is the caller's to show while the check runs.
    pub status: UpdaterStatus,
    /// `Some` exactly when `status` is `available`.
    pub update: Option<UpdateTarget>,
}

impl CheckResult {
    fn status(status: UpdaterStatus) -> CheckResult {
        CheckResult {
            status,
            update: None,
        }
    }
}

/// Whether the regular releases carry the native app. They don't until T02:
/// then set this to `true`, and a release without [`DEFAULT_MANIFEST`] is a
/// release-pipeline failure again, as in the TS.
pub const RELEASES_CARRY_NATIVE: bool = false;

/// A check that failed only because the regular releases don't carry the
/// native app yet: `message` is this client's 404 for [`DEFAULT_MANIFEST`].
/// Nothing is wrong, so it gets no banner. Native only (N20).
pub fn is_before_native_releases(message: &str) -> bool {
    !RELEASES_CARRY_NATIVE
        && message.starts_with(&format!(
            "Cannot find {DEFAULT_MANIFEST} in the latest release artifacts"
        ))
        && message.contains("HttpError: 404")
}

/// `classifyCheckFailure`: a check's failure message as a status. A
/// transient failure is `offline` first (a 5xx on the manifest names the
/// manifest), a missing release manifest `feed-unavailable` (a remote 404 is
/// never benign), an absent local feed config `idle`, and the rest
/// [`classify_updater_error`] on `platform`.
pub fn classify_check_error(message: &str, platform: &str) -> UpdaterStatus {
    if is_transient_network_error(message) {
        return UpdaterStatus::Offline {
            message: message.to_string(),
        };
    }
    if is_missing_release_manifest(message) {
        return UpdaterStatus::FeedUnavailable {
            message: message.to_string(),
        };
    }
    if is_benign_no_feed_error(message) {
        return UpdaterStatus::Idle;
    }
    classify_updater_error(message, platform)
}

/// The feed host for a `CLAUDIUS_DEV` value and a [`FEED_BASE_ENV`] value:
/// [`GITHUB_BASE`] unless the dev switch is on and the override is an
/// `http(s)://host[:port]` URL (a trailing `/` dropped; a path, query,
/// fragment or credentials make it ignored).
pub fn feed_base(claudius_dev: Option<&str>, base_override: Option<&str>) -> String {
    let dev_on = !matches!(claudius_dev.map(str::trim), None | Some("" | "0" | "false"));
    if !dev_on {
        return GITHUB_BASE.to_string();
    }
    let Some(raw) = base_override.map(str::trim) else {
        return GITHUB_BASE.to_string();
    };
    let Ok(url) = reqwest::Url::parse(raw) else {
        return GITHUB_BASE.to_string();
    };
    // (An http(s) URL always has a host.)
    let plain = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    if !plain {
        return GITHUB_BASE.to_string();
    }
    url.as_str().trim_end_matches('/').to_string()
}

/// Whether `base`'s host is this machine (no proxy then: one wouldn't reach
/// the client's own loopback).
fn is_loopback(base: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    // (The URL parser lower-cases a domain.)
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The feed client. Cheap to build; the HTTP client inside is made on the
/// first check.
pub struct FeedClient {
    base: String,
    manifest: String,
    timeout: Duration,
    http: OnceLock<Option<reqwest::Client>>,
}

impl FeedClient {
    /// The app's client: the feed at [`GITHUB_BASE`], or at
    /// [`FEED_BASE_ENV`] when the process was started with [`DEV_ENV`] on.
    /// Reads both from the process environment, once, here.
    pub fn from_process_env() -> FeedClient {
        FeedClient::from_env(|name| std::env::var(name).ok())
    }

    /// [`FeedClient::from_process_env`] over `env` instead of the process
    /// environment (tests).
    pub fn from_env(env: impl Fn(&str) -> Option<String>) -> FeedClient {
        FeedClient {
            base: feed_base(env(DEV_ENV).as_deref(), env(FEED_BASE_ENV).as_deref()),
            manifest: DEFAULT_MANIFEST.to_string(),
            timeout: REQUEST_TIMEOUT,
            http: OnceLock::new(),
        }
    }

    /// The same feed, reading `manifest` (`latest-mac.yml`, say) instead of
    /// [`DEFAULT_MANIFEST`].
    pub fn with_manifest(self, manifest: impl Into<String>) -> FeedClient {
        FeedClient {
            manifest: manifest.into(),
            http: OnceLock::new(),
            ..self
        }
    }

    /// The same feed with another no-progress timeout (tests).
    pub fn with_timeout(self, timeout: Duration) -> FeedClient {
        FeedClient {
            timeout,
            http: OnceLock::new(),
            ..self
        }
    }

    /// The feed host, `https://github.com` outside dev and tests.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The manifest's file name.
    pub fn manifest(&self) -> &str {
        &self.manifest
    }

    /// Step 1's URL.
    pub fn latest_url(&self) -> String {
        format!(
            "{}/{RELEASE_OWNER}/{RELEASE_REPO}/releases/latest",
            self.base
        )
    }

    /// Step 2's URL for `tag`. The tag and the file name go through
    /// `encodeURIComponent` (electron-updater puts the tag in the path as it
    /// is; GitHub's tags never need escaping). `None` for a lone surrogate.
    pub fn manifest_url(&self, tag: &str) -> Option<String> {
        Some(format!(
            "{}/{RELEASE_OWNER}/{RELEASE_REPO}/releases/download/{}/{}",
            self.base,
            encode_uri_component(tag)?,
            encode_uri_component(&self.manifest)?
        ))
    }

    /// An asset's download URL on this feed: [`release_asset_url`] (the
    /// TS's `releaseAssetUrl`) on [`GITHUB_BASE`], the same path on a dev or
    /// test feed.
    pub fn asset_url(&self, tag: &str, filename: &str) -> Option<String> {
        let url = release_asset_url(RELEASE_OWNER, RELEASE_REPO, tag, filename)?;
        let path = url.strip_prefix(GITHUB_BASE)?;
        Some(format!("{}{path}", self.base))
    }

    /// The HTTP client, made on first use; the download (U19d) shares it.
    pub(crate) fn http(&self) -> Option<&reqwest::Client> {
        self.http
            .get_or_init(|| build_http(self.timeout, is_loopback(&self.base)))
            .as_ref()
    }

    /// Checks the feed: updater.ts's `updater:check` from
    /// `checkForUpdates()` on (the arming and the post-quit swap check
    /// before it are the caller's).
    pub async fn check(&self, running: &Running<'_>) -> CheckResult {
        match self.fetch(running).await {
            Ok(result) => result,
            Err(message) => CheckResult::status(classify_check_error(&message, running.platform)),
        }
    }

    /// The check up to the decision, `Err` being the message the TS's
    /// `checkForUpdates()` rejects with.
    async fn fetch(&self, running: &Running<'_>) -> Result<CheckResult, String> {
        // AppUpdater's constructor, before any request.
        let current = js_semver(running.version).ok_or_else(|| {
            format!(
                "App version is not a valid semver version: \"{}\"",
                running.version
            )
        })?;
        let http = self
            .http()
            .ok_or_else(|| "net::ERR_FAILED (no HTTP client)".to_string())?;

        // 1. The newest release's tag (`getLatestTagName`).
        let latest_url = self.latest_url();
        let unable = |reason: &str| {
            format!(
                "Unable to find latest version on GitHub ({latest_url}), please ensure a production release exists: {reason}"
            )
        };
        let res = http
            .get(&latest_url)
            .header("accept", "application/json")
            .header("cache-control", "no-cache")
            .send()
            .await
            .map_err(|e| transport_message(&e))?;
        let status = res.status();
        if status.as_u16() >= 400 {
            return Err(unable(&http_error(status)));
        }
        let body = read_body(res, status).await?;
        let tag = match body {
            None => None,
            Some(text) => {
                let json: Value = serde_json::from_str(&text)
                    .map_err(|e| unable(&format!("SyntaxError: {e}")))?;
                json.get("tag_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }
        };
        let tag = tag.ok_or_else(|| "No published versions on GitHub".to_string())?;

        // 2. The manifest (`fetchData`).
        let manifest_url = self
            .manifest_url(&tag)
            .ok_or_else(|| "URIError: URI malformed".to_string())?;
        let res = http
            .get(&manifest_url)
            .header("cache-control", "no-cache")
            .send()
            .await
            .map_err(|e| transport_message(&e))?;
        let status = res.status();
        if status.as_u16() == 404 {
            return Err(format!(
                "Cannot find {} in the latest release artifacts ({manifest_url}): {}",
                self.manifest,
                http_error(status)
            ));
        }
        if status.as_u16() >= 400 {
            // Rethrown as it is (`HttpError.message`, which names the URL),
            // with the prefix `errorMessage` adds.
            return Err(format!(
                "{}\nmethod: GET url: {}",
                http_error(status),
                res.url()
            ));
        }
        let cannot_parse = |reason: &str| {
            format!(
                "Cannot parse update info from {} in the latest release artifacts ({manifest_url}): {reason}",
                self.manifest
            )
        };
        let src = read_body(res, status)
            .await?
            .ok_or_else(|| cannot_parse("rawData: null"))?;
        let manifest = parse_manifest(&src).ok_or_else(|| cannot_parse("invalid YAML"))?;

        // 3. `isUpdateAvailable`.
        decide(&tag, &manifest, &current, running)
    }
}

/// reqwest on rustls (ring) with the OS trust store, HTTP/1.1, following at
/// most 10 redirects; proxies from the environment (`HTTPS_PROXY`, ...)
/// except for a loopback feed.
fn build_http(timeout: Duration, loopback: bool) -> Option<reqwest::Client> {
    // reqwest is built without a default crypto provider; another one
    // installed first is fine too.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .referer(false)
        .redirect(reqwest::redirect::Policy::limited(MAX_REDIRECTS))
        .connect_timeout(timeout)
        .read_timeout(timeout);
    let builder = if loopback {
        builder.no_proxy()
    } else {
        builder
    };
    builder.build().ok()
}

/// A 2xx / 3xx body as builder-util-runtime resolves it: `None` for a 204 or
/// an empty body.
async fn read_body(
    res: reqwest::Response,
    status: reqwest::StatusCode,
) -> Result<Option<String>, String> {
    if status.as_u16() == 204 {
        return Ok(None);
    }
    let text = res.text().await.map_err(|e| transport_message(&e))?;
    Ok(if text.is_empty() { None } else { Some(text) })
}

/// `HttpError`'s stack head: `HttpError: 404 Not Found`.
fn http_error(status: reqwest::StatusCode) -> String {
    format!(
        "HttpError: {} {}",
        status.as_u16(),
        status.canonical_reason().unwrap_or("")
    )
}

/// A transport failure as Electron's `net` (Chromium) reports it, so the
/// classifiers sort it as the TS does: a timeout is builder-util-runtime's
/// `Request timed out`, too many redirects its `Too many redirects (> 10)`,
/// a failed DNS lookup `net::ERR_NAME_NOT_RESOLVED`, and an OS socket error
/// its `net::ERR_*` (Chromium's `MapSystemError`).
pub fn transport_message(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "Request timed out".to_string();
    }
    if e.is_redirect() {
        return format!("Too many redirects (> {MAX_REDIRECTS})");
    }
    if e.is_dns() {
        return "net::ERR_NAME_NOT_RESOLVED".to_string();
    }
    let name = match first_io_error(e) {
        Some(io) => net_error_name(io, e.is_connect()),
        None if e.is_connect() => "ERR_CONNECTION_FAILED",
        None => "ERR_FAILED",
    };
    format!("net::{name}")
}

fn first_io_error(e: &reqwest::Error) -> Option<&io::Error> {
    let mut source = std::error::Error::source(e);
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<io::Error>() {
            return Some(io);
        }
        source = err.source();
    }
    None
}

/// Chromium's name for an OS socket error (net_errors_posix.cc), or a TLS
/// failure (the handshake's `rustls::Error` inside an `InvalidData`).
fn net_error_name(io: &io::Error, connect: bool) -> &'static str {
    use io::ErrorKind as K;
    match io.kind() {
        K::ConnectionRefused => "ERR_CONNECTION_REFUSED",
        K::ConnectionReset | K::BrokenPipe => "ERR_CONNECTION_RESET",
        K::ConnectionAborted => "ERR_CONNECTION_ABORTED",
        K::TimedOut => "ERR_TIMED_OUT",
        K::HostUnreachable | K::NetworkUnreachable => "ERR_ADDRESS_UNREACHABLE",
        K::NetworkDown => "ERR_INTERNET_DISCONNECTED",
        K::AddrNotAvailable => "ERR_ADDRESS_INVALID",
        K::PermissionDenied => "ERR_ACCESS_DENIED",
        K::NotConnected => "ERR_SOCKET_NOT_CONNECTED",
        K::UnexpectedEof => "ERR_CONNECTION_CLOSED",
        _ => match io.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
            Some(rustls::Error::InvalidCertificate(_)) => "ERR_CERT_INVALID",
            Some(_) => "ERR_SSL_PROTOCOL_ERROR",
            None if connect => "ERR_CONNECTION_FAILED",
            None => "ERR_FAILED",
        },
    }
}

/// The manifest's top-level mapping. `None` when the YAML doesn't parse (the
/// TS's `Cannot parse update info`); a document that parses to anything but
/// a mapping is an empty one (it has no `version`, which fails next, as in
/// the TS).
pub fn parse_manifest(src: &str) -> Option<Map<String, Value>> {
    match claudius_core::yaml::frontmatter(src).json {
        Some(Value::Object(map)) if !map.is_empty() => Some(map),
        // `{}`: an empty mapping, a non-mapping document, or a parse that
        // threw; only the last is an error.
        Some(Value::Object(map)) => {
            let threw = claudius_core::yaml::debug_report(src)["result"] == "throws";
            if threw { None } else { Some(map) }
        }
        _ => None,
    }
}

/// `semver.parse(v)` (node-semver 7, not loose), as electron-updater calls
/// it: at most 256 UTF-16 units, JS-trimmed, one optional lowercase `v`,
/// then a SemVer 2.0 version whose numbers stay below 2^53.
pub fn js_semver(v: &str) -> Option<semver::Version> {
    if v.encode_utf16().count() > 256 {
        return None;
    }
    let t = js_trim(v);
    let t = t.strip_prefix('v').unwrap_or(t);
    let ver = semver::Version::parse(t).ok()?;
    const MAX_SAFE: u64 = (1 << 53) - 1;
    if ver.major > MAX_SAFE || ver.minor > MAX_SAFE || ver.patch > MAX_SAFE {
        return None;
    }
    Some(ver)
}

/// `String(v)` for a JSON value (what the TS's template literal prints for
/// the manifest's `version`): `undefined` when absent.
fn js_string_of(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js_number(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| match i {
                Value::Null => String::new(),
                other => js_string_of(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

/// The manifest's `files` entries that have a string `url`; `sha512` and
/// `signature` (U19g) when strings, `size` when a whole non-negative number.
pub fn manifest_files(manifest: &Map<String, Value>) -> Vec<ReleaseFile> {
    let Some(Value::Array(items)) = manifest.get("files") else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let url = item.get("url")?.as_str()?.to_string();
            Some(ReleaseFile {
                url,
                sha512: item
                    .get("sha512")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                size: item.get("size").and_then(whole_number),
                signature: item
                    .get("signature")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

/// A JSON number that is a whole, non-negative JS number below 2^53 (the
/// YAML parse gives JS numbers, so `12` may come as `12.0`).
fn whole_number(v: &Value) -> Option<u64> {
    let n = v.as_f64()?;
    (n >= 0. && n.fract() == 0. && n < 9_007_199_254_740_992.).then_some(n as u64)
}

/// Steps 3 and on, from the feed's tag and parsed manifest: `Err` is the
/// TS's rejection message for a manifest `version` that isn't semver.
/// `current` is the running version, parsed.
pub fn decide(
    tag: &str,
    manifest: &Map<String, Value>,
    current: &semver::Version,
    running: &Running<'_>,
) -> Result<CheckResult, String> {
    let raw_version = manifest.get("version");
    let latest = match raw_version {
        Some(Value::String(s)) => js_semver(s).map(|v| (s.as_str(), v)),
        _ => None,
    };
    let Some((version, latest)) = latest else {
        return Err(format!(
            "This file could not be downloaded, or the latest version (from update server) does not have a valid semver version: \"{}\"",
            js_string_of(raw_version)
        ));
    };
    let files = manifest_files(manifest);
    let darwin = running.platform == "darwin";
    if latest.cmp_precedence(current).is_gt() {
        // `update-available` (L802-838).
        let label = release_label(version, Some(tag));
        if !darwin {
            return Ok(CheckResult::status(UpdaterStatus::ManualDownload {
                version: label,
                url: RELEASES_URL.to_string(),
            }));
        }
        let target_release = parse_release_tag(tag)
            .filter(|p| p.version == version)
            .and_then(|p| p.release);
        return Ok(offer(
            label,
            tag.to_string(),
            version.to_string(),
            target_release,
            files,
            running.arch,
        ));
    }
    // `update-not-available` (L839-854).
    let rerelease = detect_same_version_rerelease(&RereleaseCheck {
        current_version: running.version,
        current_release: running.release,
        latest_version: Some(version),
        latest_tag: Some(tag),
        installed: running
            .installed
            .map(|i| (i.tag.as_str(), i.version.as_str())),
    });
    match rerelease {
        // `offerRerelease` (L896-909).
        Some(r) if darwin => Ok(offer(
            r.label,
            r.tag,
            r.version,
            Some(r.release),
            files,
            running.arch,
        )),
        Some(r) => Ok(CheckResult::status(UpdaterStatus::ManualDownload {
            version: r.label,
            url: RELEASES_URL.to_string(),
        })),
        None => Ok(CheckResult::status(UpdaterStatus::UpToDate {
            version: build_label(running.version, running.release),
        })),
    }
}

fn offer(
    label: String,
    tag: String,
    target_version: String,
    target_release: Option<f64>,
    files: Vec<ReleaseFile>,
    arch: &str,
) -> CheckResult {
    let zip = pick_mac_zip(&files, arch).cloned();
    CheckResult {
        status: UpdaterStatus::Available {
            version: label.clone(),
        },
        update: Some(UpdateTarget {
            label,
            tag,
            target_version,
            target_release,
            files,
            zip,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_socket_errors_take_chromiums_names() {
        use io::ErrorKind as K;
        let name = |kind: K, connect: bool| net_error_name(&io::Error::from(kind), connect);
        for (kind, want) in [
            (K::ConnectionRefused, "ERR_CONNECTION_REFUSED"),
            (K::ConnectionReset, "ERR_CONNECTION_RESET"),
            (K::BrokenPipe, "ERR_CONNECTION_RESET"),
            (K::ConnectionAborted, "ERR_CONNECTION_ABORTED"),
            (K::TimedOut, "ERR_TIMED_OUT"),
            (K::HostUnreachable, "ERR_ADDRESS_UNREACHABLE"),
            (K::NetworkUnreachable, "ERR_ADDRESS_UNREACHABLE"),
            (K::NetworkDown, "ERR_INTERNET_DISCONNECTED"),
            (K::AddrNotAvailable, "ERR_ADDRESS_INVALID"),
            (K::PermissionDenied, "ERR_ACCESS_DENIED"),
            (K::NotConnected, "ERR_SOCKET_NOT_CONNECTED"),
            (K::UnexpectedEof, "ERR_CONNECTION_CLOSED"),
        ] {
            assert_eq!(name(kind, true), want, "{kind:?}");
            assert_eq!(name(kind, false), want, "{kind:?}");
        }
        assert_eq!(name(K::Other, true), "ERR_CONNECTION_FAILED");
        assert_eq!(name(K::Other, false), "ERR_FAILED");
        // A TLS handshake failure: rustls's error inside an InvalidData.
        let tls = |e: rustls::Error| net_error_name(&io::Error::new(K::InvalidData, e), true);
        assert_eq!(
            tls(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer
            )),
            "ERR_CERT_INVALID"
        );
        assert_eq!(tls(rustls::Error::DecryptError), "ERR_SSL_PROTOCOL_ERROR");
        assert_eq!(
            net_error_name(&io::Error::new(K::InvalidData, "not tls"), false),
            "ERR_FAILED"
        );
        // Which of them the TS calls transient (offline).
        for (name, offline) in [
            ("ERR_CONNECTION_REFUSED", true),
            ("ERR_CONNECTION_RESET", true),
            ("ERR_CONNECTION_ABORTED", true),
            ("ERR_CONNECTION_CLOSED", true),
            ("ERR_TIMED_OUT", true),
            ("ERR_ADDRESS_UNREACHABLE", true),
            ("ERR_INTERNET_DISCONNECTED", true),
            ("ERR_NAME_NOT_RESOLVED", true),
            ("ERR_ACCESS_DENIED", false),
            ("ERR_CONNECTION_FAILED", false),
            ("ERR_CERT_INVALID", false),
            ("ERR_SSL_PROTOCOL_ERROR", false),
            ("ERR_FAILED", false),
        ] {
            let msg = format!("net::{name}");
            assert_eq!(
                classify_check_error(&msg, "darwin").kind() == "offline",
                offline,
                "{msg}"
            );
        }
        assert_eq!(
            classify_check_error("Request timed out", "darwin").kind(),
            "offline"
        );
        assert_eq!(
            classify_check_error("Too many redirects (> 10)", "darwin").kind(),
            "error"
        );
    }

    #[test]
    fn loopback_feeds_skip_the_proxy() {
        for base in [
            "http://127.0.0.1:4000",
            "http://127.9.9.9",
            "http://localhost:1",
            "http://LOCALHOST",
            "http://[::1]:4000",
        ] {
            assert!(is_loopback(base), "{base}");
        }
        for base in [
            "https://github.com",
            "http://10.0.0.1",
            "http://localhost.example",
            "http://[::2]",
            "not a url",
        ] {
            assert!(!is_loopback(base), "{base}");
        }
    }
}
