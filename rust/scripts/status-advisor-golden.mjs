#!/usr/bin/env node
// Golden fixture for the model picker's advisor and "More models" sections
// (U09d): lib/shared/advisor.ts (advisorFamily, isCustomAdvisor,
// hasFableModel, advisorOptions, advisorPairingRejected, prettyModelName)
// and the rules components/panels/widgets/ModelPicker.tsx keeps inline
// (the advisor rows' checked / refused state, the custom row and the
// pairing warning; "More models"' dedupe against the main list, when it
// hides, its rows).
//
//   node rust/scripts/status-advisor-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` and extensionless imports, twice;
// both recordings must agree byte for byte. The component is JSX, so its
// inline rules are cut out of the real source text (each marker must occur
// exactly once) into a .ts module in the temp dir; only the JSX text around
// them (the badge's "not for", the warning's sentence) is spelled here.
//
// Every section is a list of `{ args, out }` (the section cases name their
// model lists and probe states by index into `advisorLists`, `moreLists`
// and `moreProbes`): `args` went through
// `JSON.stringify` / `JSON.parse` before the call, `out` is the result with
// `undefined` as `null`; the file is ASCII, every other code unit written as
// a `\u` escape.
//
// Written to rust/app/crates/claudius-status/tests/fixtures/status_advisor_golden.json
// and replayed by app/crates/claudius-status/tests/status_advisor_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-status/tests/fixtures/status_advisor_golden.json");

if (!process.env.STATUS_ADVISOR_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "status-advisor-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", LANG: "en_US.UTF-8", STATUS_ADVISOR_GOLDEN_CHILD: root },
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

const ROOT_DIR = process.env.STATUS_ADVISOR_GOLDEN_CHILD;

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

const MP = "components/panels/widgets/ModelPicker.tsx";
const MP_SRC = readFileSync(join(repo, MP), "utf8");

/** `text` itself, which must occur exactly once in ModelPicker.tsx. */
function once(text) {
  const at = MP_SRC.indexOf(text);
  if (at < 0 || MP_SRC.indexOf(text, at + 1) >= 0) {
    throw new Error(`${MP} no longer holds \`${text}\` exactly once: update the recorder`);
  }
  return text;
}

/** The text from `start` (which must occur exactly once) through `end`. */
function cut(start, end) {
  const at = MP_SRC.indexOf(once(start));
  const stop = MP_SRC.indexOf(end, at + start.length);
  if (stop < 0) throw new Error(`${MP}: \`${start}\` has no closing \`${end}\``);
  return MP_SRC.slice(at, stop + end.length);
}

const extracted = [
  "// Cut out of components/panels/widgets/ModelPicker.tsx by status-advisor-golden.mjs.",
  'import { ADVISOR_FABLE_VALUE, advisorFamily, advisorOptions, advisorPairingRejected, hasFableModel, isCustomAdvisor, prettyModelName } from "@/lib/shared/advisor";',
  'import { findModelEntry } from "@/lib/shared/model-id";',
  "export function advisorSection(models, currentModel, advisorModel) {",
  "  " + once("const activeModel = findModelEntry(models, currentModel);"),
  cut("        const current = advisorFamily(advisorModel);", "advisorPairingRejected(executorId, advisorModel);"),
  "  const rows = advisorRows.map((opt) => {",
  cut("                const isCurrent =\n                  opt.value === null", ": opt.value === current;"),
  "    " + once("const rejected = opt.value !== null && advisorPairingRejected(executorId, opt.value);"),
  "    return {",
  "      value: opt.value,",
  "      label: opt.label,",
  "      current: isCurrent,",
  "      title: rejected ? " + once("`The API won't accept ${opt.label} as an advisor for ${executorLabel}`") + " : null,",
  '      badge: rejected ? "not for " + executorLabel : opt.recommended ? "recommended" : null,',
  "    };",
  "  });",
  "  return {",
  "    rows,",
  "    custom: custom ? custom : null,",
  "    warning: currentRejected",
  "      ? `The API won't accept ${prettyModelName(advisorModel)} as an advisor for ${executorLabel} \\u2014 the advisor must be at least as capable as the main model. Pick another advisor, or turn it off.`",
  "      : null,",
  "  };",
  "}",
  "export function moreSection(models, probe, currentModel) {",
  "  const { moreExpanded, probeResults, probeError } = probe;",
  "  " + once("const probing = moreExpanded && probeResults === null && probeError === null;"),
  cut("const mainValues = new Set(", "return null;"),
  "  return {",
  "    expanded: moreExpanded,",
  "    probing,",
  "    error: probeError ? probeError : null,",
  "    rows: probeResults !== null",
  "      ? extra.map((r) => {",
  "          " + once("const isCurrent = r.value === currentModel;"),
  "          return {",
  "            value: r.value,",
  "            label: r.displayName,",
  "            ok: r.ok,",
  "            current: isCurrent,",
  "            title: (" + once('r.ok ? undefined : r.error ?? "Not available"') + ") ?? null,",
  "            error: !r.ok && r.error ? r.error : null,",
  "          };",
  "        })",
  "      : null,",
  "  };",
  "}",
].join("\n");
const extractedPath = join(ROOT_DIR, "extracted.ts");
writeFileSync(extractedPath, extracted);
const { advisorSection, moreSection } = await import(pathToFileURL(extractedPath).href);
const {
  ADVISOR_ACTIVE_SENTINEL,
  ADVISOR_COPY,
  advisorFamily,
  advisorOptions,
  advisorPairingRejected,
  hasFableModel,
  isCustomAdvisor,
  prettyModelName,
} = await import(join(repo, "lib/shared/advisor.ts"));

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

const RAWS = [
  null, "", ADVISOR_ACTIVE_SENTINEL,
  "claude-opus-5-5", "claude-opus-4-8", "claude-sonnet-5", "claude-fable-5",
  "opus", "OPUS", "Opus", "claude-opus", "CLAUDE-OPUS", "claude-Opus-4", "claude-opus-4-7", "claude-opus-4-20250514",
  "opus-4", "opus-3-5", "opus-5", "opus-6", "opus-x", "opus-", "opus.4", "opus.5", "opus-04", "opus- 4", "opus-+4", "opus-4e9",
  "claude-opus-5", "claude-opus-5-5[1m]", "claude-opus-4-8[1m]", "opusx", "claude-claude-opus",
  "sonnet", "SONNET", "claude-sonnet-4-6", "sonnet-5-5", "sonnet.5", "sonnetx", "claude-sonnet",
  "fable", "fable-5-2", "claude-fable-5-2", "fable.5", "fablex",
  "haiku", "claude-haiku-5-5", "mythos", "claude-mythos-5", "my-plugin/advisor", "default",
  // CC 2.1.354.
  "claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-6[1m]",
];
record("advisorFamily", advisorFamily, one(RAWS));
record("isCustomAdvisor", isCustomAdvisor, one(RAWS));

const m = (value, extra = {}) => ({ value, displayName: value, description: "", ...extra });
const MODEL_LISTS = [
  null,
  [],
  [m("opus"), m("sonnet")],
  [m("fable")],
  [m("FABLE")],
  [m("claude-fable-5")],
  [m("fable-5-2")],
  [m("fablex")],
  [m("default", { resolvedModel: "claude-fable-5-2" })],
  [m("default", { resolvedModel: "claude-opus-5-5" }), m("opus", { resolvedModel: "claude-opus-5-5" })],
  [m("my-fable")],
];
record("hasFableModel", hasFableModel, one(MODEL_LISTS));
record("advisorOptions", advisorOptions, one([false, true]));
record("advisorCopy", () => ADVISOR_COPY, [[]]);

const IDS = [
  null, "", "opus", "sonnet",
  "claude-haiku-4-5", "claude-sonnet-4-6", "claude-sonnet-5", "claude-haiku-5-5", "claude-opus-4-6", "claude-opus-4-7",
  "claude-opus-4-8", "claude-opus-5", "claude-opus-5-5", "claude-fable-5", "claude-mythos-5", "claude-fable-5-1",
  "claude-mythos-5-1", "claude-fable-5-2", "claude-mythos-5-2", "claude-sonnet-5-5",
  "claude-opus-4-20250514", "claude-sonnet-5-5[1m]", "us.anthropic.claude-sonnet-5-5-v1:0", "claude-haiku-4", "claude-opus-6",
  // CC 2.1.354: the 5.6 advisors are listed; a 5.6 executor flags nothing.
  "claude-opus-5-6", "claude-sonnet-5-6", "claude-opus-5-6[1m]", "claude-opus-4-5-20251101",
];
record(
  "advisorPairingRejected",
  advisorPairingRejected,
  IDS.flatMap((e) => IDS.map((a) => [e, a])),
);
record("prettyModelName", prettyModelName, one(IDS));

const LISTS = [
  null,
  [],
  [
    m("default", { resolvedModel: "claude-opus-5-5" }),
    m("opus", { resolvedModel: "claude-opus-5-5" }),
    m("sonnet", { resolvedModel: "claude-sonnet-5-5" }),
    m("haiku", { resolvedModel: "claude-haiku-5-5" }),
  ],
  [m("sonnet", { resolvedModel: "claude-sonnet-5-5" }), m("fable", { resolvedModel: "claude-fable-5-2" })],
  [m("opus[1m]", { resolvedModel: "" })],
  [
    m("default", { resolvedModel: "claude-opus-5-6" }),
    m("opus", { resolvedModel: "claude-opus-5-6" }),
    m("sonnet", { resolvedModel: "claude-sonnet-5-6" }),
    m("claude-opus-5-5", { resolvedModel: "claude-opus-5-5" }),
  ],
];
const CURRENT = [null, "opus", "sonnet", "claude-sonnet-5-5", "claude-opus-4-8", "opus[1m]", "fable", "claude-opus-5-5"];
const ADVISORS = [
  null, "", ADVISOR_ACTIVE_SENTINEL, "claude-opus-5-5", "claude-opus-4-8", "claude-sonnet-5", "claude-fable-5",
  "opus", "sonnet", "claude-opus-4-7", "claude-haiku-5-5", "my-plugin/advisor", "claude-fable-5-2",
  "claude-opus-5-6", "claude-sonnet-5-6",
];
// The lists themselves once; the sections' cases name them by index.
record("advisorLists", (i) => LISTS[i], LISTS.map((_, i) => [i]));
record(
  "advisorSection",
  (i, c, a) => advisorSection(LISTS[i], c, a),
  LISTS.flatMap((_, i) => CURRENT.flatMap((c) => ADVISORS.map((a) => [i, c, a]))),
);

const r = (value, ok, error) => ({ value, displayName: value.toUpperCase(), description: "", ok, ...(error === undefined ? {} : { error }) });
const PROBES = [
  { moreExpanded: false, probeResults: null, probeError: null },
  { moreExpanded: true, probeResults: null, probeError: null },
  { moreExpanded: true, probeResults: null, probeError: "HTTP 500" },
  { moreExpanded: true, probeResults: null, probeError: "" },
  { moreExpanded: false, probeResults: null, probeError: "Failed to fetch" },
  { moreExpanded: true, probeResults: [], probeError: null },
  { moreExpanded: false, probeResults: [], probeError: null },
  { moreExpanded: true, probeResults: [r("opus", true), r("sonnet", true)], probeError: null },
  {
    moreExpanded: true,
    probeResults: [r("opus", true), r("claude-opus-4-8", true), r("claude-sonnet-4-6", false, "not on your plan"), r("claude-haiku-4-5", false), r("claude-opus-4-7", false, ""), r("claude-sonnet-4-5", true, "slow")],
    probeError: null,
  },
  { moreExpanded: false, probeResults: [r("claude-opus-4-8", true)], probeError: null },
];
const MAIN = [null, [], [m("opus"), m("sonnet")], [m("opus"), m("sonnet"), m("claude-opus-4-8")]];
record("moreLists", (i) => MAIN[i], MAIN.map((_, i) => [i]));
record("moreProbes", (j) => PROBES[j], PROBES.map((_, j) => [j]));
record(
  "moreSection",
  (i, j, c) => moreSection(MAIN[i], PROBES[j], c),
  MAIN.flatMap((_, i) => PROBES.flatMap((_, j) => [null, "opus", "claude-opus-4-8", "claude-sonnet-4-6"].map((c) => [i, j, c]))),
);

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
