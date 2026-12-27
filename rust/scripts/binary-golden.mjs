#!/usr/bin/env node
// Golden fixture for how the SDK finds and launches the `claude` binary.
//
//   node rust/scripts/binary-golden.mjs     (macOS; builds claudius-fake-claude)
//
// 1. `candidates`: the SDK's default lookup, `xZ(resolve, {platform, arch,
//    exists, preferMusl})`, sliced out of sdk.mjs and run with a fake
//    resolver over Node platform/arch names, both libc preferences and
//    several sets of installed packages. Records what it tried, in order,
//    and what it picked.
// 2. `notFound`: the error template when no package is installed.
// 3. `launches`: real `query()` runs with `pathToClaudeCodeExecutable`
//    pointing at things that fail to launch (missing, a directory, not
//    executable, no shebang, a JS entry with or without `node` on PATH, a
//    secret-looking path, a working directory that is missing or a file).
//    Records the error each stream ended with, or
//    that `query()` itself threw (Node's `spawn` throws synchronously for
//    any errno but EACCES/EAGAIN/EMFILE/ENFILE/ENOENT). Paths are written
//    relative to a `$TMP` placeholder.
// 4. `jsEntry`: a `.js` entry the SDK runs through `node` with
//    `executableArgs`. The script records its argv and exec args.
// 5. `errnoNames`: `util.getSystemErrorName(-n)` for n = 1..120, the names
//    those messages use.
// 6. `ldLibraryPath` (SDK 0.3.358): the launch env's `LD_LIBRARY_PATH` tidy
//    (`sG`), sliced out of sdk.mjs by shape and run with a fake
//    `process.platform` over a list of values (`null`: unset), with its
//    protection flag read as the SDK's own reader reads it when no reader is
//    installed (the default).
//
// Written to rust/crates/claudius-agent/tests/fixtures/binary_golden.json and
// replayed by crates/claudius-agent/tests/binary_golden.rs.
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { getSystemErrorName } from "node:util";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { scannerSafeJson } from "./scanner-safe-json.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const sdkPath = join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const { query } = await import(pathToFileURL(join(sdkPath, "sdk.mjs")).href);
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
const bundle = readFileSync(join(sdkPath, "sdk.mjs"), "utf8");

if (process.platform !== "darwin") throw new Error("record on macOS: the launch errors are macOS errno behaviour");

// ---- 1. candidate lookup ----
// Minification renames the lookup on every SDK bump, so it's found by shape:
// the `(resolve, {platform, arch, exists, preferMusl})` function that follows
// the package-name constant. The slice between them carries the glibc check
// it calls; `existsSync` is imported, so it's passed in (every call site here
// passes `exists` explicitly anyway).
function extractLookup() {
  const pkg = /var ([\w$]+)="@anthropic-ai\/claude-agent-sdk";/.exec(bundle);
  const lookup = /function ([\w$]+)\(e,t=\{\}\)\{let n=t\.platform\?\?process\.platform/.exec(bundle);
  if (!pkg || !lookup || lookup.index < pkg.index) {
    throw new Error("the native-binary lookup moved in sdk.mjs: re-derive the extraction");
  }
  // The match already consumed the body's opening brace (its parameter list
  // has a `{}` default, so the first brace after the name isn't the body's).
  let depth = 1;
  let end = -1;
  for (let i = lookup.index + lookup[0].length; i < bundle.length; i++) {
    if (bundle[i] === "{") depth++;
    else if (bundle[i] === "}" && --depth === 0) {
      end = i + 1;
      break;
    }
  }
  const slice = bundle.slice(pkg.index, end);
  const exists = /\.exists\?\?([\w$]+)/.exec(slice);
  if (end < 0 || slice.length > 4000 || !exists) {
    throw new Error("the native-binary lookup slice is wrong: re-derive the extraction");
  }
  return new Function(exists[1], `${slice};return ${lookup[1]};`)(() => {
    throw new Error("unexpected default exists");
  });
}
const xZ = extractLookup();
const PLATFORMS = ["darwin", "linux", "win32", "android", "freebsd"];
const ARCHES = ["arm64", "x64", "ia32", "arm"];
const INSTALLS = [
  [],
  ["darwin-arm64"],
  ["linux-x64"],
  ["linux-x64-musl"],
  ["linux-x64", "linux-x64-musl"],
  ["linux-arm64-android"],
  ["win32-x64"],
  ["win32-arm64", "darwin-arm64"],
];
const candidates = [];
for (const platform of PLATFORMS)
  for (const arch of ARCHES)
    for (const preferMusl of [false, true])
      for (const installed of INSTALLS) {
        const tried = [];
        const resolveFn = (spec) => {
          tried.push(spec);
          // Like `require.resolve`: throws for a package that isn't there.
          const pkg = spec.split("/").slice(0, 2).join("/");
          if (!installed.some((i) => pkg === `@anthropic-ai/claude-agent-sdk-${i}`)) throw new Error("MODULE_NOT_FOUND");
          return `/nm/${spec}`;
        };
        const picked = xZ(resolveFn, { platform, arch, preferMusl, exists: () => true });
        candidates.push({ platform, arch, preferMusl, installed, tried, picked });
      }

// ---- 2. not-found message template ----
const nf = bundle.match(/Native CLI binary for \$\{process\.platform\}-\$\{process\.arch\} not found\.[^`]*/);
if (!nf) throw new Error("not-found message moved in sdk.mjs");
const notFound = nf[0];

// ---- 3 and 4. launches ----
function buildFake() {
  execFileSync("cargo", ["build", "-q", "-p", "claudius-agent", "--bin", "claudius-fake-claude"], {
    cwd: rustDir,
    stdio: "inherit",
    env: { ...process.env, PATH: `${process.env.HOME}/.cargo/bin:${process.env.PATH}` },
  });
  return join(rustDir, "target/debug/claudius-fake-claude");
}
buildFake();
const tmp = realpathSync(mkdtempSync(join(tmpdir(), "binary-golden-")));
const nodeDir = dirname(process.execPath);
const emptyDir = join(tmp, "empty-bin");
mkdirSync(emptyDir);
mkdirSync(join(tmp, "a-directory"));
writeFileSync(join(tmp, "not-executable"), "#!/bin/sh\nexit 0\n");
chmodSync(join(tmp, "not-executable"), 0o644);
writeFileSync(join(tmp, "no-shebang"), "exit 0\n");
chmodSync(join(tmp, "no-shebang"), 0o755);
writeFileSync(join(tmp, "runs"), "#!/bin/sh\nexit 0\n");
chmodSync(join(tmp, "runs"), 0o755);
const ENTRY = `const fs = require("fs");
fs.writeFileSync(process.env.ARGV_OUT, JSON.stringify({ argv: process.argv.slice(1), execArgv: process.execArgv }));
`;
symlinkSync(join(tmp, "loop-b"), join(tmp, "loop-a"));
symlinkSync(join(tmp, "loop-a"), join(tmp, "loop-b"));
writeFileSync(join(tmp, "entry.js"), ENTRY);
writeFileSync(join(tmp, "entry.cjs.ts"), ENTRY);
const secret = `sk-ant-api03-${"a1B2".repeat(10)}`;

// [name, relative path, PATH dirs ("$NODE" = this node's dir), cwd?]: the
// cwd (relative to the scratch dir) is the scratch dir itself unless given
// (SDK 0.3.352: a missing one gets its own message).
const LAUNCHES = [
  ["missing_native", "nope/claude", ["/usr/bin", "/bin"]],
  ["directory", "a-directory", ["/usr/bin", "/bin"]],
  ["not_executable", "not-executable", ["/usr/bin", "/bin"]],
  ["no_shebang", "no-shebang", ["/usr/bin", "/bin"]],
  ["parent_is_a_file", "not-executable/claude", ["/usr/bin", "/bin"]],
  ["name_too_long", `${"n".repeat(300)}/claude`, ["/usr/bin", "/bin"]],
  ["symlink_loop", "loop-a", ["/usr/bin", "/bin"]],
  ["missing_js_without_node", "nope.mjs", [emptyDir]],
  ["js_without_node", "entry.js", [emptyDir]],
  ["secret_in_path", `${secret}/claude`, ["/usr/bin", "/bin"]],
  ["secret_js_without_node", `${secret}.js`, [emptyDir]],
  ["missing_cwd", "runs", ["/usr/bin", "/bin"], "gone"],
  ["missing_cwd_missing_native", "nope/claude", ["/usr/bin", "/bin"], "gone"],
  ["missing_cwd_not_executable", "not-executable", ["/usr/bin", "/bin"], "gone/deeper"],
  ["missing_cwd_js", "entry.js", ["$NODE", "/usr/bin", "/bin"], "gone"],
  ["missing_cwd_secret", "runs", ["/usr/bin", "/bin"], `${secret}-gone`],
  ["cwd_is_a_file", "runs", ["/usr/bin", "/bin"], "not-executable"],
];
const sub = (s) => s.split(tmp).join("$TMP");

async function launch([name, rel, dirs, cwd]) {
  const pathDirs = dirs.map((d) => (d === "$NODE" ? nodeDir : d));
  const base = { name, path: rel, pathDirs: dirs.map((d) => (d === emptyDir ? "$EMPTY" : d)), ...(cwd && { cwd }) };
  let q;
  try {
    q = query({
    prompt: "go",
    options: {
      pathToClaudeCodeExecutable: join(tmp, rel),
      cwd: cwd ? join(tmp, cwd) : tmp,
      executable: "node",
      env: { PATH: pathDirs.join(":"), HOME: tmp },
    },
  });
  } catch (e) {
    return { ...base, threw: true, error: sub(e.message) };
  }
  let error = null;
  try {
    for await (const msg of q) void msg;
  } catch (e) {
    error = e instanceof Error ? e.message : String(e);
  }
  return { ...base, threw: false, error: error && sub(error) };
}
const launches = [];
for (const l of LAUNCHES) launches.push(await launch(l));

async function jsEntry(file, executableArgs) {
  const out = join(tmp, `argv-${launches.length}-${file}.json`);
  const q = query({
    prompt: "go",
    options: {
      pathToClaudeCodeExecutable: join(tmp, file),
      cwd: tmp,
      executable: "node",
      executableArgs,
      env: { PATH: `${nodeDir}:/usr/bin:/bin`, HOME: tmp, ARGV_OUT: out },
    },
  });
  let error = null;
  try {
    for await (const msg of q) void msg;
  } catch (e) {
    error = e instanceof Error ? e.message : String(e);
  }
  const seen = JSON.parse(readFileSync(out, "utf8"));
  return { file, executableArgs, argv: seen.argv.map(sub), execArgv: seen.execArgv, error: error && sub(error) };
}
const jsEntries = [await jsEntry("entry.js", ["--no-warnings", "--max-old-space-size=64"]), await jsEntry("entry.cjs.ts", [])];

const errnoNames = Array.from({ length: 120 }, (_, i) => getSystemErrorName(-(i + 1)));

// ---- 6. LD_LIBRARY_PATH tidy ----
function extractLdTidy() {
  const head = /function ([\w$]+)\(([\w$]+)\)\{if\(process\.platform!=="linux"\|\|!\2\.LD_LIBRARY_PATH\)return;/.exec(bundle);
  if (!head) throw new Error("the LD_LIBRARY_PATH tidy moved in sdk.mjs: re-derive the extraction");
  let depth = 1;
  let end = -1;
  for (let i = head.index + head[0].length; i < bundle.length; i++) {
    if (bundle[i] === "{") depth++;
    else if (bundle[i] === "}" && --depth === 0) {
      end = i + 1;
      break;
    }
  }
  const src = bundle.slice(head.index, end);
  // `&&flagRead(FLAG,!0))e.LD_LIBRARY_PATH=t||FALLBACK}`
  const tail = /&&([\w$]+)\(([\w$]+),!0\)\)[\w$]+\.LD_LIBRARY_PATH=[\w$]+\|\|([\w$]+)\}$/.exec(src);
  const fallback = tail && new RegExp(`[,;]${tail[3].replace(/\$/g, "\\$")}="([^"]*)"`).exec(bundle);
  if (end < 0 || src.length > 600 || !tail || !fallback) {
    throw new Error("the LD_LIBRARY_PATH tidy slice is wrong: re-derive the extraction");
  }
  // The flag reader returns the default when no protection reader is
  // installed, as in the SDK host.
  return (platform) =>
    new Function("process", tail[1], tail[2], tail[3], `${src};return ${head[1]};`)(
      { platform },
      (_flag, dflt) => dflt,
      "flag",
      fallback[1],
    );
}
const tidyFor = extractLdTidy();
const LD_VALUES = [
  null, "", "/usr/lib", "/a:/b", ":", "::", ";", "\n", ":;\n", "/a:", ":/a", "::/a::", ";/a;",
  "/a::/b", "/a:::/b", "/a;;/b", "/a\n\n/b", "/a:;/b", "/a;:/b", "/a:\n:/b", "/a;b", "/a\nb",
  "/a::/b;;/c", "/a:;:/b", " :/a", "/a: :/b", "\t:/a", "/a:\r:/b", "/a\u00e9::/b", "/a::\u2028",
  "\ud83d\ude00::/x", "/dev/null/none",
];
const ldLibraryPath = [];
for (const platform of ["linux", "darwin"])
  for (const value of platform === "linux" ? LD_VALUES : ["::/a::", ":"]) {
    const env = value === null ? { PATH: "/bin" } : { PATH: "/bin", LD_LIBRARY_PATH: value };
    tidyFor(platform)(env);
    ldLibraryPath.push({ platform, value, after: env.LD_LIBRARY_PATH ?? null, keys: Object.keys(env) });
  }

rmSync(tmp, { recursive: true, force: true });
const file = join(rustDir, "crates/claudius-agent/tests/fixtures/binary_golden.json");
// The secret-shaped paths go through scannerSafeJson (push protection).
writeFileSync(file, scannerSafeJson(`${JSON.stringify({ sdkVersion, os: "macos", candidates, notFound, launches, jsEntries, errnoNames, ldLibraryPath }, null, 1)}\n`));
for (const l of launches) console.log(`${l.name.padEnd(26)} ${l.threw ? "(threw) " : ""}${l.error}`);
for (const j of jsEntries) console.log(`${j.file.padEnd(26)} ${JSON.stringify(j.execArgv)} ${JSON.stringify(j.argv.slice(0, 4))}\u2026 ${j.error}`);
console.log(`${candidates.length} lookup cases; wrote ${file.slice(repo.length + 1)}`);
