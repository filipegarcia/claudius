#!/usr/bin/env node
// Golden fixture for CC 2.1.316 / 2.1.323's unknown-model warning (U21c1):
// lib/shared/model-recognition.ts and the settings / env merge of
// `Session.unrecognizedModelWarningFor` (lib/server/session.ts), which
// `POST /api/sessions/:id/model` and the `model_changed` broadcast carry.
//
//   node rust/scripts/model-recognition-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR in a temp dir, no other env, and a resolve hook for the
// extensionless / `@/` imports, twice (two temp roots); both recordings must
// agree byte for byte. No SDK call is made, so the fixture isn't SDK-stamped.
//
// Records, from the TS sources themselves:
// - `constants`: the exported docs URL, link text and assumed windows;
// - `strip`: `stripOneMTag(id)` (lib/shared/model-id.ts);
// - `recognized`: `isRecognizedModel(id, models, overrides)` over ids and
//   catalog / `modelOverrides` shapes (`catalog` / `overrides`: an index
//   into the fixture's `catalogs` / `overrides`);
// - `text`: `unknownModelWarningText(model, window)`;
// - `suppressed`: `unknownModelWarningSuppressed(model, env, settings)`;
// - `warning`: `unknownModelWarning({model, models, env, settings})`;
// - `merged`: the real `unrecognizedModelWarningFor(model, models)` on a
//   stand-in `this` (`{cwd}`: it reads nothing else), with the user, project
//   and local settings files written as given (`{dir: true}`: a directory)
//   and `process.env` holding exactly `processEnv` of the gate variables.
// An argument that is `undefined` is a missing key. Each `out` is the return
// value, or `threw: true` (a TypeError: V8's wording isn't compared, the
// route turns any throw into Next's empty 500). Objects with a `__proto__`
// key come from JSON.parse, so the key is an own property, as in a parsed
// settings file.
//
// Written to rust/crates/claudius-core/tests/fixtures/model_recognition_golden.json
// and replayed by crates/claudius-core/tests/model_recognition_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-core/tests/fixtures/model_recognition_golden.json");

// ------------------------------- recording -------------------------------

if (!process.env.MODEL_RECOGNITION_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "model-recognition-golden-")));
    try {
      const home = join(root, "home");
      mkdirSync(home);
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: home,
            CLAUDE_CONFIG_DIR: join(root, "config"),
            NODE_OPTIONS: "--no-warnings",
            MODEL_RECOGNITION_GOLDEN_CHILD: root,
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
  if (runs[0] !== runs[1]) {
    writeFileSync(join(tmpdir(), "model-recognition-golden-run0.json"), runs[0]);
    writeFileSync(join(tmpdir(), "model-recognition-golden-run1.json"), runs[1]);
    throw new Error("the two recordings differ (both written to the temp dir)");
  }
  const fixture = JSON.parse(runs[0]);
  writeFileSync(out, `${JSON.stringify(fixture, null, 1)}\n`);
  const n = ["strip", "recognized", "text", "suppressed", "warning", "merged"].map((k) => `${fixture[k].length} ${k}`);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${n.join(", ")} (stable)`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT_DIR = process.env.MODEL_RECOGNITION_GOLDEN_CHILD;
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

const mr = await import(join(repo, "lib/shared/model-recognition.ts"));
const { stripOneMTag } = await import(join(repo, "lib/shared/model-id.ts"));
const { Session } = await import(join(repo, "lib/server/session.ts"));

// A parsed JSON value: a `__proto__` key stays an own property.
const J = (text) => JSON.parse(text);
const call = (f) => {
  try {
    return { out: f() };
  } catch (e) {
    if (!(e instanceof TypeError)) throw e;
    return { threw: true };
  }
};
const callAsync = async (f) => {
  try {
    return { out: await f() };
  } catch (e) {
    if (!(e instanceof TypeError)) throw e;
    return { threw: true };
  }
};
// A case object without its `undefined` arguments.
const args = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined));

// ---------------------------------- ids ----------------------------------

const RECOGNIZED = [
  "opus",
  "opus[1m]",
  "OpusPlan",
  "default",
  "best",
  "fable",
  "mythos",
  "haiku",
  "sonnet",
  "claude-opus-4.8",
  "claude-opus-4-8-20260101",
  "us.anthropic.claude-sonnet-5-5-v1:0",
  "anthropic.claude-opus-4-8-v1:0",
  "publishers/anthropic/models/claude-sonnet-5-5",
  "arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-opus-4-8-v1:0",
  "claude-opus-4-8@20260101",
  "claude-opus-9-1",
  "claude-mythos-7",
  "claude-sonnet-4-finetune",
  "sonnet-5.5",
  "claude-3-5-sonnet-20241022",
  "claude-2.1",
  "acme-internal-coder",
  "claude-sonnet-5-5",
];
const UNRECOGNIZED = [
  "my-gateway-model",
  "gpt-x",
  "llama-70b",
  "claude-custom",
  "my-claude-sonnet-4-finetune",
  "foo-claude-opus-5",
  "my-opus-4-x",
  "my-claude-3-5-sonnet",
];
const ODD_IDS = [
  "",
  "   ",
  " \u00a0\ufeff\u3000",
  "\u0085",
  "\u2028opus\u2029",
  "  opus  ",
  "\u00a0opus\u3000",
  "\ufeffopus",
  "opus\u0085",
  "opus[1M]",
  "opus[1m][1m]",
  "opus [1m]",
  "opus[1m] ",
  "[1m]",
  "[1M]",
  "opus[2m]",
  "OPUS",
  "Claude-Opus-4-8",
  "CLAUDE-3-5-SONNET",
  "claude-opus-\u0664",
  "claude-\u017fonnet-4",
  "claude-\u212aaiku-4",
  "\u212a",
  "claude-instant",
  "claude-instant-1.2",
  "claude-instantx",
  "claude-instant_1",
  "claude-instant\u00e9",
  "claude-1",
  "claude-2",
  "claude-3",
  "claude-1.5",
  "claude-2.10",
  "claude-2.1x",
  "claude-2x",
  "claude-12",
  "claude-3-opus",
  "claude-3-opusx",
  "claude-3-opus_",
  "claude-3-opus\u00e9",
  "claude-3-opus.",
  "claude-3.5-sonnet",
  "claude-3-5-haiku-20241022",
  "claude-3-5-6-sonnet",
  "claude-3--opus",
  "x.claude-opus-4",
  "x/opus-4",
  "x:sonnet-4",
  "x@haiku-4",
  "x_opus-4",
  "x-opus-4",
  "x opus-4",
  "fable-1",
  "mythos-2",
  "claude-fable-5",
  "claude-haiku-4.5",
  "\u00e9claude-opus-4",
  "opus-",
  "opus-x",
  "claude-opus",
  "a.b.claude-2",
  "x.claude-2.1",
  "x.claude-2.1.3",
  "gateway-big",
  "GATEWAY-BIG",
  "gateway-res",
  "gateway-big[1m]",
  "constructor",
  "__proto__",
  "toString",
  "0",
  "1",
];
const IDS = [...RECOGNIZED, ...UNRECOGNIZED, ...ODD_IDS];

const CATALOG = [{ value: "sonnet", resolvedModel: "claude-sonnet-5-5" }, { value: "acme-internal-coder" }];
const CATALOGS = [
  null,
  [],
  CATALOG,
  [{ value: "Gateway-Big[1m]" }, { value: "x", resolvedModel: " Gateway-Res[1M] " }],
  [{ value: "no", resolvedModel: "" }, { value: "no", resolvedModel: 0 }, { value: "no", resolvedModel: null }, { value: "no", resolvedModel: false }],
  [{ value: "my-gateway-model" }, null],
  [{ value: "gpt-x", resolvedModel: 5 }],
  [{ value: 5 }],
  [null],
  ["x"],
  [{}],
  [[]],
  [true],
  [{ value: "no", resolvedModel: 5 }],
  [{ value: "no", resolvedModel: ["x"] }],
  {},
  "abc",
  5,
];
const OVERRIDES = [
  null,
  { "claude-opus-4-8": "arn:aws:bedrock:us-east-1:1:application-inference-profile/abc123" },
  { "my-gateway-model": "x" },
  { "MY-GATEWAY-MODEL[1m]": "z" },
  { x: " Gpt-X[1M] " },
  { x: 5, y: null, z: ["llama-70b"] },
  ["my-gateway-model", 5],
  "not-a-map",
  "my-gateway-model",
  5,
  true,
  J('{"__proto__": "my-gateway-model"}'),
  J('{"0": "claude-custom", "__proto__": {"a": 1}}'),
];

const strip = IDS.map((id) => ({ id, out: stripOneMTag(id) }));

// `catalog` / `overrides`: an index into `catalogs` / `overrides`.
const CATALOG_AT = CATALOGS.indexOf(CATALOG);
const recognized = [];
for (const id of [undefined, null, ...IDS]) {
  recognized.push(args({ id, ...call(() => mr.isRecognizedModel(id)) }));
  for (const [catalog, models] of CATALOGS.entries()) {
    recognized.push(args({ id, catalog, ...call(() => mr.isRecognizedModel(id, models)) }));
  }
  for (const [overrides, o] of OVERRIDES.entries()) {
    recognized.push(args({ id, catalog: CATALOG_AT, overrides, ...call(() => mr.isRecognizedModel(id, CATALOG, o)) }));
  }
}

// --------------------------------- text ----------------------------------

const TEXT_MODELS = [
  "my-gateway-model",
  "bad id<script>",
  "   ",
  "",
  "x".repeat(127),
  "x".repeat(128),
  "x".repeat(129),
  "x".repeat(200),
  "\u00e9\ud83d\ude00a/b:c@d.e_f-g[1m] \t+!",
  "[1m]",
  "a".repeat(127) + "\u00e9bc",
  "\ud83d\ude00",
  "my gateway\u0085model",
];
const WINDOWS = [
  1e6, 2e5, 0, 0.5, -5, 999, 1000, 1250, 1350, 1500, 1234.5, 999999, 1_050_000, 1_150_000, 1_250_000, 1_999_999,
  2_500_000, 1e9, 1e27,
];
const text = [];
for (const model of TEXT_MODELS) text.push({ model, out: mr.unknownModelWarningText(model) });
for (const window of WINDOWS) text.push({ model: "my-gateway-model", window, out: mr.unknownModelWarningText("my-gateway-model", window) });

// ------------------------------ suppressed -------------------------------

const M = "my-gateway-model";
const ENVS = [
  {},
  ...["1", "TRUE", " yes ", "On", "\u00a0true\ufeff", "0", "no", "", "2", "\u0085true", "true\u0085"].map((v) => ({
    CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: v,
  })),
  { CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: 1 },
  { CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: true },
  { CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: null },
  { DISABLE_AUTO_COMPACT: "true" },
  { DISABLE_AUTO_COMPACT: "off" },
  { DISABLE_AUTO_COMPACT: 1 },
  { DISABLE_COMPACT: "1" },
  { DISABLE_COMPACT: "yes " },
  ...["500000", "0", "-1", "abc", " 0x10 ", "1e3", "Infinity", "", "1_000", ".5", "5.", "0b11", "0o7", "+5", "-0", "1e-400", "1e400"].map((v) => ({
    CLAUDE_CODE_AUTO_COMPACT_WINDOW: v,
  })),
  { CLAUDE_CODE_AUTO_COMPACT_WINDOW: 5 },
  { CLAUDE_CODE_AUTO_COMPACT_WINDOW: 0 },
  { CLAUDE_CODE_AUTO_COMPACT_WINDOW: -5 },
  { CLAUDE_CODE_AUTO_COMPACT_WINDOW: true },
  { CLAUDE_CODE_AUTO_COMPACT_WINDOW: ["5"] },
  { CLAUDE_CODE_MAX_CONTEXT_TOKENS: "400000" },
  { CLAUDE_CODE_MAX_CONTEXT_TOKENS: "0" },
  { CLAUDE_CODE_MAX_CONTEXT_TOKENS: 0.1 },
  { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" },
];
const SETTINGS = [
  undefined,
  null,
  {},
  { autoCompactEnabled: false },
  { autoCompactEnabled: true },
  { autoCompactEnabled: "false" },
  { autoCompactEnabled: 0 },
  { autoCompactEnabled: null },
  { autoCompactWindow: 300000 },
  { autoCompactWindow: "300000" },
  { autoCompactWindow: " 3e5 " },
  { autoCompactWindow: 0 },
  { autoCompactWindow: -5 },
  { autoCompactWindow: true },
  { autoCompactWindow: "x" },
  { modelSettings: { [M]: { autoCompactWindow: 128000 } } },
  { modelSettings: { "other-model": { autoCompactWindow: 128000 } } },
  { modelSettings: { [M]: { autoCompactWindow: "7" } } },
  { modelSettings: { [M]: { autoCompactWindow: 0 } } },
  { modelSettings: { [M]: [1] } },
  { modelSettings: { [M]: 5 } },
  { modelSettings: { [M]: null } },
  { modelSettings: { [M]: {} } },
  { modelSettings: [{ autoCompactWindow: 5 }] },
  { modelSettings: "str" },
  { modelSettings: null },
  { modelSettings: { [M.toUpperCase()]: { autoCompactWindow: 5 } } },
  J('{"modelSettings": {"__proto__": {"autoCompactWindow": 5}}}'),
  J('{"__proto__": {"autoCompactEnabled": false}}'),
];
const suppressed = [];
for (const env of ENVS) suppressed.push({ model: M, env, settings: {}, out: mr.unknownModelWarningSuppressed(M, env, {}) });
for (const settings of SETTINGS) suppressed.push(args({ model: M, env: {}, settings, out: mr.unknownModelWarningSuppressed(M, {}, settings) }));
for (const [model, settings] of [
  ["0", { modelSettings: [{ autoCompactWindow: 5 }] }],
  ["00", { modelSettings: [{ autoCompactWindow: 5 }] }],
  ["1", { modelSettings: [{ autoCompactWindow: 5 }] }],
  ["length", { modelSettings: [{ autoCompactWindow: 5 }] }],
  ["__proto__", { modelSettings: { x: { autoCompactWindow: 5 } } }],
  ["__proto__", J('{"modelSettings": {"__proto__": {"autoCompactWindow": 5}}}')],
  ["constructor", { modelSettings: {} }],
  ["toString", { modelSettings: [] }],
  [`${M}[1m]`, { modelSettings: { [`${M}[1m]`]: { autoCompactWindow: 5 } } }],
  [`${M}[1m]`, { modelSettings: { [M]: { autoCompactWindow: 5 } } }],
  [` ${M}`, { modelSettings: { [M]: { autoCompactWindow: 5 } } }],
]) {
  suppressed.push({ model, env: {}, settings, out: mr.unknownModelWarningSuppressed(model, {}, settings) });
}

// -------------------------------- warning --------------------------------

const warning = [];
const warn = (o) => warning.push(args({ ...o, ...call(() => mr.unknownModelWarning(o)) }));
for (const model of [undefined, null, ...IDS]) warn({ model, models: CATALOG, env: {} });
for (const model of [M, `${M}[1m]`, ` ${M}[1M]\u00a0`, `${M}[1m]x`, `${M}[1m] `, "[1m]", "opus[1m]"]) {
  for (const v of [undefined, "1", "true", "0", "yes", " On ", "", 1, null]) {
    warn({ model, models: CATALOG, env: args({ CLAUDE_CODE_DISABLE_1M_CONTEXT: v }) });
  }
}
for (const env of ENVS) warn({ model: M, models: CATALOG, env });
for (const settings of SETTINGS) warn({ model: M, models: CATALOG, env: {}, settings });
for (const overrides of [undefined, ...OVERRIDES]) warn({ model: M, models: CATALOG, env: {}, settings: args({ modelOverrides: overrides }) });
for (const models of [undefined, ...CATALOGS]) {
  for (const model of [M, "opus", "claude-opus-4-8", `${M}[1m]`, "gpt-x", ""]) warn({ model, models, env: {} });
}
warn({ model: M, env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1", DISABLE_AUTO_COMPACT: "1" } });
warn({ model: M, env: {}, settings: J('{"__proto__": {"modelOverrides": {"x": "my-gateway-model"}}}') });

// -------------------------------- merged ---------------------------------

const GATES = [
  "CLAUDE_CODE_DISABLE_1M_CONTEXT",
  "CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT",
  "DISABLE_AUTO_COMPACT",
  "DISABLE_COMPACT",
  "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
  "CLAUDE_CODE_MAX_CONTEXT_TOKENS",
];
const S = (v) => JSON.stringify(v);
const MERGED = [
  ["nothing configured", {}, {}],
  ["the process env", { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" }, {}],
  ["a user env block", {}, { user: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" } }) }],
  ["a project env block over the user's", {}, {
    user: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" } }),
    project: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "0" } }),
  }],
  ["a settings env block over the process env", { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" }, { local: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "no" } }) }],
  ["a null env value", { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" }, { local: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: null } }) }],
  ["a numeric env window", {}, { user: S({ env: { CLAUDE_CODE_AUTO_COMPACT_WINDOW: 5 } }) }],
  ["a numeric env switch", {}, { user: S({ env: { DISABLE_AUTO_COMPACT: 1 } }) }],
  ["an array env switch", {}, { user: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: ["1"] } }) }],
  ["the enforcement switch in settings", {}, { project: S({ env: { CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: "yes" } }) }],
  ["the process enforcement switch", { CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT: "1" }, {}],
  ["the process max context tokens", { CLAUDE_CODE_MAX_CONTEXT_TOKENS: "400000" }, {}],
  ["a local max context tokens", {}, { local: S({ env: { CLAUDE_CODE_MAX_CONTEXT_TOKENS: "400000" } }) }],
  ["auto-compact off", {}, { user: S({ autoCompactEnabled: false }) }],
  ["auto-compact off, then on", {}, { user: S({ autoCompactEnabled: false }), project: S({ autoCompactEnabled: true }) }],
  ["a top-level window", {}, { local: S({ autoCompactWindow: "250000" }) }],
  ["a per-model window", {}, { user: S({ modelSettings: { [M]: { autoCompactWindow: 1 } } }) }],
  ["a per-model map replaced whole", {}, {
    user: S({ modelSettings: { [M]: { autoCompactWindow: 1 } } }),
    project: S({ modelSettings: { other: {} } }),
  }],
  ["model overrides", {}, { local: S({ modelOverrides: { "claude-opus-4-8": M } }) }],
  ["model overrides replaced whole", {}, {
    user: S({ modelOverrides: { "claude-opus-4-8": M } }),
    local: S({ modelOverrides: {} }),
  }],
  ["a null project file", {}, { project: "null" }],
  ["a null local file under a suppressing user file", {}, { user: S({ autoCompactEnabled: false }), local: " null\n" }],
  ["a null user file", {}, { user: "null" }],
  ["an infinite project file", {}, { project: "1e400" }],
  ["an array user file", {}, { user: "[1, 2]" }],
  ["a string user file", {}, { user: '"str"' }],
  ["a number user file", {}, { user: "5" }],
  ["a file that doesn't parse", { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" }, { user: "{bad", project: "" }],
  ["a directory", {}, { project: { dir: true } }],
  ["an env block that is null", {}, { user: S({ env: null }) }],
  ["an env block that is a string", {}, { user: S({ env: "CLAUDE_CODE_DISABLE_1M_CONTEXT" }) }],
  ["an env block that is an array", {}, { user: S({ env: ["1"] }) }],
  ["a prototype from a layer", {}, { user: '{"__proto__": {"autoCompactEnabled": false}}' }],
  ["an own key over the prototype", {}, {
    user: '{"__proto__": {"autoCompactEnabled": false}}',
    project: S({ autoCompactEnabled: true }),
  }],
  ["a prototype replaced", {}, { user: '{"__proto__": {"autoCompactEnabled": false}}', project: '{"__proto__": {}}' }],
  ["a prototype with a __proto__ key", {}, {
    user: '{"__proto__": {"__proto__": 5}}',
    project: '{"__proto__": {"autoCompactEnabled": false}}',
  }],
  ["a null prototype", {}, { user: '{"__proto__": null}', project: '{"__proto__": {"autoCompactEnabled": false}}' }],
  ["a primitive prototype", {}, { user: '{"__proto__": 5}' }],
  ["an array prototype, then an object", {}, {
    user: '{"__proto__": [1]}',
    project: '{"__proto__": {"autoCompactWindow": 9}}',
  }],
  ["model overrides on the prototype", {}, { local: '{"__proto__": {"modelOverrides": {"x": "my-gateway-model"}}}' }],
  ["an env prototype", {}, { user: '{"env": {"__proto__": {"CLAUDE_CODE_DISABLE_1M_CONTEXT": "1"}}}' }],
  ["a process env var over an env prototype", { CLAUDE_CODE_DISABLE_1M_CONTEXT: "0" }, {
    user: '{"env": {"__proto__": {"CLAUDE_CODE_DISABLE_1M_CONTEXT": "1"}}}',
  }],
  ["an env prototype replaced", {}, {
    user: '{"env": {"__proto__": {"CLAUDE_CODE_DISABLE_1M_CONTEXT": "1"}}}',
    local: '{"env": {"__proto__": {"DISABLE_COMPACT": "on"}}}',
  }],
].map(([name, processEnv, files]) => ({ name, processEnv, files }));
// Other models, and other catalogs.
MERGED.push(
  { name: "a tagged id", processEnv: {}, files: {}, model: `${M}[1m]` },
  { name: "a tagged id with 1M off in settings", processEnv: {}, files: { user: S({ env: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "true" } }) }, model: `${M}[1m]` },
  { name: "a tagged id with its own window", processEnv: { CLAUDE_CODE_DISABLE_1M_CONTEXT: "1" }, files: {
    user: S({ modelSettings: { [`${M}[1m]`]: { autoCompactWindow: 1 } } }),
  }, model: `${M}[1m]` },
  { name: "no id under a null file", processEnv: {}, files: { project: "null" }, model: "" },
  { name: "a blank id under a null file", processEnv: {}, files: { project: "null" }, model: "  " },
  { name: "a catalog id", processEnv: {}, files: {}, model: "acme-internal-coder", models: CATALOG },
  { name: "a resolved catalog id", processEnv: {}, files: {}, model: "claude-sonnet-5-5[1M]", models: CATALOG },
  { name: "a malformed catalog", processEnv: {}, files: {}, model: M, models: [null] },
  { name: "a malformed catalog after a match", processEnv: {}, files: {}, model: M, models: [{ value: M }, null] },
  { name: "an alias with a malformed catalog", processEnv: {}, files: {}, model: "sonnet", models: [null] },
  { name: "a family id", processEnv: {}, files: {}, model: "claude-opus-9-1" },
  { name: "an id to sanitize", processEnv: {}, files: {}, model: "gw model<1>" },
);

const HOME = process.env.HOME;
const userDir = join(HOME, ".claude");
const merged = [];
for (const [i, c] of MERGED.entries()) {
  const project = join(ROOT_DIR, `p${i}`);
  mkdirSync(join(project, ".claude"), { recursive: true });
  rmSync(userDir, { recursive: true, force: true });
  mkdirSync(userDir, { recursive: true });
  const place = (file, content) => {
    if (content === undefined) return;
    if (typeof content === "object") mkdirSync(file);
    else writeFileSync(file, content);
  };
  place(join(userDir, "settings.json"), c.files.user);
  place(join(project, ".claude/settings.json"), c.files.project);
  place(join(project, ".claude/settings.local.json"), c.files.local);
  for (const k of GATES) delete process.env[k];
  Object.assign(process.env, c.processEnv);
  const model = c.model ?? M;
  const got = await callAsync(() => Session.prototype.unrecognizedModelWarningFor.call({ cwd: project }, model, c.models));
  merged.push(args({ name: c.name, processEnv: c.processEnv, files: c.files, model, models: c.models, ...got }));
}
for (const k of GATES) delete process.env[k];

const constants = {
  UNKNOWN_MODEL_WINDOW_DOCS_URL: mr.UNKNOWN_MODEL_WINDOW_DOCS_URL,
  UNKNOWN_MODEL_WINDOW_LINK_TEXT: mr.UNKNOWN_MODEL_WINDOW_LINK_TEXT,
  UNKNOWN_MODEL_ASSUMED_WINDOW: mr.UNKNOWN_MODEL_ASSUMED_WINDOW,
  UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M: mr.UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M,
};

// A file, not stdout: `process.exit` would cut a piped stdout short.
writeFileSync(
  join(ROOT_DIR, "out.json"),
  JSON.stringify({ constants, catalogs: CATALOGS, overrides: OVERRIDES, strip, recognized, text, suppressed, warning, merged }),
);
process.exit(0);
