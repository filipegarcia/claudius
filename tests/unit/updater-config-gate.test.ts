/**
 * Updater feed-config gate.
 *
 * `electron-updater` reads `app-update.yml` from `process.resourcesPath`.
 * Local `--dir` packages are `app.isPackaged === true` but ship no such file,
 * so `checkForUpdates()` throws `ENOENT … app-update.yml` and paints a
 * permanent red "Updater error" banner. `registerUpdaterHandlers` must treat a
 * packaged-but-unconfigured build like dev: settle to `idle`, never `error`,
 * and never reach `checkForUpdates()`.
 *
 * `electron` / `electron-updater` are mocked (vitest runs under plain Node);
 * `node:fs` is mocked so we can toggle the presence of `app-update.yml`.
 */
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

const send = vi.fn();
const ipcHandlers = new Map<string, (...args: unknown[]) => void>();
const checkForUpdates = vi.fn(() => Promise.resolve(null));
// Toggled per-test to exercise the dev (unpackaged) vs packaged arming gate.
let appIsPackaged = true;

vi.mock("electron", () => ({
  app: {
    get isPackaged() {
      return appIsPackaged;
    },
    // Used by the post-quit swap-failure detector to compare against the
    // persisted target. The tests inject `currentVersion` directly so this
    // value is incidental — but updater.ts reads it at the production call
    // site, so the mock must expose something.
    getVersion: () => "0.0.0-test",
    getPath: (key: string) => (key === "userData" ? "/tmp" : "/tmp"),
  },
  BrowserWindow: {
    getAllWindows: () => [{ isDestroyed: () => false, webContents: { send } }],
  },
  ipcMain: {
    on: (topic: string, handler: (...args: unknown[]) => void) => {
      ipcHandlers.set(topic, handler);
    },
  },
  // App Management → Settings deep link uses shell.openExternal; the
  // config-gate tests don't exercise that handler but updater.ts imports
  // `shell` at module top, so the mock must expose it.
  shell: { openExternal: vi.fn(() => Promise.resolve()) },
}));

vi.mock("electron-updater", () => ({
  autoUpdater: {
    autoDownload: false,
    autoInstallOnAppQuit: false,
    logger: null,
    on: vi.fn(),
    checkForUpdates,
    quitAndInstall: vi.fn(),
    setFeedURL: vi.fn(),
  },
}));

let updateConfigPresent = false;
vi.mock("node:fs", () => ({
  default: { existsSync: () => updateConfigPresent },
}));

beforeEach(() => {
  // `process.resourcesPath` is typed read-only; cast to override it for the
  // test (the updater config gate reads it to locate bundled resources).
  (process as unknown as { resourcesPath: string }).resourcesPath = "/tmp/fake-resources";
  appIsPackaged = true;
  send.mockClear();
  checkForUpdates.mockClear();
  ipcHandlers.clear();
});

afterEach(() => {
  vi.resetModules();
});

async function loadAndRegister() {
  const mod = await import("@/electron/ipc/updater");
  mod.registerUpdaterHandlers();
}

describe("updater arming gate (IPC)", () => {
  test("unpackaged dev electron → check broadcasts idle, never error, never calls checkForUpdates", async () => {
    appIsPackaged = false;
    updateConfigPresent = false;
    await loadAndRegister();

    const check = ipcHandlers.get("updater:check");
    expect(check).toBeTypeOf("function");
    check!();

    expect(send).toHaveBeenCalledWith("updater:status", { kind: "idle" });
    expect(send).not.toHaveBeenCalledWith(
      "updater:status",
      expect.objectContaining({ kind: "error" }),
    );
    expect(checkForUpdates).not.toHaveBeenCalled();
  });

  // NOTE: the *packaged* check paths (with or without app-update.yml) defer to
  // `electron-updater`, which the module pulls in via a lazy CommonJS
  // `require(...)` that bypasses vitest's `vi.mock`. Exercising them here would
  // instantiate the real `MacUpdater`/`AppImageUpdater` against a stubbed
  // Electron `app` and crash on version probing — not a useful unit-level
  // assertion. The arming + fallback-feed + linux decisions are pure functions,
  // tested directly below; the wired-up paths are exercised by the packaged
  // smoke build.
});

describe("updaterArming (arm + fallback-feed decision)", () => {
  test("unpackaged dev electron → not armed", async () => {
    const { updaterArming } = await import("@/electron/ipc/updater");
    expect(updaterArming({ isPackaged: false, hasConfig: false })).toEqual({
      arm: false,
      useFallbackFeed: false,
    });
    // A stray app-update.yml in dev still shouldn't arm.
    expect(updaterArming({ isPackaged: false, hasConfig: true }).arm).toBe(false);
  });

  test("packaged full distributable (has app-update.yml) → armed, real feed", async () => {
    const { updaterArming } = await import("@/electron/ipc/updater");
    expect(updaterArming({ isPackaged: true, hasConfig: true })).toEqual({
      arm: true,
      useFallbackFeed: false,
    });
  });

  test("packaged sideloaded / --dir build (no app-update.yml) → armed, fallback feed", async () => {
    const { updaterArming } = await import("@/electron/ipc/updater");
    expect(updaterArming({ isPackaged: true, hasConfig: false })).toEqual({
      arm: true,
      useFallbackFeed: true,
    });
  });
});

describe("fallbackFeedConfig", () => {
  test("mirrors the electron-builder.yml publish target", async () => {
    const { fallbackFeedConfig } = await import("@/electron/ipc/updater");
    expect(fallbackFeedConfig()).toEqual({
      provider: "github",
      owner: "filipegarcia",
      repo: "claudius",
    });
  });
});

describe("linuxNeedsManualDownload (deb/rpm vs AppImage)", () => {
  test("linux system package (no $APPIMAGE) → manual download", async () => {
    const { linuxNeedsManualDownload } = await import("@/electron/ipc/updater");
    expect(linuxNeedsManualDownload({ platform: "linux", isAppImage: false })).toBe(true);
  });

  test("linux AppImage → self-update (no manual download)", async () => {
    const { linuxNeedsManualDownload } = await import("@/electron/ipc/updater");
    expect(linuxNeedsManualDownload({ platform: "linux", isAppImage: true })).toBe(false);
  });

  test("macOS and Windows are never gated by this predicate", async () => {
    const { linuxNeedsManualDownload } = await import("@/electron/ipc/updater");
    expect(linuxNeedsManualDownload({ platform: "darwin", isAppImage: false })).toBe(false);
    expect(linuxNeedsManualDownload({ platform: "win32", isAppImage: false })).toBe(false);
  });
});

describe("updater App Management classifier", () => {
  const originalPlatform = process.platform;
  function setPlatform(p: NodeJS.Platform): void {
    Object.defineProperty(process, "platform", { value: p, configurable: true });
  }
  afterEach(() => {
    setPlatform(originalPlatform);
  });

  // Test classifyUpdaterError directly — the IPC-level integration path
  // routes through a lazy `require("electron-updater")` that bypasses
  // vi.mock (see note on the config-gate describe block above), so an
  // end-to-end assertion would fight the module system. The classifier
  // is the only piece of logic that meaningfully changes between the
  // two error variants; exporting + testing it directly is honest.
  // The exact string electron-updater surfaced when the user's wifi changed
  // mid-check. Its wrapper text ("please ensure a production release exists")
  // pointed at a broken release pipeline; the real cause was a dropped socket.
  const REAL_WORLD_NETWORK_CHANGED =
    "Cannot parse releases feed: Error: Unable to find latest version on GitHub " +
    "(https://github.com/filipegarcia/claudius/releases/latest), please ensure a " +
    "production release exists: Error: net::ERR_NETWORK_CHANGED at " +
    "SimpleURLLoaderWrapper.<anonymous> (node:electron/js2c/browser_init:2:81181)";

  test("transient network failure → offline, not a red error", async () => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(classifyUpdaterError(REAL_WORLD_NETWORK_CHANGED).kind).toBe("offline");
  });

  test.each([
    "net::ERR_INTERNET_DISCONNECTED",
    "net::ERR_NAME_NOT_RESOLVED",
    "net::ERR_CONNECTION_RESET",
    "net::ERR_CONNECTION_TIMED_OUT",
    "net::ERR_PROXY_CONNECTION_FAILED",
    "getaddrinfo ENOTFOUND github.com",
    "connect ECONNREFUSED 140.82.121.4:443",
    "socket hang up",
  ])("connectivity failure %s → offline", async (msg) => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(classifyUpdaterError(msg).kind).toBe("offline");
  });

  test("a genuine permission denial is still blocked-app-management", async () => {
    // Guard the ordering: the network check runs first, so it must not
    // swallow the macOS App Management case.
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(
      classifyUpdaterError("EPERM: operation not permitted, rename '/Applications/Claudius.app'")
        .kind,
    ).toBe("blocked-app-management");
  });

  test("a non-network, non-permission error stays a real error", async () => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(classifyUpdaterError("update archive is corrupt").kind).toBe("error");
  });

  test("darwin EPERM → blocked-app-management", async () => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(
      classifyUpdaterError(
        "EPERM: operation not permitted, rename '/Applications/Claudius.app'",
      ),
    ).toEqual({
      kind: "blocked-app-management",
      message: expect.stringContaining("EPERM"),
    });
  });

  test("darwin EACCES → blocked-app-management", async () => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(classifyUpdaterError("EACCES: permission denied").kind).toBe(
      "blocked-app-management",
    );
  });

  test("darwin 'Operation not permitted' (no errno) → blocked-app-management", async () => {
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(
      classifyUpdaterError(
        "Could not move update bundle: Operation not permitted",
      ).kind,
    ).toBe("blocked-app-management");
  });

  test("non-darwin EPERM stays generic error (avoids false-positive remediation)", async () => {
    setPlatform("linux");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    expect(
      classifyUpdaterError("EPERM: operation not permitted").kind,
    ).toBe("error");
  });

  test("darwin network error is never mistaken for a permission denial", async () => {
    // Originally asserted `error`; a connectivity failure is now classified as
    // the retryable `offline` state instead. The load-bearing part of this test
    // is unchanged: it must NOT come back as blocked-app-management.
    setPlatform("darwin");
    const { classifyUpdaterError } = await import("@/electron/ipc/updater");
    const kind = classifyUpdaterError("net::ERR_NAME_NOT_RESOLVED github.com").kind;
    expect(kind).not.toBe("blocked-app-management");
    expect(kind).toBe("offline");
  });
});

describe("release-manifest 404 vs. benign no-feed classification", () => {
  // Regression guard for the v0.3.259.0–v0.3.268.2 outage: the manifest-merge
  // job died, no latest-mac.yml shipped, and the GitHub provider's 404 was
  // classified "benign" → idle → "You're on the latest version" on every
  // client. A missing REMOTE manifest must surface; only a missing LOCAL feed
  // config is benign.
  test("GitHub provider 'Cannot find latest-mac.yml' → missing manifest, not benign", async () => {
    const { isMissingReleaseManifest, isBenignNoFeedError } = await import(
      "@/electron/ipc/updater"
    );
    const msg =
      "Cannot find latest-mac.yml in the latest release artifacts " +
      "(https://github.com/filipegarcia/claudius/releases/download/v0.3.268.2/latest-mac.yml): " +
      "HttpError: 404 ";
    expect(isMissingReleaseManifest(msg)).toBe(true);
    expect(isBenignNoFeedError(msg)).toBe(false);
  });

  test("bare HttpError: 404 → missing manifest", async () => {
    const { isMissingReleaseManifest } = await import("@/electron/ipc/updater");
    expect(isMissingReleaseManifest("HttpError: 404 Not Found")).toBe(true);
  });

  test("local app-update.yml ENOENT → benign (idle), not a missing manifest", async () => {
    const { isMissingReleaseManifest, isBenignNoFeedError } = await import(
      "@/electron/ipc/updater"
    );
    const msg = "ENOENT: no such file or directory, open '/x/Resources/app-update.yml'";
    expect(isBenignNoFeedError(msg)).toBe(true);
    expect(isMissingReleaseManifest(msg)).toBe(false);
  });

  test("unrelated network error → neither (falls through to classifyUpdaterError)", async () => {
    const { isMissingReleaseManifest, isBenignNoFeedError } = await import(
      "@/electron/ipc/updater"
    );
    const msg = "net::ERR_NAME_NOT_RESOLVED github.com";
    expect(isMissingReleaseManifest(msg)).toBe(false);
    expect(isBenignNoFeedError(msg)).toBe(false);
  });
});

describe("classifyCheckFailure (GitHub 5xx / embedded feed / ordering)", () => {
  // Trimmed from the real error seen in v0.3.318.2: GitHub's edge 504'd on
  // /releases/latest. electron-updater wrapped it twice and appended the whole
  // releases.atom dump; the app painted it as a red error.
  const FEED_XML =
    '<?xml version="1.0" encoding="UTF-8"?>\n<feed xmlns="http://www.w3.org/2005/Atom">' +
    "<entry><title>v0.3.318.2</title><content>fix(release): stop the DMG fallback " +
    "clobbering latest-mac.yml</content></entry></feed>";
  const REAL_WORLD_GITHUB_504 =
    "Cannot parse releases feed: Error: Unable to find latest version on GitHub " +
    "(https://github.com/filipegarcia/claudius/releases/latest), please ensure a " +
    'production release exists: HttpError: 504 "method: GET url: ' +
    "https://github.com/filipegarcia/claudius/releases/latest\\n\\n Data:\\n " +
    "<html><body><h1>504 Gateway Time-out</h1>\\nThe server didn't respond in time.\\n" +
    '</body></html>\\n\\n "\nHeaders: { "x-github-edge-region": "fra" }\n' +
    "    at createHttpError (/Applications/Claudius.app/Contents/Resources/app.asar/" +
    "node_modules/electron-updater/node_modules/builder-util-runtime/out/httpExecutor.js:21:12)" +
    ",\nXML:\n" +
    FEED_XML;

  test("real-world GitHub 504 on /releases/latest → offline, not a red error", async () => {
    const { classifyCheckFailure } = await import("@/electron/ipc/updater");
    const status = classifyCheckFailure(REAL_WORLD_GITHUB_504);
    expect(status.kind).toBe("offline");
    // The ~5 KB feed dump is dropped from the diagnostic message.
    expect(status).toEqual({ kind: "offline", message: expect.not.stringContaining("<feed") });
  });

  test.each(["HttpError: 500 ", "HttpError: 502 ", "HttpError: 503 ", "HttpError: 429 "])(
    "GitHub %s → offline",
    async (code) => {
      const { classifyCheckFailure } = await import("@/electron/ipc/updater");
      expect(classifyCheckFailure(`Unable to find latest version on GitHub: ${code}"x"`).kind).toBe(
        "offline",
      );
    },
  );

  test("5xx on the manifest fetch → offline, not feed-unavailable", async () => {
    // electron-updater only wraps a manifest 404; any other status is rethrown
    // raw with the manifest URL in its text. Checked after the manifest regex,
    // the `latest-mac.yml` in that URL would blame the release pipeline.
    const { classifyCheckFailure } = await import("@/electron/ipc/updater");
    const msg =
      'HttpError: 503 "method: GET url: https://github.com/filipegarcia/claudius/' +
      'releases/download/v0.3.318.2/latest-mac.yml"';
    expect(classifyCheckFailure(msg).kind).toBe("offline");
  });

  test("release titles in the embedded feed don't steer classification", async () => {
    // Not transient, not a manifest problem — the only `latest-mac.yml` in the
    // message is inside a release title in the appended feed.
    const { classifyCheckFailure } = await import("@/electron/ipc/updater");
    const msg =
      "Cannot parse releases feed: SyntaxError: Unexpected token < in JSON,\nXML:\n" + FEED_XML;
    expect(classifyCheckFailure(msg).kind).toBe("error");
  });

  test("a real missing manifest (404) is still feed-unavailable", async () => {
    const { classifyCheckFailure } = await import("@/electron/ipc/updater");
    const msg =
      "Cannot find latest-mac.yml in the latest release artifacts " +
      "(https://github.com/filipegarcia/claudius/releases/download/v0.3.268.2/latest-mac.yml): " +
      "HttpError: 404 ";
    expect(classifyCheckFailure(msg).kind).toBe("feed-unavailable");
  });

  test("absent local app-update.yml is still idle", async () => {
    const { classifyCheckFailure } = await import("@/electron/ipc/updater");
    expect(
      classifyCheckFailure("ENOENT: no such file or directory, open '/x/app-update.yml'").kind,
    ).toBe("idle");
  });

  test("4xx other than 429 is not transient", async () => {
    const { isTransientNetworkError } = await import("@/electron/ipc/updater");
    expect(isTransientNetworkError("HttpError: 403 Forbidden")).toBe(false);
    expect(isTransientNetworkError("HttpError: 404 Not Found")).toBe(false);
  });
});

describe("isDeveloperIdSigned (auto-update safety gate)", () => {
  // The codesign dump is the only signal distinguishing a self-updatable
  // Developer ID build from an ad-hoc one that Squirrel.Mac can't swap. The
  // predicate is pure over the dump text, so we exercise it with the real
  // shapes `codesign --display --verbose=4` emits.
  test("Developer ID Application authority → safe", async () => {
    const { isDeveloperIdSigned } = await import("@/electron/ipc/updater");
    const detail = [
      "Executable=/Applications/Claudius.app/Contents/MacOS/Claudius",
      "Identifier=network.claudius.desktop",
      "Authority=Developer ID Application: Filipe Garcia (TEAMID1234)",
      "Authority=Developer ID Certification Authority",
      "Authority=Apple Root CA",
    ].join("\n");
    expect(isDeveloperIdSigned(detail)).toBe(true);
  });

  test("ad-hoc signature (no Authority chain) → unsafe", async () => {
    const { isDeveloperIdSigned } = await import("@/electron/ipc/updater");
    const detail = [
      "Executable=/Applications/Claudius.app/Contents/MacOS/Claudius",
      "Identifier=network.claudius.desktop",
      "Signature=adhoc",
      "Info.plist=not bound",
    ].join("\n");
    expect(isDeveloperIdSigned(detail)).toBe(false);
  });

  test("Mac App Store authority → unsafe (electron-updater can't drive MAS)", async () => {
    const { isDeveloperIdSigned } = await import("@/electron/ipc/updater");
    expect(
      isDeveloperIdSigned("Authority=Apple Mac OS Application Signing"),
    ).toBe(false);
  });

  test("empty / unsigned dump → unsafe", async () => {
    const { isDeveloperIdSigned } = await import("@/electron/ipc/updater");
    expect(isDeveloperIdSigned("")).toBe(false);
    expect(isDeveloperIdSigned("code object is not signed at all")).toBe(false);
  });
});

describe("detectPostQuitSwapFailure", () => {
  // Pure-function test — the production call site threads
  // process.platform/app.getVersion()/Date.now() in; we substitute
  // controlled values per case so the staleness window, version
  // comparison, and platform gate can each be exercised independently.
  const NOW = 1_700_000_000_000; // fixed instant, sidesteps clock drift
  const RECENT = NOW - 1000;

  test("darwin + downloaded but version didn't advance → blocked-app-management", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    const result = detectPostQuitSwapFailure({
      platform: "darwin",
      currentVersion: "1.0.0",
      now: NOW,
      consume: () => ({ targetVersion: "1.1.0", attemptedAt: RECENT }),
    });
    expect(result?.kind).toBe("blocked-app-management");
    expect(result?.kind === "blocked-app-management" && result.message).toMatch(/1\.1\.0/);
    expect(result?.kind === "blocked-app-management" && result.message).toMatch(/1\.0\.0/);
  });

  test("version matches → swap succeeded → null (no banner)", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "1.1.0",
        now: NOW,
        consume: () => ({ targetVersion: "1.1.0", attemptedAt: RECENT }),
      }),
    ).toBeNull();
  });

  test("no pending marker → null", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "1.0.0",
        now: NOW,
        consume: () => null,
      }),
    ).toBeNull();
  });

  test("stale marker (>14d) → null (user just never restarted)", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    const tooOld = NOW - 15 * 24 * 60 * 60 * 1000;
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "1.0.0",
        now: NOW,
        consume: () => ({ targetVersion: "1.1.0", attemptedAt: tooOld }),
      }),
    ).toBeNull();
  });

  test("non-darwin → null (Windows/Linux failure modes are different)", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "win32",
        currentVersion: "1.0.0",
        now: NOW,
        consume: () => ({ targetVersion: "1.1.0", attemptedAt: RECENT }),
      }),
    ).toBeNull();
  });
});

describe("detectPostQuitSwapFailure — same-version re-releases", () => {
  // A re-release (0.3.289.0 → 0.3.289.1) keeps the semver, so the swap check
  // also compares the release counter, with the bundle inode as tie-breaker.
  const NOW = 1_700_000_000_000;
  const RECENT = NOW - 1000;
  const pending = { targetVersion: "0.3.289", targetRelease: 1, targetTag: "v0.3.289.1", attemptedAt: RECENT };

  test("same semver but the old counter is still running → blocked-app-management", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    const result = detectPostQuitSwapFailure({
      platform: "darwin",
      currentVersion: "0.3.289",
      currentRelease: 0,
      now: NOW,
      consume: () => ({ ...pending, bundleIno: 42 }),
      currentBundleIno: 42,
    });
    expect(result?.kind).toBe("blocked-app-management");
    expect(result?.kind === "blocked-app-management" && result.message).toMatch(/0\.3\.289\.1.*0\.3\.289\.0/);
  });

  test("counter advanced → swap succeeded", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "0.3.289",
        currentRelease: 1,
        now: NOW,
        consume: () => pending,
      }),
    ).toBeNull();
  });

  test("counter disagrees but the bundle was replaced → swap succeeded (no false banner)", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "0.3.289",
        currentRelease: 0,
        currentBundleIno: 99,
        now: NOW,
        consume: () => ({ ...pending, bundleIno: 42 }),
      }),
    ).toBeNull();
  });

  test("unknown running counter falls back to the semver check", async () => {
    const { detectPostQuitSwapFailure } = await import("@/electron/ipc/updater");
    expect(
      detectPostQuitSwapFailure({
        platform: "darwin",
        currentVersion: "0.3.289",
        currentRelease: null,
        now: NOW,
        consume: () => pending,
      }),
    ).toBeNull();
  });
});
