#!/usr/bin/env node
// Golden fixture for the status line's seams (U09c): the done time's
// clock settings (lib/shared/time-format.ts resolveClockOptions /
// isValidTimeZone, lib/client/format-message-time.ts formatClockTime with
// those options), the verbosity labels (lib/shared/verbose.ts), and the
// rules components/chat/SessionPicker.tsx, SessionNotifyMenu.tsx and
// ChatSurface.tsx keep inline (the picker's label, row meta and
// cwdBasename, `pickerSessions`, the bell's tooltip).
//
//   node rust/scripts/status-seams-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir, TZ=UTC and a resolve hook for the `@/` and extensionless imports,
// twice; both recordings must agree byte for byte. The components are JSX,
// so their inline rules are cut out of the real source text (each marker
// must occur exactly once) into a .ts module in the temp dir.
//
// Every section is a list of `{ args, out }`: `args` went through
// `JSON.stringify` / `JSON.parse` before the call, `out` is the result with
// `undefined` as `null`; the file is ASCII, every other code unit written as
// a `\u` escape.
//
// Written to rust/app/crates/claudius-status/tests/fixtures/status_seams_golden.json
// and replayed by app/crates/claudius-status/tests/status_seams_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-status/tests/fixtures/status_seams_golden.json");

if (!process.env.STATUS_SEAMS_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "status-seams-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", LANG: "en_US.UTF-8", STATUS_SEAMS_GOLDEN_CHILD: root },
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
  const counts = Object.entries(fixture.sections).map(([k, v]) => `${k} ${v.length}`);
  const total = Object.values(fixture.sections).reduce((n, v) => n + v.length, 0);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${total} cases (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.STATUS_SEAMS_GOLDEN_CHILD;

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
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

// ------------------------------- the inline rules, cut out of the JSX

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

const SP = "components/chat/SessionPicker.tsx";
const NM = "components/chat/SessionNotifyMenu.tsx";
const CS = "components/chat/ChatSurface.tsx";
const extracted = [
  "// Cut out of components/chat/*.tsx by status-seams-golden.mjs.",
  cut(SP, "function cwdBasename(cwd: string): string {", "\n}"),
  "export { cwdBasename };",
  "export function sessionLabel(current) {",
  cut(SP, "  const label = current ?", ";"),
  "  return label;",
  "}",
  "export function sessionMeta(s, showAccounts) {",
  "  return s.id.slice(0, 8)",
  "    + (" + "__CWD__" + ")",
  "    + (" + "__MODEL__" + ")",
  "    + (" + "__ACCT__" + ");",
  "}",
  "export function pickerSessions(contextRoot, session) {",
  "  return (" + "__PICKER__" + ")();",
  "}",
  "export function notifyTitle(prefs, now, permissionState, workspaceEnabled, isElectron) {",
  cut(NM, "  const blocked = prefs?.blocked === true;", '"Notifications off \u2014 click to configure";'),
  "  return { blocked, snoozedUntil, muted, triggerTitle };",
  "}",
]
  .join("\n")
  .replace("__CWD__", cut(SP, "{s.cwd ? ", ': ""}').slice(1, -1))
  .replace("__MODEL__", cut(SP, "{s.model ? ", ': ""}').slice(1, -1))
  .replace("__ACCT__", cut(SP, "{showAccounts && s.accountLabel ? ", ': ""}').slice(1, -1))
  .replace("__PICKER__", cut(CS, "() => {\n    const root = contextRoot;", "\n  }"));
const extractedPath = join(ROOT_DIR, "extracted.ts");
writeFileSync(extractedPath, extracted);
const { cwdBasename, sessionLabel, sessionMeta, pickerSessions, notifyTitle } = await import(pathToFileURL(extractedPath).href);
const { resolveClockOptions, isValidTimeZone } = await import(join(repo, "lib/shared/time-format.ts"));
const { formatClockTime } = await import(join(repo, "lib/client/format-message-time.ts"));
const { VERBOSE_LEVELS, verboseLabel, verboseDescription, isVerboseLevel } = await import(join(repo, "lib/shared/verbose.ts"));

// ------------------------------------------------------------------- cases

const sections = {};
function record(name, fn, argsList) {
  sections[name] = argsList.map((a) => {
    const args = JSON.parse(JSON.stringify(a));
    const r = fn(...args);
    return { args, out: r === undefined ? null : r };
  });
}
const one = (xs) => xs.map((x) => [x]);

const ZONES = [
  "UTC", "utc", "Etc/UTC", "GMT", "Z", "+05:30", "-08:00", "+0530", "+05", "+14:00", "+24:00", "-00:00",
  "+5", "+005", "05:30", "+1:00", "UTC+1", "GMT+1", "Etc/GMT+5", "Etc/GMT-14", "EST", "est", "EST5EDT",
  "CET", "PST8PDT", "America/New_York", "america/new_york", "AMERICA/NEW_YORK", "Europe/Kyiv", "Europe/Kiev",
  "US/Pacific", "Asia/Kolkata", "Asia/Calcutta", "Asia/Kathmandu", "Pacific/Chatham", "Australia/Lord_Howe",
  "Antarctica/Troll", "Mars/Olympus", "local", "", "Factory", "Etc/Unknown", "PST", "IST", "JST", "CTT",
  "VST", "AST", "Japan", "NZ", "Universal", "Zulu", "Greenwich", "GMT0",
];
record("isValidTimeZone", isValidTimeZone, one(ZONES));

const FORMATS = [null, "auto", "12-hour", "24-hour", "24-hour-utc", "%H:%M", "24-HOUR", "", 12, true];
const TZS = [null, "", "   ", " Asia/Kolkata ", "Asia/Kolkata", "America/New_York", "Mars/Olympus", "UTC", "+05:30", 5, ["UTC"]];
record(
  "resolveClockOptions",
  (f, z) => resolveClockOptions(f ?? undefined, z ?? undefined),
  FORMATS.flatMap((f) => TZS.map((z) => [f, z])),
);

const T0 = 1795683600000; // 09:00 UTC
const STAMPS = [null, 0, T0, T0 + 5 * 60e3, T0 + 3 * 3600e3 + 7 * 60e3, T0 - 9 * 3600e3 + 5 * 60e3, T0 + 3 * 3600e3, T0 + 14 * 3600e3 + 59 * 60e3 + 59e3, T0 + 0.9, -1, 8.64e15, 8.64e15 + 1, -8.64e15];
const OPTS = [
  {},
  { hourCycle: "h12" },
  { hourCycle: "h23" },
  { hourCycle: "h23", timeZone: "UTC" },
  { timeZone: "Asia/Kolkata" },
  { hourCycle: "h23", timeZone: "Asia/Kathmandu" },
  { hourCycle: "h12", timeZone: "America/New_York" },
  { timeZone: "+05:30" },
  { hourCycle: "h23", timeZone: "-08:00" },
  { timeZone: "Pacific/Chatham" },
  { timeZone: "PST" },
];
record(
  "formatClockTime",
  (at, opts) => formatClockTime(at ?? undefined, opts),
  STAMPS.flatMap((at) => OPTS.map((o) => [at, o])).filter(([at, o]) => Math.abs(at ?? 0) < 1e15 || Object.keys(o).length === 0 || o.timeZone === undefined),
);
// The settings end to end: what the status line's done time reads.
record(
  "doneClock",
  (f, z, at) => formatClockTime(at, resolveClockOptions(f ?? undefined, z ?? undefined)),
  FORMATS.slice(0, 6).flatMap((f) => [null, "Asia/Kolkata", "America/New_York", "+05:30"].flatMap((z) => [T0 + 5 * 60e3, T0 - 9 * 3600e3 + 7 * 60e3, T0 + 13 * 3600e3].map((at) => [f, z, at]))),
);

record("verbose", (lvl) => ({ label: verboseLabel(lvl), description: verboseDescription(lvl) }), one([...VERBOSE_LEVELS]));
record("isVerboseLevel", isVerboseLevel, one([null, "", "normal", "Normal", "ultra-compact", "ultra_compact", 3, "verbose", "ultra-verbose", "extra"]));

record("cwdBasename", cwdBasename, one(["/", "", "/a", "/a/b", "/a/b/", "a/b", "//x//", "/Users/demo/src/claudius", "rel"]));
record("sessionLabel", (c) => sessionLabel(c), one([null, "", "abc", "12345678", "123456789abcdef", "\ud83d\ude00\ud83d\ude00\ud83d\ude00\ud83d\ude00x", "sess-\ud83d\ude00-1"]));
const S = { id: "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70" };
record(
  "sessionMeta",
  (s, show) => sessionMeta(s, show),
  [
    [S, false],
    [{ ...S, cwd: "/Users/demo/src/claudius" }, false],
    [{ ...S, cwd: "/Users/demo/src/claudius/", model: "claude-opus-4-5" }, false],
    [{ ...S, cwd: "", model: "" }, false],
    [{ ...S, model: "sonnet", accountLabel: "Work" }, false],
    [{ ...S, model: "sonnet", accountLabel: "Work" }, true],
    [{ ...S, accountLabel: "" }, true],
    [{ id: "short", cwd: "/", model: 5 }, true],
  ],
);
const SESSIONS = [
  { id: "a", cwd: "/p" },
  { id: "b", cwd: "/q" },
  { id: "c", cwd: "/p/" },
  { id: "d" },
  { id: "e", cwd: "/p" },
];
record(
  "pickerSessions",
  (root, sid) => pickerSessions(root, { sessions: SESSIONS, sessionId: sid }).map((s) => s.id),
  [[null, null], ["", "b"], ["/p", null], ["/p", "b"], ["/p", "a"], ["/p", "d"], ["/q", "zz"], ["/p/", null]],
);

const NOW = T0;
const PREFS = [
  null,
  { blocked: true, snoozeUntil: null },
  { blocked: "true", snoozeUntil: null },
  { blocked: false, snoozeUntil: NOW + 15 * 60e3 },
  { blocked: false, snoozeUntil: NOW - 1 },
  { blocked: false, snoozeUntil: 0 },
  { blocked: true, snoozeUntil: NOW + 60e3 },
];
record(
  "notifyTitle",
  (prefs, now, perm, ws) => notifyTitle(prefs, now, perm, ws, true),
  PREFS.flatMap((p) =>
    [NOW, 0].flatMap((now) =>
      ["default", "granted", "denied", "unsupported"].flatMap((perm) => [true, false].map((ws) => [p, now, perm, ws])),
    ),
  ),
);

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
