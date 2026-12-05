#!/usr/bin/env node
// Static export of the UI for the Rust server (rust/TODO.md N04).
//
//   bun run build:export                                # build out/, check it
//   node scripts/build-static-export.mjs --check [dir]  # check an export (default out/)
//   node scripts/build-static-export.mjs --keep-next    # build, leave .next/ as Next left it
//
// The build is `next build` with CLAUDIUS_STATIC_EXPORT=1, which next.config.ts
// turns into `output: "export"` plus `pageExtensions: ["export.tsx", "tsx"]`
// (no route handlers, no proxy.ts, the `layout.export.tsx` placeholders).
// Next writes the export to `out/`; `claudius --ui-dir out` serves it, and
// `cargo build -p claudius-server --features embed-ui` builds it in (it
// reads the repo's `out/` by default; rust/README.md, N05).
//
// Next 16 always does the build's own work in `.next/`, the folder a normal
// `bun run build` uses, and clears it first. So once the export is written,
// this script clears `.next/` too (keeping what Next's own clean keeps: the
// cache, the dev server's folder, locks, traces). An export build left there
// would look like a production build to `next start` and `claudiusd up`, and
// serve every workspace page as a 404 (its layouts allow only the
// placeholders). Run `bun run build` again before `bun start`; `make up`
// rebuilds on its own when `.next/` holds no build. A failed build is left
// alone (it may have stopped before touching `.next/`); the script says so.
//
// The check reads `app/` the way the export build does and makes sure every
// page made it into the export under N05's placeholder names, and that no
// route handler or unexpanded dynamic segment did.

import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, rmSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/**
 * The placeholder each dynamic segment is exported under, by its directory
 * under `app/`. Must match the `generateStaticParams` in that directory's
 * `layout.export.tsx` and `WS` / `SID` / `CUST` in static_ui.rs. An empty
 * string is a catch-all's empty match: the segment drops out of the path.
 */
export const PLACEHOLDERS = Object.freeze({
  "[workspaceId]": "__ws__",
  "[workspaceId]/sessions/[id]": "__sid__",
  "customize/[id]": "__cust__",
  "sessions/[[...rest]]": "",
  "dev/[[...rest]]": "",
});

/** What the export build's `pageExtensions` route as a page. */
const EXPORT_PAGE_FILE = /^page\.(?:export\.tsx|tsx)$/;

/** Next's own working-folder entries that survive its clean (build/index.js). */
const NEXT_KEEP = new Set(["cache", "dev", "diagnostics", "lock", "trace"]);

/**
 * Every page the export build makes from `appDir`, with the files it should
 * write (`html`, `txt`, relative to the export folder), plus the problems
 * found on the way (a dynamic segment with no placeholder here).
 */
export function exportPages(appDir) {
  const pages = [];
  const problems = [];
  // The exported path of a page in `dirParts`, or null (a problem noted).
  const exportedPath = (dirParts) => {
    const segs = [];
    for (let i = 0; i < dirParts.length; i++) {
      const part = dirParts[i];
      if (/^\(.*\)$/.test(part)) continue; // a route group
      if (!part.startsWith("[")) {
        segs.push(part);
        continue;
      }
      const key = dirParts.slice(0, i + 1).join("/");
      const placeholder = Object.hasOwn(PLACEHOLDERS, key) ? PLACEHOLDERS[key] : undefined;
      if (placeholder === undefined) {
        problems.push(
          `app/${key}: a dynamic segment with no placeholder (add a layout.export.tsx with ` +
            `generateStaticParams, then name it in PLACEHOLDERS and in static_ui.rs)`,
        );
        return null;
      }
      if (placeholder !== "") segs.push(placeholder);
    }
    return segs;
  };
  const walk = (dirParts) => {
    const entries = readdirSync(join(appDir, ...dirParts), { withFileTypes: true });
    for (const e of entries) {
      if (e.isDirectory()) {
        // Private folders aren't routed; neither are route handlers.
        if (e.name.startsWith("_")) continue;
        if (dirParts.length === 0 && e.name === "api") continue;
        walk([...dirParts, e.name]);
      } else if (e.isFile() && EXPORT_PAGE_FILE.test(e.name)) {
        const segs = exportedPath(dirParts);
        if (segs === null) continue;
        const base = segs.length === 0 ? "index" : segs.join("/");
        pages.push({
          file: ["app", ...dirParts, e.name].join("/"),
          route: `/${segs.join("/")}`,
          html: `${base}.html`,
          txt: `${base}.txt`,
        });
      }
    }
  };
  walk([]);
  pages.sort((a, b) => (a.html < b.html ? -1 : a.html > b.html ? 1 : 0));
  return { pages, problems: [...new Set(problems)] };
}

/** Every file under `dir`, relative and `/`-joined. */
function filesUnder(dir, prefix = "") {
  const out = [];
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...filesUnder(join(dir, e.name), rel));
    else out.push(rel);
  }
  return out;
}

/** The problems with the export in `outDir` (none: `[]`). */
export function checkExport(outDir, appDir = join(ROOT, "app")) {
  if (!existsSync(outDir) || !statSync(outDir).isDirectory()) {
    return [`${outDir}: no export folder`];
  }
  const { pages, problems } = exportPages(appDir);
  const files = new Set(filesUnder(outDir));
  if (!files.has("404.html")) problems.push("404.html is missing");
  for (const p of pages) {
    for (const name of [p.html, p.txt]) {
      if (!files.has(name)) problems.push(`${name} is missing (${p.file})`);
    }
  }
  for (const name of files) {
    if (name === "api" || name.startsWith("api/")) {
      problems.push(`${name}: a route handler made it into the export`);
    } else if (!name.startsWith("_next/") && /[[\]]/.test(name)) {
      problems.push(`${name}: an unexpanded dynamic segment`);
    }
  }
  return problems;
}

function report(outDir) {
  const problems = checkExport(outDir);
  if (problems.length === 0) {
    const { pages } = exportPages(join(ROOT, "app"));
    console.log(`static export: ${outDir} has all ${pages.length} pages, 404.html, no API routes`);
    return true;
  }
  console.error(`static export: ${problems.length} problem(s) in ${outDir}:`);
  for (const p of problems) console.error(`  - ${p}`);
  return false;
}

/**
 * Clear the export build's working files out of `nextDir` (see the top),
 * keeping what Next's own clean keeps. Returns the names removed.
 */
export function retireNextDir(nextDir) {
  if (!existsSync(nextDir)) return [];
  const removed = readdirSync(nextDir).filter((name) => !NEXT_KEEP.has(name)).sort();
  for (const name of removed) rmSync(join(nextDir, name), { recursive: true, force: true });
  return removed;
}

/** The environment `next build` runs in for the export. */
export function exportBuildEnv(env) {
  // next.config.ts ignores NEXT_DIST_DIR in export mode; drop it so nothing
  // else in the build reads a stray one either.
  const out = { ...env, CLAUDIUS_STATIC_EXPORT: "1", NODE_ENV: "production" };
  delete out.NEXT_DIST_DIR;
  return out;
}

function build({ keepNext }) {
  if (process.env.CLAUDIUS_PACKAGED === "1") {
    console.error("static export: unset CLAUDIUS_PACKAGED first (that's the desktop app's build)");
    return 1;
  }
  const patch = spawnSync(process.execPath, [join(ROOT, "scripts/patch-next-generate-build-id.mjs")], {
    cwd: ROOT,
    stdio: "inherit",
  });
  if (patch.status !== 0) return patch.status ?? 1;

  const next = spawnSync(process.execPath, [join(ROOT, "node_modules/next/dist/bin/next"), "build"], {
    cwd: ROOT,
    env: exportBuildEnv(process.env),
    stdio: "inherit",
  });
  if (next.status !== 0) {
    // Not cleared: a build that stopped early (say, on another build's lock)
    // never made .next/ its own.
    console.error(
      "static export: next build failed; .next/ may hold part of an export build, so run " +
        "`bun run build` before `bun start`",
    );
    return next.status ?? 1;
  }
  if (!keepNext) {
    retireNextDir(join(ROOT, ".next"));
    console.log(
      "static export: cleared the export build out of .next/; run `bun run build` before " +
        "`bun start` (`make up` rebuilds on its own)",
    );
  }
  return report(join(ROOT, "out")) ? 0 : 1;
}

function main(argv) {
  if (argv[0] === "--check") {
    const outDir = resolve(argv[1] ?? join(ROOT, "out"));
    return report(outDir) ? 0 : 1;
  }
  return build({ keepNext: argv.includes("--keep-next") });
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  process.exitCode = main(process.argv.slice(2));
}
