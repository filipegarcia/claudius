#!/usr/bin/env node
// Golden fixture for the SDK's sandbox merge (0.3.358 `AO()` + `que()`;
// 0.3.352 `CZ()` + `bZ()`).
//
//   node rust/scripts/sandbox-merge-golden.mjs
//
// `query({sandbox})` folds the sandbox option into the `--settings` JSON. This
// script lifts that code out of the installed
// node_modules/@anthropic-ai/claude-agent-sdk/sdk.mjs, runs it over the edge
// cases below, and writes the inputs and results to
// rust/crates/claudius-agent/tests/fixtures/sandbox_merge.json.
// `crates/claudius-agent/tests/sandbox_merge.rs` replays every case against
// `claudius_agent::sandbox::merge_into_args` and compares byte for byte.
//
// The bundle is minified and renamed on every SDK bump, so the merge and its
// helpers are found by the shape of their code, not by name: the merge is the
// `(options, sandbox)` function that throws "Cannot use both a settings file
// path and the sandbox option", and the slice around it runs from the
// settings-JSON braces check through the deep merge and the key sets it
// reads. `JSON.parse` / `JSON.stringify` sit behind the bundle's tracing
// wrappers, so those two names are stubbed out. Since 0.3.352 the merge also
// prunes `allowRead` against the option's `denyRead` with node's `path` and
// `os.homedir()`: the names the slice imports from `path` / `os` are bound
// to the real modules, with `process.cwd()` and `HOME` pinned to
// GOLDEN_CWD / GOLDEN_HOME (both recorded) so the fixture is the same on
// every machine. 0.3.358 reworked the schema: `network.allow` /
// `allowedDomains` and `filesystem.allow` / `allowWrite` from the option
// replace both inherited keys together; `limits: "all"` (not `default:
// "deny"`) re-enables the filesystem and an inherited `limits: "network"`
// goes; `filesystem.deny` / `ask` rules (strings, or `{path}` objects
// without `access`) prune `allowRead` beside `denyRead`; and `network.allow`
// / `ask` / `deny` restrict domains (where any key ending in Read / Write
// did).
import { readFileSync, writeFileSync } from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const bundle = readFileSync(join(sdkPath, "sdk.mjs"), "utf8");
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
// What the merge's `path.relative` / `path.resolve` and `os.homedir()` see.
const GOLDEN_CWD = "/work/project";
const GOLDEN_HOME = "/Users/Golden";
process.cwd = () => GOLDEN_CWD;
process.env.HOME = GOLDEN_HOME;
if (os.homedir() !== GOLDEN_HOME || path.resolve("x") !== `${GOLDEN_CWD}/x`) {
  throw new Error("couldn't pin the cwd and home dir");
}

function shape(re, what, haystack = bundle) {
  const m = re.exec(haystack);
  if (!m) throw new Error(`${what} moved in sdk.mjs ${sdkVersion}: re-derive the extraction`);
  return m;
}
function oneLiner(name) {
  // A name can hold `$` (0.3.358's dedupe is `$e`), a regex anchor.
  const m = bundle.match(new RegExp(`function ${name.replaceAll("$", "\\$")}\\([^)]*\\)\\{[^}]*\\}`));
  if (!m) throw new Error(`function ${name} is not a one-liner in sdk.mjs ${sdkVersion}`);
  return m[0];
}
/** The end of the function starting at `from`, by matching its braces. */
function functionEnd(from) {
  let depth = 0;
  for (let i = bundle.indexOf("{", from); i < bundle.length; i++) {
    if (bundle[i] === "{") depth++;
    else if (bundle[i] === "}" && --depth === 0) return i + 1;
  }
  throw new Error(`unbalanced braces from ${from} in sdk.mjs ${sdkVersion}`);
}

// `(settings) => settings.trim()` is braced-JSON is the first declaration the merge
// needs; the merge itself is the last. Everything between (the deep merge and
// the four key sets it reads) comes along in one slice.
const braces = shape(/function ([\w$]+)\(e\)\{let t=e\.trim\(\);return t\.startsWith\("\{"\)&&t\.endsWith\("\}"\)\}/, "the settings-JSON check");
const mergeIntoArgs = shape(/function ([\w$]+)\(e,t\)\{let n=\{\.\.\.e\};if\(!t\)return n;/, "the sandbox merge");
const lifted = bundle.slice(braces.index, functionEnd(mergeIntoArgs.index));
if (!lifted.includes("Cannot use both a settings file path and the sandbox option")) {
  throw new Error(`lifted code isn't the sandbox merge in sdk.mjs ${sdkVersion}; re-derive the extraction`);
}
// The helpers the lifted code calls, named inside it: a plain-object test, a
// `[...new Set]` dedupe, and the two JSON wrappers (stubbed). Each name is
// read out of the slice, not the whole bundle, so an identical shape
// elsewhere can't win.
const isPlainObject = shape(/([\w$]+)\(e\)\?\{\.\.\.e\}:\{\}/, "the plain-object test", lifted)[1];
const dedupe = shape(/=([\w$]+)\(\[\.\.\.[\w$]+,\.\.\.[\w$]+\]\)/, "the array-union dedupe", lifted)[1];
// 0.3.352: `try{o=<parse>(r.trim())}catch{throw Error("Invalid JSON ...")}`.
const jsonParse = shape(/try\{[\w$]+=([\w$]+)\([\w$]+\.trim\(\)\)\}catch\{throw /, "the settings JSON.parse", lifted)[1];
const jsonStringify = shape(/\.settings=([\w$]+)\(\{\.\.\.[\w$]+,sandbox:[\w$]+\}\)/, "the settings JSON.stringify", lifted)[1];
// The module-level names bound by `import{a as b,...}from"path"` / `"os"`,
// and those of them the slice uses.
const imported = new Map();
for (const m of bundle.matchAll(/import\{([^}]*)\}from"(?:node:)?(path|os)";/g)) {
  for (const spec of m[1].split(",")) {
    const [name, local = name] = spec.trim().split(/\s+as\s+/);
    imported.set(local, [m[2], name]);
  }
}
const used = [...new Set([...lifted.matchAll(/(?<![\w$.])[\w$]+(?![\w$])/g)].map((m) => m[0]))].filter((n) => imported.has(n));
if (!used.some((n) => imported.get(n).join(".") === "path.relative") || !used.some((n) => imported.get(n).join(".") === "os.homedir")) {
  throw new Error(`the allowRead pruning moved in sdk.mjs ${sdkVersion}; re-derive the extraction`);
}
const bindings = used.map((n) => `const ${n} = ${imported.get(n)[0]}.${imported.get(n)[1]};`).join(" ");
const CZ = new Function(
  "path",
  "os",
  [
    lifted,
    oneLiner(isPlainObject),
    oneLiner(dedupe),
    `const ${jsonParse} = (s) => JSON.parse(s); const ${jsonStringify} = (v) => JSON.stringify(v);`,
    bindings,
    `return ${mergeIntoArgs[1]};`,
  ].join("\n"),
)(path, os);

// Inputs are JSON text so `__proto__` keys become own properties, the way
// they do when JSON reaches the SDK. `args` is `{...extraArgs, settings?}`;
// `sandbox` is the option (`null` = falsy, not absent).
const S = (o) => JSON.stringify(o);
const claudiusSandbox = {
  enabled: true,
  autoAllowBashIfSandboxed: true,
  failIfUnavailable: false,
  filesystem: { disabled: true },
  network: { allowedDomains: ["github.com"], strictAllowlist: true },
};
const cases = [
  ["enabled_no_settings", {}, S({ enabled: true })],
  ["empty_option", {}, "{}"],
  ["falsy_null", { settings: S({ a: 1 }) }, "null"],
  ["falsy_false", {}, "false"],
  ["falsy_zero", {}, "0"],
  ["falsy_empty_string", {}, '""'],
  ["settings_path_conflict", { settings: "/etc/claude/settings.json" }, S({ enabled: true })],
  ["settings_path_not_closed", { settings: "{ not closed" }, S({ enabled: true })],
  ["settings_empty_string", { settings: "" }, S({ enabled: true })],
  ["settings_unparseable", { settings: "  {bad json}  " }, S({ enabled: true })],
  ["settings_nbsp_trimmed_then_parsed", { settings: "\u00a0{\"a\":1}" }, S({ enabled: true })],
  ["settings_json_whitespace", { settings: "\n {\"a\":1} \n" }, S({ enabled: true })],
  ["settings_null_extra_arg", { foo: "1", settings: null, bar: null }, S({ enabled: true })],
  ["extra_args_keep_settings_position", { foo: "1", settings: S({ a: 1 }), bar: null }, S({ enabled: true })],
  [
    "golden_sandbox_bypass",
    { settings: S({ includeCoAuthoredBy: true, sandbox: { autoAllowBashIfSandboxed: true } }) },
    S({ enabled: true }),
  ],
  ["claudius_session_no_settings", {}, S(claudiusSandbox)],
  [
    "claudius_session_over_user_sandbox",
    {
      settings: S({
        model: "x",
        sandbox: {
          filesystem: { denyRead: ["/a"], disabled: false },
          network: { httpProxyPort: 8080, socksProxyPort: 1080, deniedDomains: ["x.com"] },
        },
        after: true,
      }),
    },
    S(claudiusSandbox),
  ],
  [
    "union_paths",
    {
      settings: S({
        sandbox: {
          filesystem: { denyRead: ["/a", "/b"], denyWrite: ["/w"], allowWrite: ["/k"] },
          network: { deniedDomains: ["a.com", 1], allowedDomains: ["keep.com"] },
          credentials: { files: [{ path: "/p", mode: "deny" }], envVars: ["A"] },
        },
      }),
    },
    S({
      filesystem: { denyRead: ["/b", "/c"], allowWrite: ["/z"] },
      network: { deniedDomains: ["a.com", "b.com", 1.0] },
      credentials: { files: [{ path: "/p", mode: "deny" }], envVars: ["A", "B"] },
    }),
  ],
  [
    "union_needs_both_arrays",
    { settings: S({ sandbox: { filesystem: { denyRead: "/a" } } }) },
    S({ filesystem: { denyRead: ["/b"] } }),
  ],
  [
    "replace_paths",
    {
      settings: S({
        sandbox: {
          ripgrep: { command: "rg", args: ["-x"] },
          network: { tlsTerminate: { a: 1, b: 2 }, other: { a: 1, b: 2 } },
        },
      }),
    },
    S({ ripgrep: { command: "rg2" }, network: { tlsTerminate: { a: 9 }, other: { a: 9 } } }),
  ],
  [
    "fs_disabled_dropped_when_option_configures_fs",
    { settings: S({ sandbox: { filesystem: { disabled: true, denyRead: ["/a"] } } }) },
    S({ filesystem: { denyRead: ["/b"] } }),
  ],
  [
    "fs_disabled_kept_when_option_sets_null",
    { settings: S({ sandbox: { filesystem: { disabled: true } } }) },
    S({ filesystem: { disabled: null } }),
  ],
  [
    "fs_disabled_dropped_by_credential_deny",
    { settings: S({ sandbox: { filesystem: { disabled: true } } }) },
    S({ credentials: { files: [{ path: "/k", mode: "deny" }] } }),
  ],
  [
    "fs_disabled_dropped_for_credential_allow",
    { settings: S({ sandbox: { filesystem: { disabled: true } } }) },
    S({ credentials: { files: [{ path: "/k", mode: "allow" }, "deny"] } }),
  ],
  [
    "fs_option_null_replaces",
    { settings: S({ sandbox: { filesystem: { disabled: true } } }) },
    S({ filesystem: null }),
  ],
  [
    "proxy_ports_dropped_by_allowed_domains_null",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: 2, x: 3 } } }) },
    S({ network: { allowedDomains: null } }),
  ],
  [
    "proxy_ports_kept_for_empty_denied",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: 2 } } }) },
    S({ network: { deniedDomains: [] } }),
  ],
  [
    "proxy_ports_dropped_by_denied_string",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: null } } }) },
    S({ network: { deniedDomains: "x.com" } }),
  ],
  [
    "proxy_ports_dropped_by_denied_length_object",
    { settings: S({ sandbox: { network: { httpProxyPort: 1 } } }) },
    S({ network: { deniedDomains: { length: 2 } } }),
  ],
  [
    "proxy_port_set_by_option_survives",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: 2 } } }) },
    S({ network: { strictAllowlist: true, httpProxyPort: 9 } }),
  ],
  [
    "strict_allowlist_must_be_true",
    { settings: S({ sandbox: { network: { httpProxyPort: 1 } } }) },
    S({ network: { strictAllowlist: "true" } }),
  ],
  [
    "fail_if_unavailable_user_false_kept",
    { settings: S({ sandbox: { failIfUnavailable: false } }) },
    S({ enabled: true }),
  ],
  ["fail_if_unavailable_null_kept", {}, S({ enabled: true, failIfUnavailable: null })],
  ["enabled_must_be_true", {}, S({ enabled: "true" })],
  ["prototype_keys_skipped", {}, '{"__proto__":{"x":1},"constructor":1,"prototype":2,"ok":1}'],
  [
    "prototype_keys_in_settings_kept",
    { settings: '{"sandbox":{"__proto__":{"y":1}},"__proto__":{"z":2}}' },
    S({ enabled: true }),
  ],
  ["key_order_sandbox_in_middle", { settings: S({ a: 1, sandbox: { x: 1 }, b: 2 }) }, S({ y: 2 })],
  [
    "numbers_normalized_like_js",
    { settings: '{"n":[1.0,1e2,-0,1E21,12345678901234567890,0.000001,1e-7]}' },
    S({ enabled: true }),
  ],
  ["integer_keys_first", { settings: '{"b":1,"10":2,"2":3,"01":4,"-1":5}' }, S({ enabled: true })],
  ["duplicate_keys_last_wins", { settings: '{"a":1,"sandbox":{"q":1},"a":2}' }, S({ enabled: true })],
  ["user_sandbox_not_object", { settings: S({ sandbox: ["x"], k: 1 }) }, S({ enabled: true })],
  ["option_true", {}, "true"],
  ["option_string", {}, '"ab"'],
  ["option_array", {}, S([{ enabled: true }])],
  ["unicode_and_escapes", { settings: S({ s: "\u00e9\n\u001f\"\u2028" }) }, S({ enabled: true })],
  // SDK 0.3.352: unparseable settings throw, and they're trimmed first.
  ["settings_trimmed_before_parse", { settings: "\u00a0\ufeff {\"a\":1}\u2028" }, S({ enabled: true })],
  ["settings_lone_brace_pair_invalid", { settings: "{} }" }, S({ enabled: true })],
  // What re-enables the filesystem: any `credentials.files`, a standard
  // credentials preset, or a top-level `default: "deny"`.
  ["fs_disabled_dropped_by_any_credential_file", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ credentials: { files: ["~/.aws"] } })],
  ["fs_disabled_kept_for_empty_credential_files", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ credentials: { files: [] } })],
  ["fs_disabled_kept_for_credential_files_object", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ credentials: { files: { length: 1 } } })],
  ["fs_disabled_dropped_by_standard_preset", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ credentials: { preset: "standard" } })],
  ["fs_disabled_kept_for_other_preset", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ credentials: { preset: "strict" } })],
  ["fs_disabled_dropped_by_default_deny", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ default: "deny" })],
  // ... which also drops an inherited `default: "allow"`, unless the option
  // allows by default itself.
  [
    "default_allow_dropped",
    { settings: S({ sandbox: { default: "allow", x: 1, filesystem: { default: "allow", denyRead: ["/a"] } } }) },
    S({ filesystem: { denyWrite: ["/w"] } }),
  ],
  ["default_allow_kept_without_fs_option", { settings: S({ sandbox: { default: "allow", filesystem: { default: "allow" } } }) }, S({ network: {} })],
  ["default_allow_kept_for_option_allow", { settings: S({ sandbox: { filesystem: { default: "allow" } } }) }, S({ default: "allow", filesystem: {} })],
  ["default_allow_kept_for_fs_option_allow", { settings: S({ sandbox: { default: "allow", filesystem: { default: "allow" } } }) }, S({ filesystem: { default: "allow" } })],
  ["default_fs_null_falls_back", { settings: S({ sandbox: { default: "allow", filesystem: { default: "allow" } } }) }, S({ default: "allow", filesystem: { default: null } })],
  ["default_fs_deny_over_allow", { settings: S({ sandbox: { filesystem: { default: "allow" } } }) }, S({ default: "allow", filesystem: { default: "deny" } })],
  ["default_option_deny_replaces", { settings: S({ sandbox: { default: "allow" } }) }, S({ default: "deny" })],
  ["default_not_object_fs", { settings: S({ sandbox: { default: "allow", filesystem: "allow" } }) }, S({ credentials: { preset: "standard" } })],
  // `allowRead` entries a `denyRead` of the option covers are pruned:
  // case-folded, `~` expanded, `/**` cut, globs up to their segment.
  [
    "allow_read_pruned_by_deny_read",
    {
      settings: S({
        sandbox: {
          filesystem: {
            allowRead: [
              "/Users/Golden/proj",
              "/USERS/golden/proj/sub",
              "~/proj/sub/**",
              "~",
              "~other/x",
              "/Users/Golden",
              "/Users/Golden/*",
              "/Users/Golden/pro*",
              "/Users/Golden/other/*.txt",
              "/etc/passwd",
              "  /etc/passwd",
              "/etc/passwd  ",
              "/etc/**",
              "/etc/*",
              "/var/log/[a-z]*/x",
              "relative/path",
              "./x",
              "*.txt",
              "/work/project/secret/../ok",
              "/work/project",
              "/work/**",
              "/work/*",
              "\\server\\share\\**",
              7,
              null,
              { path: "/etc" },
            ],
            denyWrite: ["/w"],
          },
        },
      }),
    },
    S({ filesystem: { denyRead: ["~/proj", "/etc/passwd", 3, "secret", " /Var/Log/nginx "] } }),
  ],
  [
    "allow_read_kept_when_option_sets_allow_read",
    { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/passwd", "rel"] } } }) },
    S({ filesystem: { denyRead: ["/etc"], allowRead: null } }),
  ],
  [
    "allow_read_relative_dropped_by_any_deny",
    { settings: S({ sandbox: { filesystem: { allowRead: ["rel", "/abs", ""] } } }) },
    S({ filesystem: { denyRead: ["/nowhere"] } }),
  ],
  [
    "allow_read_kept_for_empty_deny_read",
    { settings: S({ sandbox: { filesystem: { allowRead: ["rel", "/abs"] } } }) },
    S({ filesystem: { denyRead: [] } }),
  ],
  [
    "allow_read_kept_for_non_string_deny_read",
    { settings: S({ sandbox: { filesystem: { allowRead: ["rel", "/abs"] } } }) },
    S({ filesystem: { denyRead: [1, null] } }),
  ],
  [
    "allow_read_kept_for_deny_read_string",
    { settings: S({ sandbox: { filesystem: { allowRead: ["rel"] } } }) },
    S({ filesystem: { denyRead: "/etc" } }),
  ],
  [
    "allow_read_not_array",
    { settings: S({ sandbox: { filesystem: { allowRead: "/etc/passwd" } } }) },
    S({ filesystem: { denyRead: ["/etc"] } }),
  ],
  [
    "allow_read_unicode_case",
    { settings: S({ sandbox: { filesystem: { allowRead: ["/D\u00c9P\u00d4T/\u03a3\u0391\u03a3", "/\u0130stanbul/x", "/dep\u00f4t"] } } }) },
    S({ filesystem: { denyRead: ["/d\u00e9p\u00f4t/\u03c3\u03b1\u03c2", "/i\u0307stanbul"] } }),
  ],
  [
    "deny_read_root_prunes_absolute",
    { settings: S({ sandbox: { filesystem: { allowRead: ["/a", "/", "/a/*", "x"] } } }) },
    S({ filesystem: { denyRead: ["/"] } }),
  ],
  [
    "deny_read_glob_inside_allow",
    { settings: S({ sandbox: { filesystem: { allowRead: ["/data/*", "/data", "/data/x?", "/da*/y"] } } }) },
    S({ filesystem: { denyRead: ["/data/secret/*.key", "/data/x1"] } }),
  ],
  // Read / write network keys restrict domains too, and `trustGitOverSsh`
  // is dropped with the proxy ports.
  [
    "proxy_ports_dropped_by_read_write_key",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: 2, trustGitOverSsh: true, x: 3 } } }) },
    S({ network: { askRead: ["a.com"] } }),
  ],
  [
    "proxy_ports_dropped_by_write_key_null",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, trustGitOverSsh: false } } }) },
    S({ network: { denyWrite: null } }),
  ],
  [
    "read_write_key_must_end_the_name",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, trustGitOverSsh: true } } }) },
    S({ network: { readOnly: true, Writer: 1, read: 1 } }),
  ],
  [
    "trust_git_over_ssh_set_by_option_survives",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, trustGitOverSsh: true } } }) },
    S({ network: { allowedDomains: ["a.com"], trustGitOverSsh: false } }),
  ],
  [
    "network_option_not_object",
    { settings: S({ sandbox: { network: { httpProxyPort: 1, trustGitOverSsh: true } } }) },
    S({ network: "allRead" }),
  ],
  [
    "network_read_write_unions",
    {
      settings: S({
        sandbox: { network: { askRead: ["a", "b"], askWrite: ["w"], denyRead: ["r"], denyWrite: ["x"], allowRead: ["k"] } },
      }),
    },
    S({ network: { askRead: ["b", "c"], askWrite: ["w2"], denyRead: ["r", "r2"], denyWrite: ["x"], allowRead: ["k2"] } }),
  ],
  // SDK 0.3.358 (R15a).
  // `network.allow` / `allowedDomains`, `filesystem.allow` / `allowWrite`:
  // either key in the option drops both inherited ones before the merge.
  [
    "replaced_together_network_allow",
    { settings: S({ sandbox: { network: { allow: ["a.com"], allowedDomains: ["b.com"], deniedDomains: ["d.com"], x: 1 } } }) },
    S({ network: { allow: ["c.com"] } }),
  ],
  [
    "replaced_together_network_allowed_domains",
    { settings: S({ sandbox: { network: { allow: ["a.com"], allowedDomains: ["b.com"] } } }) },
    S({ network: { allowedDomains: ["c.com"] } }),
  ],
  [
    "replaced_together_null_counts",
    { settings: S({ sandbox: { network: { allow: ["a.com"], allowedDomains: ["b.com"], httpProxyPort: 1 } } }) },
    S({ network: { allow: null } }),
  ],
  [
    "replaced_together_neither_key",
    { settings: S({ sandbox: { network: { allow: ["a.com"], allowedDomains: ["b.com"] }, filesystem: { allow: ["/a"], allowWrite: ["/w"] } } }) },
    S({ network: { ask: ["q.com"] }, filesystem: { denyWrite: ["/x"] } }),
  ],
  [
    "replaced_together_filesystem",
    { settings: S({ sandbox: { filesystem: { allow: ["/a"], allowWrite: ["/w"], denyWrite: ["/d"] } } }) },
    S({ filesystem: { allowWrite: ["/z"] } }),
  ],
  [
    "replaced_together_filesystem_allow",
    { settings: S({ sandbox: { filesystem: { allow: ["/a"], allowWrite: ["/w"] } } }) },
    S({ filesystem: { allow: [{ path: "/p", access: "read" }] } }),
  ],
  [
    "replaced_together_inherited_not_object",
    { settings: S({ sandbox: { network: ["allow"], filesystem: "x" } }) },
    S({ network: { allow: ["c.com"] }, filesystem: { allow: ["/z"] } }),
  ],
  [
    "replaced_together_option_section_string",
    { settings: S({ sandbox: { network: { allow: ["a.com"], allowedDomains: ["b.com"] } } }) },
    S({ network: "allow" }),
  ],
  [
    "replaced_together_option_section_array",
    { settings: S({ sandbox: { network: { allow: ["a.com"], 0: "z" } } }) },
    S({ network: ["allow"] }),
  ],
  // Unions: `filesystem.ask` / `deny`, `network.ask` / `deny`.
  [
    "union_ask_deny_rules",
    {
      settings: S({
        sandbox: { filesystem: { ask: ["/a"], deny: ["/d"] }, network: { ask: ["a.com"], deny: ["d.com"], allow: ["k.com"] } },
      }),
    },
    S({ filesystem: { ask: ["/a", "/b"], deny: [{ path: "/e" }] }, network: { ask: ["b.com"], deny: ["d.com", "e.com"] } }),
  ],
  // `limits: "all"` re-enables the filesystem; an inherited `limits:
  // "network"` goes when the option configures it and sets no `limits`.
  ["fs_disabled_dropped_by_limits_all", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ limits: "all" })],
  ["fs_disabled_kept_for_limits_network", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ limits: "network" })],
  ["fs_disabled_kept_for_default_deny", { settings: S({ sandbox: { filesystem: { disabled: true } } }) }, S({ default: "deny" })],
  ["limits_network_dropped", { settings: S({ sandbox: { limits: "network", x: 1 } }) }, S({ filesystem: {} })],
  ["limits_network_dropped_by_limits_all", { settings: S({ sandbox: { limits: "network" } }) }, S({ limits: "all" })],
  ["limits_network_kept_for_option_limits_null", { settings: S({ sandbox: { limits: "network" } }) }, S({ filesystem: {}, limits: null })],
  ["limits_network_kept_without_fs_option", { settings: S({ sandbox: { limits: "network" } }) }, S({ network: {} })],
  ["limits_all_kept", { settings: S({ sandbox: { limits: "all" } }) }, S({ filesystem: {} })],
  ["limits_network_dropped_by_credential_file", { settings: S({ sandbox: { limits: "network" } }) }, S({ credentials: { files: ["~/.aws"] } })],
  ["default_allow_no_longer_dropped", { settings: S({ sandbox: { default: "allow", filesystem: { default: "allow" } } }) }, S({ filesystem: { denyWrite: ["/w"] } })],
  // `filesystem.deny` / `ask` rules prune `allowRead` too: strings, and the
  // `path` (a string or an array) of a rule without a truthy `access`.
  [
    "allow_read_pruned_by_deny_and_ask_rules",
    {
      settings: S({
        sandbox: {
          filesystem: {
            allowRead: ["/etc/passwd", "/srv/a", "/srv/b/x", "/opt/q", "/opt/r", "/keep", "/var/one", "/var/two", "/nested/x", "/deeper/x", "rel"],
          },
        },
      }),
    },
    S({
      filesystem: {
        deny: ["/etc", { path: "/srv/a" }, { path: ["/srv/b", 5] }, { path: "/keep", access: "read" }, [["/nested"], "/var/one"]],
        ask: [{ path: "/opt/q", access: "" }, { path: "/opt/r", access: 0 }, [[["/deeper"]]], 7, true],
      },
    }),
  ],
  ["allow_read_pruned_by_deny_string", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "/k"] } } }) }, S({ filesystem: { deny: "/etc" } })],
  ["allow_read_pruned_by_ask_object", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "/k"] } } }) }, S({ filesystem: { ask: { path: "/etc" } } })],
  ["allow_read_kept_for_deny_access_rules", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "rel"] } } }) }, S({ filesystem: { deny: [{ path: "/etc", access: "write" }] } })],
  ["allow_read_kept_for_deny_numbers", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "rel"] } } }) }, S({ filesystem: { deny: [5, false, { path: 3 }] } })],
  ["allow_read_deny_null_section", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "rel"] } } }) }, S({ filesystem: { deny: null, ask: null, denyRead: null } })],
  ["allow_read_deny_and_deny_read", { settings: S({ sandbox: { filesystem: { allowRead: ["/a/x", "/b/x", "/c"] } } }) }, S({ filesystem: { denyRead: "/a", deny: ["/b"] } })],
  ["deny_read_string_now_prunes", { settings: S({ sandbox: { filesystem: { allowRead: ["/etc/x", "rel", "/k"] } } }) }, S({ filesystem: { denyRead: "/etc" } })],
  // A `null` rule (at either flattened level) reads `null.access`: a TypeError.
  ["deny_null_rule_throws", {}, S({ filesystem: { deny: [null] } })],
  ["ask_nested_null_rule_throws", { settings: S({ sandbox: { filesystem: { allowRead: ["/x"] } } }) }, S({ filesystem: { ask: [[null]] } })],
  ["deny_deep_null_rule_ignored", {}, S({ filesystem: { deny: [[[null]]] } })],
  ["deny_null_rule_with_settings_path_conflict", { settings: "/etc/s.json" }, S({ filesystem: { deny: [null] } })],
  ["filesystem_option_string_no_rules", { settings: S({ sandbox: { filesystem: { allowRead: ["rel"], disabled: true } } }) }, S({ filesystem: "deny" })],
  // `network.allow` / `ask` / `deny` (truthy) restrict domains.
  ["proxy_ports_dropped_by_network_allow", { settings: S({ sandbox: { network: { httpProxyPort: 1, socksProxyPort: 2, trustGitOverSsh: true } } }) }, S({ network: { allow: ["a.com"] } })],
  ["proxy_ports_dropped_by_network_ask", { settings: S({ sandbox: { network: { httpProxyPort: 1 } } }) }, S({ network: { ask: "a.com" } })],
  ["proxy_ports_dropped_by_network_deny_empty_array", { settings: S({ sandbox: { network: { httpProxyPort: 1 } } }) }, S({ network: { deny: [] } })],
  ["proxy_ports_kept_for_falsy_allow", { settings: S({ sandbox: { network: { httpProxyPort: 1, trustGitOverSsh: true } } }) }, S({ network: { allow: null, ask: 0, deny: "" } })],
  ["proxy_ports_kept_for_read_key_now", { settings: S({ sandbox: { network: { httpProxyPort: 1 } } }) }, S({ network: { askRead: ["a.com"], denyWrite: ["b"] } })],
];

const out = cases.map(([name, args, sandboxJson]) => {
  const sandbox = JSON.parse(sandboxJson);
  let result;
  try {
    result = { args: CZ({ ...args }, sandbox) };
  } catch (e) {
    result = { error: e.message };
  }
  return { name, args, sandbox, result };
});

const file = join(rustDir, "crates/claudius-agent/tests/fixtures/sandbox_merge.json");
writeFileSync(file, JSON.stringify({ sdkVersion, cwd: GOLDEN_CWD, home: GOLDEN_HOME, cases: out }, null, 2) + "\n");
console.log(`wrote ${out.length} cases to ${file}`);
