#!/usr/bin/env node
// Re-records the golden fixtures from the real TS and Agent SDK, twice, and
// reports what changed: the Rust drift net that the sdk-update / cc-parity
// gate runs (rust/scripts/update-gate.sh, TODO T05a).
//
//   node rust/scripts/rerecord-goldens.mjs [--check] [--all] [--list]
//                                          [--report FILE] [--timeout-min N]
//                                          [NAME ...]
//
//   (node 22, as the recorders; bun on PATH for the bun recorders; cargo for
//   the ones that build claudius-fake-claude)
//
// Which recorders: by default the SDK-stamped ones, whose source writes
// `sdkVersion` or `recordedWith`. Their fixtures are the ones
// crates/claudius-agent/tests/sdk_snapshot.rs ties to SDK_VERSION, so an SDK
// bump changes every one of them. `--all` takes every `*-golden.mjs` and
// golden-wire.mjs. NAMEs (`models`, `models-golden`, `models-golden.mjs`)
// pick recorders by name instead. `--list` prints the selection and exits.
//
// Each recorder runs twice, one at a time, from the repo root, under the
// runtime its header names (`//   bun rust/scripts/...`, or a bun shebang:
// bun; else this node). Recorders whose header says `(macOS` are skipped on
// other platforms. Every file under rust/crates/*/tests/fixtures and
// rust/app/crates/*/tests/fixtures is snapshotted before the first run and
// after each run. A fixture that the second run wrote differently from the
// first means a nondeterministic recorder, and fails the run.
//
// A fixture listed in sdk_snapshot.rs's PENDING_RERECORD is stale on purpose,
// and the task named there re-records it (run its recorder directly): the
// recorder whose source names it doesn't run (it may not even run on this SDK:
// list-sessions-golden.mjs doesn't on 0.3.327), and any other recorder that
// writes it gets its committed bytes put back.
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
// recorder, or an SDK-stamped fixture no recorder wrote; 2 a missing tool or
// bad arguments.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const SNAPSHOT_RS = join(rustDir, "crates/claudius-agent/tests/sdk_snapshot.rs");

// ------------------------------- arguments --------------------------------

function usage(msg) {
  if (msg) console.error(`rerecord-goldens: ${msg}`);
  console.error(
    "usage: node rust/scripts/rerecord-goldens.mjs [--check] [--all] [--list] [--report FILE] [--timeout-min N] [NAME ...]",
  );
  process.exit(2);
}

const opts = { check: false, all: false, list: false, report: null, timeoutMin: 30, names: [] };
{
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--check") opts.check = true;
    else if (a === "--all") opts.all = true;
    else if (a === "--list") opts.list = true;
    else if (a === "--report") opts.report = argv[++i] ?? usage("--report needs a file");
    else if (a === "--timeout-min") {
      opts.timeoutMin = Number(argv[++i]);
      if (!(opts.timeoutMin > 0)) usage("--timeout-min needs a positive number");
    } else if (a === "-h" || a === "--help") usage();
    else if (a.startsWith("-")) usage(`unknown flag ${a}`);
    else opts.names.push(a);
  }
  if (opts.all && opts.names.length) usage("--all and NAMEs don't mix");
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

const every = recorders();
let selected;
let scope;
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
}

if (opts.list) {
  for (const r of selected) {
    const tags = [r.runtime, r.sdk ? "sdk" : null, r.fake ? "fake-cli" : null, r.macOnly ? "macOS" : null].filter(Boolean);
    console.log(`${r.file}  (${tags.join(", ")})`);
  }
  console.log(`${selected.length} recorders (${scope})`);
  process.exit(0);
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

/** PENDING_RERECORD's entries: fixture file name -> owning task. */
function pendingRerecord() {
  const out = new Map();
  if (!existsSync(SNAPSHOT_RS)) return out;
  const src = readFileSync(SNAPSHOT_RS, "utf8");
  const m = /const PENDING_RERECORD: &\[\(&str, &str\)\] = &\[([\s\S]*?)\n\];/.exec(src);
  if (!m) {
    console.error(`rerecord-goldens: no PENDING_RERECORD list in ${relative(repo, SNAPSHOT_RS)}`);
    process.exit(2);
  }
  const body = m[1].replace(/\/\/[^\n]*/g, "");
  for (const e of body.matchAll(/\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,?\s*\)/g)) out.set(e[1], e[2]);
  return out;
}
const pending = pendingRerecord();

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
const writers = new Map(); // fixture -> recorder that wrote it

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
    failed.push(`${rec.file}: ${runs.find((r) => !r.ok).why}`);
    failedRecs.push(rec);
    continue;
  }
  const differ = changedPaths(runs[0].snap, runs[1].snap);
  if (differ.length) nondeterministic.push(`${rec.file}: ${differ.join(", ")}`);
}

const final = prev;
const changed = changedPaths(baseline, final);
const kept = [];
const drift = [];
for (const rel of changed) {
  const task = pending.get(basename(rel));
  if (task) kept.push({ rel, task });
  else drift.push(rel);
}
restore(baseline, kept.map((k) => k.rel));

// Every SDK-stamped fixture is the default set's to write.
const unwritten = [];
if (scope === "SDK-stamped") {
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
if (skipped.length) lines.push(`  skipped on ${process.platform}: ${skipped.map((r) => r.file).join(", ")}`);
for (const p of skippedPending) lines.push(`  not run, pending re-record: ${p.rec.file} -> ${p.why}`);
for (const f of failed) lines.push(`  FAILED ${f}`);
for (const n of nondeterministic) lines.push(`  NONDETERMINISTIC (the two runs differ) ${n}`);
for (const u of unwritten) lines.push(`  NOT RE-RECORDED: ${u} is SDK-stamped, but no recorder in the set wrote it`);
for (const k of kept) lines.push(`  pending re-record (${k.task}, PENDING_RERECORD): ${k.rel} kept as committed`);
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
        "`cargo test --workspace` pass: port the change in Rust, or keep the old fixture and list it in PENDING_RERECORD " +
        "(rust/crates/claudius-agent/tests/sdk_snapshot.rs) with a rust/TODO.md task.",
    );
  } else {
    lines.push("  Re-recorded fixtures are in place: review them, commit them, and run cargo test --workspace.");
  }
} else {
  lines.push(`  no fixture changed (${baseline.size} files checked)`);
}
const bad = failed.length + nondeterministic.length + unwritten.length + (opts.check ? drift.length : 0);
lines.push(`rerecord-goldens: ${bad ? "FAILED" : "ok"}`);

const text = `${lines.join("\n")}\n`;
process.stdout.write(`\n${text}`);
if (opts.report) writeFileSync(opts.report, text);
process.exit(bad ? 1 : 0);
