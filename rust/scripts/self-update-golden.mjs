#!/usr/bin/env node
// Golden fixture for the native self-updater's pure halves (U19b):
// electron/ipc/release-counter.ts (parseReleaseTag, buildLabel, releaseLabel,
// detectSameVersionRerelease), electron/ipc/self-replace-mac.ts (pickMacZip,
// releaseAssetUrl, appBundleFromExecPath, sha512Base64, buildSwapScript) and
// electron/ipc/updater.ts's pure exports (classifyUpdaterError on darwin,
// linux and win32, isMissingReleaseManifest, isTransientNetworkError,
// isBenignNoFeedError, detectPostQuitSwapFailure, updaterArming), run as
// written over a table of inputs. updater.ts imports `electron` at module
// top: it gets a stub, as tests/unit/updater-config-gate.test.ts mocks it.
//
//   node rust/scripts/self-update-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir, twice; both recordings must agree byte for byte. The file is ASCII:
// every other character is a \u escape, in this script and in the fixture.
//
// Written to rust/app/crates/claudius-self-update/tests/fixtures/self_update_golden.json
// and replayed by app/crates/claudius-self-update/tests/golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-self-update/tests/fixtures/self_update_golden.json");

if (!process.env.SELF_UPDATE_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "self-update-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", SELF_UPDATE_GOLDEN_CHILD: root },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  console.log(`wrote ${out.slice(repo.length + 1)} (stable): ${Object.keys(fixture).join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.SELF_UPDATE_GOLDEN_CHILD;

// The stub `electron`: updater.ts only touches it inside its handlers, none
// of which the recorder calls.
const stub = `
export const app = { isPackaged: false, getVersion: () => "0.0.0-test", getPath: () => "/nonexistent" };
export const BrowserWindow = { getAllWindows: () => [] };
export const ipcMain = { on: () => {} };
export const net = {};
export const shell = { openExternal: async () => {} };
`;
const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const STUB = ${JSON.stringify(`data:text/javascript,${encodeURIComponent(stub)}`)};
export async function resolve(spec, ctx, next) {
  if (spec === "electron") return { url: STUB, shortCircuit: true };
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  return next(s, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const rc = await import(join(repo, "electron/ipc/release-counter.ts"));
const sr = await import(join(repo, "electron/ipc/self-replace-mac.ts"));
const up = await import(join(repo, "electron/ipc/updater.ts"));

/** A JS number as `String(n)` prints it (JSON has no Infinity), or null. */
const num = (n) => (n === null || n === undefined ? null : String(n));

// ---- release-counter.ts ---------------------------------------------------

const HUGE = "9".repeat(400);
const tags = [
  "v0.3.289.1",
  "0.3.289.12",
  "v0.3.290",
  "",
  "latest",
  "v0.3",
  "v0.3.289-beta.1",
  "v0.3.289.1.2",
  null,
  "  v1.2.3.4  ",
  "\tv1.2.3\n",
  "\u00a0v1.2.3\u00a0",
  "\ufeffv1.2.3",
  "\u2028v1.2.3\u3000",
  "\u0085v1.2.3",
  "V1.2.3",
  "vv1.2.3",
  "v1.2.3.007",
  "v01.002.0003.4",
  "v1.2.3.99999999999999999999",
  `v1.2.3.${HUGE}`,
  "v1.2.3.",
  "v1.2.3.-1",
  "v1.2.3.+1",
  "v1.2.3.1e3",
  "v\u0661.2.3",
  "v1.2.3\n.4",
  "v 1.2.3",
  ".1.2.3",
  "1..2.3",
];
const parseReleaseTag = tags.map((tag) => {
  const p = rc.parseReleaseTag(tag);
  return { tag, parsed: p === null ? null : { version: p.version, release: num(p.release) } };
});

const buildLabel = [
  ["0.3.289", 1],
  ["0.3.289", null],
  ["0.3.289", 0],
  ["1.2.3", 1e21],
  ["1.2.3", 123456789012345680000],
  ["1.2.3", 2 ** 53 + 2],
  ["x", 1.5],
  ["", 7],
].map(([version, release]) => ({ version, release, label: rc.buildLabel(version, release) }));

const releaseLabel = [
  { version: "0.3.290", tag: "v0.3.290.0" },
  { version: "0.3.290", tag: "v0.3.289.4" },
  { version: "0.3.290" },
  { version: "0.3.290", tag: "v0.3.290" },
  { version: "0.3.290", tag: "garbage" },
  { version: "0.3.290", tag: " v0.3.290.7 " },
  { version: "0.3.290", tag: "0.3.290.7" },
  { version: "0.3.290", tag: "v0.3.290.007" },
  { version: "0.3.290", tag: "" },
  { version: "v0.3.290", tag: "v0.3.290.1" },
].map((info) => ({ version: info.version, tag: info.tag ?? null, label: rc.releaseLabel(info) }));

const base = {
  currentVersion: "0.3.289",
  currentRelease: 0,
  latestVersion: "0.3.289",
  latestTag: "v0.3.289.1",
  installed: null,
};
const rereleaseCases = [
  {},
  { currentRelease: 1 },
  { currentRelease: 2 },
  { currentRelease: null },
  { latestVersion: "0.3.290", latestTag: "v0.3.290.0" },
  { latestTag: "v0.3.288.5" },
  { latestTag: "v0.3.289" },
  // No counter on the tag: nothing, even against a counter below any tag's.
  { currentRelease: -1, latestTag: "v0.3.289" },
  { latestTag: null },
  { latestTag: "" },
  { latestVersion: null },
  { installed: { tag: "v0.3.289.1", version: "0.3.289" } },
  { latestTag: "v0.3.289.2", installed: { tag: "v0.3.289.1", version: "0.3.289" } },
  { installed: { tag: "v0.3.289.1", version: "0.3.288" } },
  { installed: { tag: "v0.3.289.0", version: "0.3.289" } },
  { latestTag: "v0.3.289.01" },
  { latestTag: " v0.3.289.3 " },
  { latestTag: "0.3.289.4" },
  { latestTag: "v0.3.289.0" },
  { currentRelease: 0.5 },
  { latestTag: "v0.3.289.99999999999999999999" },
  { latestTag: `v0.3.289.${HUGE}` },
  { currentRelease: 1e20, latestTag: "v0.3.289.100000000000000000001" },
  { currentVersion: "0.3.290", latestVersion: "0.3.290", latestTag: "v0.3.289.9" },
];
const detectSameVersionRerelease = rereleaseCases.map((c) => {
  const input = { ...base, ...c };
  const r = rc.detectSameVersionRerelease({
    ...input,
    latestVersion: input.latestVersion ?? undefined,
    latestTag: input.latestTag ?? undefined,
  });
  return {
    input,
    result: r === null ? null : { tag: r.tag, version: r.version, release: num(r.release), label: r.label },
  };
});

// ---- self-replace-mac.ts --------------------------------------------------

const fileLists = [
  [
    { url: "Claudius-1.2.3-mac-arm64.zip", sha512: "a", size: 1 },
    { url: "Claudius-1.2.3-mac-x64.zip", sha512: "b", size: 2 },
    { url: "Claudius-1.2.3-mac-arm64.dmg", sha512: "c", size: 3 },
  ],
  [{ url: "Claudius_1.2.3_arm64.zip" }, { url: "Claudius_1.2.3_x64.zip" }],
  [{ url: "Claudius.dmg" }],
  [],
  [
    { url: "Claudius-1.2.3-mac-universal.zip" },
    { url: "Claudius-1.2.3-mac-x64.ZIP" },
    { url: "Claudius-1.2.3-mac-x64.zip.blockmap" },
  ],
  [{ url: "Claudius-1.2.3-mac-x64-arm64.zip" }, { url: "Claudius-1.2.3-arm64.x64.zip" }],
  [{ url: "Claudius-1.2.3-mac-arm.zip" }, { url: "Claudius-1.2.3-mac-arm64.zip" }],
  [{ url: "latest-mac.yml" }, { url: "Claudius-1.2.3-mac-x64.zip" }, { url: "Claudius-1.2.3-mac-arm64.zip" }],
  [
    { url: "Claudius-1.2.3-mac-arm64e.zip" },
    { url: "Claudius-1.2.3-mac-arm64.zip" },
    { url: "Claudius_x64e.zip" },
    { url: "Claudius_x64.zip" },
  ],
];
const arches = ["arm64", "x64", "ia32", "arm", ""];
const pickMacZip = fileLists.map((files) => ({
  files,
  picked: Object.fromEntries(
    arches.map((arch) => {
      const f = sr.pickMacZip(files, arch);
      return [arch, f === null ? null : files.indexOf(f)];
    }),
  ),
}));

const releaseAssetUrl = [
  ["filipegarcia", "claudius", "1.2.3", "Claudius-1.2.3-mac-arm64.zip"],
  ["o", "r", "v2.0.0", "a.zip"],
  ["filipegarcia", "claudius", "v0.3.268.4", "Claudius-0.3.268-mac-arm64.zip"],
  ["o", "r", "V1.2.3", "a.zip"],
  ["o", "r", "", "a.zip"],
  ["o", "r", "v1.2.3+build/7", "Claudius 1.2.3 (arm64).zip"],
  ["o", "r", "v1.0.0", "a#b?c&d=e;f,g:h@i$j.zip"],
  ["o", "r", "v1.0.0", "100% done!~*'().zip"],
  ["o", "r", "v1.0.0", "na\u00efve-\u00e9t\u00e9.zip"],
  ["o", "r", "v1.0.0", "\ud83d\ude80 rocket.zip"],
  ["o w", "r/x", "v1", "[a]{b}|c^d`e<f>g\\h.zip"],
  ["o", "r", "v1", "tab\there\nnewline.zip"],
  ["o", "r", "v\u00e9", "\u0000.zip"],
].map(([owner, repo, versionOrTag, filename]) => ({
  owner,
  repo,
  versionOrTag,
  filename,
  url: sr.releaseAssetUrl(owner, repo, versionOrTag, filename),
}));

const appBundleFromExecPath = [
  "/Applications/Claudius.app/Contents/MacOS/Claudius",
  "/Users/x/Applications/Claudius.app/Contents/MacOS/Claudius",
  "/usr/local/bin/electron",
  "/Volumes/My Disk/Claudius Beta.app/Contents/MacOS/Claudius",
  "/a.app/b.app/Contents/MacOS/x",
  "/x/Claudius.app",
  ".app/",
  "/tmp/Foo.APP/Contents/MacOS/Foo",
  "/Users/jos\u00e9/\ud83d\ude80.app/Contents/MacOS/x",
  "",
  "/tmp/x.apps/y.app/Contents",
].map((execPath) => ({ execPath, bundle: sr.appBundleFromExecPath(execPath) }));

const bytes256 = Buffer.from(Array.from({ length: 256 }, (_, i) => i));
const sha512Base64 = [
  Buffer.from("", "utf8"),
  Buffer.from("claudius", "utf8"),
  Buffer.from("na\u00efve \ud83d\ude80", "utf8"),
  Buffer.from("a".repeat(1000), "utf8"),
  bytes256,
].map((buf) => ({ hex: buf.toString("hex"), digest: sr.sha512Base64(buf) }));

const buildSwapScript = [
  {
    pid: 4242,
    newApp: "/tmp/claudius-update-1.2.3/Claudius.app",
    targetApp: "/Applications/Claudius.app",
    logPath: "/Users/x/Library/Application Support/Claudius/self-replace.log",
  },
  { pid: 1, newApp: "/tmp/it's here/Claudius.app", targetApp: "/Applications/Claudius.app", logPath: "/tmp/log" },
  {
    pid: 77,
    newApp: "/Users/o'brien/My Apps/Claudius.app",
    targetApp: "/Applications/Claudius 'Beta'.app",
    logPath: "/tmp/''/log",
  },
  {
    pid: 8,
    newApp: "/tmp/$(rm -rf ~)/Claudius.app",
    targetApp: "/tmp/`id`/Claudius.app",
    logPath: "/tmp/a\"b\\c;d&e|f/log",
  },
  { pid: 9, newApp: "/tmp/new\nline/Claudius.app", targetApp: "/Applications/C.app", logPath: "/tmp/l\tog" },
  {
    pid: 10,
    newApp: "/Users/jos\u00e9/\ud83d\ude80/Claudius.app",
    targetApp: "/Applications/Claudius \u2264.app",
    logPath: "/tmp/log",
  },
  { pid: 0, newApp: "", targetApp: "", logPath: "" },
  { pid: 2147483647, newApp: "'", targetApp: "''", logPath: "'\\''" },
].map((opts) => ({ ...opts, script: sr.buildSwapScript(opts) }));

// ---- updater.ts -----------------------------------------------------------

const REAL_WORLD_NETWORK_CHANGED =
  "Cannot parse releases feed: Error: Unable to find latest version on GitHub " +
  "(https://github.com/filipegarcia/claudius/releases/latest), please ensure a " +
  "production release exists: Error: net::ERR_NETWORK_CHANGED at " +
  "SimpleURLLoaderWrapper.<anonymous> (node:electron/js2c/browser_init:2:81181)";
const messages = [
  REAL_WORLD_NETWORK_CHANGED,
  "net::ERR_INTERNET_DISCONNECTED",
  "net::ERR_NAME_NOT_RESOLVED",
  "net::ERR_CONNECTION_RESET",
  "net::ERR_CONNECTION_TIMED_OUT",
  "net::ERR_PROXY_CONNECTION_FAILED",
  "getaddrinfo ENOTFOUND github.com",
  "connect ECONNREFUSED 140.82.121.4:443",
  "socket hang up",
  "EPERM: operation not permitted, rename '/Applications/Claudius.app'",
  "update archive is corrupt",
  "EACCES: permission denied",
  "Could not move update bundle: Operation not permitted",
  "net::ERR_NAME_NOT_RESOLVED github.com",
  "Cannot find latest-mac.yml in the latest release artifacts " +
    "(https://github.com/filipegarcia/claudius/releases/download/v0.3.268.2/latest-mac.yml): " +
    "HttpError: 404 ",
  "HttpError: 404 Not Found",
  "ENOENT: no such file or directory, open '/x/Resources/app-update.yml'",
  "EPERMISSION denied",
  "xEPERM",
  "eperm",
  "\u00e9EPERM",
  "EPERM\u00e9",
  "\u212aEPERM",
  "EPERM\u0130",
  "_EPERM",
  "EPERM_",
  "1EACCES",
  "permitted",
  "NOT PERMITTED",
  "notpermitted",
  "Denied By MDM Policy",
  "denied by  policy",
  "denied by policy",
  "denied by x\ny policy",
  "denied by x\ry policy",
  "denied by x\u2028y policy",
  "denied by x\u2029y policy",
  "denied by x\u0085y policy",
  "denied by \ud83d\ude80 policy",
  "app management",
  "APP MANAGEMENT",
  "App\u00a0Management",
  "Cannot find x\u2028y in the latest release",
  "cannot find  in the latest release",
  "CANNOT FIND latest-linux.yml IN THE LATEST RELEASE",
  "cannot find foo\nin the latest release",
  "latest-win.yml",
  "latest-mac.yaml",
  "latest-macXyml",
  "LATEST-MAC.YML",
  "HttpError: 4040",
  "httperror: 404",
  "HttpError:  404",
  "net::err_network_changed",
  "NET::ERR_TIMED_OUT",
  "net::ERR_CONNECTION_CLOSED",
  "net::ERR_CONNECTION_ABORTED",
  "net::ERR_CONNECTION_REFUSED",
  "net::ERR_CONNECTION_FAILED",
  "net::ERR_NETWORK_IO_SUSPENDED",
  "net::ERR_ADDRESS_UNREACHABLE",
  "net::ERR_NAME_RESOLUTION_FAILED",
  "net::ERR_TIMED_OUTX",
  "net:ERR_TIMED_OUT",
  "ETIMEDOUTS",
  "ETIMEDOUT",
  "EAI_AGAIN",
  "eai_again: x",
  "1ENOTFOUND",
  "-ENOTFOUND-",
  "ENETDOWN",
  "ENETUNREACH",
  "EHOSTUNREACH",
  "ECONNRESET",
  "getaddrinfo",
  "GETADDRINFO",
  "Socket Hang Up",
  "soc\u212aet hang up",
  "\u017focket hang up",
  "NETWORK TIMEOUT",
  "Request Timed Out",
  "request  timed out",
  "ENOENT",
  "enoent",
  "app-update.yml",
  "app-updateXyml",
  "APP-UPDATE.YML",
  "",
  "\u0130",
  "unknown updater error",
  "EPERM: net::ERR_TIMED_OUT",
  "\u00e9ENOTFOUND",
  "ECONNRESET\u00e9",
  "\u00e9EACCES",
  "EACCES\u00e9",
  "HttpError: 403",
  "HttpError: 4",
  "net::ERR_CONNECTION_RESETX",
  "xnet::err_timed_out",
];
const platforms = ["darwin", "linux", "win32"];
const realPlatform = process.platform;
function setPlatform(p) {
  Object.defineProperty(process, "platform", { value: p, configurable: true });
}
const classify = messages.map((message) => {
  const byPlatform = {};
  for (const p of platforms) {
    setPlatform(p);
    byPlatform[p] = up.classifyUpdaterError(message);
  }
  setPlatform(realPlatform);
  return {
    message,
    isMissingReleaseManifest: up.isMissingReleaseManifest(message),
    isTransientNetworkError: up.isTransientNetworkError(message),
    isBenignNoFeedError: up.isBenignNoFeedError(message),
    classifyUpdaterError: byPlatform,
  };
});

const updaterArming = [
  [false, false],
  [false, true],
  [true, false],
  [true, true],
].map(([isPackaged, hasConfig]) => ({ isPackaged, hasConfig, arming: up.updaterArming({ isPackaged, hasConfig }) }));

const NOW = 1_700_000_000_000;
const RECENT = NOW - 1000;
const DAY = 24 * 60 * 60 * 1000;
const rr = { targetVersion: "0.3.289", targetRelease: 1, targetTag: "v0.3.289.1", attemptedAt: RECENT };
const swapCases = [
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: RECENT } },
  { platform: "darwin", currentVersion: "1.1.0", pending: { targetVersion: "1.1.0", attemptedAt: RECENT } },
  { platform: "darwin", currentVersion: "1.0.0", pending: null },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: NOW - 15 * DAY } },
  { platform: "win32", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: RECENT } },
  { platform: "linux", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: RECENT } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, currentBundleIno: 42, pending: { ...rr, bundleIno: 42 } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 1, pending: rr },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, currentBundleIno: 99, pending: { ...rr, bundleIno: 42 } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: null, pending: rr },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: NOW - 14 * DAY } },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: NOW - 14 * DAY - 1 } },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: NOW + 5000 } },
  {
    platform: "darwin",
    currentVersion: "0.3.289",
    currentRelease: 0,
    pending: { targetVersion: "0.3.290", targetRelease: 2, attemptedAt: RECENT },
  },
  {
    platform: "darwin",
    currentVersion: "0.3.289",
    currentRelease: null,
    pending: { targetVersion: "0.3.290", targetRelease: 2, attemptedAt: RECENT },
  },
  {
    platform: "darwin",
    currentVersion: "0.3.289",
    currentRelease: 5,
    pending: { targetVersion: "0.3.290", attemptedAt: RECENT },
  },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, currentBundleIno: null, pending: { ...rr, bundleIno: 42 } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, currentBundleIno: 42, pending: rr },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "1.1.0", attemptedAt: RECENT + 0.5 } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, pending: { ...rr, targetRelease: 1e21 } },
  { platform: "darwin", currentVersion: "0.3.289", currentRelease: 0, pending: { ...rr, targetRelease: 0 } },
  { platform: "darwin", currentVersion: "1.0.0", pending: { targetVersion: "", attemptedAt: RECENT } },
];
const detectPostQuitSwapFailure = swapCases.map((c) => {
  const input = {
    platform: c.platform,
    currentVersion: c.currentVersion,
    currentRelease: c.currentRelease ?? null,
    currentBundleIno: c.currentBundleIno ?? null,
    now: NOW,
    pending: c.pending,
  };
  let consumed = false;
  const result = up.detectPostQuitSwapFailure({
    ...input,
    consume: () => {
      consumed = true;
      return c.pending;
    },
  });
  return { input, consumed, result };
});

const fixture = {
  parseReleaseTag,
  buildLabel,
  releaseLabel,
  detectSameVersionRerelease,
  pickMacZip,
  releaseAssetUrl,
  appBundleFromExecPath,
  sha512Base64,
  buildSwapScript,
  classify,
  updaterArming,
  detectPostQuitSwapFailure,
};

// ASCII only: every other character as a \u escape.
const json = JSON.stringify(fixture, null, 2).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), `${json}\n`);
process.exit(0);
