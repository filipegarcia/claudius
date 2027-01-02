//! The download and staging step (U19d): updater.ts's `startMacSelfReplace`
//! (L911-973) and `downloadFile` (L975-1012). Once the user agrees to an
//! [`UpdateTarget`] the check offered, [`Stager::stage`] downloads its zip,
//! checks it, unpacks it with `ditto` and leaves the new `.app` in a staging
//! directory for the apply step (U19e), reporting the statuses the TS
//! broadcasts on the way:
//!
//! 1. `downloading {percent: 0}` (L930), then, per chunk read and only when
//!    the total size is known, `downloading {percent: min(99,
//!    round(received / total * 100))}` (L1001);
//! 2. the download must answer HTTP 200 (L989-992), and its SHA-512 (base64)
//!    must equal the manifest's `sha512` (L937-940), which it has to record;
//!    then, in a build with an update key compiled in (U19g,
//!    [`crate::signature`]), the zip's Ed25519 `signature` must verify;
//! 3. `installing {version: label}` (L945), then `/usr/bin/ditto -x -k <zip>
//!    <dir>` (L949-952), the one `.app` inside (L954-956), and `/usr/bin/xattr
//!    -cr <app>`, whose failure is ignored (L958);
//! 4. `downloaded {version: label}` (L967).
//!
//! Any failure ends in `manual-download {version: label, url:
//! RELEASES_URL}` (L968-972), and so does a target without a zip
//! (L920-924). Every status goes to the caller's `progress` callback in
//! order, the last one included; [`Stager::stage`] returns the staged bundle,
//! or the final `manual-download` with the reason the TS only logs
//! (`console.warn`, L970).
//!
//! **Where things go.** Everything is written inside the caller's staging
//! directory ([`StageOptions::staging_dir`]), never anywhere else:
//! `<staging>/<asset name>.part` while downloading (hashed as it streams),
//! renamed to `<staging>/<asset name>` once complete and verified, unpacked
//! into `<staging>/claudius-update-<label>/`. The asset's name is the
//! manifest's `files[].url` and the label comes from the feed too: each path
//! must resolve (`..` and all) to a direct child of the staging directory,
//! checked where it is made, as the security rules require; anything else
//! is refused before a byte is downloaded. A failure deletes whatever this
//! run created, and so does a cancelled stage (its future dropped part-way);
//! a success deletes the zip and keeps only the unpacked bundle. Bundles
//! staged by earlier runs (other labels) are left alone: clearing the
//! staging directory is the caller's (U19e / U19f).
//!
//! **Deliberate differences from the TS** (each documented where it lives):
//!
//! - New: a bundle the swap could never replace is refused up front, before
//!   anything is downloaded: one App Translocation runs from
//!   (`/private/var/folders/.../AppTranslocation/...`, [`is_translocated`]),
//!   one on a read-only volume under `/Volumes` ([`on_mounted_volume`] plus
//!   the [`StageOptions::read_only_volume`] probe), and a process that isn't
//!   running from a bundle at all (the TS finds that out only at apply,
//!   L1025-1030). The status is the same `manual-download`.
//! - The zip keeps its asset name (the TS names it `claudius-update-<label>.zip`
//!   in Electron's temp dir) and is deleted once unpacked; it is written to
//!   a `.part` file and renamed when verified, and any failure removes what
//!   the run wrote (the TS leaves a partial zip in temp).
//! - A download larger than the manifest's `size`, or that ends at another
//!   size, fails (the TS only finds a short or long download through the
//!   checksum).
//! - A file whose manifest records no `sha512` is left for a manual download,
//!   before anything is fetched.
//! - A repeated percent isn't re-sent (the TS broadcasts one status per
//!   chunk, mostly the same number again).
//! - The `.app` must be the archive's only one, and a real directory (the
//!   TS takes the first name ending in `.app` that `readdir` lists, in the
//!   file system's order, file or symlink alike).
//! - `ditto` and `xattr` run with a timeout ([`DITTO_TIMEOUT`],
//!   [`XATTR_TIMEOUT`]); the TS's `spawnSync` waits forever. `xattr`'s
//!   failure, timeout included, is still ignored.
//! - The download's transport errors are named as the check's
//!   ([`crate::feed::transport_message`]); they only reach the reason.
//! - New (GF259): the staging directory is held until the app exits, so
//!   another app's launch doesn't clear what this one staged
//!   ([`crate::staging_lock`]).
//! - New (U19g): with an update key compiled in
//!   ([`StageOptions::update_key`]), a zip whose `signature` is missing or
//!   doesn't verify fails here, after its sha512 and before `ditto`. The
//!   whole zip is read back into memory for that (Ed25519 has no streaming
//!   verify), once, then dropped.

use std::io::Write as _;
use std::time::Duration;

use base64::Engine as _;
use claudius_core::exec_file::{ErrorCode, ExecFileOptions, exec_file};
use claudius_core::node_path;
use sha2::{Digest, Sha512};

use crate::feed::{FeedClient, UpdateTarget, transport_message};
use crate::signature::{self, UpdateKey};
use crate::status::UpdaterStatus;
use crate::updater::RELEASES_URL;

/// The macOS-correct unzip (L947-951): keeps the bundle's symlinks,
/// permissions and signature structure, which `unzip` mangles.
pub const DITTO_BIN: &str = "/usr/bin/ditto";

/// Strips quarantine (and every other extended attribute it may remove)
/// from the staged bundle (L957-958).
pub const XATTR_BIN: &str = "/usr/bin/xattr";

/// How long `ditto` may take to unpack (a release zip is ~370 MB).
pub const DITTO_TIMEOUT: Duration = Duration::from_secs(600);

/// How long `xattr -cr` may take.
pub const XATTR_TIMEOUT: Duration = Duration::from_secs(120);

/// The unpacked bundle's directory, `<staging>/claudius-update-<label>`
/// (L928).
pub const EXTRACT_PREFIX: &str = "claudius-update-";

/// What a download in progress is called: `<staging>/<asset name>.part`.
pub const PART_SUFFIX: &str = ".part";

/// Whether `bundle` runs from App Translocation's randomized read-only
/// mount (`/private/var/folders/<..>/AppTranslocation/<uuid>/d/X.app`): a
/// quarantined app launched from where it was downloaded or unpacked.
/// The swap could only replace the translocated copy, so the update must be
/// installed by hand (or the app moved, e.g. to /Applications, first).
/// `/var` is the same directory as `/private/var`; `..` segments are
/// resolved first.
pub fn is_translocated(bundle: &str) -> bool {
    let bundle = node_path::normalize(bundle);
    bundle
        .strip_prefix("/private/var/folders/")
        .or_else(|| bundle.strip_prefix("/var/folders/"))
        .is_some_and(|rest| rest.split('/').any(|seg| seg == "AppTranslocation"))
}

/// Whether `bundle` lies on a volume mounted under `/Volumes` (a disk
/// image, a USB disk, a network share): the volumes that may be read-only,
/// which [`StageOptions::read_only_volume`] then decides. `..` segments are
/// resolved first.
pub fn on_mounted_volume(bundle: &str) -> bool {
    let bundle = node_path::normalize(bundle);
    bundle
        .strip_prefix("/Volumes/")
        .is_some_and(|rest| !rest.split('/').next().unwrap_or("").is_empty())
}

/// The read-only probe the app uses: whether the file system holding `path`
/// is mounted read-only (`statvfs`'s `ST_RDONLY`), as a disk image mounted
/// from a `.dmg` is. A path that can't be examined counts as writable, so
/// the download goes ahead, as in the TS. Off unix (no `statvfs`;
/// U21c2w2c) every path counts as writable.
pub fn volume_is_read_only(path: &str) -> bool {
    #[cfg(unix)]
    {
        rustix::fs::statvfs(path)
            .is_ok_and(|s| s.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Whether this user may not write in `folder`, where the swap puts the new
/// bundle (GF402). One that can't be examined counts as writable.
fn folder_is_locked(folder: &str) -> bool {
    #[cfg(unix)]
    {
        use rustix::io::Errno;
        matches!(
            rustix::fs::access(folder, rustix::fs::Access::WRITE_OK),
            Err(Errno::ACCESS | Errno::PERM | Errno::ROFS)
        )
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        false
    }
}

/// `downloadFile`'s `total` (L993-995): the manifest's `size` unless it is
/// missing or 0, else the response's `Content-Length`, else 0 (unknown).
pub fn download_total(expected_size: Option<u64>, content_length: Option<u64>) -> u64 {
    match expected_size {
        Some(size) if size > 0 => size,
        _ => content_length.unwrap_or(0),
    }
}

/// `downloadFile`'s percent (L1001): `Math.min(99, Math.round((received /
/// total) * 100))`, or `None` while the total is unknown (0). It never
/// reaches 100: the next status is `installing`.
pub fn progress_percent(received: u64, total: u64) -> Option<u32> {
    if total == 0 {
        return None;
    }
    // JS's arithmetic, in doubles; `Math.round` and `f64::round` agree on
    // positive numbers.
    let pct = ((received as f64 / total as f64) * 100.).round();
    Some(pct.min(99.) as u32)
}

/// `manual-download` for `label` (L922, L971).
pub fn manual_download(label: &str) -> UpdaterStatus {
    UpdaterStatus::ManualDownload {
        version: label.to_string(),
        url: RELEASES_URL.to_string(),
    }
}

/// What [`Stager::stage`] works with besides the target.
#[derive(Clone, Copy)]
pub struct StageOptions<'a> {
    /// The directory everything is written into (created when missing).
    /// Absolute; the caller's own (e.g. under the app's data directory).
    pub staging_dir: &'a str,
    /// The running app's bundle root (`app_bundle_from_exec_path` of the
    /// executable's path), `None` outside a bundle.
    pub running_bundle: Option<&'a str>,
    /// `process.platform`'s name ([`crate::node_platform`]): the
    /// self-replace is macOS's (`darwin`) only.
    pub platform: &'a str,
    /// Whether the volume holding a path is read-only
    /// ([`volume_is_read_only`] in the app); asked only about a bundle
    /// under `/Volumes`.
    pub read_only_volume: &'a (dyn Fn(&str) -> bool + Sync),
    /// The unzip, [`DITTO_BIN`] (tests swap in a stand-in).
    pub ditto: &'a str,
    /// The attribute stripper, [`XATTR_BIN`].
    pub xattr: &'a str,
    /// [`DITTO_TIMEOUT`].
    pub ditto_timeout: Duration,
    /// [`XATTR_TIMEOUT`].
    pub xattr_timeout: Duration,
    /// The key zips must be signed with (U19g): [`UpdateKey::baked`] in the
    /// app, [`UpdateKey::None`] (sha512 only) when none is compiled in.
    pub update_key: UpdateKey,
}

impl<'a> StageOptions<'a> {
    /// The app's options: macOS's tools and timeouts, the real read-only
    /// probe, on this OS.
    pub fn new(staging_dir: &'a str, running_bundle: Option<&'a str>) -> Self {
        StageOptions {
            staging_dir,
            running_bundle,
            platform: crate::node_platform(),
            read_only_volume: &volume_is_read_only,
            ditto: DITTO_BIN,
            xattr: XATTR_BIN,
            ditto_timeout: DITTO_TIMEOUT,
            xattr_timeout: XATTR_TIMEOUT,
            update_key: UpdateKey::baked(),
        }
    }
}

/// A staged update: updater.ts's `customStaged` (L960-966,
/// `MacUpdateTarget & { newAppPath }`), what the apply step (U19e) needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    /// The new bundle, `<staging>/claudius-update-<label>/<Name>.app`
    /// (`newAppPath`).
    pub app: String,
    /// The directory it was unpacked into, `<staging>/claudius-update-<label>`.
    pub extract_dir: String,
    /// The staging directory, resolved.
    pub staging_dir: String,
    /// What the UI shows (`0.3.330.1`).
    pub label: String,
    /// The release tag (`v0.3.330.1`).
    pub tag: String,
    /// The semver the new build runs.
    pub target_version: String,
    /// Its release counter, when the tag has one for that semver.
    pub target_release: Option<f64>,
}

/// A failed stage: the status the TS broadcasts (always `manual-download`)
/// and why (what the TS logs).
#[derive(Clone, Debug, PartialEq)]
pub struct StageFailure {
    pub status: UpdaterStatus,
    pub reason: String,
}

/// The files a run created and still owns: whatever is left in here when
/// it is dropped is deleted, on a failure and when the stage is cancelled
/// (its future dropped mid-way) alike.
#[derive(Default)]
struct Created {
    part: Option<String>,
    zip: Option<String>,
    extract: Option<String>,
}

impl Drop for Created {
    fn drop(&mut self) {
        if let Some(part) = self.part.take() {
            let _ = std::fs::remove_file(part);
        }
        if let Some(zip) = self.zip.take() {
            let _ = std::fs::remove_file(zip);
        }
        if let Some(dir) = self.extract.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Downloads and stages updates from a feed.
pub struct Stager<'a> {
    feed: &'a FeedClient,
}

impl<'a> Stager<'a> {
    /// Downloads from `feed`'s host ([`FeedClient::asset_url`]), with its
    /// HTTP client (redirects followed, the no-progress timeout).
    pub fn new(feed: &'a FeedClient) -> Self {
        Stager { feed }
    }

    /// `startMacSelfReplace(target)`: downloads, verifies and unpacks the
    /// target's zip into `opts.staging_dir`, calling `progress` with each
    /// status in turn (see the module docs). Dropping the future part-way
    /// cancels the stage and deletes what it wrote.
    pub async fn stage<F>(
        &self,
        target: &UpdateTarget,
        opts: &StageOptions<'_>,
        mut progress: F,
    ) -> Result<Staged, StageFailure>
    where
        F: FnMut(UpdaterStatus),
    {
        let mut created = Created::default();
        let result = self.run(target, opts, &mut progress, &mut created).await;
        if result.is_ok() {
            // The unpacked bundle stays; the zip has served its purpose.
            created.extract = None;
        }
        drop(created);
        match result {
            Ok(staged) => {
                progress(UpdaterStatus::Downloaded {
                    version: target.label.clone(),
                });
                Ok(staged)
            }
            Err(reason) => {
                let status = manual_download(&target.label);
                progress(status.clone());
                Err(StageFailure { status, reason })
            }
        }
    }

    async fn run<F>(
        &self,
        target: &UpdateTarget,
        opts: &StageOptions<'_>,
        progress: &mut F,
        created: &mut Created,
    ) -> Result<Staged, String>
    where
        F: FnMut(UpdaterStatus),
    {
        // Up front, before any status: what makes the TS's in-place update
        // impossible (the zip, L920-924) or doomed (the rest, new here).
        if opts.platform != "darwin" {
            return Err(format!(
                "the in-place update is macOS only (platform {})",
                opts.platform
            ));
        }
        let Some(bundle) = opts.running_bundle else {
            return Err("not running from a .app bundle".to_string());
        };
        if is_translocated(bundle) {
            return Err(format!(
                "the app runs from App Translocation ({bundle}); move it to /Applications"
            ));
        }
        if on_mounted_volume(bundle) && (opts.read_only_volume)(bundle) {
            return Err(format!("the app runs from a read-only volume ({bundle})"));
        }
        let folder = node_path::dirname(bundle);
        if folder_is_locked(&folder) {
            return Err(format!(
                "the app can't be replaced: no permission to change {folder}"
            ));
        }
        let Some(asset) = target.zip.as_ref() else {
            return Err("the release has no zip for this Mac".to_string());
        };
        let url = self
            .feed
            .asset_url(&target.tag, &asset.url)
            .ok_or_else(|| "URIError: URI malformed".to_string())?;

        // The paths, each a direct child of the staging directory: the
        // asset's name and the label come from the feed.
        let root = node_path::resolve(&[opts.staging_dir]);
        let inside = format!("{root}/");
        let zip_path = node_path::resolve(&[&root, &asset.url]);
        if !zip_path.starts_with(&inside) || zip_path[inside.len()..].contains('/') {
            return Err(format!("unsafe asset name {:?}", asset.url));
        }
        // (A suffix on a direct child's name keeps it one.)
        let part_path = format!("{zip_path}{PART_SUFFIX}");
        let extract_dir =
            node_path::resolve(&[&root, &format!("{EXTRACT_PREFIX}{}", target.label)]);
        if !extract_dir.starts_with(&inside) || extract_dir[inside.len()..].contains('/') {
            return Err(format!("unsafe label {:?}", target.label));
        }

        // A file whose release records no checksum isn't downloaded.
        let Some(want) = asset.sha512.as_deref().filter(|s| !s.is_empty()) else {
            return Err("the release has no checksum for this file".to_string());
        };

        // `downloadFile` (L979-1012).
        progress(UpdaterStatus::Downloading { percent: 0 });
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|e| format!("staging directory {root}: {e}"))?;
        let held = root.clone();
        let _ = tokio::task::spawn_blocking(move || crate::staging_lock::hold(&held)).await;
        let http = self
            .feed
            .http()
            .ok_or_else(|| "net::ERR_FAILED (no HTTP client)".to_string())?;
        let mut res = http
            .get(&url)
            .send()
            .await
            .map_err(|e| transport_message(&e))?;
        let status = res.status().as_u16();
        if status != 200 {
            return Err(format!("download HTTP {status}"));
        }
        let total = download_total(asset.size, res.content_length());
        let limit = asset.size.filter(|&size| size > 0);

        // A `.part` left by an earlier run goes (a symlink is removed, not
        // followed), and the new one must not exist yet. Plain writes: one
        // chunk at a time into the page cache, each done when `write_all`
        // returns, so the file is whole before it is renamed and unpacked.
        let _ = tokio::fs::remove_file(&part_path).await;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .map_err(|e| format!("{part_path}: {e}"))?;
        created.part = Some(part_path.clone());
        let mut hasher = Sha512::new();
        let mut received: u64 = 0;
        let mut shown = 0;
        while let Some(chunk) = res.chunk().await.map_err(|e| transport_message(&e))? {
            received += chunk.len() as u64;
            if let Some(size) = limit
                && received > size
            {
                return Err(format!(
                    "the download is larger than the manifest's {size} bytes"
                ));
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .map_err(|e| format!("{part_path}: {e}"))?;
            if let Some(percent) = progress_percent(received, total)
                && percent != shown
            {
                shown = percent;
                progress(UpdaterStatus::Downloading { percent });
            }
        }
        drop(file);
        if let Some(size) = limit
            && received != size
        {
            return Err(format!(
                "the download ended at {received} of the manifest's {size} bytes"
            ));
        }

        // The integrity check (L935-940).
        let got = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
        if got != want {
            return Err("downloaded update failed checksum verification".to_string());
        }
        // The signature (U19g), when this build checks them: over the whole
        // zip as written, before it is renamed or unpacked.
        if opts.update_key.enforced() {
            let bytes = tokio::fs::read(&part_path)
                .await
                .map_err(|e| format!("{part_path}: {e}"))?;
            signature::verify(&opts.update_key, &bytes, asset.signature.as_deref())?;
        }
        tokio::fs::rename(&part_path, &zip_path)
            .await
            .map_err(|e| format!("{zip_path}: {e}"))?;
        created.zip = Some(zip_path.clone());

        // Unpack and stage (L942-958).
        progress(UpdaterStatus::Installing {
            version: target.label.clone(),
        });
        match tokio::fs::symlink_metadata(&extract_dir).await {
            Ok(meta) if meta.is_dir() => tokio::fs::remove_dir_all(&extract_dir).await,
            Ok(_) => tokio::fs::remove_file(&extract_dir).await,
            Err(_) => Ok(()),
        }
        .map_err(|e| format!("{extract_dir}: {e}"))?;
        tokio::fs::create_dir(&extract_dir)
            .await
            .map_err(|e| format!("{extract_dir}: {e}"))?;
        created.extract = Some(extract_dir.clone());
        run_tool(
            opts.ditto,
            &["-x", "-k", &zip_path, &extract_dir],
            opts.ditto_timeout,
        )
        .await
        .map_err(|why| format!("ditto extract failed: {why}"))?;

        let mut apps = Vec::new();
        let mut entries = tokio::fs::read_dir(&extract_dir)
            .await
            .map_err(|e| format!("{extract_dir}: {e}"))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| format!("{extract_dir}: {e}"))?
        {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let real_dir = entry.file_type().await.is_ok_and(|t| t.is_dir());
            if name.ends_with(".app") && real_dir {
                apps.push(name);
            }
        }
        apps.sort();
        let name = match apps.as_slice() {
            [] => return Err("no .app found inside the update archive".to_string()),
            [one] => one,
            several => {
                return Err(format!(
                    "more than one .app inside the update archive ({})",
                    several.join(", ")
                ));
            }
        };
        let app = node_path::resolve(&[&extract_dir, name]);
        if !app.starts_with(&format!("{extract_dir}/")) {
            return Err(format!("unsafe bundle name {name:?}"));
        }
        // Quarantine off, so the relaunch after the swap isn't blocked
        // (L957-958); a failure changes nothing, as `spawnSync`'s ignored
        // status.
        let _ = run_tool(opts.xattr, &["-cr", &app], opts.xattr_timeout).await;

        Ok(Staged {
            app,
            extract_dir,
            staging_dir: root,
            label: target.label.clone(),
            tag: target.tag.clone(),
            target_version: target.target_version.clone(),
            target_release: target.target_release,
        })
    }
}

/// Runs `program` with `args` (an argv, never a shell) for at most
/// `timeout`; `Err` is L952's `dit.stderr || dit.status`: the tool's
/// stderr, else its exit code, else `null` (a signal, as the timeout's
/// SIGTERM), else why it couldn't start.
pub async fn run_tool(program: &str, args: &[&str], timeout: Duration) -> Result<(), String> {
    let opts = ExecFileOptions {
        cwd: None,
        // 0 would mean no timeout at all.
        timeout_ms: u64::try_from(timeout.as_millis())
            .unwrap_or(u64::MAX)
            .max(1),
        ..ExecFileOptions::default()
    };
    match exec_file(program, args, opts).await {
        Ok(_) => Ok(()),
        Err(e) if !e.stderr.is_empty() => Err(e.stderr),
        Err(e) => Err(match e.code {
            ErrorCode::Exit(code) => code.to_string(),
            ErrorCode::Null => "null".to_string(),
            ErrorCode::Name(_) | ErrorCode::Undefined => e.message,
        }),
    }
}
