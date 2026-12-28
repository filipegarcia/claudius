/**
 * Remove what Next's standalone output copies but the packaged app never
 * runs or reads.
 *
 * About 20 server files do dynamic `fs`/`path` work (plugins.ts, git.ts,
 * peer-source.ts, the files and local-image routes…), so Turbopack's file
 * tracer gives up and traces the whole project root into
 * `.next/standalone`. `outputFileTracingExcludes` in next.config.ts trims
 * the route traces, but not the instrumentation hook's trace, so `docs/`,
 * `tests/` and `site/` still arrived through it. On the Rust port branch
 * that meant `rust/` (118 MB of sources and golden fixtures) and the repo's
 * `.git` (69 MB) shipped inside Claudius.app as well: 238 MB of the 1.57 GB
 * arm64 app, plus 49 MB of `.nft.json` trace lists that only the build
 * reads.
 *
 * Pruning the staged tree is the guarantee; the config excludes stay as the
 * first line. What stays: the server (`server.js`, `.next/`,
 * `node_modules/`), `public/`, and the app's own source (`app/`, `lib/`,
 * `components/`, configs, `CLAUDE.md`…), which Customize copies to make an
 * editable mirror of Claudius.
 */
import fs from "node:fs";
import path from "node:path";

/**
 * Top-level entries of `.next/standalone` never needed at run time. Mirrors
 * next.config.ts's `outputFileTracingExcludes`, plus `rust/` and `.git`.
 * Nothing in `app/`, `lib/` or `electron/` reads any of them in a packaged
 * build (the Rust backend ships as the built `Resources/bin/claudius`), and
 * Customize already skips `.git` when it copies the source.
 */
export const PRUNE_TOP_LEVEL = [
  ".git",
  "rust",
  "docs",
  "tests",
  "site",
  "chat-server",
  "cloudflare",
  "release",
  "playwright-report",
  "test-results",
  ".claude",
  ".next-e2e",
  ".next-buildtest",
];

/** Top-level files dropped too: test logs and test-runner configs. */
export const PRUNE_TOP_LEVEL_FILES = [
  /\.log$/,
  /^playwright(\..+)?\.config\.ts$/,
  /^vitest\.config\.ts$/,
];

/** Total size in bytes of the regular files under `p` (symlinks not followed). */
function sizeOf(p) {
  const st = fs.lstatSync(p);
  if (!st.isDirectory()) return st.isFile() ? st.size : 0;
  let total = 0;
  for (const entry of fs.readdirSync(p)) total += sizeOf(path.join(p, entry));
  return total;
}

/**
 * Prune `dir` (a `.next/standalone` tree) in place. Returns what went and
 * how many bytes that freed; `log` gets one line per removed entry.
 *
 * @param {string} dir
 * @param {(line: string) => void} [log]
 * @returns {{ removed: string[], traceLists: number, bytes: number }}
 */
export function pruneStandalone(dir, log = () => {}) {
  const removed = [];
  let bytes = 0;
  const drop = (p, label) => {
    const n = sizeOf(p);
    fs.rmSync(p, { recursive: true, force: true });
    removed.push(label);
    bytes += n;
    log(`${label} (${(n / 1e6).toFixed(1)} MB)`);
  };

  for (const name of PRUNE_TOP_LEVEL) {
    const p = path.join(dir, name);
    if (fs.existsSync(p)) drop(p, name);
  }
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    if (PRUNE_TOP_LEVEL_FILES.some((re) => re.test(entry.name))) {
      drop(path.join(dir, entry.name), entry.name);
    }
  }

  // Next's per-route trace lists: build-time file manifests that the server
  // never opens.
  let traceLists = 0;
  let traceBytes = 0;
  const server = path.join(dir, ".next", "server");
  const walk = (d) => {
    for (const entry of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, entry.name);
      if (entry.isDirectory()) walk(p);
      else if (entry.isFile() && entry.name.endsWith(".nft.json")) {
        traceBytes += fs.statSync(p).size;
        fs.rmSync(p);
        traceLists += 1;
      }
    }
  };
  if (fs.existsSync(server)) walk(server);
  if (traceLists > 0) {
    bytes += traceBytes;
    log(`${traceLists} .nft.json trace lists (${(traceBytes / 1e6).toFixed(1)} MB)`);
  }

  return { removed, traceLists, bytes };
}

/** Per-platform npm packages: `<name>-<os>-<cpu>`, with an optional `-musl`. */
const PLATFORM_PACKAGE = /-(darwin|linux|linuxmusl|win32)-(x64|arm64)(-musl)?$/;

/**
 * Remove `node_modules` packages built for another OS or CPU than the one
 * being packaged. The Intel app is built on an Apple Silicon machine, where
 * `bun install` lands the arm64 packages: without this it ships a second,
 * unusable 340 MB `claude` CLI and an arm64 libvips.
 *
 * @param {string} dir a `.next/standalone` tree
 * @param {{ os: string, arch: string }} target
 * @param {(line: string) => void} [log]
 * @returns {{ removed: string[], bytes: number }}
 */
export function pruneOtherPlatforms(dir, target, log = () => {}) {
  const removed = [];
  let bytes = 0;
  for (const scope of ["@anthropic-ai", "@img"]) {
    const base = path.join(dir, "node_modules", scope);
    if (!fs.existsSync(base)) continue;
    for (const name of fs.readdirSync(base).sort()) {
      const m = PLATFORM_PACKAGE.exec(name);
      if (!m || (m[1].replace("musl", "") === target.os && m[2] === target.arch)) continue;
      const p = path.join(base, name);
      const n = sizeOf(p);
      fs.rmSync(p, { recursive: true, force: true });
      removed.push(`${scope}/${name}`);
      bytes += n;
      log(`${scope}/${name} (${(n / 1e6).toFixed(1)} MB)`);
    }
  }
  return { removed, bytes };
}
