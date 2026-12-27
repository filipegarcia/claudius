import type { NextConfig } from "next";
import { execFileSync } from "node:child_process";
import { join } from "node:path";

// When Claudius is packaged inside Electron (electron-builder sets
// CLAUDIUS_PACKAGED=1 on the `electron:build` script), emit a
// standalone server tree so the main process can require Next from
// inside the .asar without dragging the entire node_modules along.
// Default web builds stay unchanged.
const packaged = process.env.CLAUDIUS_PACKAGED === "1";

// Static export of the UI for the Rust server (rust/TODO.md N04; served by
// `claudius --ui-dir out` or the `embed-ui` build, N05). Opt-in:
// `bun run build:export` (scripts/build-static-export.mjs) sets
// CLAUDIUS_STATIC_EXPORT=1. Without it the config below is exactly what it
// was, so `bun run build` / `bun run dev`, the packaged standalone build and
// the e2e servers don't change. With it:
//  - `output: "export"` writes the UI as static files to `out/`. Next 16
//    makes a non-default `distDir` the export folder itself, so NEXT_DIST_DIR
//    (`.next-e2e`, …) is ignored here: the export always lands in `out/`.
//    The build's working files still go to `.next/`, replacing a normal
//    production build there (the build script clears them afterwards).
//  - `pageExtensions: ["export.tsx", "tsx"]`: Next (and Turbopack, which
//    splits a file name at its first dot) then sees only `.tsx` route files
//    and the `*.export.tsx` ones. Route handlers (`app/api/**/route.ts`),
//    `proxy.ts` and `instrumentation.ts` drop out, as an export can't have
//    them. The `layout.export.tsx` files only exist for this build: each
//    gives a dynamic segment its one placeholder param (`__ws__`, `__sid__`,
//    `__cust__`, the catch-alls' empty match) and `dynamicParams = false`,
//    which a normal build must not see (it would 404 every real id).
//    `app/[workspaceId]/layout.ts` is the normal build's layout for the
//    segment whose `layout.export.tsx` replaces it here.
const staticExport = process.env.CLAUDIUS_STATIC_EXPORT === "1";
if (staticExport && packaged) {
  throw new Error(
    "CLAUDIUS_STATIC_EXPORT=1 and CLAUDIUS_PACKAGED=1 can't be combined: the static export " +
      "and the desktop app's standalone build are different outputs. Unset one of them.",
  );
}

// Claudius "release" counter — the per-release ordinal for the current SDK
// version: the highest `.N` among the `v<version>.N` release tags (one tag is
// minted per push to main by auto-tag.yml), see scripts/claudius-release.mjs.
// Computed once at build / dev-server start and baked into the bundle as
// NEXT_PUBLIC_CLAUDIUS_RELEASE; the UI joins it with `version` to render the
// version tag, e.g. v0.3.152.7 (lib/shared/version.ts). An SDK bump changes
// `version` (no `v<new-sdk>.*` tags yet), which resets this to 0 with no
// stored state. Falls back to "0" when git/tags aren't available so the build
// never fails over a cosmetic tag.
//
// Precedence (env-var first):
//   1. If NEXT_PUBLIC_CLAUDIUS_RELEASE is already set in the build env, use
//      it verbatim. This is the path .github/workflows/release.yml takes
//      when triggered by auto-tag.yml — it passes the tag's `.N` component
//      as a workflow input, so the in-app footer of the SHIPPED binary
//      matches the GitHub release tag exactly. Without this, release.yml's
//      shallow `actions/checkout@v5` would starve the script (no release
//      tags fetched → max is none → returns 0) and produce v<version>.0
//      in-app for every .N>0 release — the exact mismatch this whole
//      machinery was built to prevent.
//   2. Otherwise, run the tag-reading script (dev server, local
//      production builds, anywhere with the release tags fetched).
//   3. Script failure (no .git, no `node`, etc.) → "0".
//
// Empty-string env var (e.g. `NEXT_PUBLIC_CLAUDIUS_RELEASE=` from a workflow
// that conditionally sets it) is treated as unset — `||` falls through.
const claudiusRelease =
  process.env.NEXT_PUBLIC_CLAUDIUS_RELEASE ||
  (() => {
    try {
      return (
        execFileSync("node", [join(process.cwd(), "scripts/claudius-release.mjs")], {
          stdio: ["ignore", "pipe", "ignore"],
        })
          .toString()
          .trim() || "0"
      );
    } catch {
      return "0";
    }
  })();

// Release notes — every build bundles the per-release changelog for itself and
// all earlier releases as `public/release-notes.json` (gitignored), which the
// post-update "What's new" window and /release-notes read. Generated from the
// release tags, so it needs full history: release.yml checks out with
// `fetch-depth: 0`. The script never throws and leaves an existing file alone
// on a shallow clone / non-git tree.
//
// Deliberately NOT de-duplicated with an env flag even though Next evaluates
// this config in more than one process: anything spawned from a running
// Claudius (its terminal, the source-install self-updater's `bun run build`)
// would inherit the flag and silently ship stale notes. The script is ~0.2s,
// idempotent, and only rewrites the file when its content changes.
try {
  execFileSync("node", [join(process.cwd(), "scripts/release-notes.mjs")], {
    stdio: ["ignore", "ignore", "inherit"],
    timeout: 30_000,
  });
} catch {
  // Cosmetic: a build without notes shows a "see GitHub" fallback.
}

const nextConfig: NextConfig = {
  // Allow the e2e Playwright server to opt into its own dist dir
  // (`.next-e2e/`) so it can run alongside the user's own `next dev`
  // against the same project root without tripping the exclusive
  // lockfile under `<project>/.next/dev/lock`. Next 16 dropped the CLI
  // `--dist-dir` flag for `next dev`, so the only way to override is
  // here. Default stays `.next` for every other invocation.
  distDir: process.env.NEXT_DIST_DIR || ".next",
  // Next 16 blocks cross-origin requests to dev-only assets and endpoints
  // (HMR socket, SSE streams under /api/*) unless the requesting origin is
  // explicitly allow-listed. Localhost works out of the box, but the moment
  // the user opens the dev URL from another device on the LAN (laptop ↔
  // phone, or two machines on the same Wi-Fi) every dev resource gets
  // silently dropped — the page shell loads but the API/SSE traffic that
  // drives the Activity rail and chat stream never makes it through, so
  // the UI hangs on "Starting…". The patterns below cover the RFC1918
  // private ranges (the only addresses a LAN device would ever have here),
  // so a LAN dev server is reachable from any device on the same Wi-Fi.
  // `bun run dev` binds 127.0.0.1 by default; LAN dev is
  // `CLAUDIUS_ACCESS_TOKEN=… bun run dev --hostname 0.0.0.0` (the request
  // guard in proxy.ts requires the token for anything off-machine).
  // Production builds are unaffected — `allowedDevOrigins` is dev-only.
  allowedDevOrigins: [
    "10.*.*.*",
    "172.16.*.*",
    "172.17.*.*",
    "172.18.*.*",
    "172.19.*.*",
    "172.20.*.*",
    "172.21.*.*",
    "172.22.*.*",
    "172.23.*.*",
    "172.24.*.*",
    "172.25.*.*",
    "172.26.*.*",
    "172.27.*.*",
    "172.28.*.*",
    "172.29.*.*",
    "172.30.*.*",
    "172.31.*.*",
    "192.168.*.*",
  ],
  // The dev-only on-screen indicator (Next.js logo badge) defaults to
  // bottom-left, where it collides with the "claudius / vX.Y.Z" footer at
  // the bottom of the workspace rail. Park it bottom-right instead. Dev
  // only — it never renders in a production build.
  //
  // The e2e dev server (NEXT_DIST_DIR=.next-e2e — see playwright.config.ts)
  // disables it outright: the indicator's "N · 1 Issue" badge was bleeding
  // into the marketing screenshots captured off that server. Disabling only
  // hides the on-screen badge — build/runtime errors still surface in the
  // console and fail CI, so we don't lose any signal.
  devIndicators:
    process.env.NEXT_DIST_DIR === ".next-e2e" ? false : { position: "bottom-right" },
  // Next 16.4's upgrade reminders: when an advisory covers the installed
  // version, `next dev` stops once on start-up and DevTools shows a
  // "Vulnerability Insight" badge bottom-left, regardless of devIndicators.
  // On the e2e server that badge covers the rail's version label (whats-new
  // spec) and the start-up stop fails the webServer launch. When a coding
  // agent runs `next build`, the first reminder also exits 1 ("retry the same
  // command"), which turns an unattended update-pipeline gate red. Turn
  // reminders off for the e2e server and for update-pipeline runs
  // (scripts/update-pipeline.sh exports CLAUDIUS_E2E_WEBSERVER_LOG for both
  // pipelines; see playwright.config.ts). Your own `next dev` / `next build`
  // still show them.
  ...(process.env.NEXT_DIST_DIR === ".next-e2e" || process.env.CLAUDIUS_E2E_WEBSERVER_LOG
    ? { experimental: { agentUpgrade: false as const } }
    : {}),
  // Standalone output for Electron — Next traces every required file
  // and copies them under `.next/standalone/`, which the Electron build
  // ships verbatim as an extraResource.
  ...(packaged ? { output: "standalone" as const } : {}),
  // The static export (see `staticExport` above). Spread over `distDir` so
  // the key keeps its place; adds nothing without the switch.
  ...(staticExport
    ? {
        output: "export" as const,
        distDir: ".next",
        pageExtensions: ["export.tsx", "tsx"],
      }
    : {}),
  // Dynamic `fs`/`path` operations in some route handlers make Next's
  // file tracer conservatively pull the ENTIRE project root into the
  // standalone output (it warns: "the whole project was traced
  // unintentionally"). Left unchecked that copies `chat-server/` (which
  // imports `bun:sqlite` and breaks the production type-check), the
  // `release/` output dir (recursive nesting → multi-GB bundles), test
  // fixtures, docs, and worktrees into the shipped app. None of these are
  // runtime dependencies, so prune them from the trace for every route.
  // Keys are route globs (picomatch); values are globs resolved from the
  // project root. See next.config docs `outputFileTracingExcludes`.
  // These only trim the per-route traces: the instrumentation hook's trace
  // ignores them, so scripts/electron-stage-standalone.mjs also prunes the
  // staged tree (scripts/lib/standalone-prune.mjs).
  outputFileTracingExcludes: {
    "**": [
      // The repo's history and the Rust port's sources and fixtures: the
      // packaged app runs the built Resources/bin/claudius, never rust/.
      "./.git/**/*",
      "./rust/**/*",
      "./release/**/*",
      "./chat-server/**/*",
      "./.claude/**/*",
      "./tests/**/*",
      "./site/**/*",
      "./docs/**/*",
      "./playwright-report/**/*",
      "./test-results/**/*",
      "./.next-e2e/**/*",
      "./.next-buildtest/**/*",
    ],
  },
  env: {
    // Default community chat-server URL. Baked into the client bundle
    // at build time so a fresh `bun run build` ships a working
    // /community page out of the box — no extra env setup required for
    // anyone running Claudius against the canonical community.
    //
    // Override by setting NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL in
    // `.env.local` (dev) or your deployment env (prod). Setting it to
    // an empty string disables /community (renders the "not configured"
    // empty state) — useful for forks that don't want a community.
    NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL:
      process.env.NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL ??
      "https://chat.claudius.network",
    // See `claudiusRelease` above — surfaced to the client bundle for the
    // version tag in the workspace-rail footer.
    NEXT_PUBLIC_CLAUDIUS_RELEASE: claudiusRelease,
  },
};

export default nextConfig;
