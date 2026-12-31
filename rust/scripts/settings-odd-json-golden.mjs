#!/usr/bin/env node
// Golden fixture for saves over odd but valid JSON (GF482), recorded from
// the TS sources:
//
//   node rust/scripts/settings-odd-json-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with a resolve hook
// for the extensionless / `@/` imports, twice (two temp roots, both through
// realpath); both recordings must agree byte for byte. The child runs with
// its cwd at `<root>/project` (the first trusted root), HOME at `<root>/home`
// and CLAUDE_CONFIG_DIR at `<root>/config`, all empty.
//
// `odd` is one JSON text holding what a rewrite can damage: lone surrogates
// in keys and values (two keys that differ only there), astral characters
// raw and escaped, control escapes, array-index keys out of order, repeated
// keys, an own `__proto__`, and numbers past f64, past 2^53, very precise,
// denormal, `-0` and with exponents. Before each request it is written, as
// is, to all four files the routes save (`files`: the user, project and
// local settings and `.mcp.json`).
//
// `cases` are the real route handlers called with `Request` objects, each
// on fresh files and mostly changing some other key: `method`, `url`,
// `body`, the answer (`status`, `text`; `text` is null for the import, whose
// ids are random; `$ROOT` stands for the root) and `changed`, the text of
// each file that differs from `odd` afterwards.
//
// Written to rust/crates/claudius-server/tests/fixtures/settings_odd_json_golden.json
// and replayed by crates/claudius-server/tests/settings_writes.rs against
// the real binary.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "crates/claudius-server/tests/fixtures/settings_odd_json_golden.json");

if (!process.env.SETTINGS_ODD_JSON_ROOT) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "settings-odd-json-")));
    try {
      if (!/^[A-Za-z0-9_./-]+$/.test(root)) throw new Error(`root needs escaping: ${root}`);
      mkdirSync(join(root, "project"));
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: join(root, "project"),
          encoding: "utf8",
          maxBuffer: 1 << 26,
          timeout: 60_000,
          env: {
            PATH: process.env.PATH,
            HOME: join(root, "home"),
            CLAUDE_CONFIG_DIR: join(root, "config"),
            SETTINGS_ODD_JSON_ROOT: root,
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
  console.log(`wrote ${out.slice(repo.length + 1)}: ${fixture.cases.length} cases, node ${fixture.node}`);
  process.exit(0);
}

// --------------------------------- child ---------------------------------

const ROOT = process.env.SETTINGS_ODD_JSON_ROOT;
process.umask(0o022);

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
}
export async function load(url, ctx, next) {
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const route = (path) => import(join(repo, "app/api", path, "route.ts"));
const ROUTES = {
  "/api/settings": await route("settings"),
  "/api/settings/full": await route("settings/full"),
  "/api/settings/permissions": await route("settings/permissions"),
  "/api/settings/auto-mode": await route("settings/auto-mode"),
  "/api/settings/additional-dirs": await route("settings/additional-dirs"),
  "/api/settings/skill-overrides": await route("settings/skill-overrides"),
  "/api/settings/import": await route("settings/import"),
  "/api/hooks": await route("hooks"),
  "/api/hooks/disabled": await route("hooks/disabled"),
  "/api/plugins": await route("plugins"),
  "/api/community/prefs": await route("community/prefs"),
  "/api/mcp": await route("mcp"),
};
const mcpName = await route("mcp/[name]");

/** A `\uXXXX` escape in raw JSON text, and a raw character (this file stays ASCII). */
const E = (hex) => `${String.fromCharCode(92)}u${hex}`;
const HALF = E("d83d");
const LOW = E("de00");
const GRIN = String.fromCodePoint(0x1f600);

const ODD = `{
  "z": 1, "10": "ten", "2": "two", "01": "not an index", "-1": "nor this",
  "half": "a ${HALF} b", "low ${LOW}": "${LOW}${HALF}", "k${E("d800")}": 1, "k${E("d801")}": 2,
  "pair": "${HALF}${LOW}", "raw": "${GRIN}", "upper": "${E("D83D")}",
  "controls": "${E("0000")}${E("001f")}${E("007f")}${E("2028")}\\t\\/\\"",
  "dup": { "first": 1 }, "between": true, "dup": { "x": 2, "y": 3, "x": 4 },
  "__proto__": { "own": 1 },
  "numbers": [12345678901234567890, 9007199254740993, -9007199254740993, 18446744073709551616,
    123456789012345678901234567890, 0.1234567890123456789012, 0.1, 1.10, 1.0, -0, -0.0, 1E5, 1e21, 1e-7,
    1.7976931348623157e308, 1e400, -1e400, 5e-324, 1e-400, 2.2250738585072011e-308, 0.30000000000000004],
  "permissions": { "allow": ["Bash(echo ${HALF})", "Read(./a)"], "7": 9007199254740993, "3": "${LOW}",
    "additionalDirectories": ["/odd/${HALF}", "/plain"] },
  "autoMode": { "allow": ["${HALF}"], "soft_deny": ["keep"] },
  "skillOverrides": { "s${HALF}": "off", "plain": "name-only" },
  "hooks": { "PreToolUse": [{ "matcher": "${HALF}", "hooks": [{ "type": "command", "command": "echo ${LOW}", "timeout": 1.50 }] }] },
  "enabledPlugins": { "p${HALF}@m": true, "q@m": true },
  "pluginConfigs": { "q@m": { "options": { "o${HALF}": "${LOW}", "n": 1e3 } } },
  "extraKnownMarketplaces": { "m${HALF}": { "source": { "source": "github", "repo": "a/${LOW}" } }, "n": { "source": { "source": "github", "repo": "a/b" } } },
  "mcpServers": { "h${HALF}": { "command": "x${LOW}", "args": ["${HALF}", 1.0], "env": { "K${HALF}": "v" } }, "gone": { "command": "x" } },
  "communityNick": "nick${HALF}",
  "arr": [[], {}, [null, { "9": 1, "1": 2 }]]
}
`;
const FILES = {
  user: "home/.claude/settings.json",
  project: "project/.claude/settings.json",
  local: "project/.claude/settings.local.json",
  mcp: "project/.mcp.json",
};

const J = JSON.stringify;
const cases = [];
const add = (method, url, body) => cases.push({ method, url, ...(body === undefined ? {} : { body: typeof body === "string" ? body : J(body) }) });

for (const u of [
  "/api/settings",
  "/api/settings?scope=user",
  "/api/settings/full",
  "/api/settings/permissions",
  "/api/settings/auto-mode",
  "/api/settings/skill-overrides",
  "/api/hooks",
  "/api/plugins",
  "/api/community/prefs",
  "/api/mcp",
]) {
  add("GET", u);
}
for (const scope of ["user", "project", "local"]) {
  add("PUT", "/api/settings/full", { scope, patch: { set: { added: 1 } } });
  add("PUT", "/api/settings/full", { scope, patch: { unset: ["between"] } });
  add("PUT", "/api/settings/full", `{"scope":"${scope}","patch":{"set":{"half":"${LOW}","new${HALF}":[1e400,12345678901234567890]},"unset":["k${E("d800")}"]}}`);
  add("PUT", "/api/settings/full", `{"scope":"${scope}","settings":${ODD}}`);
  add("POST", "/api/settings/permissions", { scope, patch: { deny: ["Bash(rm *)"] } });
  add("POST", "/api/settings/permissions", { scope, ruleDelta: { kind: "allow", add: ["Bash(ls)"] } });
  add("POST", "/api/settings/permissions", `{"scope":"${scope}","ruleDelta":{"kind":"allow","add":["Bash(echo ${LOW})"],"remove":["Bash(echo ${HALF})"]}}`);
  add("POST", "/api/settings/additional-dirs", { scope, add: ["/new"] });
  add("POST", "/api/settings/additional-dirs", `{"scope":"${scope}","remove":["/odd/${HALF}"]}`);
  add("POST", "/api/hooks", { scope, event: "PreToolUse", group: { matcher: "Bash", hooks: [{ type: "command", command: "true" }] } });
  add("POST", "/api/hooks", `{"scope":"${scope}","event":"Stop","group":{"hooks":[{"type":"command","command":"echo ${HALF}"}]}}`);
  add("DELETE", "/api/hooks", { scope, event: "PreToolUse", index: 0 });
  add("POST", "/api/hooks/disabled", { scope, disabled: true });
  add("POST", "/api/plugins", { kind: "toggle", scope, pluginId: "new@m", enabled: true });
  add("POST", "/api/plugins", `{"kind":"toggle","scope":"${scope}","pluginId":"p${HALF}@m","enabled":false}`);
  add("POST", "/api/plugins", { kind: "marketplaces", op: "add-extra", scope, name: "mine", source: { source: "github", repo: "o/r" } });
  add("POST", "/api/plugins", `{"kind":"marketplaces","op":"remove-extra","scope":"${scope}","name":"m${HALF}"}`);
  add("POST", "/api/plugins", { kind: "plugin-config", scope, pluginId: "q@m", name: "n", value: 5 });
  add("POST", "/api/plugins", `{"kind":"plugin-config","scope":"${scope}","pluginId":"q@m","name":"o${HALF}","value":"${HALF}"}`);
  add("POST", "/api/mcp", { scope, name: "new", config: { command: "npx" } });
  add("POST", "/api/mcp", `{"scope":"${scope}","name":"n${HALF}","config":{"command":"${LOW}","big":9007199254740993}}`);
  add("DELETE", `/api/mcp/gone?scope=${scope}`);
}
add("POST", "/api/settings/auto-mode", { patch: { hard_deny: ["$defaults"] } });
add("POST", "/api/settings/auto-mode", `{"patch":{"allow":["${LOW}"]}}`);
add("DELETE", "/api/settings/auto-mode");
add("POST", "/api/settings/skill-overrides", { name: "other", value: "off" });
add("POST", "/api/settings/skill-overrides", `{"name":"s${HALF}","value":"on"}`);
add("POST", "/api/settings/skill-overrides", `{"name":"t${HALF}","value":"off"}`);
add("PUT", "/api/community/prefs", { consent: "yes" });
add("PUT", "/api/community/prefs", `{"nick":"${HALF}"}`);
add("PUT", "/api/community/prefs", `{"nick":"${HALF.repeat(64)}"}`);
add("PUT", "/api/community/prefs", `{"nick":"${HALF.repeat(65)}"}`);
add("POST", "/api/settings/import", { version: 1, system: { userSettings: { imported: true } }, workspaces: [] });

const recorded = [];
for (const c of cases) {
  rmSync(join(ROOT, "home"), { recursive: true, force: true });
  for (const f of Object.values(FILES)) {
    mkdirSync(dirname(join(ROOT, f)), { recursive: true });
    writeFileSync(join(ROOT, f), ODD);
  }
  const url = new URL(`http://localhost${c.url}`);
  const req = new Request(url, {
    method: c.method,
    ...(c.body === undefined ? {} : { body: c.body, headers: { "content-type": "application/json" } }),
  });
  const name = /^\/api\/mcp\/([^/]+)$/.exec(url.pathname)?.[1];
  const res = name
    ? await mcpName[c.method](req, { params: Promise.resolve({ name: decodeURIComponent(name) }) })
    : await ROUTES[url.pathname][c.method](req);
  const text = (await res.text()).replaceAll(ROOT, "$ROOT");
  const changed = {};
  for (const [k, f] of Object.entries(FILES)) {
    const now = readFileSync(join(ROOT, f), "utf8");
    if (now !== ODD) changed[k] = now;
  }
  recorded.push({ ...c, status: res.status, text: url.pathname === "/api/settings/import" ? null : text, changed });
}
writeFileSync(join(ROOT, "out.json"), J({ node: process.versions.node, files: FILES, odd: ODD, cases: recorded }));
process.exit(0);
