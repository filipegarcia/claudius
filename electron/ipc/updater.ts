/**
 * Auto-updater IPC bridge — Phase 7 of
 * docs/electron-conversion/PLAN.md.
 *
 * Wraps `electron-updater`'s `autoUpdater` so the renderer can:
 *   - trigger a check  (`updater:check`)
 *   - kick off the install  (`updater:apply`)
 *   - subscribe to status events  (`updater:status`)
 *
 * Status events are normalized to the `ClaudiusUpdaterStatus` union
 * defined in `lib/shared/electron.d.ts` so the existing
 * `UpdaterBanner` can reuse them without a parallel data shape.
 *
 * Configuration comes from `electron-builder.yml`'s `publish` block
 * (currently GitHub Releases) — `autoUpdater` reads it automatically
 * from the packaged app.yml.
 *
 * Notes:
 *   - This file is only loaded when running inside Electron (the
 *     server-side `lib/server/updater/*` continues to drive the web
 *     build's git-pull updater).
 *   - autoUpdater throws if you call `checkForUpdates()` in dev /
 *     unpackaged. We early-return in that case so calling check during
 *     `electron:dev` doesn't crash.
 *   - macOS App Management denials happen POST-QUIT (the bundle swap
 *     is performed by Squirrel.Mac's `ShipIt` helper after our process
 *     has exited), so `u.on("error", …)` never sees them. To still
 *     surface a remediation banner we persist the target version on
 *     `update-downloaded` and, on the next launch's first
 *     `updater:check`, compare it against `app.getVersion()`. A
 *     mismatch on darwin is the load-bearing trigger for the
 *     `blocked-app-management` status — the live classifier remains a
 *     belt-and-suspenders second source for the rare in-process
 *     denial.
 */
import { app, BrowserWindow, ipcMain, net, shell } from "electron";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import {
  appBundleFromExecPath,
  buildSwapScript,
  isMissingAssetError,
  latestTagFromReleasesJson,
  pickMacZip,
  releaseAssetUrl,
  sameReleaseTag,
  sha512Base64,
  type ReleaseFile,
} from "./self-replace-mac";
import {
  buildLabel,
  detectSameVersionRerelease,
  parseReleaseTag,
  releaseCounterFromServerFiles,
  releaseLabel,
  type Rerelease,
} from "./release-counter";

/**
 * Where we send macOS users when the in-place self-update is disabled (see
 * `autoUpdateIsSafe`). Mirrors the `publish:` owner/repo in
 * electron-builder.yml; `/releases/latest` always resolves to the newest
 * published release's download page.
 */
const RELEASES_URL = "https://github.com/filipegarcia/claudius/releases/latest";

/** Owner/repo for the GitHub Releases feed — mirrors electron-builder.yml's `publish`. */
const RELEASE_OWNER = "filipegarcia";
const RELEASE_REPO = "claudius";

/**
 * A new build we've downloaded + extracted ourselves and staged for an in-place
 * swap on next quit. Set only on the macOS custom-self-replace path (ad-hoc /
 * unsigned builds, where Squirrel.Mac refuses the swap). When set, `updater:apply`
 * runs the detached swap helper + relaunch instead of `quitAndInstall()`.
 */
let customStaged: (MacUpdateTarget & { newAppPath: string }) | null = null;
/**
 * The update announced by the last `available` status, parked until the user
 * consents. Downloads are no longer fire-and-forget: the mac zip is ~370 MB,
 * so we hold the release info here and only fetch once TOPIC_DOWNLOAD arrives.
 */
let pendingMacUpdate: (MacUpdateTarget & { files?: ReleaseFile[] }) | null = null;

/**
 * What a macOS self-replace is installing. `label` is display-only
 * ("0.3.289.1"); `targetVersion` + `targetRelease` are the build identity the
 * post-quit swap check compares against the relaunched app — a same-version
 * re-release differs from the running build ONLY in `targetRelease`.
 */
type MacUpdateTarget = {
  label: string;
  tag?: string;
  targetVersion: string;
  targetRelease: number | null;
};

/**
 * The running build's release counter (the `.N` of its `vX.Y.Z.N` tag), read
 * once from the bundled Next config — see `release-counter.ts`. Null for dev
 * and local builds that never set `NEXT_PUBLIC_CLAUDIUS_RELEASE`.
 */
let runningReleaseCache: number | null | undefined;
function runningRelease(): number | null {
  if (runningReleaseCache !== undefined) return runningReleaseCache;
  let release: number | null = null;
  try {
    const file = path.join(process.resourcesPath, "standalone", ".next", "required-server-files.json");
    release = releaseCounterFromServerFiles(fs.readFileSync(file, "utf8"));
  } catch {
    release = null;
  }
  runningReleaseCache = release;
  return release;
}

/** Inode of the running `.app` bundle — changes when the swap script replaces it. */
function runningBundleIno(): number | null {
  try {
    const bundle = appBundleFromExecPath(app.getPath("exe"));
    return bundle ? fs.statSync(bundle).ino : null;
  } catch {
    return null;
  }
}

/**
 * `electron-updater` reads its publish/feed config from `app-update.yml`,
 * which electron-builder only emits for full distributable targets
 * (dmg/nsis/zip with a `publish` block). Local `--dir` builds (e.g.
 * `bun run electron:app`) ARE packaged — `app.isPackaged === true` — but ship
 * no `app-update.yml`.
 *
 * This is no longer a reason to give up: when the file is absent, `bootstrap()`
 * synthesizes the same GitHub feed via `setFeedURL(fallbackFeedConfig())` so
 * the build still self-updates from Releases. So `hasUpdateConfig()` now only
 * decides whether we need that fallback — NOT whether we arm at all (see
 * `updaterArming`). The result is still memo-free (a packaged bundle's
 * resources don't change under us).
 */
function hasUpdateConfig(): boolean {
  try {
    return fs.existsSync(path.join(process.resourcesPath, "app-update.yml"));
  } catch {
    return false;
  }
}

/**
 * Whether the updater should arm at all, and if so whether it must synthesize a
 * feed.
 *
 * Contract (the "update ALWAYS" guarantee for non-git binaries):
 *   - Unpackaged dev electron (`isPackaged === false`) → never arm. There is no
 *     signed binary or feed to update from; the renderer settles to `idle`.
 *   - Any packaged build → arm. Full distributables carry `app-update.yml`;
 *     sideloaded / local `--dir` builds (e.g. `bun run electron:app`, or a
 *     `.app` built from a git checkout) ship none, so they get a feed
 *     synthesized from the hardcoded publish target (`useFallbackFeed`). Either
 *     way the build can discover + pull published releases.
 *
 * Pure over its inputs so the arming decision is unit-testable without the
 * lazily-required `electron-updater` module.
 */
export function updaterArming(deps: { isPackaged: boolean; hasConfig: boolean }): {
  arm: boolean;
  useFallbackFeed: boolean;
} {
  if (!deps.isPackaged) return { arm: false, useFallbackFeed: false };
  return { arm: true, useFallbackFeed: !deps.hasConfig };
}

/**
 * GitHub Releases feed config, mirroring electron-builder.yml's `publish:`
 * block. Used to point a sideloaded / `--dir` build (which ships no
 * `app-update.yml`) at the same release channel a full distributable reads
 * automatically. Keep owner/repo in sync with `electron-builder.yml`.
 */
export function fallbackFeedConfig(): { provider: "github"; owner: string; repo: string } {
  return { provider: "github", owner: RELEASE_OWNER, repo: RELEASE_REPO };
}

/**
 * Linux only: whether this package format must fall back to a manual Releases
 * download instead of an in-place self-update.
 *
 * electron-updater can self-replace an **AppImage** (it re-execs its own single
 * file), but it cannot swap a system-installed **deb/rpm** — those files live
 * under `/opt` and `/usr` and are owned by apt/dnf. The AppImage runtime sets
 * `$APPIMAGE` to the image path; its absence on Linux means a system package,
 * which we route to the same `manual-download` banner the unsupported-mac path
 * uses. Non-Linux platforms are never affected here.
 *
 * Pure over its inputs for testability; the runtime wrapper threads
 * `process.platform` and `$APPIMAGE` in.
 */
export function linuxNeedsManualDownload(deps: {
  platform: NodeJS.Platform;
  isAppImage: boolean;
}): boolean {
  return deps.platform === "linux" && !deps.isAppImage;
}

function isUnsupportedLinuxPackage(): boolean {
  return linuxNeedsManualDownload({
    platform: process.platform,
    isAppImage: Boolean(process.env.APPIMAGE),
  });
}

// We lazy-load electron-updater inside `bootstrap()` rather than at
// module top because importing it eagerly evaluates a `MacUpdater` /
// `NsisUpdater` constructor that needs a live Electron `app` —
// importing this module under vitest (where `app` is mocked or
// unavailable) would throw. Lazy-loading also keeps the dev /
// unpackaged path cleaner since we never reach the require there.
type AutoUpdater = typeof import("electron-updater").autoUpdater;
let cachedUpdater: AutoUpdater | null = null;
function loadAutoUpdater(): AutoUpdater {
  if (cachedUpdater) return cachedUpdater;
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const mod = require("electron-updater") as typeof import("electron-updater");
  cachedUpdater = mod.autoUpdater;
  return cachedUpdater;
}

const TOPIC_CHECK = "updater:check";
const TOPIC_DOWNLOAD = "updater:download";
const TOPIC_APPLY = "updater:apply";
const TOPIC_STATUS = "updater:status";
const TOPIC_OPEN_APP_MANAGEMENT = "updater:open-app-management-settings";

type Status =
  /**
   * Nothing known yet. Emitted before the first check completes and by builds
   * that have no feed to check (dev/unpackaged). Deliberately NOT "you are up
   * to date" — see `up-to-date` for the state that actually claims that.
   */
  | { kind: "idle" }
  | { kind: "checking" }
  /**
   * A check completed and the running build is the newest published one.
   * Split out of `idle` so the UI only claims "you're on the latest version"
   * when a check really said so.
   */
  | { kind: "up-to-date"; version: string }
  /**
   * The check couldn't reach GitHub (wifi flip, VPN, DNS, captive portal), or
   * GitHub answered 5xx/429 (edge timeout, outage, rate limit). Transient and
   * retryable — NOT a release-pipeline failure, and not worth a
   * red banner. `message` is the raw error for diagnostics.
   */
  | { kind: "offline"; message: string }
  | { kind: "available"; version: string; size?: number }
  | { kind: "downloading"; percent: number }
  /**
   * Unpacking + staging the downloaded bundle. Its own state so the update
   * modal can show "Install" as a distinct step — ditto on a ~370 MB bundle
   * runs long enough that a 100% progress bar reads as a hang.
   */
  | { kind: "installing"; version: string }
  | { kind: "downloaded"; version: string }
  | { kind: "error"; message: string }
  | { kind: "blocked-app-management"; message: string }
  /**
   * macOS-only: an update exists but this build can't install it in place
   * (ad-hoc signed — Squirrel.Mac would reject the swap; see
   * `autoUpdateIsSafe`). The renderer shows a "download from Releases"
   * prompt instead of a "restart to install" button. `url` points at the
   * GitHub Releases page carrying the DMG.
   */
  | { kind: "manual-download"; version: string; url: string }
  /**
   * The newest GitHub release exists but is missing its update manifest
   * (`latest-mac.yml` etc.) — a release-pipeline failure, not "up to date".
   * Surfaced instead of being folded into `idle`; see `isMissingReleaseManifest`.
   */
  | { kind: "feed-unavailable"; message: string };

/**
 * Classify a raw `electron-updater` error message.
 *
 * On macOS Ventura+, "App Management" gates writes to other apps' bundles
 * (including self-replacement of `/Applications/Claudius.app`). When the
 * user hasn't authorized Claudius, the OS surfaces a Privacy & Security
 * notification AND the in-process write fails with `EPERM` / `EACCES` /
 * "Operation not permitted". The raw error is useless to a non-developer
 * — we promote it to a `blocked-app-management` status so the renderer
 * can show a one-click remediation banner.
 *
 * The detector is intentionally broad: any darwin permission-denied error
 * from the updater is overwhelmingly likely to be App Management, since
 * the only thing the updater writes is the app bundle, and `/Applications`
 * itself is writable by the user. False positives just show a slightly
 * over-specific banner — still strictly better than the cryptic raw
 * message.
 *
 * Exported so unit tests can exercise the classifier directly without
 * trying to mock the lazily-required `electron-updater` module (whose
 * CommonJS `require` bypasses `vi.mock`).
 */
export function classifyUpdaterError(message: string): Status {
  // Checked before the permission heuristics: a dropped connection is the most
  // common failure by far and has nothing to do with the release or the OS.
  if (isTransientNetworkError(message)) {
    return { kind: "offline", message };
  }
  if (process.platform === "darwin") {
    // Match EPERM/EACCES codes, the "Operation not permitted" / "not
    // permitted" strings the kernel returns, and any error that explicitly
    // references the .app bundle path getting rejected.
    if (
      /\bEPERM\b|\bEACCES\b|operation not permitted|not permitted|denied by .* policy|App Management/i.test(
        message,
      )
    ) {
      return { kind: "blocked-app-management", message };
    }
  }
  return { kind: "error", message };
}

/**
 * True when a `codesign --display --verbose=4` dump describes a real Developer
 * ID Application signature (the only macOS signing flavour Squirrel.Mac can
 * self-update across builds). Ad-hoc signed bundles — our certless release
 * pipeline (`codesign --sign -` in build/after-pack.js) — print `Signature=adhoc`
 * and carry NO `Authority=` chain, so they fail this test.
 *
 * Mac App Store receipts (`Authority=Apple Mac OS Application Signing`) also fail
 * it, which is correct: we never ship MAS builds and electron-updater can't drive
 * a MAS install anyway.
 *
 * Pure over its input so the codesign-output parsing is unit-testable without
 * shelling out (the production wrapper `autoUpdateIsSafe` runs the command).
 */
export function isDeveloperIdSigned(codesignDetail: string): boolean {
  return /^Authority=Developer ID Application/m.test(codesignDetail);
}

/**
 * Whether electron-updater may perform an in-place macOS self-update.
 *
 * Squirrel.Mac (the `ShipIt` helper) validates that the downloaded update
 * satisfies the INSTALLED app's *designated code requirement*. Ad-hoc signed
 * bundles have no Team ID / Developer ID anchor — every build gets a distinct
 * cdhash-bound signature, so no two ad-hoc bundles ever satisfy each other's
 * requirement. The swap is rejected post-quit with "code failed to satisfy
 * specified code requirement(s)", stranding the user on a half-applied update.
 *
 * So on macOS we only allow the in-place swap when the running app is Developer
 * ID signed; otherwise the caller falls back to a manual-download prompt (open
 * Releases, install the DMG). The probe is runtime (not a build-time flag), so a
 * future signed/notarized build re-enables auto-update with zero code change.
 *
 * Non-darwin platforms are always safe — this gate is macOS/Squirrel-specific.
 * Result is memoised: the running bundle's signature can't change under us.
 *
 * Defaults to UNSAFE on darwin on any error/uncertainty: a needless
 * manual-download prompt on a signed build is a mild annoyance; a false "safe"
 * resurrects the broken ShipIt swap.
 */
let autoUpdateSafeCache: boolean | null = null;
function autoUpdateIsSafe(): boolean {
  if (process.platform !== "darwin") return true;
  if (autoUpdateSafeCache !== null) return autoUpdateSafeCache;
  let safe = false;
  try {
    // codesign writes the signing detail (incl. the `Authority=` chain) to
    // stderr; spawnSync captures both streams and never throws on a non-zero
    // exit, so we scan across stdout+stderr.
    const res = spawnSync(
      "/usr/bin/codesign",
      ["--display", "--verbose=4", app.getPath("exe")],
      { encoding: "utf8" },
    );
    safe = isDeveloperIdSigned(`${res.stdout ?? ""}${res.stderr ?? ""}`);
  } catch {
    safe = false;
  }
  autoUpdateSafeCache = safe;
  return safe;
}

/**
 * Persistent marker for "we downloaded version X and asked the OS to
 * install it on quit." Stored under `userData/` so it survives the quit.
 *
 * Why this exists: the live `error` event from `electron-updater` is
 * almost never the one that catches an App Management denial. The
 * bundle swap is performed by Squirrel.Mac's ShipIt helper AFTER
 * `quitAndInstall()` has terminated our process — by which point
 * neither our `u.on("error", …)` listener nor the renderer's IPC
 * subscription can hear about the failure. The macOS notification the
 * user sees (overlaying System Settings) fires at this same post-quit
 * moment, attributed to Claudius even though Claudius is gone.
 *
 * The reliable signal is at NEXT launch: we wrote down "expected to
 * become version X on next start"; if the running process is still on
 * the previous version, the swap failed. App Management is the
 * overwhelmingly likely cause on darwin.
 */
type PendingUpdate = {
  /** Version we expected to be running after the next launch. */
  targetVersion: string;
  /** When `update-downloaded` fired. */
  attemptedAt: number;
  /**
   * Release counter of the build we installed, when known. The only thing
   * that tells a same-version re-release (0.3.289.0 → 0.3.289.1) apart from
   * a swap that silently didn't happen.
   */
  targetRelease?: number;
  /** The release tag we installed (`v0.3.289.1`), when known. */
  targetTag?: string;
  /**
   * Inode of the `.app` bundle before our own swap script ran. The script
   * `rm -rf`s the bundle and `mv`s the new one in, so a different inode on
   * relaunch is hard evidence the swap happened — independent of what
   * counter the new build baked in.
   */
  bundleIno?: number;
};

function pendingUpdatePath(): string {
  return path.join(app.getPath("userData"), "claudius-pending-update.json");
}

function persistPendingUpdate(target: {
  version: string;
  release?: number | null;
  tag?: string;
  bundleIno?: number | null;
}): void {
  try {
    const data: PendingUpdate = {
      targetVersion: target.version,
      attemptedAt: Date.now(),
      ...(target.release != null ? { targetRelease: target.release } : {}),
      ...(target.tag ? { targetTag: target.tag } : {}),
      ...(target.bundleIno != null ? { bundleIno: target.bundleIno } : {}),
    };
    fs.writeFileSync(pendingUpdatePath(), JSON.stringify(data), "utf8");
  } catch (err) {
    // Best-effort: a failed persist just means we won't catch a
    // *subsequent* post-quit swap denial. Still worth logging so the
    // user can spot it via the updater log file.
    console.warn("[updater] failed to persist pending update marker", err);
  }
}

/**
 * Read + delete the pending-update marker. Idempotent: returns null if
 * the marker doesn't exist, was already consumed this launch, or is
 * unreadable. The marker is consumed on read because we only want to
 * compare against the FIRST process started after the download — a
 * later attempt creates its own marker.
 */
function consumePendingUpdate(): PendingUpdate | null {
  const p = pendingUpdatePath();
  let raw: string;
  try {
    raw = fs.readFileSync(p, "utf8");
  } catch {
    return null;
  }
  try {
    fs.unlinkSync(p);
  } catch {
    // already gone (race with a parallel launch) — fall through and
    // honor whatever we read.
  }
  try {
    const parsed = JSON.parse(raw) as Partial<PendingUpdate>;
    if (
      typeof parsed.targetVersion !== "string" ||
      typeof parsed.attemptedAt !== "number"
    ) {
      return null;
    }
    return {
      targetVersion: parsed.targetVersion,
      attemptedAt: parsed.attemptedAt,
      ...(typeof parsed.targetRelease === "number" ? { targetRelease: parsed.targetRelease } : {}),
      ...(typeof parsed.targetTag === "string" ? { targetTag: parsed.targetTag } : {}),
      ...(typeof parsed.bundleIno === "number" ? { bundleIno: parsed.bundleIno } : {}),
    };
  } catch {
    return null;
  }
}

/**
 * Detect "we downloaded an update but it didn't take effect."
 *
 * Returns a `blocked-app-management` status when the previous launch
 * downloaded version X but the current launch is still on a different
 * version. Returns `null` when:
 *   - no marker (no pending update)
 *   - version matches (swap succeeded — happy path, marker cleared)
 *   - marker is stale (>14d — user probably never restarted; don't
 *     guilt them about an old download)
 *
 * The detector is darwin-only: on Windows the failed-update flow is
 * different (NSIS exit codes, UAC denials surface differently) and
 * conflating the two would produce confusing copy in the banner.
 *
 * Pure function over its deps for testability — the production call
 * site below threads in `process.platform`, `app.getVersion()`,
 * `Date.now()`, and the filesystem-backed `consumePendingUpdate`.
 */
export function detectPostQuitSwapFailure(deps: {
  platform: NodeJS.Platform;
  currentVersion: string;
  /** Running build's release counter, when known. */
  currentRelease?: number | null;
  /** Inode of the running `.app` bundle, when known. */
  currentBundleIno?: number | null;
  now: number;
  consume: () => PendingUpdate | null;
}): Status | null {
  if (deps.platform !== "darwin") return null;
  const pending = deps.consume();
  if (!pending) return null;
  if (pending.targetVersion === deps.currentVersion) {
    // Same semver. For an ordinary update that means the swap succeeded. For a
    // same-version re-release the semver can't tell — the counter can.
    const releaseDiffers =
      pending.targetRelease != null &&
      deps.currentRelease != null &&
      pending.targetRelease !== deps.currentRelease;
    if (!releaseDiffers) return null;
    // The counter disagrees, but if the bundle was replaced the swap did
    // happen (the new build just baked a different counter than its tag).
    const bundleReplaced =
      pending.bundleIno != null && deps.currentBundleIno != null && pending.bundleIno !== deps.currentBundleIno;
    if (bundleReplaced) return null;
  }
  const STALE_MS = 14 * 24 * 60 * 60 * 1000;
  if (deps.now - pending.attemptedAt > STALE_MS) return null;
  const target = buildLabel(pending.targetVersion, pending.targetRelease);
  const current = buildLabel(deps.currentVersion, pending.targetRelease != null ? deps.currentRelease : null);
  return {
    kind: "blocked-app-management",
    message: `Attempted to install Claudius ${target} but the running version is still ${current}. The most common cause on macOS is App Management blocking the bundle replacement.`,
  };
}

/**
 * The last same-version re-release this machine verifiably installed. Fed to
 * `detectSameVersionRerelease` so a build whose baked counter ever disagreed
 * with its tag can't be re-offered in a loop.
 */
type InstalledRelease = { tag: string; version: string };

function installedReleasePath(): string {
  return path.join(app.getPath("userData"), "claudius-installed-release.json");
}

function readInstalledRelease(): InstalledRelease | null {
  try {
    const parsed = JSON.parse(fs.readFileSync(installedReleasePath(), "utf8")) as Partial<InstalledRelease>;
    return typeof parsed.tag === "string" && typeof parsed.version === "string"
      ? { tag: parsed.tag, version: parsed.version }
      : null;
  } catch {
    return null;
  }
}

function writeInstalledRelease(rec: InstalledRelease): void {
  try {
    fs.writeFileSync(installedReleasePath(), JSON.stringify(rec), "utf8");
  } catch (err) {
    console.warn("[updater] failed to record installed release", err);
  }
}

/**
 * Best-effort deep link into the macOS App Management pane.
 *
 * On macOS 13+ (Ventura) System Settings exposes this as a dedicated
 * Privacy & Security subpage. The `?Privacy_AppManagement` anchor jumps
 * straight there; if Apple ever renames the anchor the URL still opens
 * the Privacy & Security root, which is one click away from the right
 * panel. On older macOS we'd fall through to the legacy security pane —
 * but App Management itself only exists on 13+, so this code path won't
 * fire in practice on those builds.
 */
function openAppManagementSettings(): void {
  if (process.platform !== "darwin") return;
  void shell
    .openExternal(
      "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AppManagement",
    )
    .catch(() => {
      // Fall back to the Privacy & Security root if the deep anchor
      // ever stops resolving — better one extra click than a dead button.
      void shell
        .openExternal(
          "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension",
        )
        .catch(() => {});
    });
}

let started = false;
// Latched once the post-quit-swap-failure check runs at first
// TOPIC_CHECK after registration. Subsequent checks proceed normally so
// the user can retry the update after fixing their App Management
// permission.
let postQuitSwapChecked = false;

/**
 * How often an already-running app re-checks for updates.
 *
 * The renderer only checks on mount (`useElectronUpdater`), so without this a
 * session left open for days never looks again — and, worse, a single
 * transient failure (a check that lands mid-release and 404s on a
 * half-uploaded asset) latches the degraded `manual-download` banner for the
 * rest of that session. A periodic re-check is what lets that heal itself.
 *
 * Six hours is a deliberate compromise: frequent enough that a bad check
 * recovers the same day, rare enough that it's invisible in GitHub's rate
 * limit and never competes with the user's own work.
 */
const PERIODIC_CHECK_MS = 6 * 60 * 60 * 1000;
let periodicTimer: NodeJS.Timeout | null = null;

/**
 * How many self-replace attempts are in flight. The periodic re-check must not
 * fire during that window: `checkForUpdates()` re-broadcasts `checking` →
 * `available`, which would stomp the live progress bar and make a running
 * download look like it had been cancelled.
 *
 * A counter rather than a boolean because the stale-tag recovery path starts a
 * *second* attempt from inside the first one's `try`. The outer attempt then
 * returns and runs its `finally` while the inner download is still going — a
 * boolean would clear the guard right at the point it's most needed.
 */
let selfReplaceInFlight = 0;

/**
 * Latched once we've retried a download against a re-resolved release tag, so
 * a feed that is genuinely broken can't put us in a check→404→check loop. Reset
 * on a successful download so a later update gets its own retry budget.
 */
let staleTagRetryUsed = false;

/**
 * Set while a re-check is running purely to recover from a stale-tag 404. The
 * user already consented to the download, so when the fresh check re-announces
 * the update we resume it automatically instead of asking again.
 */
let resumeDownloadAfterRecheck = false;

function broadcast(status: Status): void {
  const wins = BrowserWindow.getAllWindows();
  for (const win of wins) {
    if (win.isDestroyed()) continue;
    win.webContents.send(TOPIC_STATUS, status);
  }
}

export function registerUpdaterHandlers(): void {
  // Arm for every packaged build. Full distributables read `app-update.yml`;
  // sideloaded / `--dir` builds get a feed synthesized in bootstrap() from the
  // publish target, so they self-update too (the "update ALWAYS" guarantee for
  // non-git binaries). Only dev/unpackaged electron has nothing to update from.
  const canUpdate = updaterArming({
    isPackaged: app.isPackaged,
    hasConfig: hasUpdateConfig(),
  }).arm;

  const runCheck = (): void => {
    if (!canUpdate) {
      // Dev / unpackaged electron has no signed binary or feed to update from.
      // Previously we also bailed here for packaged `--dir` builds (no
      // `app-update.yml`); those now arm via the synthesized fallback feed.
      // Broadcasting `idle` (not `error`) keeps the banner hidden in dev —
      // developers know the dev build can't self-update.
      broadcast({ kind: "idle" });
      return;
    }
    // FIRST check after launch is also our chance to surface a swap
    // that the OS denied post-quit on the previous shutdown. Runs once
    // per process — a retry after the user fixes the permission goes
    // straight into the normal check flow below.
    if (!postQuitSwapChecked) {
      postQuitSwapChecked = true;
      let consumed: PendingUpdate | null = null;
      const failure = detectPostQuitSwapFailure({
        platform: process.platform,
        currentVersion: app.getVersion(),
        currentRelease: runningRelease(),
        currentBundleIno: runningBundleIno(),
        now: Date.now(),
        consume: () => (consumed = consumePendingUpdate()),
      });
      if (failure) {
        broadcast(failure);
        return;
      }
      // The swap we kicked off last time took. Remember which release it was
      // so the same-version re-release check never offers it again.
      const done = consumed as PendingUpdate | null;
      if (done?.targetTag && done.targetVersion === app.getVersion()) {
        writeInstalledRelease({ tag: done.targetTag, version: done.targetVersion });
      }
    }
    bootstrap();
    loadAutoUpdater()
      .checkForUpdates()
      // Network/GitHub blips → offline (silent in the banner); a release
      // missing its manifest → feed-unavailable (the user should SEE that);
      // no local feed config → idle. See `classifyCheckFailure`.
      .catch((err) => broadcast(classifyCheckFailure(errorMessage(err))));
  };

  ipcMain.on(TOPIC_CHECK, runCheck);

  // Re-check on a timer so a long-lived session notices new releases, and so a
  // check that failed transiently (the `manual-download` dead-end) recovers
  // without the user having to restart the app. Skipped whenever acting on the
  // result would destroy state the user can see: a download in flight, a build
  // already staged for restart, or an announced update awaiting consent.
  if (canUpdate && !periodicTimer) {
    periodicTimer = setInterval(() => {
      if (selfReplaceInFlight > 0 || customStaged || pendingMacUpdate) return;
      runCheck();
    }, PERIODIC_CHECK_MS);
    // Never let the update timer be the reason the process stays alive.
    periodicTimer.unref?.();
    app.once("before-quit", () => {
      if (periodicTimer) clearInterval(periodicTimer);
      periodicTimer = null;
    });
  }

  // User consented to the download from the update modal. Two paths:
  //   - darwin ad-hoc: we own the fetch (parked in `pendingMacUpdate`).
  //   - everything else that can self-install: hand back to electron-updater,
  //     which we deliberately left with `autoDownload = false`.
  ipcMain.on(TOPIC_DOWNLOAD, () => {
    if (!canUpdate) return;
    if (pendingMacUpdate) {
      const pending = pendingMacUpdate;
      pendingMacUpdate = null;
      void startMacSelfReplace(pending);
      return;
    }
    if (isUnsupportedLinuxPackage() || !autoUpdateIsSafe()) {
      // No in-place install available — the renderer shows manual-download for
      // these, but guard anyway so a stray call can't start a doomed fetch.
      return;
    }
    try {
      void loadAutoUpdater()
        .downloadUpdate()
        .catch((err: unknown) => broadcast(classifyUpdaterError(errorMessage(err))));
    } catch (err) {
      broadcast(classifyUpdaterError(errorMessage(err)));
    }
  });

  ipcMain.on(TOPIC_APPLY, () => {
    if (!canUpdate) return;
    // macOS custom self-replace: we downloaded + staged the new bundle
    // ourselves; swap it in place and relaunch (no Squirrel, no signing).
    if (customStaged) {
      applyCustomStaged();
      return;
    }
    if (isUnsupportedLinuxPackage() || !autoUpdateIsSafe()) {
      // No in-place swap available: a Linux deb/rpm (system-owned, can't be
      // replaced by electron-updater) or a macOS build whose staged download
      // failed. Send the user to the Releases page to grab the new package.
      void shell.openExternal(RELEASES_URL).catch(() => {});
      return;
    }
    try {
      loadAutoUpdater().quitAndInstall();
    } catch (err) {
      broadcast(classifyUpdaterError(errorMessage(err)));
    }
  });

  // Deep-link to System Settings → Privacy & Security → App Management
  // so the `blocked-app-management` banner can offer a one-click fix.
  // Registered even on non-darwin: the helper is a no-op there, so a
  // stray renderer call doesn't error.
  ipcMain.on(TOPIC_OPEN_APP_MANAGEMENT, () => {
    openAppManagementSettings();
  });

  // Pre-attach listeners on first window so that an auto-check fired
  // by electron-updater on its own schedule still surfaces to the
  // renderer. We don't call checkForUpdates() automatically here —
  // the renderer decides when to ask. Wrapped in try/catch because
  // require("electron-updater") can throw in some packaging edge
  // cases (missing assets, broken signing) — failing softly preserves
  // the rest of the app.
  if (canUpdate) {
    try {
      bootstrap();
    } catch (err) {
      broadcast({ kind: "error", message: errorMessage(err) });
    }
  }
}

function bootstrap(): void {
  if (started) return;
  started = true;
  const u = loadAutoUpdater();

  // Sideloaded / local `--dir` builds (and `.app`s built from a git checkout)
  // ship no `app-update.yml`. Synthesize the GitHub feed from the same publish
  // target electron-builder bakes into full distributables so these builds can
  // still discover + pull published releases — without this they sit idle
  // forever, since a non-git binary has no other place to learn about a new
  // version. Best-effort: a failed set just leaves the build unable to check.
  if (!hasUpdateConfig()) {
    try {
      u.setFeedURL(fallbackFeedConfig());
    } catch (err) {
      console.warn("[updater] failed to set fallback GitHub feed", err);
    }
  }

  // The in-place swap is impossible on (a) ad-hoc signed macOS builds — see
  // autoUpdateIsSafe — and (b) Linux deb/rpm packages (system-owned files
  // electron-updater can't replace). In both cases we must NOT download or
  // stage an install: doing so only strands the user on a half-applied update.
  // Leaving autoDownload off still lets `update-available` fire (handled
  // below), which drives the manual-download prompt. Always true off-darwin for
  // AppImage and on genuinely Developer ID signed macOS builds.
  const allowSelfUpdate = autoUpdateIsSafe() && !isUnsupportedLinuxPackage();
  // Never download unprompted, even on the paths that CAN self-install. The
  // renderer shows "update available" and calls TOPIC_DOWNLOAD on consent, so
  // the user is never surprised by a few-hundred-MB background fetch.
  // `autoInstallOnAppQuit` still tracks `allowSelfUpdate`: if the user picks
  // "Later" after staging, quitting finishes the job for free.
  u.autoDownload = false;
  u.autoInstallOnAppQuit = allowSelfUpdate;
  // Logs go to the OS-specific log path; users can inspect via
  // /api/doctor or by opening the file directly.
  u.logger = {
    info: (...args: unknown[]) => console.log("[updater]", ...args),
    warn: (...args: unknown[]) => console.warn("[updater]", ...args),
    error: (...args: unknown[]) => console.error("[updater]", ...args),
    debug: (...args: unknown[]) => console.debug("[updater]", ...args),
  };

  u.on("checking-for-update", () => broadcast({ kind: "checking" }));
  u.on("update-available", (info) => {
    const tag = (info as { tag?: string }).tag;
    const label = releaseLabel({ version: info.version, tag });
    if (isUnsupportedLinuxPackage()) {
      // Linux deb/rpm — electron-updater can't swap a system package in place.
      // Point the user at Releases to install the new .deb/.rpm themselves.
      broadcast({ kind: "manual-download", version: label, url: RELEASES_URL });
      return;
    }
    if (!autoUpdateIsSafe()) {
      // Ad-hoc / unsigned macOS build — Squirrel.Mac would reject the swap
      // post-quit. Instead of dead-ending at a "download the DMG yourself"
      // prompt, run our OWN download + extract + in-place swap + relaunch
      // (no signing required). `startMacSelfReplace` falls back to the
      // manual-download banner if any step fails.
      if (process.platform === "darwin") {
        // Park it — the renderer's update modal drives the actual fetch via
        // TOPIC_DOWNLOAD once the user says go.
        const parsed = parseReleaseTag(tag);
        offerMacUpdate({
          label,
          // electron-updater's GitHub provider resolves the REAL tag and
          // exposes it as `GithubUpdateInfo.tag`; it is not always `v<version>`
          // (our auto-tag adds a fourth rebuild component). Use it verbatim.
          tag,
          targetVersion: info.version,
          targetRelease: parsed && parsed.version === info.version ? parsed.release : null,
          files: info.files as ReleaseFile[],
        });
        return;
      }
      broadcast({ kind: "manual-download", version: label, url: RELEASES_URL });
      return;
    }
    broadcast({ kind: "available", version: label, size: updateDownloadSize(info.files as ReleaseFile[]) });
  });
  u.on("update-not-available", (info) => {
    // electron-updater compares semver only, so `v0.3.289.1` looks identical
    // to a running `v0.3.289.0`. Check the release counter ourselves.
    const rerelease = detectSameVersionRerelease({
      currentVersion: app.getVersion(),
      currentRelease: runningRelease(),
      latestVersion: info?.version,
      latestTag: (info as { tag?: string } | undefined)?.tag,
      installed: readInstalledRelease(),
    });
    if (rerelease) {
      offerRerelease(rerelease, (info?.files ?? []) as ReleaseFile[]);
      return;
    }
    broadcast({ kind: "up-to-date", version: buildLabel(app.getVersion(), runningRelease()) });
  });
  u.on("download-progress", (p) =>
    broadcast({ kind: "downloading", percent: Math.round(p.percent) }),
  );
  u.on("update-downloaded", (info) => {
    // Persist FIRST so a synchronous broadcast → "Restart now" click
    // can't race the disk write and let a swap failure go undetected.
    const tag = (info as { tag?: string }).tag;
    const parsed = parseReleaseTag(tag);
    persistPendingUpdate({
      version: info.version,
      release: parsed && parsed.version === info.version ? parsed.release : null,
      tag,
    });
    broadcast({ kind: "downloaded", version: releaseLabel({ version: info.version, tag }) });
  });
  // The autoUpdater's scheduled/event-path errors bypass the
  // checkForUpdates().catch above, so apply the same classification here.
  u.on("error", (err) => broadcast(classifyCheckFailure(errorMessage(err))));
}

/**
 * Surface a same-version re-release that electron-updater filtered out.
 *
 * macOS installs it through our own download + swap (`startMacSelfReplace`),
 * which doesn't care about semver and works for ad-hoc and signed builds
 * alike. electron-updater itself can't: it only remembers the release for
 * `downloadUpdate()` when its own check said "available". Everywhere else
 * (Linux AppImage/deb/rpm, Windows) points at the Releases page.
 */
/** Byte size of the macOS zip we'd download, when the feed reports it. */
function updateDownloadSize(files: ReleaseFile[] | undefined): number | undefined {
  if (process.platform !== "darwin" || !files) return undefined;
  const size = pickMacZip(files, process.arch)?.size;
  return typeof size === "number" && size > 0 ? size : undefined;
}

function offerRerelease(r: Rerelease, files: ReleaseFile[]): void {
  if (process.platform === "darwin") {
    offerMacUpdate({
      label: r.label,
      tag: r.tag,
      targetVersion: r.version,
      targetRelease: r.release,
      files,
    });
    return;
  }
  broadcast({ kind: "manual-download", version: r.label, url: RELEASES_URL });
}

/**
 * Park a macOS update for the renderer's consent prompt and announce it.
 *
 * The one wrinkle is `resumeDownloadAfterRecheck`: when this announcement is
 * the result of a re-check we ran *ourselves* to recover from a stale-tag 404,
 * the user already pressed Download once. Asking a second time would be a
 * confusing regression, so we consume the parked update and resume the fetch
 * immediately — now against the freshly resolved tag, with the sha512/size from
 * that release's manifest rather than the superseded one's.
 */
function offerMacUpdate(target: MacUpdateTarget & { files?: ReleaseFile[] }): void {
  pendingMacUpdate = target;
  broadcast({ kind: "available", version: target.label, size: updateDownloadSize(target.files) });
  if (!resumeDownloadAfterRecheck) return;
  resumeDownloadAfterRecheck = false;
  pendingMacUpdate = null;
  void startMacSelfReplace(target);
}

/**
 * Recover from "the asset isn't at that tag."
 *
 * The feed's manifest and the tag its assets live under are resolved
 * separately, so they can disagree — most easily when a check lands between
 * two releases of the same version (our auto-tag mints `v0.3.318.0` then
 * `v0.3.318.1` for one `0.3.318`), or when `GithubUpdateInfo.tag` is missing
 * and we fall back to `v<version>`, a tag that never exists in this repo.
 * Either way the download 404s and the old code dead-ended at the
 * "drag it into Applications" banner until the app was restarted.
 *
 * Rather than retry the same manifest against a different tag — whose zip may
 * differ byte-for-byte and would then fail the checksum — re-run the whole
 * check so the correct manifest is fetched for the correct tag.
 *
 * Returns true when a recovery check has taken ownership of the flow; false
 * when the caller should fail through to the manual-download banner.
 */
async function recheckAfterMissingAsset(message: string, attemptedTag: string): Promise<boolean> {
  if (!isMissingAssetError(message)) return false;
  if (staleTagRetryUsed) return false;
  const latest = await resolveLatestReleaseTag();
  if (!latest || sameReleaseTag(latest, attemptedTag)) return false;
  staleTagRetryUsed = true;
  resumeDownloadAfterRecheck = true;
  console.warn(
    `[updater] ${message} for tag ${attemptedTag}; re-checking against ${latest}`,
  );
  broadcast({ kind: "checking" });
  try {
    await loadAutoUpdater().checkForUpdates();
  } catch (err) {
    resumeDownloadAfterRecheck = false;
    console.warn("[updater] recovery re-check failed:", errorMessage(err));
    return false;
  }
  // `update-available` / `update-not-available` fire synchronously inside the
  // check, so a flag still set here means nothing picked the update back up
  // (feed now says we're current). Hand back to the manual-download fallback.
  if (resumeDownloadAfterRecheck) {
    resumeDownloadAfterRecheck = false;
    return false;
  }
  return true;
}

/**
 * The real tag of the newest published release, via the same endpoint
 * electron-updater's GitHubProvider uses (`/releases/latest` with a JSON
 * Accept header). Null on any failure — callers treat that as "can't recover".
 */
async function resolveLatestReleaseTag(): Promise<string | null> {
  try {
    const body = await fetchText(
      `https://github.com/${RELEASE_OWNER}/${RELEASE_REPO}/releases/latest`,
      { Accept: "application/json" },
    );
    return latestTagFromReleasesJson(body);
  } catch (err) {
    console.warn("[updater] could not resolve latest release tag:", errorMessage(err));
    return null;
  }
}

/** GET `url` as UTF-8 text through Electron's `net` (system proxy + redirects). */
function fetchText(url: string, headers: Record<string, string> = {}): Promise<string> {
  return new Promise((resolve, reject) => {
    const req = net.request(url);
    for (const [key, value] of Object.entries(headers)) req.setHeader(key, value);
    req.on("response", (res) => {
      const status = res.statusCode ?? 0;
      if (status !== 200) {
        reject(new Error(`HTTP ${status}`));
        return;
      }
      let body = "";
      res.on("data", (chunk: Buffer) => {
        body += chunk.toString("utf8");
      });
      res.on("end", () => resolve(body));
      res.on("error", (e: Error) => reject(e));
    });
    req.on("error", reject);
    req.end();
  });
}

/**
 * macOS custom self-replace, step 1: download the new build's zip and stage it.
 *
 * Runs on ad-hoc/unsigned darwin builds where Squirrel.Mac can't swap. Drives
 * the same `downloading` → `downloaded` renderer states the signed path uses, so
 * the banner and settings card need no special case. Any failure falls back to
 * the manual-download prompt — the user can still grab the DMG.
 */
async function startMacSelfReplace(info: MacUpdateTarget & { files?: ReleaseFile[] }): Promise<void> {
  const asset = pickMacZip(info.files ?? [], process.arch);
  if (!asset) {
    broadcast({ kind: "manual-download", version: info.label, url: RELEASES_URL });
    return;
  }
  const attemptedTag = info.tag ?? info.targetVersion;
  const url = releaseAssetUrl(RELEASE_OWNER, RELEASE_REPO, attemptedTag, asset.url);
  const tmp = app.getPath("temp");
  const zipPath = path.join(tmp, `claudius-update-${info.label}.zip`);
  const extractDir = path.join(tmp, `claudius-update-${info.label}`);
  selfReplaceInFlight += 1;
  try {
    broadcast({ kind: "downloading", percent: 0 });
    try {
      await downloadFile(url, zipPath, asset.size, (pct) =>
        broadcast({ kind: "downloading", percent: pct }),
      );
    } catch (err) {
      // The asset isn't at the tag we asked for — usually a check that raced a
      // re-release, or a tag we had to guess from the version. Re-resolve and
      // run the whole check again rather than dead-ending on the manual banner.
      if (await recheckAfterMissingAsset(errorMessage(err), attemptedTag)) return;
      throw err;
    }

    // Integrity check (TLS already covers transport; this catches truncation /
    // a mismatched feed). Skip only if the feed didn't record a digest.
    if (asset.sha512) {
      const got = sha512Base64(fs.readFileSync(zipPath));
      if (got !== asset.sha512) throw new Error("downloaded update failed checksum verification");
    }

    // Unpack + stage. Surfaced as its own `installing` status because ditto on
    // a ~370 MB bundle runs for a while, and a progress bar frozen at 100%
    // looks like a hang.
    broadcast({ kind: "installing", version: info.label });

    // `ditto -x -k` is the macOS-correct unzip — preserves the .app bundle
    // (symlinks, perms, signature structure) which `unzip` mangles.
    fs.rmSync(extractDir, { recursive: true, force: true });
    fs.mkdirSync(extractDir, { recursive: true });
    const dit = spawnSync("/usr/bin/ditto", ["-x", "-k", zipPath, extractDir], { encoding: "utf8" });
    if (dit.status !== 0) throw new Error(`ditto extract failed: ${dit.stderr || dit.status}`);

    const appName = fs.readdirSync(extractDir).find((e) => e.endsWith(".app"));
    if (!appName) throw new Error("no .app found inside the update archive");
    const newAppPath = path.join(extractDir, appName);
    // Strip any quarantine now so the post-quit relaunch isn't Gatekeeper-blocked.
    spawnSync("/usr/bin/xattr", ["-cr", newAppPath]);

    customStaged = {
      label: info.label,
      tag: info.tag,
      targetVersion: info.targetVersion,
      targetRelease: info.targetRelease,
      newAppPath,
    };
    broadcast({ kind: "downloaded", version: info.label });
    // This update is staged; give the next one a fresh retry budget.
    staleTagRetryUsed = false;
  } catch (err) {
    customStaged = null;
    console.warn("[updater] mac self-replace download failed:", errorMessage(err));
    broadcast({ kind: "manual-download", version: info.label, url: RELEASES_URL });
  } finally {
    selfReplaceInFlight -= 1;
  }
}

/**
 * Download `url` to `dest`, reporting integer percent. Uses Electron's `net`
 * (honours system proxy + follows the GitHub→CDN redirect automatically).
 */
function downloadFile(
  url: string,
  dest: string,
  expectedSize: number | undefined,
  onProgress: (pct: number) => void,
): Promise<void> {
  return new Promise((resolve, reject) => {
    const req = net.request(url);
    req.on("response", (res) => {
      const status = res.statusCode ?? 0;
      if (status !== 200) {
        reject(new Error(`download HTTP ${status}`));
        return;
      }
      const header = res.headers["content-length"];
      const fromHeader = Array.isArray(header) ? Number(header[0]) : Number(header);
      const total = expectedSize || (Number.isFinite(fromHeader) ? fromHeader : 0);
      const out = fs.createWriteStream(dest);
      let received = 0;
      res.on("data", (chunk: Buffer) => {
        received += chunk.length;
        out.write(chunk);
        if (total > 0) onProgress(Math.min(99, Math.round((received / total) * 100)));
      });
      res.on("end", () => out.end(() => resolve()));
      res.on("error", (e: Error) => {
        out.destroy();
        reject(e);
      });
    });
    req.on("error", reject);
    req.end();
  });
}

/**
 * macOS custom self-replace, step 2: swap the staged bundle in place + relaunch.
 *
 * Writes a detached helper script that waits for us to exit, swaps the bundle,
 * de-quarantines it, and reopens the app — then we quit. We persist the
 * post-quit marker first so the existing `detectPostQuitSwapFailure` check
 * surfaces a `blocked-app-management` banner on next launch if macOS denied the
 * bundle replacement.
 */
function applyCustomStaged(): void {
  if (!customStaged) return;
  const target = appBundleFromExecPath(app.getPath("exe"));
  if (!target) {
    // Not running from a .app bundle (shouldn't happen in a packaged build) —
    // fall back to the Releases page.
    broadcast({ kind: "manual-download", version: customStaged.label, url: RELEASES_URL });
    return;
  }
  try {
    const logPath = path.join(app.getPath("userData"), "claudius-self-replace.log");
    const script = buildSwapScript({
      pid: process.pid,
      newApp: customStaged.newAppPath,
      targetApp: target,
      logPath,
    });
    const scriptPath = path.join(app.getPath("temp"), `claudius-swap-${customStaged.label}.sh`);
    fs.writeFileSync(scriptPath, script, { mode: 0o755 });
    // Reuse the post-quit-swap-failure detector: if the swap is blocked (App
    // Management), next launch is still on the old build and we surface it.
    // The release counter + bundle inode let it judge same-version
    // re-releases too, where the semver alone can't tell.
    let bundleIno: number | null = null;
    try {
      bundleIno = fs.statSync(target).ino;
    } catch {
      bundleIno = null;
    }
    persistPendingUpdate({
      version: customStaged.targetVersion,
      release: customStaged.targetRelease,
      tag: customStaged.tag,
      bundleIno,
    });
    const child = spawn("/bin/bash", [scriptPath], { detached: true, stdio: "ignore" });
    child.unref();
    // Give the helper a beat to start its wait loop, then quit so it can swap.
    setTimeout(() => app.quit(), 250);
  } catch (err) {
    broadcast(classifyUpdaterError(errorMessage(err)));
  }
}

/**
 * Classify a failed update CHECK (both the `checkForUpdates()` rejection and
 * the autoUpdater `error` event route through here so they can't drift).
 *
 * Order matters:
 *   1. Transient (network / GitHub 5xx / 429) → `offline`. FIRST, because a 5xx
 *      on the manifest fetch is rethrown raw by electron-updater with the
 *      manifest URL (`…/latest-mac.yml`) in its text — checked later, that
 *      would be misread as a missing manifest and blame the release pipeline.
 *   2. Missing remote manifest → `feed-unavailable` (a real pipeline failure).
 *   3. Absent local feed config → `idle`.
 *   4. Everything else → `classifyUpdaterError`.
 *
 * Classification runs on the message with electron-updater's embedded
 * `releases.atom` dump stripped (see `stripEmbeddedFeed`), and that stripped
 * text is what the status carries. Exported for unit tests.
 */
export function classifyCheckFailure(raw: string): Status {
  const msg = stripEmbeddedFeed(raw);
  if (isTransientNetworkError(msg)) return { kind: "offline", message: msg };
  if (isMissingReleaseManifest(msg)) return { kind: "feed-unavailable", message: msg };
  if (isBenignNoFeedError(msg)) return { kind: "idle" };
  return classifyUpdaterError(msg);
}

/**
 * electron-updater's GitHub provider wraps any failure while resolving the
 * latest tag as `Cannot parse releases feed: <inner>,\nXML:\n<whole feed>`. The
 * feed carries the last ~10 release titles (= commit subjects), so free text
 * like "fix(release): stop clobbering latest-mac.yml" would otherwise steer the
 * regex classifiers below — and it's ~5 KB of noise in the diagnostic tooltip.
 * Exported for unit tests.
 */
export function stripEmbeddedFeed(msg: string): string {
  const at = msg.search(/,\s*XML:\s*</);
  return at === -1 ? msg : msg.slice(0, at);
}

/**
 * A published release exists but its update manifest (`latest-mac.yml` /
 * `latest-linux.yml` / `latest-win.yml`) is missing: electron-updater's GitHub
 * provider resolves the newest tag from `releases.atom`, then 404s fetching the
 * manifest. That is a release-pipeline failure (the `macos-manifest-merge` job
 * in release.yml died), NOT "nothing to update" — from v0.3.259.0 to v0.3.268.2
 * every release shipped without `latest-mac.yml`, and because this case used
 * to be folded into `isBenignNoFeedError` → `idle`, every client showed
 * "You're on the latest version" for a week. Surface it as `feed-unavailable`
 * so the breakage is visible. Exported for unit tests.
 */
export function isMissingReleaseManifest(msg: string): boolean {
  return /cannot find .* in the latest release|latest-(?:linux|mac|win)\.yml|HttpError: 404/i.test(
    msg,
  );
}

/**
 * Transient failures that say nothing about whether a release exists:
 *   - connectivity, as reported by Chromium's net stack (the `net::ERR_*`
 *     family, since electron-updater fetches through `electron.net`) and by
 *     Node's socket layer;
 *   - GitHub itself having a bad moment — a 5xx from its edge (`504 Gateway
 *     Time-out` on `/releases/latest` is the one seen in the wild) or a 429.
 *     These arrive as `HttpError: 5xx …` (wrapped by electron-updater, or a raw
 *     HttpError normalized to that prefix by `errorMessage`), or as the
 *     downloader's `Cannot download "…", status 503: …`.
 *
 * electron-updater wraps all of these in its own "please ensure a production
 * release exists" text, which sent users hunting for a broken release pipeline
 * when their wifi had changed networks mid-check, or GitHub had hiccupped.
 */
export function isTransientNetworkError(msg: string): boolean {
  return (
    /net::ERR_(?:NETWORK_CHANGED|INTERNET_DISCONNECTED|NAME_NOT_RESOLVED|NAME_RESOLUTION_FAILED|CONNECTION_(?:RESET|REFUSED|TIMED_OUT|CLOSED|ABORTED)|TIMED_OUT|ADDRESS_UNREACHABLE|PROXY_CONNECTION_FAILED|NETWORK_IO_SUSPENDED)/i.test(
      msg,
    ) ||
    /\b(?:ENOTFOUND|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN|ENETUNREACH|ENETDOWN|EHOSTUNREACH)\b/i.test(
      msg,
    ) ||
    /getaddrinfo|socket hang up|network timeout|request timed out/i.test(msg) ||
    /\bHttpError: (?:5\d\d|429)\b|\bstatus (?:5\d\d|429):/i.test(msg)
  );
}

/**
 * Genuinely "nothing to update from": no LOCAL feed config at all
 * (`app-update.yml` absent / ENOENT on a resource). Settles to `idle`. Must be
 * consulted AFTER `isMissingReleaseManifest` — a remote 404 is never benign.
 * Exported for unit tests.
 */
export function isBenignNoFeedError(msg: string): boolean {
  return /app-update\.yml|ENOENT/i.test(msg);
}

function errorMessage(err: unknown): string {
  // A raw builder-util-runtime HttpError's `.message` is just `504 "method: …"`
  // — the `HttpError:` prefix only appears when electron-updater wraps it (it
  // interpolates `e.stack`). Normalize so `isTransientNetworkError` /
  // `isMissingReleaseManifest` see one shape either way.
  if (err instanceof Error && err.name === "HttpError" && !err.message.startsWith("HttpError")) {
    return `HttpError: ${err.message}`;
  }
  if (err instanceof Error) return err.message;
  if (typeof err === "string") return err;
  try {
    return JSON.stringify(err);
  } catch {
    return "unknown updater error";
  }
}
