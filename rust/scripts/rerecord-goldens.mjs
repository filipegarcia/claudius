#!/usr/bin/env node
// Re-records the golden fixtures from the real TS and Agent SDK, twice, and
// reports what changed: the Rust drift net that the sdk-update / cc-parity
// gate runs (rust/scripts/update-gate.sh, TODO T05a).
//
//   node rust/scripts/rerecord-goldens.mjs [--check] [--all] [--list] [--deps]
//                                          [--changed-since REF]
//                                          [--report FILE] [--timeout-min N]
//                                          [NAME ...]
//
//   (node 22, as the recorders; bun on PATH for the bun recorders; cargo for
//   the ones that build claudius-fake-claude)
//
// Which recorders: by default the SDK-stamped ones, whose source writes
// `sdkVersion` or `recordedWith`. Their fixtures are the ones
// crates/claudius-agent/tests/sdk_snapshot.rs ties to SDK_VERSION, so an SDK
// bump changes every one of them. `--changed-since REF` adds the recorders
// that read a file the branch changed (TODO T05c; --list tags every
// recorder such a file reaches, SDK-stamped or not, `changed:`): the files
// `git diff --name-only $(git merge-base REF HEAD)` lists (commits and
// uncommitted edits) plus untracked ones, mapped to the recorders whose
// sources, recorder or fixture they are (see "what each recorder reads"
// below). The gate passes `--changed-since origin/main`. `--all` takes every
// `*-golden.mjs` and golden-wire.mjs. NAMEs (`models`, `models-golden`,
// `models-golden.mjs`) pick recorders by name instead. `--list` prints the
// selection and exits; `--deps` prints the files each selected recorder
// reads, one `recorder file` pair a line, and fails when a recorder that
// isn't SDK-stamped reads no lib/, app/, components/ or electron/ file and
// isn't listed in NO_TS_READS.
//
// Each recorder runs twice, one at a time, from the repo root, under the
// runtime its header names (`//   bun rust/scripts/...`, or a bun shebang:
// bun; else this node). Recorders whose header says `(macOS` are skipped on
// other platforms. Every file under rust/crates/*/tests/fixtures and
// rust/app/crates/*/tests/fixtures is snapshotted before the first run and
// after each run. A fixture that the second run wrote differently from the
// first means a nondeterministic recorder, and fails the run.
//
// Two lists in sdk_snapshot.rs hold fixtures back on purpose, each entry
// with the rust/TODO.md task that re-records it:
// - PENDING_RERECORD: recorded on an older SDK. The recorder whose source
//   names it doesn't run (it may not even run on this SDK:
//   list-sessions-golden.mjs doesn't on 0.3.327), and any other recorder
//   that writes it gets its committed bytes put back.
// - PENDING_TS_RERECORD: on the current SDK (or unstamped), behind a TS
//   change the task ports (T05b). Its recorder still runs. A change to the
//   fixture's content is reported as deferred and the committed bytes are
//   put back; so is a recorder that fails, or whose two runs differ, when
//   every fixture it names (or that differs) is deferred: the TS change can
//   break the recorder too. A fixture that re-records with no change (or
//   only its SDK stamp) fails the run: the TS and the fixture agree again,
//   so drop the entry (commit the re-record if its stamp moved). An entry
//   no recorder in the run writes is reported as not checked.
//
// At the end it lists every fixture that differs from before the run, with
// the first JSON paths that differ. Without --check the re-recorded fixtures
// stay, for you to review and commit. With --check (the gate's mode) every
// fixture is put back as it was, and any change fails the run. When the
// whole default set ran, every SDK-stamped fixture must have been written by
// one of its recorders; one that wasn't means the selection missed a
// recorder.
//
// Exit: 0 clean; 1 drift under --check, a failed or nondeterministic
// recorder, an SDK-stamped fixture no recorder wrote, a stale
// PENDING_TS_RERECORD entry, or (--deps) an unmapped recorder; 2 a missing
// tool, an unknown --changed-since ref, or bad arguments.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const SNAPSHOT_RS = join(rustDir, "crates/claudius-agent/tests/sdk_snapshot.rs");

// ------------------------------- arguments --------------------------------

const opts = {
  check: false,
  all: false,
  list: false,
  deps: false,
  changedSince: null,
  report: null,
  timeoutMin: 30,
  names: [],
};

/** Exit 2 with a message, which also goes to --report when it was given. */
function fatal(msg) {
  console.error(`rerecord-goldens: ${msg}`);
  if (opts.report) writeFileSync(opts.report, `rerecord-goldens: ${msg}\nrerecord-goldens: FAILED\n`);
  process.exit(2);
}

function usage(msg) {
  if (msg) console.error(`rerecord-goldens: ${msg}`);
  console.error(
    "usage: node rust/scripts/rerecord-goldens.mjs [--check] [--all] [--list] [--deps] " +
      "[--changed-since REF] [--report FILE] [--timeout-min N] [NAME ...]",
  );
  process.exit(2);
}

{
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--check") opts.check = true;
    else if (a === "--all") opts.all = true;
    else if (a === "--list") opts.list = true;
    else if (a === "--deps") opts.deps = true;
    else if (a === "--changed-since") {
      opts.changedSince = argv[++i];
      if (!opts.changedSince || opts.changedSince.startsWith("-")) usage("--changed-since needs a git ref");
    } else if (a === "--report") opts.report = argv[++i] ?? usage("--report needs a file");
    else if (a === "--timeout-min") {
      opts.timeoutMin = Number(argv[++i]);
      if (!(opts.timeoutMin > 0)) usage("--timeout-min needs a positive number");
    } else if (a === "-h" || a === "--help") usage();
    else if (a.startsWith("-")) usage(`unknown flag ${a}`);
    else opts.names.push(a);
  }
  if (opts.all && opts.names.length) usage("--all and NAMEs don't mix");
  if (opts.changedSince && opts.names.length) usage("--changed-since and NAMEs don't mix");
}

// ------------------------------- recorders --------------------------------

const stem = (file) => file.replace(/\.mjs$/, "").replace(/-golden$/, "");

function recorders() {
  const files = readdirSync(here)
    .filter((f) => f.endsWith("-golden.mjs") || f === "golden-wire.mjs")
    .sort();
  return files.map((file) => {
    const src = readFileSync(join(here, file), "utf8");
    // The usage line: `//   node rust/scripts/<file>     (node@22; ...)`.
    const usageLine = /^\/\/\s+(node|bun) rust\/scripts\/.*$/m.exec(src.split("\n").slice(0, 40).join("\n"));
    const bun = /^#!.*\bbun\b/.test(src) || usageLine?.[1] === "bun";
    return {
      file,
      src,
      stem: stem(file),
      runtime: bun ? "bun" : "node",
      // `(macOS; ...)` on the usage line, or a refusal to record elsewhere.
      macOnly: /\(macOS\b/.test(usageLine?.[0] ?? "") || src.includes('process.platform !== "darwin"'),
      sdk: /\b(sdkVersion|recordedWith)\b/.test(src),
      fake: src.includes("claudius-fake-claude"),
      // The fixture files its source names (`foo_golden.json`).
      names: new Set(src.match(/[\w-]+\.json\b/g) ?? []),
    };
  });
}

// ------------------------ what each recorder reads -------------------------
//
// `--changed-since` and `--deps` map a recorder to the repo files it reads,
// statically, so the gate re-records exactly the recorders a branch's TS
// change can reach (T05c):
// 1. the paths its source spells out: a `lib/...`, `app/...`,
//    `components/...` or `electron/...` file, with or without its
//    extension (`join(repo, "lib/server/db.ts")`,
//    `"/lib/server/session.ts"`, a comment naming one). A directory it names counts through the sub-paths its other
//    string literals name under it (`const api = join(repo, "app/api/x")`
//    with `join(api, "[id]/route.ts")`; `` `.../git/${r}/route.ts` `` with
//    `["stage", ...]`), or whole when none does. A bare `lib/`, `app/`,
//    `components/` or `electron/` (resolve hooks, prose) counts for nothing;
// 2. EXTRA_READS, for the reads that leaves out;
// 3. everything those files import, transitively: `from "x"`, `import "x"`,
//    `import("x")` and `require("x")` with a literal relative or `@/`
//    specifier (what TypeScript's preProcessFile finds), resolved as the
//    bundler would (extensions, `index`, `.js` for `.ts`), minus type-only
//    imports, which the type stripping erases before anything runs. Plus
//    RUNTIME_READS, for files a module reads by path at run time.
// The recorder's own source and the helpers it imports count too, and a
// changed fixture maps to the recorders whose source names it.

// electron/ holds the main process's TS (menu-golden reads electron/menu.ts,
// self-update-golden electron/ipc/*): a change there must reach them (U19b1).
const SOURCE_DIRS = ["lib", "app", "components", "electron"];
const MODULE_EXTS = [".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs", ".json"];

/** Reads a recorder makes that its source doesn't spell out, by recorder. */
const EXTRA_READS = new Map([
  // Tailwind's scanner reads every file under these for class names, and the
  // compiled stylesheet's theme, spacing and color-mix sets follow them.
  ["theme-golden.mjs", ["app", "components", "lib"]],
  // The Playwright specs whose canned streams it replays (U21e), and the
  // test helper they import: a new or changed spec re-records it.
  ["e2e-streams-golden.mjs", ["tests/e2e", "tests/helpers"]],
]);

/** Files a module reads by path at run time, beyond its imports. */
const RUNTIME_READS = new Map([
  // openDb() applies every `<cwd>/lib/server/db-migrations/*.sql`.
  ["lib/server/db.ts", ["lib/server/db-migrations"]],
]);

/** Recorders that read no lib/, app/, components/ or electron/ file, and why. */
const NO_TS_READS = new Map([
  // Chromium's own line layout of fixed texts in the bundled fonts: the
  // boxes copy the TS sites' CSS (U36c2m), they don't read it.
  ["clamp-golden.mjs", "Chromium's own -webkit-line-clamp layout"],
  ["clamp-text-golden.mjs", "Chromium's own line breaking and tab stops"],
  ["date-parse-golden.mjs", "node 22's own Date.parse"],
  ["json-parse-golden.mjs", "V8's own JSON.parse errors"],
]);

const entries = new Map();
/** Whether every name in `abs` below the repo is spelled as on disk: macOS ignores case, git doesn't. */
function exactName(abs) {
  for (let p = abs; p.startsWith(`${repo}/`); p = dirname(p)) {
    const dir = dirname(p);
    let names = entries.get(dir);
    if (!names) {
      try {
        names = new Set(readdirSync(dir));
      } catch {
        names = new Set();
      }
      entries.set(dir, names);
    }
    if (!names.has(basename(p))) return false;
  }
  return true;
}
const isFile = (p) => (statSync(p, { throwIfNoEntry: false })?.isFile() ?? false) && exactName(p);
const isDir = (p) => (statSync(p, { throwIfNoEntry: false })?.isDirectory() ?? false) && exactName(p);

/** The repo-relative form of an absolute path; null outside the repo or in node_modules. */
function repoRel(abs) {
  const r = relative(repo, abs);
  if (!r || r.startsWith("..") || isAbsolute(r) || r.split("/").includes("node_modules")) return null;
  return r;
}

/** The file a module specifier's target names, as a bundler resolves it. */
function resolveModule(abs) {
  if (isFile(abs)) return abs;
  for (const ext of MODULE_EXTS) if (isFile(abs + ext)) return abs + ext;
  const js = /\.(?:m?js|jsx)$/.exec(abs);
  if (js) {
    for (const ext of [".ts", ".tsx", ".mts"]) {
      const p = abs.slice(0, -js[0].length) + ext;
      if (isFile(p)) return p;
    }
  }
  for (const ext of MODULE_EXTS) if (isFile(join(abs, `index${ext}`))) return join(abs, `index${ext}`);
  return null;
}

/** Every file under a repo-relative directory, repo-relative. */
function filesUnder(dir) {
  const out = [];
  const walk = (rel) => {
    for (const ent of readdirSync(join(repo, rel), { withFileTypes: true })) {
      if (ent.name === "node_modules" || ent.name === ".DS_Store") continue;
      const p = `${rel}/${ent.name}`;
      if (ent.isDirectory()) walk(p);
      else if (ent.isFile()) out.push(p);
    }
  };
  if (isDir(join(repo, dir))) walk(dir);
  return out;
}

const IMPORT_RE = /\b(?:from|import|require)\s*\(?\s*(["'])([^"'\n]+)\1/g;
const TYPE_ONLY_RE =
  /\b(?:import\s+type\s+(?:[\w$]+|\{[^}]*\}|\*\s*as\s+[\w$]+)|export\s+type\s+(?:\{[^}]*\}|\*(?:\s*as\s+[\w$]+)?))\s*from\s*(["'])[^"'\n]*\1/g;

const directCache = new Map();
/** The repo files a file imports (or reads at run time), repo-relative. */
function directDeps(rel) {
  let out = directCache.get(rel);
  if (out) return out;
  out = new Set();
  directCache.set(rel, out);
  for (const d of RUNTIME_READS.get(rel) ?? []) for (const f of filesUnder(d)) out.add(f);
  if (!/\.[cm]?[jt]sx?$/.test(rel)) return out;
  const abs = join(repo, rel);
  if (!isFile(abs)) return out;
  const src = readFileSync(abs, "utf8").replace(TYPE_ONLY_RE, "");
  for (const m of src.matchAll(IMPORT_RE)) {
    const spec = m[2];
    let target;
    if (spec.startsWith("@/")) target = resolve(repo, spec.slice(2));
    else if (spec.startsWith("./") || spec.startsWith("../")) target = resolve(dirname(abs), spec);
    else continue; // a package or a node: builtin
    const file = resolveModule(target);
    const r = file && repoRel(file);
    if (r) out.add(r);
  }
  return out;
}

// A repo path in a recorder's source, not the tail of a longer one
// (`rust/app/crates`, `node_modules/typescript/lib/...`).
const SEED_RE = /(?<![\w.$-]|[\w.$-]\/)((?:lib|app|components|electron)\/[\w.@()[\]/-]*)/g;
// A string literal that could be a sub-path: `"[id]/route.ts"`, `"stage"`.
const SUBPATH_RE = /^[\w.@()[\]-]+(?:\/[\w.@()[\]-]+)*$/;

/** The repo files a recorder's source names (step 1 and 2 above). */
function recorderSeeds(rec) {
  const files = new Set();
  const dirs = new Set();
  let strings = null;
  const literals = () => {
    if (!strings) {
      strings = new Set();
      for (const re of [/"([^"\n]{1,200})"/g, /'([^'\n]{1,200})'/g, /`([^`\n]{1,200})`/g]) {
        for (const m of rec.src.matchAll(re)) if (SUBPATH_RE.test(m[1]) && !m[1].split("/").includes("..")) strings.add(m[1]);
      }
    }
    return strings;
  };
  for (const m of rec.src.matchAll(SEED_RE)) {
    const path = m[1].replace(/[).,:;]+$/, "").replace(/\/+$/, "");
    const abs = join(repo, path);
    if (isDir(abs)) {
      if (!path.includes("/")) continue;
      // `${...}` right after it: a template, `dir/${x}/route.ts`.
      const hole = /^\$\{[^}]*\}([\w.@()[\]/-]*)/.exec(rec.src.slice(m.index + m[0].length));
      for (const s of literals()) {
        const file = resolveModule(join(abs, hole ? s + hole[1] : s));
        const r = file && repoRel(file);
        if (r?.startsWith(`${path}/`)) files.add(r);
      }
      dirs.add(path);
      continue;
    }
    const file = resolveModule(abs);
    const r = file && repoRel(file);
    if (r) files.add(r);
  }
  // A directory with no file under it named counts whole.
  for (const d of dirs) {
    if (![...files].some((f) => f.startsWith(`${d}/`))) for (const f of filesUnder(d)) files.add(f);
  }
  for (const d of EXTRA_READS.get(rec.file) ?? []) for (const f of filesUnder(d)) files.add(f);
  return files;
}

const scriptsRel = relative(repo, here);
const depsCache = new Map();
/** Every repo file a recorder reads, its own source included, repo-relative. */
function recorderDeps(rec) {
  let seen = depsCache.get(rec.file);
  if (seen) return seen;
  seen = new Set();
  const stack = [`${scriptsRel}/${rec.file}`, ...recorderSeeds(rec)];
  while (stack.length) {
    const f = stack.pop();
    if (seen.has(f)) continue;
    seen.add(f);
    for (const g of directDeps(f)) stack.push(g);
  }
  depsCache.set(rec.file, seen);
  return seen;
}

const readsSource = (rec) => [...recorderDeps(rec)].some((f) => SOURCE_DIRS.includes(f.split("/")[0]));
const FIXTURE_RE = /^rust\/(?:app\/)?crates\/[^/]+\/tests\/fixtures\//;

function git(args) {
  const r = spawnSync("git", args, { cwd: repo, encoding: "utf8", maxBuffer: 256 << 20 });
  if (r.error) fatal(`--changed-since: git: ${r.error.message}`);
  return r;
}

/** The files changed since REF's merge base with HEAD, repo-relative: commits, edits, untracked. */
function changedFiles(ref) {
  const base = git(["merge-base", ref, "HEAD"]);
  if (base.status !== 0) {
    fatal(`--changed-since: no merge base of ${ref} and HEAD (${base.stderr.trim() || `git exit ${base.status}`})`);
  }
  const sha = base.stdout.trim();
  const diff = git(["diff", "--name-only", "--no-renames", "-z", sha]);
  if (diff.status !== 0) fatal(`--changed-since: git diff ${sha}: ${diff.stderr.trim()}`);
  const untracked = git(["ls-files", "--others", "--exclude-standard", "--full-name", "-z"]);
  if (untracked.status !== 0) fatal(`--changed-since: git ls-files: ${untracked.stderr.trim()}`);
  const files = new Set([...diff.stdout.split("\0"), ...untracked.stdout.split("\0")].filter(Boolean));
  return { base: sha, files: [...files].sort() };
}

/** Why a change reaches a recorder: the changed files it reads, or its fixtures. */
function hitsOf(rec, changed) {
  const deps = recorderDeps(rec);
  const hits = changed.filter((f) => deps.has(f));
  for (const f of changed) if (FIXTURE_RE.test(f) && rec.names.has(basename(f)) && !hits.includes(f)) hits.push(f);
  return hits;
}

// ------------------------------- selection --------------------------------

const every = recorders();
let selected;
let scope;
const reached = new Map(); // recorder file -> the changed files it reads
let changed = null;
if (opts.names.length) {
  selected = opts.names.map((n) => {
    const want = stem(basename(n));
    const hit = every.find((r) => r.stem === want);
    if (!hit) usage(`no recorder named ${n} (try --list --all)`);
    return hit;
  });
  scope = "named";
} else if (opts.all) {
  selected = every;
  scope = "all";
} else {
  selected = every.filter((r) => r.sdk);
  scope = "SDK-stamped";
  if (opts.changedSince) {
    changed = changedFiles(opts.changedSince);
    for (const rec of every) {
      const hits = hitsOf(rec, changed.files);
      if (hits.length) reached.set(rec.file, hits);
    }
    selected = every.filter((r) => r.sdk || reached.has(r.file));
    const added = selected.filter((r) => !r.sdk).length;
    scope = `SDK-stamped + ${added} reading files changed since ${opts.changedSince}`;
  }
}
/** The whole default set runs: every SDK-stamped fixture is its to write. */
const defaultSet = !opts.names.length && !opts.all;

const hitText = (hits) => `${hits[0]}${hits.length > 1 ? ` +${hits.length - 1} more` : ""}`;

if (opts.list) {
  if (changed) {
    console.log(`changed since ${opts.changedSince} (merge base ${changed.base.slice(0, 12)}): ${changed.files.length} files`);
  }
  for (const r of selected) {
    const tags = [r.runtime, r.sdk ? "sdk" : null, r.fake ? "fake-cli" : null, r.macOnly ? "macOS" : null];
    if (reached.has(r.file)) tags.push(`changed: ${hitText(reached.get(r.file))}`);
    console.log(`${r.file}  (${tags.filter(Boolean).join(", ")})`);
  }
  console.log(`${selected.length} recorders (${scope})`);
  process.exit(0);
}

if (opts.deps) {
  const unmapped = [];
  for (const r of selected) {
    const deps = [...recorderDeps(r)].filter((f) => f !== `${scriptsRel}/${r.file}`).sort();
    for (const f of deps) console.log(`${r.file} ${f}`);
    if (readsSource(r)) continue;
    if (NO_TS_READS.has(r.file)) console.log(`${r.file} (no lib/app/components/electron file: ${NO_TS_READS.get(r.file)})`);
    else if (r.sdk) console.log(`${r.file} (no lib/app/components/electron file; SDK-stamped, so always in the gate's set)`);
    else unmapped.push(r.file);
  }
  const bad = [...unmapped.map((f) => `${f} reads no lib/, app/, components/ or electron/ file that the scan can see`)];
  // A NO_TS_READS entry that names no recorder, or one the scan maps, is stale.
  for (const [f, why] of NO_TS_READS) {
    const rec = every.find((r) => r.file === f);
    if (!rec) bad.push(`NO_TS_READS names ${f} (${why}), which isn't a recorder`);
    else if (readsSource(rec)) bad.push(`NO_TS_READS names ${f}, which reads ${[...recorderDeps(rec)].find((d) => SOURCE_DIRS.includes(d.split("/")[0]))}`);
  }
  for (const f of EXTRA_READS.keys()) if (!every.some((r) => r.file === f)) bad.push(`EXTRA_READS names ${f}, which isn't a recorder`);
  for (const f of RUNTIME_READS.keys()) if (!isFile(join(repo, f))) bad.push(`RUNTIME_READS names ${f}, which doesn't exist`);
  for (const b of bad) console.log(`UNMAPPED: ${b}`);
  if (unmapped.length) {
    console.log(
      "  A recorder must name what it reads: a lib/, app/, components/ or electron/ path in its source (a comment will do), " +
        "or an EXTRA_READS / NO_TS_READS entry in rust/scripts/rerecord-goldens.mjs.",
    );
  }
  console.log(`${selected.length} recorders (${scope}): ${bad.length ? "FAILED" : "ok"}`);
  process.exit(bad.length ? 1 : 0);
}

// ------------------------------ environment -------------------------------

const toolPath = `${process.env.HOME}/.cargo/bin:${process.env.PATH}`;
function missing(tool, args, why) {
  const r = spawnSync(tool, args, { encoding: "utf8", env: { ...process.env, PATH: toolPath } });
  if (r.error || r.status !== 0) {
    console.error(`rerecord-goldens: ${tool} not found on PATH (${why}).`);
    return true;
  }
  return false;
}
{
  const major = process.versions.node.split(".")[0];
  let bad = false;
  if (major !== "22") {
    console.error(
      `rerecord-goldens: running on node ${process.version}; the recorders need node 22 ` +
        "(macOS: brew install node@22, then put /opt/homebrew/opt/node@22/bin first on PATH).",
    );
    bad = true;
  }
  const runnable = selected.filter((r) => !r.macOnly || process.platform === "darwin");
  if (runnable.some((r) => r.runtime === "bun")) bad = missing("bun", ["--version"], "some recorders run on bun") || bad;
  if (runnable.some((r) => r.fake)) bad = missing("cargo", ["--version"], "recorders build claudius-fake-claude; install rustup") || bad;
  if (bad) process.exit(2);
}

// ---------------------------- pending fixtures ----------------------------

/**
 * One of sdk_snapshot.rs's `const NAME: &[(&str, &str)] = &[...];` lists, as
 * fixture file name -> owning task; null when the file has no such list.
 */
function snapshotList(src, name) {
  const head = `const ${name}: &[(&str, &str)] = &[`;
  const at = src.indexOf(head);
  if (at < 0) return null;
  // The body runs to the `]` that closes the slice; strings and comments
  // may hold brackets.
  const start = at + head.length;
  let depth = 0;
  let i = start;
  for (; i < src.length; i++) {
    const c = src[i];
    if (c === "/" && src[i + 1] === "/") {
      i = src.indexOf("\n", i);
      if (i < 0) return null;
    } else if (c === '"') {
      for (i++; i < src.length && src[i] !== '"'; i++) if (src[i] === "\\") i++;
    } else if (c === "[") depth++;
    else if (c === "]" && depth-- === 0) break;
  }
  if (i >= src.length) return null;
  const out = new Map();
  const body = src.slice(start, i).replace(/\/\/[^\n]*/g, "");
  for (const e of body.matchAll(/\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,?\s*\)/g)) out.set(e[1], e[2]);
  return out;
}

let pending = new Map();
let tsPending = new Map();
if (existsSync(SNAPSHOT_RS)) {
  const src = readFileSync(SNAPSHOT_RS, "utf8");
  pending = snapshotList(src, "PENDING_RERECORD") ?? fatal(`no PENDING_RERECORD list in ${relative(repo, SNAPSHOT_RS)}`);
  // A tree from before T05b has no second list.
  tsPending = snapshotList(src, "PENDING_TS_RERECORD") ?? new Map();
  // An SDK-stale fixture is PENDING_RERECORD's (sdk_snapshot.rs rejects both).
  for (const n of pending.keys()) tsPending.delete(n);
}

// ------------------------------- snapshots --------------------------------

function fixtureDirs() {
  const dirs = [];
  for (const base of ["crates", "app/crates"]) {
    const dir = join(rustDir, base);
    if (!existsSync(dir)) continue;
    for (const name of readdirSync(dir).sort()) {
      const f = join(dir, name, "tests/fixtures");
      if (existsSync(f) && statSync(f).isDirectory()) dirs.push(f);
    }
  }
  return dirs;
}

/** rel path -> {size, mtimeMs, bytes}; bytes reused from `prev` when the stat matches. */
function snapshot(prev) {
  const snap = new Map();
  const walk = (dir) => {
    for (const ent of readdirSync(dir, { withFileTypes: true })) {
      const p = join(dir, ent.name);
      if (ent.isDirectory()) walk(p);
      else if (ent.isFile()) {
        const rel = relative(rustDir, p);
        const st = statSync(p);
        const old = prev?.get(rel);
        const same = old && old.size === st.size && old.mtimeMs === st.mtimeMs;
        snap.set(rel, { size: st.size, mtimeMs: st.mtimeMs, bytes: same ? old.bytes : readFileSync(p) });
      }
    }
  };
  for (const d of fixtureDirs()) walk(d);
  return snap;
}

/** Paths whose bytes differ between two snapshots (added and removed too). */
function changedPaths(a, b) {
  const out = [];
  for (const [rel, f] of b) if (!a.has(rel) || !a.get(rel).bytes.equals(f.bytes)) out.push(rel);
  for (const rel of a.keys()) if (!b.has(rel)) out.push(rel);
  return out.sort();
}

/** Paths a run wrote: a new mtime, new bytes, created or removed. */
function writtenPaths(a, b) {
  const out = new Set(changedPaths(a, b));
  for (const [rel, f] of b) if (a.has(rel) && a.get(rel).mtimeMs !== f.mtimeMs) out.add(rel);
  return out;
}

function restore(baseline, rels) {
  for (const rel of rels) {
    const abs = join(rustDir, rel);
    const orig = baseline.get(rel);
    if (orig) writeFileSync(abs, orig.bytes);
    else rmSync(abs, { force: true });
  }
}

// ------------------------------- json diff --------------------------------

const preview = (v) => {
  const s = v === undefined ? "(absent)" : JSON.stringify(v);
  return s.length > 60 ? `${s.slice(0, 57)}...` : s;
};

/** The SDK version stamps sdk_snapshot.rs reads; an SDK bump changes them. */
const STAMPS = new Set([".sdkVersion", ".recordedWith.sdk"]);

/** The first `limit` leaf paths where two JSON values differ, stamps aside. */
function jsonDiff(a, b, limit) {
  const out = [];
  const walk = (x, y, path) => {
    if (out.length >= limit || STAMPS.has(path)) return;
    const xo = x !== null && typeof x === "object";
    const yo = y !== null && typeof y === "object";
    if (xo && yo && Array.isArray(x) === Array.isArray(y)) {
      if (Array.isArray(x)) {
        for (let i = 0; i < Math.max(x.length, y.length); i++) walk(x[i], y[i], `${path}[${i}]`);
      } else {
        const keys = [...new Set([...Object.keys(x), ...Object.keys(y)])];
        for (const k of keys) walk(x[k], y[k], /^[A-Za-z_$][\w$]*$/.test(k) ? `${path}.${k}` : `${path}[${JSON.stringify(k)}]`);
      }
      return;
    }
    if (JSON.stringify(x) !== JSON.stringify(y)) out.push(`${path || "."}: ${preview(x)} -> ${preview(y)}`);
  };
  walk(a, b, "");
  return out;
}

/**
 * How a fixture changed: `null` when only its SDK stamp did (the change an
 * SDK bump makes to every fixture, nothing to port), else a few lines.
 */
function describeChange(before, after) {
  if (!before) return ["new file"];
  if (!after) return ["removed"];
  let a;
  let b;
  try {
    a = JSON.parse(before.bytes.toString("utf8"));
    b = JSON.parse(after.bytes.toString("utf8"));
  } catch {
    return [`bytes differ (${before.size} -> ${after.size} bytes)`];
  }
  const lines = jsonDiff(a, b, 2);
  if (lines.length) return lines;
  const stamp = (d) => d?.sdkVersion ?? d?.recordedWith?.sdk;
  if (stamp(a) !== stamp(b)) return null;
  return [`same JSON value, different bytes (${before.size} -> ${after.size} bytes)`];
}

/** The SDK a fixture says it was recorded from, as sdk_snapshot.rs reads it. */
function recordedSdk(rel, bytes) {
  if (!rel.endsWith(".json")) return null;
  try {
    const doc = JSON.parse(bytes.toString("utf8"));
    if (doc === null || typeof doc !== "object" || Array.isArray(doc)) return null;
    return doc.sdkVersion ?? doc.recordedWith?.sdk ?? null;
  } catch {
    return null;
  }
}

// --------------------------------- running --------------------------------

let current = null;
let baseline = null;
let interrupted = false;

function onSignal(sig) {
  interrupted = true;
  if (current) {
    try {
      current.kill(sig);
    } catch {
      // already gone
    }
  }
  if (opts.check && baseline) restore(baseline, changedPaths(baseline, snapshot(baseline)));
  console.error(`rerecord-goldens: ${sig}${opts.check ? ", fixtures restored" : ""}`);
  process.exit(sig === "SIGINT" ? 130 : 143);
}
process.on("SIGINT", onSignal);
process.on("SIGTERM", onSignal);

function run(rec) {
  return new Promise((done) => {
    const started = Date.now();
    const cmd = rec.runtime === "bun" ? "bun" : process.execPath;
    const child = spawn(cmd, [join(here, rec.file)], { cwd: repo, stdio: ["ignore", "inherit", "inherit"] });
    current = child;
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill("SIGTERM");
      setTimeout(() => child.kill("SIGKILL"), 10_000).unref();
    }, opts.timeoutMin * 60_000);
    const finish = (code, err) => {
      clearTimeout(timer);
      current = null;
      const secs = ((Date.now() - started) / 1000).toFixed(1);
      if (err) done({ ok: false, why: `could not start ${cmd}: ${err.message}`, secs });
      else if (timedOut) done({ ok: false, why: `timed out after ${opts.timeoutMin} min`, secs });
      else done({ ok: code === 0, why: code === 0 ? "" : `exit ${code}`, secs });
    };
    child.on("error", (err) => finish(-1, err));
    child.on("close", (code, signal) => finish(code ?? (signal ? `signal ${signal}` : -1)));
  });
}

const startedAt = Date.now();
baseline = snapshot(null);
let prev = baseline;
const failed = [];
const failedRecs = [];
const nondeterministic = [];
const skipped = [];
const skippedPending = [];
const ranOk = []; // recorders whose two runs both passed
const deferredRuns = []; // a failure or nondeterminism only deferred fixtures see
const writers = new Map(); // fixture -> recorder that wrote it

/** The PENDING_TS_RERECORD tasks behind all of these fixtures; null when one isn't listed. */
function deferredTasks(rels) {
  if (!rels.length) return null;
  const tasks = new Set();
  for (const rel of rels) {
    const task = tsPending.get(basename(rel));
    if (!task) return null;
    tasks.add(task);
  }
  return [...tasks].join(", ");
}

for (const [i, rec] of selected.entries()) {
  const tag = `[${i + 1}/${selected.length}] ${rec.file}`;
  if (rec.macOnly && process.platform !== "darwin") {
    console.log(`rerecord-goldens: ${tag}: skipped (macOS only, this is ${process.platform})`);
    skipped.push(rec);
    continue;
  }
  const held = [...rec.names].filter((n) => pending.has(n));
  if (held.length) {
    const why = held.map((n) => `${n} (${pending.get(n)})`).join(", ");
    console.log(`rerecord-goldens: ${tag}: not run, PENDING_RERECORD holds ${why}`);
    skippedPending.push({ rec, why });
    continue;
  }
  const runs = [];
  for (const n of [1, 2]) {
    console.log(`rerecord-goldens: ${tag} (${rec.runtime}) run ${n}/2`);
    const r = await run(rec);
    if (interrupted) break;
    const snap = snapshot(prev);
    runs.push({ ...r, snap });
    for (const rel of writtenPaths(prev, snap)) writers.set(rel, rec.file);
    prev = snap;
    console.log(`rerecord-goldens: ${tag} run ${n}/2 ${r.ok ? "ok" : `FAILED (${r.why})`} in ${r.secs}s`);
    if (!r.ok) break;
  }
  if (runs.some((r) => !r.ok)) {
    const why = runs.find((r) => !r.ok).why;
    // The deferred TS change may break the recorder itself (many assert on
    // the TS source): deferred too when every fixture it names is.
    const tasks = deferredTasks([...baseline.keys()].filter((rel) => rec.names.has(basename(rel))));
    if (tasks) deferredRuns.push({ rec, tasks, why: `failed (${why})` });
    else failed.push(`${rec.file}: ${why}`);
    failedRecs.push(rec);
    continue;
  }
  ranOk.push(rec);
  const differ = changedPaths(runs[0].snap, runs[1].snap);
  if (differ.length) {
    const tasks = deferredTasks(differ);
    if (tasks) deferredRuns.push({ rec, tasks, why: `isn't deterministic (${differ.join(", ")})` });
    else nondeterministic.push(`${rec.file}: ${differ.join(", ")}`);
  }
}

const final = prev;
const changedFixtures = changedPaths(baseline, final);
const kept = [];
const deferred = [];
const drift = [];
for (const rel of changedFixtures) {
  const name = basename(rel);
  if (pending.has(name)) kept.push({ rel, task: pending.get(name) });
  else if (tsPending.has(name)) {
    const how = describeChange(baseline.get(rel), final.get(rel));
    // Only the SDK stamp moved: no TS drift left, so it's stale (below).
    if (how) deferred.push({ rel, task: tsPending.get(name), how });
  } else drift.push(rel);
}
restore(baseline, [...kept, ...deferred].map((k) => k.rel));

// A PENDING_TS_RERECORD entry is checked when a recorder that names its
// fixture ran: with no content change left to defer, the entry is stale.
const staleTs = [];
const uncheckedTs = [];
for (const [name, task] of tsPending) {
  const rels = [...baseline.keys()].filter((rel) => basename(rel) === name);
  if (!rels.length) continue; // sdk_snapshot.rs rejects an entry with no fixture
  if (deferredRuns.some((d) => d.rec.names.has(name))) continue; // reported as deferred
  const recs = ranOk.filter((r) => r.names.has(name));
  if (!recs.length) {
    uncheckedTs.push({ name, task });
    continue;
  }
  if (deferred.some((d) => basename(d.rel) === name)) continue;
  const wrote = rels.some((rel) => writers.has(rel));
  const why = !wrote
    ? `${recs.map((r) => r.file).join(", ")} ran but didn't write it`
    : changedFixtures.some((rel) => basename(rel) === name)
      ? "it re-records with only its SDK stamp changed: commit the re-record"
      : "it re-records with no change";
  staleTs.push({ name, task, why });
}

// Every SDK-stamped fixture is the default set's to write.
const unwritten = [];
if (defaultSet) {
  // A skipped or failed recorder's fixtures, by the `x-y-golden.mjs` ->
  // `x_y_golden.json` naming, are already accounted for.
  const excused = new Set([...skipped, ...failedRecs, ...skippedPending.map((p) => p.rec)].map((r) => r.stem));
  for (const [rel, f] of baseline) {
    if (writers.has(rel) || recordedSdk(rel, f.bytes) === null) continue;
    const conventional = basename(rel).replace(/_golden\.json$/, "").replace(/\.json$/, "").replaceAll("_", "-");
    if (excused.has(conventional)) continue;
    unwritten.push(rel);
  }
}

// ---------------------------------- report --------------------------------

const lines = [];
const mins = ((Date.now() - startedAt) / 60_000).toFixed(1);
const ran = selected.length - skipped.length - skippedPending.length;
lines.push(`rerecord-goldens: ${ran} recorders (${scope}), each run twice, ${mins} min`);
if (changed) {
  const added = selected.filter((r) => !r.sdk);
  lines.push(
    `  changed since ${opts.changedSince} (merge base ${changed.base.slice(0, 12)}): ${changed.files.length} files; ` +
      `${reached.size} recorders read them, ${added.length} beyond the SDK-stamped set`,
  );
  for (const r of added) lines.push(`    + ${r.file} (${hitText(reached.get(r.file))})`);
}
if (skipped.length) lines.push(`  skipped on ${process.platform}: ${skipped.map((r) => r.file).join(", ")}`);
for (const p of skippedPending) lines.push(`  not run, pending re-record: ${p.rec.file} -> ${p.why}`);
for (const f of failed) lines.push(`  FAILED ${f}`);
for (const n of nondeterministic) lines.push(`  NONDETERMINISTIC (the two runs differ) ${n}`);
for (const u of unwritten) lines.push(`  NOT RE-RECORDED: ${u} is SDK-stamped, but no recorder in the set wrote it`);
for (const k of kept) lines.push(`  pending re-record (${k.task}, PENDING_RERECORD): ${k.rel} kept as committed`);
for (const d of deferred) {
  lines.push(`  deferred TS drift (${d.task}, PENDING_TS_RERECORD): ${d.rel} kept as committed`);
  for (const h of d.how) lines.push(`      ${h}`);
}
for (const d of deferredRuns) lines.push(`  deferred TS drift (${d.tasks}, PENDING_TS_RERECORD): ${d.rec.file} ${d.why}`);
for (const u of uncheckedTs) lines.push(`  PENDING_TS_RERECORD ${u.name} (${u.task}): not checked, no recorder in this run wrote it`);
for (const s of staleTs) {
  lines.push(
    `  STALE PENDING_TS_RERECORD entry (${s.task}): ${s.name}: ${s.why}. Remove the entry ` +
      "(rust/crates/claudius-agent/tests/sdk_snapshot.rs) and update the task.",
  );
}
if (drift.length) {
  const stampOnly = [];
  const behaviour = [];
  for (const rel of drift) {
    const how = describeChange(baseline.get(rel), final.get(rel));
    if (how) behaviour.push({ rel, how });
    else stampOnly.push(rel);
  }
  lines.push(
    `  CHANGED versus the committed fixtures (${drift.length}): ${behaviour.length} in content, ` +
      `${stampOnly.length} only in the SDK version stamp`,
  );
  for (const { rel, how } of behaviour.slice(0, 10)) {
    lines.push(`    ${rel}  (${writers.get(rel) ?? "?"})`);
    for (const d of how) lines.push(`      ${d}`);
  }
  if (behaviour.length > 10) lines.push(`    ... and ${behaviour.length - 10} more in content`);
  if (stampOnly.length) {
    const names = stampOnly.map((rel) => basename(rel));
    for (let i = 0; i < names.length; i += 4) lines.push(`    stamp only: ${names.slice(i, i + 4).join(", ")}`);
  }
  if (opts.check) {
    restore(baseline, drift);
    lines.push(
      "  The fixtures were put back. Re-record them (node rust/scripts/rerecord-goldens.mjs), commit them, and make " +
        "`cargo test --workspace` pass: port the change in Rust, or keep the old fixture and list it, with a " +
        "rust/TODO.md task, in rust/crates/claudius-agent/tests/sdk_snapshot.rs: PENDING_RERECORD when it stays on an " +
        "older SDK, PENDING_TS_RERECORD when only the TS moved.",
    );
  } else {
    lines.push("  Re-recorded fixtures are in place: review them, commit them, and run cargo test --workspace.");
  }
} else {
  lines.push(`  no fixture changed (${baseline.size} files checked)`);
}
if (opts.check) restore(baseline, changedPaths(baseline, snapshot(baseline)));
const bad =
  failed.length + nondeterministic.length + unwritten.length + staleTs.length + (opts.check ? drift.length : 0);
lines.push(`rerecord-goldens: ${bad ? "FAILED" : "ok"}`);

const text = `${lines.join("\n")}\n`;
process.stdout.write(`\n${text}`);
if (opts.report) writeFileSync(opts.report, text);
process.exit(bad ? 1 : 0);
