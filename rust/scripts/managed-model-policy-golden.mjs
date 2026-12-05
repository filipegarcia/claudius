#!/usr/bin/env node
// Golden fixture for the managed model policy of the session model picker
// (R14j, the server half of main's 07366b56, SDK 0.3.323):
// `lib/server/managed-model-policy.ts` (`resolveManagedModelPolicy` with
// `machinePolicy.didNotLoad`, `matchManagedDeniedModels`), the SDK's own
// `matchDeniedModels()` it calls, and `GET /api/sessions/:id/model`, which
// ORs that matcher with `isModelDeniedByManaged` before re-adding an
// always-shown alias.
//
//   node rust/scripts/managed-model-policy-golden.mjs     (node@22)
//     [--out FILE]   write the fixture there instead
//
// Re-runs itself under `--experimental-transform-types` with HOME and
// CLAUDE_CONFIG_DIR at a temp dir and a resolve hook for the `@/` imports.
// The hook maps the SDK import of `managed-model-policy.ts` to a shim: the
// real SDK, except `resolveSettings`, which answers each case's recorded
// result (the managed tiers themselves are `managed-settings-golden.mjs`'s).
// `matchDeniedModels` is the real one throughout.
//
// Records:
// - `matcher`: the SDK's `matchDeniedModels(models, deniedModels).denied`
//   for every model of `models` against each entry alone (the curated
//   entries, then every model as an entry), then a few lists. `denied` is a
//   string of 0 / 1 per model.
// - `managed`: `matchManagedDeniedModels(models, deniedModels)` (no list, an
//   empty one, no models).
// - `policy`: `resolveManagedModelPolicy(cwd)` over a `resolveSettings`
//   answer (or a throw): the policy as `JSON.stringify` writes it, and the
//   `console.warn` lines.
// - `route`: the real `GET /api/sessions/:id/model` with a stub session
//   (`{id, cwd, query: {supportedModels}}`) per case: the status, content
//   type and body, and the `console.warn` lines.
//
// Written ASCII-only (non-ASCII as \u escapes) to
// rust/crates/claudius-core/tests/fixtures/managed_model_policy_golden.json;
// replayed by crates/claudius-core/tests/managed_model_policy_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const outFlag = process.argv.indexOf("--out");
const out =
  outFlag !== -1
    ? resolve(process.argv[outFlag + 1])
    : join(rustDir, "crates/claudius-core/tests/fixtures/managed_model_policy_golden.json");

/** JSON text with every non-ASCII UTF-16 unit written as a \u escape. */
const ascii = (text) =>
  text.replace(/[\u007f-\uffff]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));

if (!process.env.MMP_GOLDEN_CHILD) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "mmp-golden-")));
  const result = join(root, "fixture.json");
  try {
    for (const d of ["home", "config", "project"]) mkdirSync(join(root, d));
    const r = spawnSync(
      process.execPath,
      ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: join(root, "project"),
        stdio: "inherit",
        env: {
          PATH: process.env.PATH,
          HOME: join(root, "home"),
          CLAUDE_CONFIG_DIR: join(root, "config"),
          MMP_GOLDEN_CHILD: "1",
          MMP_GOLDEN_ROOT: root,
          MMP_GOLDEN_OUT: result,
        },
      },
    );
    if (r.status !== 0) process.exit(r.status ?? 1);
    const fixture = JSON.parse(readFileSync(result, "utf8"));
    writeFileSync(out, ascii(JSON.stringify(fixture, null, 1)) + "\n");
    console.log(
      `wrote ${out}: ${fixture.models.length} models x ${fixture.matcher.length} lists, ` +
        `${fixture.managed.length} managed, ${fixture.policy.length} policy, ${fixture.route.length} route cases ` +
        `(SDK ${fixture.sdkVersion})`,
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
  process.exit(0);
}

// ---- child -------------------------------------------------------------------

const ROOT = process.env.MMP_GOLDEN_ROOT;
const SDK = "@anthropic-ai/claude-agent-sdk";
const realSdk = import.meta.resolve(SDK);
const shim = join(ROOT, "sdk-shim.mjs");
writeFileSync(
  shim,
  `import * as real from ${JSON.stringify(realSdk)};
export * from ${JSON.stringify(realSdk)};
export async function resolveSettings() {
  const r = globalThis.__mmpResolved;
  if (r && r.$throw !== undefined) throw new Error(r.$throw);
  return structuredClone(r);
}
`,
);
const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const SHIM = ${JSON.stringify(pathToFileURL(shim).href)};
export async function resolve(spec, ctx, next) {
  if (spec === ${JSON.stringify(SDK)} && ctx.parentURL && ctx.parentURL.endsWith("/lib/server/managed-model-policy.ts")) {
    return { url: SHIM, shortCircuit: true };
  }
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

const { matchDeniedModels } = await import(SDK);
const policyModule = await import(join(repo, "lib/server/managed-model-policy.ts"));
const { sessionManager } = await import(join(repo, "lib/server/session-manager.ts"));
const sessionModelRoute = await import(join(repo, "app/api/sessions/[id]/model/route.ts"));
const sdkVersion = JSON.parse(readFileSync(join(dirname(fileURLToPath(realSdk)), "package.json"), "utf8")).version;

let warns = [];
console.warn = (...args) => warns.push(args.map(String).join(" "));
console.error = () => {};

// ---- matchDeniedModels ------------------------------------------------------------

const MODELS = [
  // Aliases, families and names holding one.
  "fable", "opus", "sonnet", "haiku", "default", "best", "opusplan", "sonnet[1m]", "Opus[1M]", "fable[2m]",
  " fable ", "FABLE", "FaBlE", "fable2", "x-fable", "fable-x", "fables", "opuses", "my-opus-proxy", "opus_proxy",
  "opus.proxy", "[1m]", "", "  ",
  // Ids.
  "claude-fable-5", "claude-fable-5-1", "claude-fable-5-2", "claude-fable-5-2[1m]", "claude-opus-5-5", "claude-opus-5",
  "claude-opus-4-8", "claude-opus-4-1-20250805", "claude-opus-4-20250514", "claude-opus-4-0", "claude-opus-4",
  "claude-sonnet-4-5-20250929", "claude-sonnet-5-5[1m]", "claude-haiku-4-5@20251001", "claude-haiku-4-5-v1@20251001",
  "claude-3-5-sonnet-20241022", "claude-3-opus-20240229", "claude-3-5-haiku-latest", "claude-3-7-sonnet-latest",
  "claude-opus-4-5-fast", "claude-opus-4-5-latest", "claude-opus-4-v1", "claude-opus-4-1-v1:0",
  "claude-opus-4-1-20250805-v1:0", "claude-opus-4-5-fast-20250929-v2:1", "claude-opus-4-5-latest-v1@20250929",
  // Provider spellings.
  "us.anthropic.claude-opus-4-1-20250805-v1:0", "anthropic.claude-sonnet-4-5-20250929-v1:0",
  "global.anthropic.claude-haiku-4-5", "us-gov.anthropic.claude-opus-4", "xx.anthropic.claude-opus-4",
  "US.Anthropic.Claude-Opus-4-1", "anthropic.anthropic.claude-opus-4", "-.anthropic.claude-opus-4",
  "eu.anthropic.claude-3-5-sonnet-20241022-v2:0", "apac.anthropic.claude-opus-4-1[1m]",
  "arn:aws:bedrock:us-east-1:123:inference-profile/us.anthropic.claude-opus-4-1-20250805-v1:0",
  "projects/p/locations/l/publishers/anthropic/models/claude-opus-4-1@20250805", "claude-opus-4-1@20250805",
  "openrouter/anthropic/claude-sonnet-4-5", "a/b/", "claude-opus-4-5/", "/claude-opus-4-5",
  // Trailers and near misses.
  "claude-opus-4-5-thinking", "claude-opus-4-5-thinking-x", "claude-opus-4-5-thinkingx", "claude-opus-4-5x",
  "claude-opus-45", "claude-opus-123", "claude-opus-4-123", "claude-opus-04", "claude-opus-4-05", "claude-opus-4-5-6",
  "claude-opus-4.5", "claude-opus", "claude-", "claude-5", "claude-5-opus", "claude-5-5-opus", "claude-5-5-5",
  "claude-05-opus-x", "claude-123-opus", "claude-3-123-opus", "claude-2-1", "claude-2.1", "claude-instant-1-2",
  "claude-opus-4-5[1m]-x", "claude-opus[1m]-4-5", "fa[1m]ble", "claude-opus-4-5 [1m]", "claude fable 5",
  "claude-opus-4-5@", "claude-opus-4-5-", "claude-opus-4-5--x", "claude-opus-4-5@x", "claude-opus-4-5-v1234",
  "claude-opus-4-5-fast-latest", "claude-opus-4-5-latest-fast", "gpt-4o", "claude-Fable-5",
  // Tags in upper case, a separator other than "-" after the family, an
  // empty legacy family, inner whitespace after a valid base, and a family
  // whose first occurrence isn't a whole word.
  "fa[1M]ble", "claude-opus-4-5[2M]-x", "Claude-Opus-4-5[1M]", "claude-opus.4-5", "claude-opus_4", "claude-5--x",
  "claude-5-", "claude-5-@20250101", "claude-opus-4-5-thinking x", "opuses-opus", "xfable-fable", "fablex.fable",
  "claude-opus-4-5[2[1m]m]", " my-proxy-model ", " claude-opus-4.5 ",
  // Whitespace and non-ASCII.
  "claude-opus-4-5\u00a0", "\ufeffclaude-opus-4-5", "claude-opus-4-5\u0085", "claude-opus-4-5\u2028",
  "claude-opus-\u0664", "claude-\u017fonnet-4", "\u0130opus", "\u00e9opus", "opus\u00e9", "\u03a3opus\u03a3",
  "claude-opus-4-5\ud83d\ude00", "claude-\u212aopus-4", "\u212aopus", "claude-opus-4-5\u3000x",
];

const ENTRIES = [
  "", " ", "[1m]", " [2M] ", "fable", "FABLE", " fable ", "fable[1m]", "fable[2M]", "fa[1m]ble", "[1m]fable[2m]",
  "fable[1m][1m]", "opus", "sonnet", "haiku", "best", "default", "DEFAULT", "opusplan", "sonnet[1m]", "opus[1[1m]m]",
  "fable[3m]", "mythos", "claude-opus-4", "claude-opus-4-5", "claude-opus-4-1-20250805", "claude-opus-4-0", "opus-4-5",
  "opus-4", "4-5-opus", "claude-opus-4-5-thinking", "claude-opus-4-5-fast", "claude-opus-4-5-latest",
  "claude-opus-4-5@20250929", "claude-3-5-sonnet", "3-5-sonnet", "claude-3-opus", "3-opus",
  "us.anthropic.claude-opus-4-1", "eu.anthropic.claude-opus-4-1-20250805-v1:0", "xx.anthropic.claude-opus-4",
  "arn:aws:bedrock:us-east-1:123:inference-profile/us.anthropic.claude-opus-4-1", "claude-opus-4.5", "opus 4.5",
  "opus 4", "Opus 4.5", "claude-fable-5", "claude-fable", "fable-5", "fable-5-2", "claude-fable-5-2", "my-proxy-model",
  "gpt-4o", "claude-opus-4-5x", "claude-opus-45", "\u017fonnet", "claude-opus-4[1m]", "claude-opus-4 [1m]",
  "claude-opus-4-5-thinking[1m]", "claude-2", "claude-instant-1", "claude-opus-4-05", "claude-opus-04-5",
  "anthropic.claude-opus-4", "claude-opus-4-v1", "claude-opus-4-v1:0", "claude-opus-4-1-v1", "claude-opus-4-5-thinking-x",
  "claude-", "claude-opus", "claude-sonnet-4-5[1m]", "sonnet-4-5[1m]", "OPUS-4-1", " claude-haiku-4-5 ",
  "claude-haiku-4-5-20251001", "opus-4-5-thinking", "4-opus", "claude-4-opus", "claude-opus-4-5-fast-thinking",
  "claude-opus-4-5-latest-x", "claude-opus-4-5@x", "claude-opus-4-5@", "claude-opus-4-5-", "\u212aopus",
  "claude-opus-4-5[2[2m]m]", "claude-opus-4-5[1[1m]m]", "claude-5-@20250101", "fable [1m]", "opus [2m]",
];

const LISTS = [
  ["", "fable"],
  ["opus", "sonnet"],
  ["default", "claude-opus-4-5"],
  ["best", "opusplan", "default"],
  ["x", "y", "claude-fable-5"],
  ["fable[1m]", "claude-3-opus", "my-opus-proxy"],
  [],
];

const bits = (denied) => denied.map((d) => (d === true ? "1" : "0")).join("");
const matcher = [];
const seen = new Set();
for (const entry of [...ENTRIES, ...MODELS]) {
  if (seen.has(entry)) continue;
  seen.add(entry);
  const res = await matchDeniedModels(MODELS, [entry]);
  matcher.push({ deniedModels: [entry], denied: bits(res.denied) });
}
for (const list of LISTS) {
  const res = await matchDeniedModels(MODELS, list);
  matcher.push({ deniedModels: list, denied: bits(res.denied) });
}

// ---- matchManagedDeniedModels ----------------------------------------------------

const MANAGED = [
  { models: ["a", "b"], deniedModels: ["a"] },
  { models: ["a"] },
  { models: ["a", "b"], deniedModels: [] },
  { models: [], deniedModels: ["a"] },
  { models: ["fable", "claude-opus-4-5", "opus"], deniedModels: ["fable[1m]", "opus-4"] },
];
const managed = [];
for (const c of MANAGED) {
  managed.push({ ...c, got: await policyModule.matchManagedDeniedModels(c.models, c.deniedModels) });
}

// ---- resolveManagedModelPolicy ----------------------------------------------------

const src = (settings) => [{ source: "managed", settings }];
const POLICY = [
  { name: "no machinePolicy", resolved: { sources: [] } },
  { name: "didNotLoad false", resolved: { sources: src({ deniedModels: ["opus"] }), machinePolicy: { didNotLoad: false } } },
  { name: "profile", resolved: { sources: src({ deniedModels: ["opus"] }), machinePolicy: { didNotLoad: ["profile"] } } },
  { name: "registry", resolved: { sources: [], machinePolicy: { didNotLoad: ["registry"] } } },
  { name: "file", resolved: { sources: [], machinePolicy: { didNotLoad: ["file"] } } },
  { name: "registry and file", resolved: { sources: [], machinePolicy: { didNotLoad: ["registry", "file"] } } },
  {
    name: "profile and file, exact",
    resolved: {
      sources: src({ deniedModels: [1, "a", null, " b "], availableModelsMatch: "exact" }),
      machinePolicy: { didNotLoad: ["profile", "file"] },
    },
  },
  { name: "resolveSettings throws", resolved: { $throw: "resolveSettings unavailable" } },
];
const policy = [];
for (const c of POLICY) {
  globalThis.__mmpResolved = c.resolved;
  warns = [];
  const p = await policyModule.resolveManagedModelPolicy(join(ROOT, "project"));
  policy.push({ ...c, policy: JSON.parse(JSON.stringify(p)), warns });
}

// ---- GET /api/sessions/:id/model --------------------------------------------------

const PLAIN = [
  { value: "default", displayName: "Default (recommended)", description: "d" },
  { value: "opus", displayName: "Opus", description: "o" },
];
const COVERED = [{ value: "claude-fable-5-2", displayName: "Fable 5.2", description: "f" }];
const DENIED = [
  undefined,
  [],
  ["fable"],
  [" Fable "],
  ["fable[1m]"],
  ["FABLE[2M]"],
  ["fa[1m]ble"],
  ["[1m]fable[2m]"],
  ["fable[3m]"],
  ["claude-fable"],
  ["claude-fable-5"],
  ["fable-5"],
  ["claude-fable-5-2"],
  ["fable-"],
  ["opus"],
  ["default"],
  ["best"],
  ["[1m]"],
  ["opus", "fable[1m]"],
];
const ROUTE = [];
for (const deniedModels of DENIED) {
  for (const mode of [undefined, "exact"]) {
    ROUTE.push({ sdkModels: PLAIN, deniedModels, availableModelsMatch: mode, didNotLoad: false });
  }
}
ROUTE.push({ sdkModels: COVERED, deniedModels: undefined, didNotLoad: false });
ROUTE.push({ sdkModels: COVERED, deniedModels: ["fable[1m]"], didNotLoad: ["registry"] });
ROUTE.push({ sdkModels: PLAIN, deniedModels: ["fable[1m]"], didNotLoad: ["profile", "file"] });
ROUTE.push({ sdkModels: PLAIN, deniedModels: undefined, didNotLoad: ["file"] });

const route = [];
const cwd = join(ROOT, "project");
for (const c of ROUTE) {
  const settings = {};
  if (c.deniedModels !== undefined) settings.deniedModels = c.deniedModels;
  if (c.availableModelsMatch !== undefined) settings.availableModelsMatch = c.availableModelsMatch;
  globalThis.__mmpResolved = { sources: src(settings), machinePolicy: { didNotLoad: c.didNotLoad } };
  const id = "sess-mmp";
  sessionManager.sessions.set(id, { id, cwd, query: { supportedModels: async () => structuredClone(c.sdkModels) } });
  warns = [];
  let got;
  try {
    const req = new Request(`http://localhost/api/sessions/${id}/model`);
    const res = await sessionModelRoute.GET(req, { params: Promise.resolve({ id }) });
    got = { status: res.status, type: res.headers.get("content-type"), body: await res.text() };
  } catch (e) {
    got = { threw: e instanceof Error ? e.message : String(e) };
  }
  sessionManager.sessions.clear();
  route.push({ ...c, sdkModels: c.sdkModels === PLAIN ? "plain" : "covered", got, warns });
}

writeFileSync(
  process.env.MMP_GOLDEN_OUT,
  JSON.stringify({
    sdkVersion,
    node: process.version,
    lists: { plain: PLAIN, covered: COVERED },
    models: MODELS,
    matcher,
    managed,
    policy,
    route,
  }),
);
process.exit(0);
