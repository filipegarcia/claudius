#!/usr/bin/env node
// Golden fixture for U07g: ChatSurface's session cost cap, `todayKey()` and
// the `capBreached` block (sessionCapUsd, sessionSpentUsd, overrideKey,
// sessionOverridden), recorded from the real TS source:
//
//   node rust/scripts/limits-cap-golden.mjs     (node@22)
//
// The component is JSX, which the type stripper can't load, so the two rules
// are cut out of components/chat/ChatSurface.tsx's source text (each marker
// must occur exactly once) into a .ts module in a temp dir and imported from
// there. Re-runs itself under `--experimental-transform-types` with HOME in
// a temp dir, twice; both recordings must agree byte for byte. `new Date()`
// reads a pinned clock (2001-02-03T12:00:00.000Z unless a case moves it) and
// TZ is switched in-process per case (UTC unless a case says otherwise).
//
// Each case is `{ section, tz, ms, state, usage, sessionId, day, out }`:
// `state` is `limits.state` (null: no answer yet), `usage` is
// `session.usage` (null: none), `sessionId` is `session.sessionId`; all went
// through `JSON.stringify` / `JSON.parse` first. `day` is `todayKey()` at
// that instant and zone. `out` is `{ sessionCapUsd, sessionSpentUsd,
// overrideKey, sessionOverridden, capBreached }`, or `{ threw }` where the
// render would throw (a state without `limits`, or without `overrides` once
// there is an override key).
//
// Written to rust/app/crates/claudius-app/tests/fixtures/limits_cap_golden.json
// and replayed by app/crates/claudius-app/tests/limits_cap_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-app/tests/fixtures/limits_cap_golden.json");

if (!process.env.LIMITS_CAP_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "limits-cap-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", LIMITS_CAP_GOLDEN_CHILD: root },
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
  const by = {};
  for (const c of fixture.cases) by[c.section] = (by[c.section] ?? 0) + 1;
  const counts = Object.entries(by).map(([k, n]) => `${k} ${n}`);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.LIMITS_CAP_GOLDEN_CHILD;

// ------------------------------- the rules, cut out of the JSX

/** The text of `file` from `start` (which must occur exactly once) through `end`. */
function cut(file, start, end) {
  const src = readFileSync(join(repo, file), "utf8");
  const at = src.indexOf(start);
  if (at < 0 || src.indexOf(start, at + 1) >= 0) {
    throw new Error(`${file} no longer holds \`${start}\` exactly once: update the recorder`);
  }
  const stop = src.indexOf(end, at + start.length);
  if (stop < 0) throw new Error(`${file}: \`${start}\` has no closing \`${end}\``);
  return src.slice(at, stop + end.length);
}

const CS = "components/chat/ChatSurface.tsx";
const extracted = [
  "// Cut out of ChatSurface.tsx by limits-cap-golden.mjs.",
  cut(CS, "function todayKey(): string {", "\n}"),
  "export { todayKey };",
  "export function cap(limits: any, session: any) {",
  cut(
    CS,
    "  const sessionCapUsd = limits.state?.limits.sessionUsd ?? 0;",
    "sessionCapUsd > 0 && sessionSpentUsd >= sessionCapUsd && !sessionOverridden;",
  ),
  "  return { sessionCapUsd, sessionSpentUsd, overrideKey, sessionOverridden, capBreached };",
  "}",
].join("\n");
const extractedPath = join(ROOT_DIR, "extracted.ts");
writeFileSync(extractedPath, extracted);

// The pinned clock: `new Date()` and `Date.now()` both read it.
const RealDate = Date;
const BASE = RealDate.UTC(2001, 1, 3, 12);
let clock = BASE;
globalThis.Date = class extends RealDate {
  constructor(...args) {
    if (args.length === 0) super(clock);
    else super(...args);
  }
  static now() {
    return clock;
  }
};

const X = await import(pathToFileURL(extractedPath).href);

// ------------------------------------------------------------------- cases

const cases = [];
const DAY = "2001-02-03";
const key = (sid, day = DAY) => `session:${sid}:${day}`;

function record(section, input, tz = "UTC", ms = BASE) {
  const { state, usage, sessionId } = JSON.parse(JSON.stringify(input));
  process.env.TZ = tz;
  clock = ms;
  const day = X.todayKey();
  let res;
  try {
    res = X.cap({ state }, { usage, sessionId });
  } catch (e) {
    res = { threw: e instanceof Error ? `${e.name}: ${e.message}` : String(e) };
  }
  cases.push({ section, tz, ms, state, usage, sessionId, day, out: JSON.parse(JSON.stringify(res)) });
  process.env.TZ = "UTC";
  clock = BASE;
}

// Caps against spends: number, string (two strings compare as text), the
// `?? 0` fallbacks, values `Number()` reads oddly.
const CAPS = [undefined, null, 0, -1, 0.5, 9, "0.5", "9", "abc", "", true, false, [0.5], [], {}];
const SPENDS = [
  "no usage",
  undefined,
  null,
  0,
  0.4999,
  0.5,
  0.75,
  10,
  "0.75",
  "10",
  "abc",
  true,
  [1],
  {},
];
for (const capUsd of CAPS) {
  for (const spent of SPENDS) {
    const limits = capUsd === undefined ? {} : { sessionUsd: capUsd };
    const usage = spent === "no usage" ? null : spent === undefined ? {} : { totalCostUsd: spent };
    record("values", { state: { limits, overrides: {} }, usage, sessionId: "s1" });
  }
}

// The override: its value's truthiness, whose it is, no session id.
const OVERRIDES = [true, false, 1, 0, "", "yes", null, {}, []];
for (const sessionId of [null, "", "s1", "s2"]) {
  for (const v of OVERRIDES) {
    record("overrides", {
      state: { limits: { sessionUsd: 0.5 }, overrides: { [key("s1")]: v } },
      usage: { totalCostUsd: 0.75 },
      sessionId,
    });
  }
  for (const overrides of [
    "abc",
    5,
    [],
    [true],
    { [key("s1", "2001-02-02")]: true },
    { "session:s1": true },
    { [key("")]: true },
  ]) {
    record("overrides", {
      state: { limits: { sessionUsd: 0.5 }, overrides },
      usage: { totalCostUsd: 0.75 },
      sessionId,
    });
  }
}

// The override lifts the cap for its local calendar day only.
const AROUND = [
  ["UTC", RealDate.UTC(2001, 1, 3, 23, 59, 59, 999)],
  ["UTC", RealDate.UTC(2001, 1, 4)],
  ["America/Los_Angeles", RealDate.UTC(2001, 1, 4, 7, 59, 59, 999)],
  ["America/Los_Angeles", RealDate.UTC(2001, 1, 4, 8)],
  ["Asia/Tokyo", RealDate.UTC(2001, 1, 2, 15)],
  ["Asia/Tokyo", RealDate.UTC(2001, 1, 3, 14, 59, 59, 999)],
  ["Asia/Tokyo", RealDate.UTC(2001, 1, 3, 15)],
  ["Asia/Kolkata", RealDate.UTC(2001, 1, 3, 18, 29, 59, 999)],
  ["Asia/Kolkata", RealDate.UTC(2001, 1, 3, 18, 30)],
  ["Pacific/Kiritimati", RealDate.UTC(2001, 1, 2, 10)],
  ["Pacific/Kiritimati", RealDate.UTC(2001, 1, 3, 9, 59, 59, 999)],
  ["Pacific/Pago_Pago", RealDate.UTC(2001, 1, 4, 10, 59, 59, 999)],
  ["Pacific/Pago_Pago", RealDate.UTC(2001, 1, 4, 11)],
];
for (const [tz, ms] of AROUND) {
  record(
    "days",
    {
      state: { limits: { sessionUsd: 0.5 }, overrides: { [key("s1")]: true } },
      usage: { totalCostUsd: 0.75 },
      sessionId: "s1",
    },
    tz,
    ms,
  );
}

// States the render throws on (the Rust reads them as no cap / no override).
for (const sessionId of [null, "s1"]) {
  for (const state of ["x", 5, [], {}, { limits: null }, { limits: { sessionUsd: 0.5 } }, { limits: { sessionUsd: 0.5 }, overrides: null }]) {
    record("throws", { state, usage: { totalCostUsd: 0.75 }, sessionId });
  }
}
// Usages that aren't objects: read through, no throw.
for (const usage of ["x", 5, [], [0.75], true]) {
  record("usages", { state: { limits: { sessionUsd: 0.5 }, overrides: {} }, usage, sessionId: "s1" });
}

/** JSON with every non-ASCII code unit as a `\u` escape. */
const ascii = (s) => s.replace(/[\u0080-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
writeFileSync(join(ROOT_DIR, "out.json"), `${ascii(JSON.stringify({ cases }, null, 1))}\n`);
