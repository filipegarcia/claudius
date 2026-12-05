#!/usr/bin/env node
// Golden fixture for CC 2.1.317's permission-mode record (R14n): a session
// records each committed mode switch in its state bag (`permissionMode` +
// `permissionModeAt`), and a revive picks the newer of that record and the
// transcript's last stamp. Recorded from the TS sources:
//
//   node rust/scripts/permission-mode-record-golden.mjs   (node@22:
//                                                           sessions-db.ts
//                                                           needs
//                                                           better-sqlite3)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp root, TZ pinned (a timestamp without a zone is
// local time) and a resolve hook for the extensionless / `@/` imports, twice
// (two temp roots); both recordings must agree byte for byte.
//
// Records:
// - `read`: `readPermissionModeRecord(JSON.parse(text))` over state bags;
// - `pick`: `pickRecordedPermissionMode(transcript, persisted)` over every
//   pairing of a table of transcript stamps and persisted records;
// - `transcripts`: `lastRecordedPermissionModeAt(id, cwd)` over transcript
//   texts (written as is to `projectRoot(cwd)/<id>.jsonl`; null: no file);
// - `resume`: per scenario, a transcript text (or none) and a session row
//   whose `state` is `bag` (a text), or the column's default
//   (`defaultRow`), or no row, or no database at all (`noDb`); then
//   `lastRecordedPermissionModeAt`, `persistedPermissionMode` and
//   `resumePermissionMode(id, cwd, fallback)` for each fallback (null for
//   `undefined`). No session is live, as after the reaper or a restart.
//
// Written to rust/crates/claudius-core/tests/fixtures/permission_mode_record_golden.json
// and replayed by crates/claudius-core/tests/permission_mode_record_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-core/tests/fixtures/permission_mode_record_golden.json");
const TZ = "America/New_York";

// ------------------------------- recording -------------------------------

if (!process.env.PERMISSION_MODE_RECORD_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "permission-mode-record-golden-")));
    try {
      mkdirSync(join(root, "home"));
      mkdirSync(join(root, "config"));
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          // db.ts reads its migrations from `process.cwd()/lib/server/db-migrations`.
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: join(root, "home"),
            CLAUDE_CONFIG_DIR: join(root, "config"),
            TZ,
            PERMISSION_MODE_RECORD_GOLDEN_CHILD: root,
          },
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
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  console.log(
    `wrote ${out.slice(repo.length + 1)}: ${fixture.read.length} read, ${fixture.pick.length} pick, ` +
      `${fixture.transcripts.length} transcripts, ${fixture.resume.length} resume scenarios (TZ ${fixture.tz}, stable)`,
  );
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT = process.env.PERMISSION_MODE_RECORD_GOLDEN_CHILD;

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
export async function resolve(spec, ctx, next) {
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  try {
    return await next(s, ctx);
  } catch (e) {
    // A bare CJS subpath without an exports map (\`next/server\`).
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const { readPermissionModeRecord, pickRecordedPermissionMode } = await import(
  join(repo, "lib/shared/permission-mode-record.ts")
);
const { lastRecordedPermissionModeAt, persistedPermissionMode, resumePermissionMode } = await import(
  join(repo, "lib/server/session-resume.ts")
);
const { openDb, closeDb, projectRoot } = await import(join(repo, "lib/server/db.ts"));

const T0 = Date.parse("2026-11-03T10:00:00.000Z");
const L = (o) => JSON.stringify(o);
const iso = (ms) => new Date(ms).toISOString();
/** A prompt line: `at` a number (ISO), a string (as is), or absent. */
const prompt = (mode, at, extra = {}) =>
  L({
    type: "user",
    permissionMode: mode,
    message: { role: "user", content: "hi" },
    ...(at === undefined ? {} : { timestamp: typeof at === "number" ? iso(at) : at }),
    ...extra,
  });
const modeLine = (mode, at) =>
  L({ type: "permission-mode", permissionMode: mode, sessionId: "s", ...(at === undefined ? {} : { timestamp: typeof at === "number" ? iso(at) : at }) });
const lines = (...ls) => ls.map((l) => `${l}\n`).join("");

// ---- readPermissionModeRecord ----
const READ = [
  "{}",
  '{"permissionMode":"plan","permissionModeAt":1793700000000}',
  '{"permissionModeAt":1793700000000,"permissionMode":"default"}',
  '{"permissionMode":"plan"}',
  '{"permissionModeAt":1793700000000}',
  '{"permissionMode":"plan","permissionModeAt":"1793700000000"}',
  '{"permissionMode":"plan","permissionModeAt":"x"}',
  '{"permissionMode":"plan","permissionModeAt":null}',
  '{"permissionMode":"plan","permissionModeAt":true}',
  '{"permissionMode":"plan","permissionModeAt":[1]}',
  '{"permissionMode":"plan","permissionModeAt":{}}',
  '{"permissionMode":"plan","permissionModeAt":1e400}',
  '{"permissionMode":"plan","permissionModeAt":-1e400}',
  '{"permissionMode":"plan","permissionModeAt":0}',
  '{"permissionMode":"plan","permissionModeAt":-0}',
  '{"permissionMode":"plan","permissionModeAt":-5}',
  '{"permissionMode":"plan","permissionModeAt":1.5}',
  '{"permissionMode":"plan","permissionModeAt":1e21}',
  '{"permissionMode":"plan","permissionModeAt":1793700000000.25}',
  '{"permissionMode":"","permissionModeAt":1793700000000}',
  '{"permissionMode":" ","permissionModeAt":1793700000000}',
  '{"permissionMode":5,"permissionModeAt":1793700000000}',
  '{"permissionMode":null,"permissionModeAt":1793700000000}',
  '{"permissionMode":["plan"],"permissionModeAt":1793700000000}',
  '{"permissionMode":{"mode":"plan"},"permissionModeAt":1793700000000}',
  '{"permissionMode":"PLAN","permissionModeAt":1793700000000}',
  '{"permissionMode":"anything","permissionModeAt":1793700000000}',
  '{"permissionMode":"plan","permissionModeAt":1793700000000,"permissionMode":"acceptEdits"}',
  '{"permissionMode":"plan","permissionModeAt":"x","permissionModeAt":1793700000001}',
  '{"priorPlan":"p","manualTodoOverrides":{"1":"done"},"permissionMode":"plan","permissionModeAt":1793700000000}',
];
const read = READ.map((text) => ({ text, record: readPermissionModeRecord(JSON.parse(text)) }));

// ---- pickRecordedPermissionMode ----
const TRANSCRIPT_MODES = ["plan", "default", "acceptEdits", ""];
const TRANSCRIPT_ATS = [null, T0 - 1, T0, T0 + 1, T0 + 0.5];
const PERSISTED_MODES = ["plan", "default", "acceptEdits", "bypassPermissions"];
const PERSISTED_ATS = [T0 - 1, T0, T0 + 1, T0 + 0.5, -1, 1e21];
const transcriptsT = [null, ...TRANSCRIPT_MODES.flatMap((mode) => TRANSCRIPT_ATS.map((at) => ({ mode, at })))];
const persistedT = [null, ...PERSISTED_MODES.flatMap((mode) => PERSISTED_ATS.map((at) => ({ mode, at })))];
const pick = [];
for (const transcript of transcriptsT) {
  for (const persisted of persistedT) {
    pick.push({ transcript, persisted, picked: pickRecordedPermissionMode(transcript, persisted) });
  }
}

// ---- lastRecordedPermissionModeAt ----
const TCWD = join(ROOT, "transcripts");
mkdirSync(TCWD, { recursive: true });
mkdirSync(projectRoot(TCWD), { recursive: true });
const TRANSCRIPTS = [
  ["dated ISO", lines(prompt("plan", T0))],
  ["the last stamp wins", lines(prompt("plan", T0), L({ type: "assistant", timestamp: iso(T0 + 1) }), prompt("default", T0 + 5))],
  ["an undated mode line after a dated prompt", lines(prompt("default", T0 + 5), L({ type: "assistant", timestamp: iso(T0 + 50) }), modeLine("acceptEdits"))],
  ["a dated prompt after an undated mode line", lines(modeLine("plan"), prompt("default", T0 + 9))],
  ["a dated mode line", lines(prompt("default", T0), modeLine("plan", T0 + 3))],
  ["no timestamps at all", lines(prompt("plan"))],
  ["a dated sidechain line is skipped", lines(prompt("plan", T0), prompt("default", T0 + 7, { isSidechain: true }))],
  ["a dated non-mode line doesn't date it", lines(prompt("plan"), L({ type: "assistant", permissionMode: "default", timestamp: iso(T0) }))],
  ["a non-string mode keeps the last one", lines(prompt("plan", T0), L({ type: "user", permissionMode: 5, timestamp: iso(T0 + 1) }))],
  ["an empty mode counts", lines(prompt("plan", T0), prompt("", T0 + 2))],
  ["no ms", lines(prompt("plan", "2026-11-03T10:00:00Z"))],
  ["an offset", lines(prompt("plan", "2026-11-03T10:00:00.000+01:00"))],
  ["local time (no zone)", lines(prompt("plan", "2026-11-03T10:00:00"))],
  ["a date only (UTC)", lines(prompt("plan", "2026-11-03"))],
  ["the legacy toString form", lines(prompt("plan", "Tue Nov 03 2026 10:00:00 GMT+0100"))],
  ["a legacy local date", lines(prompt("plan", "Nov 3, 2026"))],
  ["more than ms digits", lines(prompt("plan", "2026-11-03T10:00:00.123456Z"))],
  ["the last valid time", lines(prompt("plan", "+275760-09-13T00:00:00.000Z"))],
  ["past the last valid time", lines(prompt("plan", "+275760-09-13T00:00:00.001Z"))],
  ["an unparseable timestamp", lines(prompt("plan", "x"))],
  ["an empty timestamp", lines(prompt("plan", ""))],
  ["a number timestamp", lines(L({ type: "user", permissionMode: "plan", timestamp: T0 }))],
  ["a null timestamp", lines(L({ type: "user", permissionMode: "plan", timestamp: null }))],
  ["an object timestamp", lines(L({ type: "user", permissionMode: "plan", timestamp: {} }))],
  ["a duplicate timestamp key: the last one", `{"type":"user","permissionMode":"plan","timestamp":"x","timestamp":"2026-11-03T10:00:00.000Z"}\n`],
  ["a dated line then an undated one with a bad stamp", lines(prompt("plan", T0), prompt("default", "nope"))],
  ["an empty file", ""],
  ["no file", null],
];
const transcripts = [];
for (const [i, [label, text]] of TRANSCRIPTS.entries()) {
  const id = `t-${i}`;
  if (text !== null) writeFileSync(join(projectRoot(TCWD), `${id}.jsonl`), text);
  transcripts.push({ label, id, text, at: await lastRecordedPermissionModeAt(id, TCWD) });
}

// ---- resumePermissionMode, no session live ----
const rec = (mode, at) => L({ permissionMode: mode, permissionModeAt: at });
const RESUME = [
  // The TS tests' cases.
  ["switched to plan after the last prompt", { transcript: lines(prompt("default", T0)), bag: rec("plan", T0 + 60_000) }],
  ["plan accepted after the last plan-mode prompt", { transcript: lines(prompt("plan", T0)), bag: rec("acceptEdits", T0 + 60_000) }],
  ["a switch older than the last prompt", { transcript: lines(prompt("default", T0 + 60_000)), bag: rec("plan", T0) }],
  ["nothing persisted", { transcript: lines(prompt("plan", T0)) }],
  ["a newer persisted bypass still falls back", { transcript: lines(prompt("default", T0)), bag: rec("bypassPermissions", T0 + 60_000) }],
  ["a CLI Shift+Tab into plan (undated)", { transcript: lines(prompt("default", T0), modeLine("plan")), bag: rec("acceptEdits", T0 + 60_000) }],
  ["a switch before the first prompt (no transcript)", { bag: rec("plan", T0) }],
  // Ties.
  ["equal stamps: the transcript's default wins", { transcript: lines(prompt("default", T0)), bag: rec("plan", T0) }],
  ["equal stamps: the transcript's plan wins", { transcript: lines(prompt("plan", T0)), bag: rec("default", T0) }],
  ["half a millisecond later", { transcript: lines(prompt("default", T0)), bag: rec("plan", T0 + 0.5) }],
  ["half a millisecond earlier", { transcript: lines(prompt("plan", T0)), bag: rec("default", T0 - 0.5) }],
  // Undated transcript stamps.
  ["undated default vs a persisted default", { transcript: lines(modeLine("default")), bag: rec("default", T0) }],
  ["undated acceptEdits vs a persisted plan", { transcript: lines(modeLine("acceptEdits")), bag: rec("plan", T0) }],
  ["undated plan vs a persisted default", { transcript: lines(modeLine("plan")), bag: rec("default", T0) }],
  ["an unparseable stamp reads as undated", { transcript: lines(prompt("default", "x")), bag: rec("plan", T0 - 1e12) }],
  // Malformed records.
  ["a record without a stamp", { transcript: lines(prompt("default", T0)), bag: L({ permissionMode: "plan" }) }],
  ["a record with a string stamp", { transcript: lines(prompt("default", T0)), bag: L({ permissionMode: "plan", permissionModeAt: String(T0 + 60_000) }) }],
  ["a record with a null stamp", { transcript: lines(prompt("default", T0)), bag: L({ permissionMode: "plan", permissionModeAt: null }) }],
  ["a record with a boolean stamp", { transcript: lines(prompt("default", T0)), bag: L({ permissionMode: "plan", permissionModeAt: true }) }],
  ["a record with an overflowing stamp", { transcript: lines(prompt("default", T0)), bag: '{"permissionMode":"plan","permissionModeAt":1e400}' }],
  ["a record with an empty mode", { transcript: lines(prompt("plan", T0)), bag: rec("", T0 + 60_000) }],
  ["a record with a non-string mode", { transcript: lines(prompt("plan", T0)), bag: L({ permissionMode: 5, permissionModeAt: T0 + 60_000 }) }],
  ["a huge stamp wins", { transcript: lines(prompt("default", T0)), bag: rec("plan", 1e21) }],
  ["a negative stamp loses", { transcript: lines(prompt("plan", T0)), bag: rec("default", -1) }],
  ["a record among other keys", { transcript: lines(prompt("default", T0)), bag: L({ priorPlan: "p", todosClearedAt: T0, permissionMode: "plan", permissionModeAt: T0 + 1 }) }],
  // Bags that aren't records at all.
  ["a malformed bag", { transcript: lines(prompt("plan", T0)), bag: "{" }],
  ["an array bag", { transcript: lines(prompt("plan", T0)), bag: "[1]" }],
  ["a null bag text", { transcript: lines(prompt("default", T0)), bag: "null" }],
  ["a string bag", { transcript: lines(prompt("plan", T0)), bag: '"plan"' }],
  ["an empty bag text", { transcript: lines(prompt("plan", T0)), bag: "" }],
  ["a row with the default state", { transcript: lines(prompt("plan", T0)), defaultRow: true }],
  ["no row", { transcript: lines(prompt("default", T0)) }],
  ["neither", {}],
  ["no database", { transcript: lines(prompt("plan", T0)), noDb: true }],
  ["no database, no transcript", { noDb: true }],
  // An id the transcript reader refuses still reads its row.
  ["an id with a space", { id: "a b", transcript: lines(prompt("default", T0)), bag: rec("plan", T0) }],
];
const FALLBACKS = [null, "default", "acceptEdits"];
const resume = [];
for (const [i, [label, spec]] of RESUME.entries()) {
  const cwd = join(ROOT, "resume", String(i));
  mkdirSync(cwd, { recursive: true });
  const id = spec.id ?? `r-${i}`;
  if (spec.transcript !== undefined) {
    mkdirSync(projectRoot(cwd), { recursive: true });
    if (/^[\w-]+$/.test(id)) writeFileSync(join(projectRoot(cwd), `${id}.jsonl`), spec.transcript);
  }
  if (!spec.noDb) {
    const db = await openDb(cwd);
    if (spec.bag !== undefined) {
      db.prepare("INSERT INTO sessions(id, cwd, state, created_at, updated_at, last_seen_at) VALUES (?, ?, ?, 0, 0, 0)").run(id, cwd, spec.bag);
    } else if (spec.defaultRow) {
      db.prepare("INSERT INTO sessions(id, cwd, created_at, updated_at, last_seen_at) VALUES (?, ?, 0, 0, 0)").run(id, cwd);
    }
    closeDb(cwd);
  }
  const results = [];
  for (const fallback of FALLBACKS) {
    results.push([fallback, (await resumePermissionMode(id, cwd, fallback ?? undefined)) ?? null]);
  }
  resume.push({
    label,
    id,
    transcript: spec.transcript ?? null,
    ...(spec.bag !== undefined ? { bag: spec.bag } : {}),
    ...(spec.defaultRow ? { defaultRow: true } : {}),
    ...(spec.noDb ? { noDb: true } : {}),
    at: await lastRecordedPermissionModeAt(id, cwd),
    persisted: await persistedPermissionMode(id, cwd),
    results,
  });
  closeDb(cwd);
}

const norm = (v) => JSON.parse(JSON.stringify(v).split(ROOT).join("$ROOT"));
writeFileSync(
  join(ROOT, "out.json"),
  JSON.stringify(norm({ node: process.version, tz: process.env.TZ, t0: T0, read, pick, transcripts, resume })),
);
process.exit(0);
