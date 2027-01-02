#!/usr/bin/env node
// Golden fixture for the managed settings source (the file tier, the macOS
// MDM plist tier, the Windows registry and the WSL chain), as read by the
// SDK's `resolveSettings()`.
//
//   node rust/scripts/managed-settings-golden.mjs     (macOS: needs plutil)
//     [--sdk DIR]    record another SDK copy instead of node_modules
//     [--out FILE]   write the fixture there instead
//     [--sequences-only]  record only the re-read sequences (with --out)
//
// The SDK's paths can't be redirected. The managed dir asks a hook that is
// compiled out (`function B9e(){return}` in 0.3.327), and the plist paths
// hardcode "/Library/Managed Preferences/". This script copies the installed
// sdk.mjs to a temp dir and patches both: the hook returns
// $CLAUDIUS_GOLDEN_MANAGED_DIR and the plist root becomes
// $CLAUDIUS_GOLDEN_MDM_DIR. Every patch site is found in the bundle's syntax
// tree (TypeScript's parser), anchored on string literals and the shape
// around them, never on a minified name, and must match exactly once, so an
// SDK bump that moves one fails here instead of recording the wrong thing.
//
// Each case runs in a fresh node process, because the SDK caches the managed
// path, the parsed files, the OS read and the platform per process. The
// process gets a temp managed dir, a temp plist root (with the per-user
// `<user>/` dir) and a temp CLAUDE_CONFIG_DIR, and an env holding only PATH,
// HOME and TMPDIR plus what the case sets. Then it runs
// `resolveSettings({cwd, settingSources: []})`. The managed source's
// settings are projected to the three keys Claudius reads (`deniedModels`,
// `availableModelsMatch`, `modelPricing`) and written with `policyOrigin` and
// the TS consumers' outputs to
// rust/crates/claudius-core/tests/fixtures/managed_settings_golden.json.
// `crates/claudius-core/tests/managed_settings_golden.rs` replays it.
//
// Plists are stored in the fixture as XML text (or base64 for binary
// plists), so the replay writes the same bytes.
//
// Windows registry cases run the SDK's win32 branch on macOS: the MDM
// loader's darwin branch calls the registry reader on $CLAUDIUS_GOLDEN_REG (a
// fake reg.exe script that prints the case's captured `reg query` stdout and
// stderr, exits with its code, or sleeps past the SDK's 5 s timeout, or kills
// itself, and logs its argv), and the tier name is "hklm". Everything after
// the two `reg query` results is the SDK's own code. `regMissing` points it
// at no program at all.
//
// Linux cases (`linux: {env, procVersion}`) emulate the OS facts instead of
// the SDK's answers: `process.platform` reads as "linux" in the WSL check,
// the loader and the platform class's sources; /proc/version is the case's
// `procVersion` text (absent if not given); the case's env vars
// (WSL_DISTRO_NAME, WSL_INTEROP, CLAUDE_CODE_ENTRYPOINT) are set; reg.exe is
// the fake one; and the Windows managed folder (normally "/mnt/c/Program
// Files/ClaudeCode") is a temp dir staged from the case's `win` tree. So the
// SDK's own WSL check decides whether this is WSL (recorded as `wsl`), and
// with the fake reg.exe that's its whole WSL chain: the
// `wslInheritsWindowsSettings` walk, HKLM/HKCU, and the file tier choice.
//
// Each case also records `resolveSettings()`'s `machinePolicy` (0.3.323:
// which machine-policy sources may exist but didn't load), and for registry
// cases `regReads`, how often that one call queried both hives (0.3.327
// reads again at once after an unanswered first read). The top-level
// `systemRoot` table is the SDK's win32 SYSTEMROOT check (0.3.327) over a list
// of values, evaluated from the bundle's own two functions.
//
// `sequences` record 0.3.327's OS-policy re-read: several resolveSettings()
// calls in one process, on a fake clock (`Date.now()` reads each step's
// `at`; the re-read reads time only through it). Between steps the fake
// reg.exe's answers (a `once` answer serves one query), the plists and the
// managed / Windows folders change as the step says. One more patch (found
// by the log line of a re-read that wasn't taken) exposes the re-read's
// state object, so after each call the worker waits for a re-read the call
// left running, then records what the call returned, `regReads`, the state
// (`unansweredReadsInARow`, whether an answered reading was ever in force,
// `lastReadAt`, `lossSeen`) and the reading in force.
//
// CLAUDE_CODE_ENTRYPOINT "remote_cowork" / "remote_cowork_trigger" (a cowork
// cloud session) also makes the SDK ask the organization (`kS()` in 0.3.327): a managed
// document the process can write is then "held" and may only restrict, and
// the WSL registry read can be withheld (`whereAsked`). Claudius doesn't
// model that, so the cowork cases stage no /etc/claude-code files (nothing
// to hold); the Windows side under /mnt/c is never held, and they pin that.
// A control pair checks that the gate is the entrypoint: the same writable
// managed file reads differently with it set.
//
// Nothing outside the temp dirs is written, and the real system dirs are
// never touched. The recorder fails if any `policyOrigin` other than
// "file" / "plist" (or "hklm" / "hkcu" for registry cases) shows up (e.g. a
// remote tier leaking in).
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir, userInfo } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const KEYS = ["availableModelsMatch", "deniedModels", "modelPricing"];
const self = fileURLToPath(import.meta.url);

/** A file spec that isn't plain text: `{base64}` bytes, or `{text, padTo}`
 * (ASCII text padded with spaces to `padTo` bytes). */
function fileBytes(spec) {
  if (spec.base64 !== undefined) return Buffer.from(spec.base64, "base64");
  return spec.text + " ".repeat(spec.padTo - spec.text.length);
}

/** Stage a managed folder from a tree spec: `dirs`, `files`, `symlinks`. */
function stageTree(dir, tree) {
  mkdirSync(dir);
  for (const d of tree?.dirs ?? []) mkdirSync(join(dir, d), { recursive: true });
  for (const [rel, spec] of Object.entries(tree?.files ?? {})) {
    mkdirSync(dirname(join(dir, rel)), { recursive: true });
    writeFileSync(join(dir, rel), typeof spec === "string" ? spec : fileBytes(spec));
  }
  for (const [rel, target] of Object.entries(tree?.symlinks ?? {})) {
    mkdirSync(dirname(join(dir, rel)), { recursive: true });
    symlinkSync(target, join(dir, rel));
  }
}

const HIVES = ["hklm", "hkcu"];
const ANSWER_FILES = ["out", "code", "err", "sleep", "signal"];

/** Write `reg query` answers for the fake reg.exe into `dir`: per hive, its
 * stdout (padded with `pad` spaces), its exit code (0 unless given), and
 * `err` / `sleep` / `signal` when given. A hive with no answer exits 1
 * with nothing on stderr. */
function stageRegistry(dir, registry) {
  for (const [hive, spec] of Object.entries(registry)) {
    writeFileSync(join(dir, `${hive}.out`), (spec.out ?? "") + " ".repeat(spec.pad ?? 0));
    writeFileSync(join(dir, `${hive}.code`), String(spec.code ?? 0));
    for (const k of ["err", "sleep", "signal"]) if (spec[k] !== undefined) writeFileSync(join(dir, `${hive}.${k}`), String(spec[k]));
  }
}

/** The fake reg.exe in `reg`: it logs its argv, then answers from the hive's
 * files there. A `<hive>.once/` folder (sequences) answers one call only:
 * the call moves it aside and answers from it, and later calls get the
 * standing answer again. */
function writeFakeReg(reg) {
  const fake = join(reg, "reg.sh");
  writeFileSync(
    fake,
    [
      "#!/bin/sh",
      `d='${reg}'`,
      // One write per call: HKLM and HKCU are queried in parallel.
      `line="$(printf '%s\\037' "$@")"; printf '%s\\n' "$line" >> "$d/calls"`,
      'case "$2" in HKLM*) f=hklm;; *) f=hkcu;; esac',
      's="$d/$f"',
      'if [ -d "$d/$f.once" ] && mv "$d/$f.once" "$d/$f.used.$$"; then s="$d/$f.used.$$/$f"; fi',
      '[ -f "$s.out" ] && cat "$s.out"',
      '[ -f "$s.err" ] && cat "$s.err" >&2',
      // Past the SDK's 5 s timeout; `exec` so its kill reaches the sleep.
      '[ -f "$s.sleep" ] && exec sleep "$(cat "$s.sleep")"',
      '[ -f "$s.signal" ] && kill -"$(cat "$s.signal")" $$',
      'if [ -f "$s.code" ]; then exit "$(cat "$s.code")"; else exit 1; fi',
      "",
    ].join("\n"),
  );
  chmodSync(fake, 0o755);
  return fake;
}

/** Stage one case under `root`, run resolveSettings, print the managed source. */
async function worker(sdkFile, caseJson) {
  const c = JSON.parse(caseJson);
  const root = mkdtempSync(join(tmpdir(), "claudius-managed-golden-"));
  try {
    const managed = join(root, "managed");
    const mdm = join(root, "mdm");
    const cfg = join(root, "cfg");
    const cwd = join(root, "proj");
    for (const d of [managed, mdm, cfg, cwd]) mkdirSync(d);
    for (const [rel, spec] of Object.entries(c.files ?? {})) {
      if (typeof spec === "string") continue;
      mkdirSync(dirname(join(managed, rel)), { recursive: true });
      writeFileSync(join(managed, rel), fileBytes(spec));
    }
    const plistPaths = {
      user: join(mdm, userInfo().username, "com.anthropic.claudecode.plist"),
      device: join(mdm, "com.anthropic.claudecode.plist"),
    };
    mkdirSync(dirname(plistPaths.user));
    for (const [role, p] of Object.entries(c.plists ?? {})) {
      const path = plistPaths[role];
      if (p.dir) mkdirSync(path);
      else writeFileSync(path, p.base64 !== undefined ? Buffer.from(p.base64, "base64") : p.xml);
      if (p.mode !== undefined) chmodSync(path, p.mode);
    }
    for (const d of c.dirs ?? []) mkdirSync(join(managed, d), { recursive: true });
    for (const [rel, text] of Object.entries(c.files ?? {})) {
      if (typeof text !== "string") continue;
      mkdirSync(dirname(join(managed, rel)), { recursive: true });
      writeFileSync(join(managed, rel), text);
    }
    for (const [rel, target] of Object.entries(c.symlinks ?? {})) {
      mkdirSync(dirname(join(managed, rel)), { recursive: true });
      symlinkSync(target, join(managed, rel));
    }
    if (c.remote !== undefined) writeFileSync(join(cfg, "remote-settings.json"), c.remote);
    const win = join(root, "win");
    stageTree(win, c.win);
    if (c.linux) {
      process.env.CLAUDIUS_GOLDEN_LINUX = "1";
      process.env.CLAUDIUS_GOLDEN_WIN_DIR = win;
      const proc = join(root, "proc-version");
      const pv = c.linux.procVersion;
      if (typeof pv === "string") writeFileSync(proc, pv);
      else if (pv?.dir) mkdirSync(proc);
      process.env.CLAUDIUS_GOLDEN_PROC_VERSION = proc;
      for (const [k, v] of Object.entries(c.linux.env ?? {})) process.env[k] = v;
    }
    for (const [k, v] of Object.entries(c.env ?? {})) process.env[k] = v;
    const reg = join(root, "reg");
    if (c.registry) {
      mkdirSync(reg);
      stageRegistry(reg, c.registry);
      const fake = writeFakeReg(reg);
      // `regMissing`: there's no reg.exe at all (the spawn fails).
      process.env.CLAUDIUS_GOLDEN_REG = c.regMissing ? join(reg, "missing", "reg.exe") : fake;
    }
    process.env.CLAUDIUS_GOLDEN_MANAGED_DIR = managed;
    process.env.CLAUDIUS_GOLDEN_MDM_DIR = mdm;
    process.env.CLAUDE_CONFIG_DIR = cfg;
    const { resolveSettings } = await import(pathToFileURL(sdkFile).href);
    const r = await resolveSettings({ cwd, settingSources: [] });
    const src = r.sources.find((s) => s.source === "managed");
    let calls = null;
    if (c.registry) {
      const log = join(reg, "calls");
      calls = (existsSync(log) ? readFileSync(log, "utf8") : "")
        .split("\n")
        .filter(Boolean)
        .map((line) => line.split("\x1f").slice(0, -1))
        .sort();
    }
    // What the SDK's own WSL check answered; see the patch below.
    const wsl = c.linux ? (globalThis.__claudiusGoldenWsl ?? null) : undefined;
    process.stdout.write(JSON.stringify({ src: src ?? null, calls, wsl, machinePolicy: r.machinePolicy ?? null }));
  } finally {
    for (const p of [join(root, "mdm", userInfo().username), join(root, "mdm")]) {
      try {
        chmodSync(join(p, "com.anthropic.claudecode.plist"), 0o644);
      } catch {
        // not there
      }
    }
    rmSync(root, { recursive: true, force: true });
  }
}

/** The three keys of a settings object, or null when it holds none. */
function projectKeys(settings) {
  const out = Object.fromEntries(KEYS.filter((k) => Object.hasOwn(settings ?? {}, k)).map((k) => [k, settings[k]]));
  return Object.keys(out).length > 0 ? out : null;
}

/** Run one sequence (0.3.327's OS-policy re-read) in one process: before each
 * step, the step's changes are staged (`registry` replaces both hives'
 * standing answers, `once` gives a hive a one-shot answer, `regMissing`
 * takes reg.exe away for that step, `plists` replaces both plists,
 * `managedDir` / `win` replace the managed / Windows folder) and `Date.now()`
 * reads the step's `at` (the clock seam: the SDK reads time only through
 * it). Then one `resolveSettings()` call, and a wait for any re-read it left
 * running. Prints per step what the call returned, how often both hives
 * were queried, and the re-read state and the reading in force after it. */
async function sequenceWorker(sdkFile, caseJson) {
  const c = JSON.parse(caseJson);
  const root = mkdtempSync(join(tmpdir(), "claudius-managed-golden-"));
  const plistPaths = {
    user: join(root, "mdm", userInfo().username, "com.anthropic.claudecode.plist"),
    device: join(root, "mdm", "com.anthropic.claudecode.plist"),
  };
  const unlockPlists = () => {
    for (const p of Object.values(plistPaths)) {
      try {
        chmodSync(p, 0o644);
      } catch {
        // not there
      }
    }
  };
  try {
    const [managed, mdm, cfg, cwd, win, reg] = ["managed", "mdm", "cfg", "proj", "win", "reg"].map((d) => join(root, d));
    for (const d of [mdm, cfg, cwd, reg]) mkdirSync(d);
    mkdirSync(dirname(plistPaths.user));
    stageTree(managed);
    stageTree(win);
    const fake = writeFakeReg(reg);
    const registryCase = c.steps.some((s) => s.registry || s.once || s.regMissing);
    if (c.linux) {
      process.env.CLAUDIUS_GOLDEN_LINUX = "1";
      process.env.CLAUDIUS_GOLDEN_WIN_DIR = win;
      process.env.CLAUDIUS_GOLDEN_PROC_VERSION = join(root, "proc-version");
      for (const [k, v] of Object.entries(c.linux.env ?? {})) process.env[k] = v;
    }
    process.env.CLAUDIUS_GOLDEN_MANAGED_DIR = managed;
    process.env.CLAUDIUS_GOLDEN_MDM_DIR = mdm;
    process.env.CLAUDE_CONFIG_DIR = cfg;
    const realNow = Date.now;
    Date.now = () => globalThis.__claudiusGoldenNow ?? realNow.call(Date);
    const callLog = join(reg, "calls");
    const callCount = () => (existsSync(callLog) ? readFileSync(callLog, "utf8").split("\n").filter(Boolean).length : 0);
    let resolveSettings;
    const out = [];
    for (const step of c.steps) {
      if (step.registry) {
        for (const hive of HIVES) for (const k of ANSWER_FILES) rmSync(join(reg, `${hive}.${k}`), { force: true });
        stageRegistry(reg, step.registry);
      }
      for (const [hive, spec] of Object.entries(step.once ?? {})) {
        mkdirSync(join(reg, `${hive}.once`));
        stageRegistry(join(reg, `${hive}.once`), { [hive]: spec });
      }
      if (registryCase) process.env.CLAUDIUS_GOLDEN_REG = step.regMissing ? join(reg, "missing", "reg.exe") : fake;
      if (step.plists) {
        unlockPlists();
        for (const p of Object.values(plistPaths)) rmSync(p, { force: true });
        for (const [role, p] of Object.entries(step.plists)) {
          writeFileSync(plistPaths[role], p.base64 !== undefined ? Buffer.from(p.base64, "base64") : p.xml);
          if (p.mode !== undefined) chmodSync(plistPaths[role], p.mode);
        }
      }
      for (const [key, dir] of [["managedDir", managed], ["win", win]]) {
        if (step[key] === undefined) continue;
        rmSync(dir, { recursive: true, force: true });
        stageTree(dir, step[key]);
      }
      globalThis.__claudiusGoldenNow = step.at;
      resolveSettings ??= (await import(pathToFileURL(sdkFile).href)).resolveSettings;
      const before = callCount();
      const r = await resolveSettings({ cwd, settingSources: [] });
      const st = globalThis.__claudiusGoldenOsState;
      if (typeof st?.unansweredReadsInARow !== "number" || typeof st.sdkReread?.lastReadAt !== "number" || !("lastAnswered" in st)) {
        throw new Error("the re-read state changed shape; re-derive the sequence records");
      }
      while (st.sdkReread.inFlight !== undefined) await new Promise((res) => setTimeout(res, 5));
      const calls = callCount() - before;
      if (calls % 2 !== 0) throw new Error(`step at ${step.at}: an odd number of reg.exe calls (${calls})`);
      const src = r.sources.find((s) => s.source === "managed");
      out.push({
        managed: projectKeys(src?.settings),
        origin: src?.policyOrigin ?? null,
        machinePolicy: r.machinePolicy ?? null,
        ...(registryCase && { regReads: calls / 2 }),
        state: {
          unansweredReadsInARow: st.unansweredReadsInARow,
          answered: st.lastAnswered !== null,
          lastReadAt: st.sdkReread.lastReadAt,
          lossSeen: st.sdkReread.lossSeen,
        },
        inForce: { mdm: projectKeys(st.mdm?.settings), hkcu: projectKeys(st.hkcu?.settings), wslInherits: st.wslInherits },
      });
    }
    process.stdout.write(JSON.stringify(out));
  } finally {
    unlockPlists();
    rmSync(root, { recursive: true, force: true });
  }
}

if (process.argv[2] === "--worker") {
  await worker(process.argv[3], process.argv[4]);
  process.exit(0);
}
if (process.argv[2] === "--sequence-worker") {
  await sequenceWorker(process.argv[3], process.argv[4]);
  process.exit(0);
}

const here = dirname(self);
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
// `--sdk DIR` records another SDK copy; `--out FILE` writes the fixture
// elsewhere (both for checking the recorder itself).
const argv = process.argv.slice(2);
const flag = (name) => {
  const i = argv.indexOf(name);
  return i === -1 ? undefined : argv[i + 1];
};
const sdkPath = flag("--sdk") ?? join(repo, "node_modules/@anthropic-ai/claude-agent-sdk");
const sdkVersion = JSON.parse(readFileSync(join(sdkPath, "package.json"), "utf8")).version;
const bundle = readFileSync(join(sdkPath, "sdk.mjs"), "utf8");

// Patch sites are found in the bundle's syntax tree (TypeScript's parser, a
// direct devDependency), anchored on string literals and on the shape around
// them, never on a minified name: each name is read off the tree. Every site
// must match exactly once.
const ts = createRequire(join(repo, "package.json"))("typescript");
const sf = ts.createSourceFile("sdk.mjs", bundle, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
const nodes = [];
(function visit(n) {
  nodes.push(n);
  n.forEachChild(visit);
})(sf);
const src = (n) => bundle.slice(n.getStart(sf), n.end);
const isStr = (n, text) => !!n && (ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n)) && n.text === text;
const idName = (n) => (n && ts.isIdentifier(n) ? n.text : undefined);
const one = (list, what) => {
  if (list.length !== 1) throw new Error(`${what} matched ${list.length} times in sdk.mjs ${sdkVersion}; re-derive the anchors`);
  return list[0];
};
const up = (n, pred) => {
  for (let p = n.parent; p; p = p.parent) if (pred(p)) return p;
  return undefined;
};
const within = (outer) => nodes.filter((n) => n.pos >= outer.pos && n.end <= outer.end && n !== outer);
const isFn = (n) => ts.isFunctionDeclaration(n) || ts.isFunctionExpression(n) || ts.isArrowFunction(n);
const topFn = (name) => one(sf.statements.filter((s) => ts.isFunctionDeclaration(s) && s.name?.text === name), `function ${name}`);
const topVars = sf.statements.filter(ts.isVariableStatement).flatMap((s) => s.declarationList.declarations);
const topVarOf = (literal, what) => one(topVars.filter((d) => isStr(d.initializer, literal)), what);
const isEq = (n) => ts.isBinaryExpression(n) && n.operatorToken.kind === ts.SyntaxKind.EqualsEqualsEqualsToken;
const isProcess = (n, a, b) => ts.isPropertyAccessExpression(n) && n.name.text === b && (a === undefined ? idName(n.expression) === "process" : isProcess(n.expression, undefined, a));
const platformIs = (n, value) => isEq(n) && isProcess(n.left, undefined, "platform") && isStr(n.right, value);
const call0 = (n) => ts.isCallExpression(n) && n.arguments.length === 0 && ts.isIdentifier(n.expression);
/** One edit of the bundle: `[start, end)` becomes `text`. */
const splice = (node, text, what) => ({ start: node.getStart(sf), end: node.end, text, what });
const insertBefore = (node, text, what) => ({ start: node.getStart(sf), end: node.getStart(sf), text, what });
/** Apply edits (offsets into `text`, which starts at `base`); none may overlap. */
function applyEdits(text, edits, base = 0) {
  const sorted = [...edits].sort((a, b) => b.start - a.start || b.end - a.end);
  for (let i = 1; i < sorted.length; i++) {
    if (sorted[i].end > sorted[i - 1].start) throw new Error(`patch sites overlap: ${sorted[i].what} / ${sorted[i - 1].what}`);
  }
  let out = text;
  for (const e of sorted) out = out.slice(0, e.start - base) + e.text + out.slice(e.end - base);
  return out;
}
const edits = [];
const linuxPlatform = '(process.env.CLAUDIUS_GOLDEN_LINUX?"linux":process.platform)';
const procVersion = '(process.env.CLAUDIUS_GOLDEN_PROC_VERSION??"/proc/version")';

// The managed-dir function (macOS literal); its first statement asks the
// override hook, which this build compiles out.
const managedDirFn = up(one(nodes.filter((n) => isStr(n, "/Library/Application Support/ClaudeCode")), "the managed-dir literal"), ts.isFunctionDeclaration);
const hookCall = managedDirFn?.body?.statements[0]?.declarationList?.declarations?.[0]?.initializer;
if (!hookCall || !call0(hookCall)) throw new Error(`the managed-dir function no longer starts with its override hook in sdk.mjs ${sdkVersion}`);
const hookFn = topFn(hookCall.expression.text);
if (src(hookFn) !== `function ${hookCall.expression.text}(){return}`) throw new Error(`the managed-dir override hook is no longer compiled out in sdk.mjs ${sdkVersion}`);
edits.push(splice(hookFn.body, "{return process.env.CLAUDIUS_GOLDEN_MANAGED_DIR}", "the managed-dir hook"));

// The plist paths (per-user, then device).
const plistHeads = nodes.filter((n) => ts.isTemplateExpression(n) && n.head.text === "/Library/Managed Preferences/").map((n) => n.head);
if (plistHeads.length !== 2 || plistHeads.some((h) => src(h) !== "`/Library/Managed Preferences/${")) {
  throw new Error(`expected the two plist paths in sdk.mjs ${sdkVersion}`);
}
for (const h of plistHeads) edits.push(splice(h, "`${process.env.CLAUDIUS_GOLDEN_MDM_DIR}/${", "a plist path"));

// The MDM loader's WSL branch: `if (<WSL check>()) return <registry
// reader>(<reg.exe under /mnt/c>, ...)`. Its darwin branch calls the same
// reader on the fake reg.exe for registry cases.
const wslRegExe = idName(topVarOf("/mnt/c/Windows/System32/reg.exe", "the WSL reg.exe path").name);
const wslReturn = one(
  nodes.filter(
    (n) =>
      ts.isReturnStatement(n) &&
      ts.isIfStatement(n.parent) &&
      call0(n.parent.expression) &&
      n.expression &&
      ts.isCallExpression(n.expression) &&
      within(n.expression).some((c) => idName(c) === wslRegExe),
  ),
  "the MDM WSL branch",
);
if (!ts.isIfStatement(wslReturn.parent) || !call0(wslReturn.parent.expression)) throw new Error(`the MDM WSL branch is no longer if(check())return in sdk.mjs ${sdkVersion}`);
const wslCheck = wslReturn.parent.expression.expression.text;
const regQuery = wslReturn.expression.expression.text;
const wslRegExeNode = one(
  within(wslReturn.expression).filter((c) => idName(c) === wslRegExe),
  "the MDM WSL reg.exe argument",
);
edits.push(splice(wslRegExeNode, `(process.env.CLAUDIUS_GOLDEN_REG??${wslRegExe})`, "the MDM WSL branch"));
const loader = up(wslReturn, isFn);
const darwinIf = one(within(loader).filter((n) => ts.isIfStatement(n) && platformIs(n.expression, "darwin")), "the MDM darwin branch");
const darwinRegCall = applyEdits(
  src(wslReturn.expression),
  [splice(wslRegExeNode, "process.env.CLAUDIUS_GOLDEN_REG", "the MDM darwin branch reg.exe")],
  wslReturn.expression.getStart(sf),
);
edits.push(insertBefore(darwinIf, `if(process.env.CLAUDIUS_GOLDEN_REG&&!process.env.CLAUDIUS_GOLDEN_LINUX)return ${darwinRegCall};`, "the MDM darwin branch"));
edits.push(splice(darwinIf.expression.left, linuxPlatform, "the MDM darwin branch's platform"));
// The registry reader, named by its `reg query <key> /v <value>` argv.
const queryArgv = one(nodes.filter((n) => ts.isArrayLiteralExpression(n) && isStr(n.elements[0], "query") && isStr(n.elements[2], "/v")), "the reg query argv");
if (up(queryArgv, ts.isFunctionDeclaration)?.name?.text !== regQuery) throw new Error(`the MDM WSL branch no longer calls the registry reader in sdk.mjs ${sdkVersion}`);
// The win32 branch: reg.exe under the SYSTEMROOT it validates. The validator
// is recorded on its own (`systemRoot` below).
const win32If = one(
  within(loader).filter(
    (n) =>
      ts.isIfStatement(n) &&
      platformIs(n.expression, "win32") &&
      within(n).some((c) => isProcess(c, "env", "SYSTEMROOT")),
  ),
  "the MDM win32 branch",
);
const rootCall = one(
  within(win32If).filter(
    (n) =>
      ts.isCallExpression(n) &&
      n.arguments.length === 1 &&
      (isProcess(n.arguments[0], "env", "SYSTEMROOT") ||
        within(n.arguments[0]).some((c) => isProcess(c, "env", "SYSTEMROOT"))),
  ),
  "the SYSTEMROOT check",
);
const rootFn = topFn(idName(rootCall.expression));
// 0.3.358 names the fallback: `mM(e) ? e : Git`, `var Git = "C:\\Windows"`.
const rootVarOf = (n) => topVars.find((d) => ts.isIdentifier(d.name) && d.name.text === idName(n) && isStr(d.initializer, "C:\\Windows"));
const rootCond = one(
  within(rootFn).filter((n) => ts.isConditionalExpression(n) && (isStr(n.whenFalse, "C:\\Windows") || rootVarOf(n.whenFalse))),
  "the SYSTEMROOT fallback",
);
const rootFallbackSrc = rootVarOf(rootCond.whenFalse) ? `var ${src(rootVarOf(rootCond.whenFalse))};` : "";
if (!ts.isCallExpression(rootCond.condition)) throw new Error(`the SYSTEMROOT check changed shape in sdk.mjs ${sdkVersion}`);
const rootValidFn = topFn(idName(rootCond.condition.expression));

// The tier name (`policyOrigin` of the MDM tier) reads "hklm" for registry cases.
const tierName = one(nodes.filter((n) => ts.isConditionalExpression(n) && isStr(n.whenTrue, "plist") && isStr(n.whenFalse, "hklm")), "the managed tier name");
const platformGetter = isEq(tierName.condition) && call0(tierName.condition.left) && isStr(tierName.condition.right, "macos") ? tierName.condition.left.expression.text : undefined;
if (!platformGetter) throw new Error(`the managed tier name no longer asks the platform in sdk.mjs ${sdkVersion}`);
edits.push(splice(tierName, `process.env.CLAUDIUS_GOLDEN_REG?"hklm":${src(tierName)}`, "the managed tier name"));
// The Windows managed folder seen from WSL.
edits.push(splice(topVarOf("/mnt/c/Program Files/ClaudeCode", "the WSL Windows dir").initializer, 'process.env.CLAUDIUS_GOLDEN_WIN_DIR??"/mnt/c/Program Files/ClaudeCode"', "the WSL Windows dir"));

// The WSL check itself: Linux, then WSL_DISTRO_NAME unless the entrypoint is
// a cowork cloud one, then /proc/version. Its answer is recorded.
const wslFn = topFn(wslCheck);
if (wslFn.parameters.length !== 0) throw new Error(`the WSL check takes arguments in sdk.mjs ${sdkVersion}`);
one(within(wslFn).filter((n) => isProcess(n, "env", "WSL_DISTRO_NAME")), "the WSL check's WSL_DISTRO_NAME");
const wslBody = applyEdits(
  bundle.slice(wslFn.body.getStart(sf) + 1, wslFn.body.end - 1),
  [
    splice(one(within(wslFn).filter((n) => isProcess(n, undefined, "platform")), "the WSL check's platform"), linuxPlatform),
    splice(one(within(wslFn).filter((n) => isStr(n, "/proc/version")), "the WSL check's /proc/version"), procVersion),
  ],
  wslFn.body.getStart(sf) + 1,
);
edits.push(splice(wslFn, `function ${wslCheck}(){return globalThis.__claudiusGoldenWsl=(()=>{${wslBody}})()}`, "the WSL check"));
// Its cowork-cloud test (cached per process) and the entrypoint list.
const readsEnv = (fn, key) => within(fn).some((n) => isProcess(n, "env", key));
const coworkFn = one(
  within(wslFn)
    .filter(call0)
    .map((n) => sf.statements.find((s) => ts.isFunctionDeclaration(s) && s.name?.text === n.expression.text))
    .filter((f) => f && readsEnv(f, "CLAUDE_CODE_ENTRYPOINT") && within(f).some((n) => ts.isPropertyAccessExpression(n) && n.name.text === "isCoworkCloud")),
  "the cowork-cloud check",
);
const coworkList = one(
  within(coworkFn).filter((n) => ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && n.expression.name.text === "some"),
  "the cowork-cloud entrypoint list",
).expression.expression;
const coworkEntrypoints = JSON.parse(src(one(topVars.filter((d) => d.name.getText(sf) === idName(coworkList)), "the cowork-cloud entrypoints").initializer));

// The platform class's sources and the sync /proc/version read it falls back to.
const propOf = (o, key) => o.properties.find((p) => p.name && ts.isIdentifier(p.name) && p.name.text === key);
const platformSources = one(
  nodes.filter((n) => ts.isObjectLiteralExpression(n) && ["platform", "env", "readProcVersionSync", "readProcVersion"].every((k) => propOf(n, k))),
  "the platform sources",
);
if (!isProcess(propOf(platformSources, "platform").initializer, undefined, "platform")) throw new Error(`the platform sources changed shape in sdk.mjs ${sdkVersion}`);
edits.push(splice(propOf(platformSources, "platform").initializer, linuxPlatform, "the platform sources"));
edits.push(splice(one(within(propOf(platformSources, "readProcVersion")).filter((n) => isStr(n, "/proc/version")), "the async /proc/version read"), procVersion, "the async /proc/version read"));
const procSyncFn = topFn(idName(propOf(platformSources, "readProcVersionSync").initializer));
edits.push(splice(one(within(procSyncFn).filter((n) => isStr(n, "/proc/version")), "the /proc/version reader"), procVersion, "the /proc/version reader"));
// The file tier's WSL choice still asks the platform class, so the emulated
// platform reaches it without a patch of its own.
one(
  sf.statements.filter((s) => {
    const ret = ts.isFunctionDeclaration(s) && s.body?.statements.length === 1 ? s.body.statements[0].expression : undefined;
    return ret && ts.isBinaryExpression(ret) && ret.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken && isEq(ret.left) && call0(ret.left.left) && ret.left.left.expression.text === platformGetter && isStr(ret.left.right, "wsl");
  }),
  "the file tier's WSL check",
);

// The remote cache's eligibility gate, removed in the control copy.
const eligibilityGate = one(
  nodes.filter((n) => {
    const ret = ts.isIfStatement(n) && ts.isReturnStatement(n.thenStatement) ? n.thenStatement.expression : undefined;
    return ret && ts.isCallExpression(ret) && ts.isPropertyAccessExpression(ret.expression) && ret.expression.name.text === "heldSoFar" && within(n.expression).some((m) => ts.isPropertyAccessExpression(m) && m.name.text === "eligible");
  }),
  "the remote-cache eligibility gate",
);

// The OS-policy re-read (0.3.327), anchored on the log line of a re-read
// that wasn't taken: right after it destructures its state object
// (`sdkReread`, the counters and the reading in force), the state is
// exposed for the sequence worker to read after each call.
const rereadFn = up(one(nodes.filter((n) => isStr(n, "MDM re-read for resolveSettings was not taken: the reading in force stays")), "the re-read's not-taken log"), ts.isFunctionDeclaration);
const rereadState = one(
  within(rereadFn).filter(
    (n) =>
      ts.isVariableStatement(n) &&
      n.declarationList.declarations.some((d) => ts.isObjectBindingPattern(d.name) && d.name.elements.some((e) => (e.propertyName ?? e.name).getText(sf) === "sdkReread")),
  ),
  "the re-read state",
);
const rereadStateName =
  idName(rereadState.declarationList.declarations[0].name) ??
  idName(rereadState.declarationList.declarations[0].initializer);
if (!rereadStateName || bundle[rereadState.end - 1] !== ";") throw new Error(`the re-read state changed shape in sdk.mjs ${sdkVersion}`);
edits.push({ start: rereadState.end, end: rereadState.end, text: `globalThis.__claudiusGoldenOsState=${rereadStateName};`, what: "the re-read state" });

const work = mkdtempSync(join(tmpdir(), "claudius-managed-sdk-"));
const sdkFile = join(work, "sdk.mjs");
writeFileSync(sdkFile, applyEdits(bundle, edits));
// Control copy for the remote cases: the same patches, with the remote
// cache's eligibility gate removed. The recorder runs one control case on it
// and expects the seeded cache to become the managed source, which proves
// the "ignored" cases seed the right file and only the gate keeps it out.
const sdkEligibleFile = join(work, "sdk-eligible.mjs");
writeFileSync(sdkEligibleFile, applyEdits(bundle, [...edits, splice(eligibilityGate, "", "the eligibility gate")]));

// The SDK's SYSTEMROOT check on win32 (`process.platform` is all it reads
// besides its argument), over a table of values.
const systemRootOf = new Function("process", `${rootFallbackSrc}\n${src(rootValidFn)}\n${src(rootFn)}\nreturn ${rootFn.name.text};`)({ platform: "win32" });
const SYSTEM_ROOTS = [
  null, "", "C:\\Windows", "c:\\windows", "D:/Win", "z:\\", "C:", "C:Windows", "C:\\\\server", "C://server", "C:\\/x", "C:/\\x",
  "\\\\server\\share", "//server/share", "/usr/lib", "1:\\x", " C:\\x", "CC:\\x", "\u00e9:\\x", ":\\x", "C:\\Windows\\..\\x", "C:\\Program Files",
];
const systemRoot = SYSTEM_ROOTS.map((v) => [v, systemRootOf(v ?? undefined)]);

// Plist specs: {json} -> XML via plutil, {binary} -> binary1 (base64),
// {xml}/{raw} -> as written; `mode` chmods it, `dir` makes a directory.
function plistFile(spec) {
  const { json, binary, xml, raw, ...rest } = spec;
  if (xml !== undefined || raw !== undefined) return { xml: xml ?? raw, ...rest };
  if (json === undefined && binary === undefined) return rest;
  const src = join(work, "plist-src.json");
  writeFileSync(src, JSON.stringify(json ?? binary));
  const format = binary !== undefined ? "binary1" : "xml1";
  const out = execFileSync("/usr/bin/plutil", ["-convert", format, "-o", "-", "--", src]);
  return binary !== undefined ? { base64: out.toString("base64"), ...rest } : { xml: out.toString("utf8"), ...rest };
}

const J = (o) => JSON.stringify(o);
const M = "managed-settings.json";
const D = (n) => `managed-settings.d/${n}`;
const row = (n) => ({ input: n, output: n, cacheRead: n, cacheWrite: n });
/** `leaf` under `depth` levels of `{a: ...}`. */
const nest = (depth, leaf) => Array.from({ length: depth }).reduce((inner) => ({ a: inner }), leaf);
const cases = [
  ["no_files", {}],
  ["empty_object", { files: { [M]: "{}" } }],
  ["unrelated_keys_only", { files: { [M]: J({ model: "x", env: { A: "1" } }) } }],
  ["denied_basic", { files: { [M]: J({ deniedModels: ["opus", "claude-sonnet-5"] }) } }],
  ["denied_filters_non_strings_keeps_dupes", { files: { [M]: J({ deniedModels: ["a", "a", 3, null, {}, "b"] }) } }],
  ["denied_all_invalid_is_empty", { files: { [M]: J({ deniedModels: [1, 2] }) } }],
  ["denied_empty_array", { files: { [M]: J({ deniedModels: [] }) } }],
  ["denied_string_dropped", { files: { [M]: J({ deniedModels: "opus" }) } }],
  ["denied_null_dropped", { files: { [M]: J({ deniedModels: null }) } }],
  ["denied_object_dropped", { files: { [M]: J({ deniedModels: { 0: "a" } }) } }],
  ["denied_union_across_docs", { files: { [M]: J({ deniedModels: ["a", "a", "b"] }), [D("10.json")]: J({ deniedModels: ["b", "c", 7] }) } }],
  ["denied_later_invalid_keeps_earlier", { files: { [M]: J({ deniedModels: ["a"] }), [D("a.json")]: J({ deniedModels: "x" }), [D("b.json")]: J({ deniedModels: null }) } }],
  ["denied_only_in_drop_in", { files: { [D("x.json")]: J({ deniedModels: ["z", "z"] }) } }],
  ["denied_dedupe_is_exact_string", { files: { [M]: J({ deniedModels: ["Opus"] }), [D("a.json")]: J({ deniedModels: ["opus", " Opus"] }) } }],
  ["match_prefix", { files: { [M]: J({ availableModelsMatch: "prefix" }) } }],
  ["match_exact", { files: { [M]: J({ availableModelsMatch: "exact" }) } }],
  ["match_bogus_fails_closed", { files: { [M]: J({ availableModelsMatch: "bogus" }) } }],
  ["match_uppercase_fails_closed", { files: { [M]: J({ availableModelsMatch: "PREFIX" }) } }],
  ["match_number_fails_closed", { files: { [M]: J({ availableModelsMatch: 5 }) } }],
  ["match_false_fails_closed", { files: { [M]: J({ availableModelsMatch: false }) } }],
  ["match_array_fails_closed", { files: { [M]: J({ availableModelsMatch: ["prefix"] }) } }],
  ["match_null_dropped", { files: { [M]: J({ availableModelsMatch: null }) } }],
  ["match_later_doc_wins", { files: { [M]: J({ availableModelsMatch: "exact" }), [D("a.json")]: J({ availableModelsMatch: "prefix" }) } }],
  ["match_later_bogus_wins", { files: { [M]: J({ availableModelsMatch: "prefix" }), [D("a.json")]: J({ availableModelsMatch: "bogus" }) } }],
  ["match_later_null_keeps_earlier", { files: { [M]: J({ availableModelsMatch: "exact" }), [D("a.json")]: J({ availableModelsMatch: null }) } }],
  ["pricing_empty_object_kept", { files: { [M]: J({ modelPricing: {} }) } }],
  ["pricing_string_dropped", { files: { [M]: J({ modelPricing: "x" }) } }],
  ["pricing_null_dropped", { files: { [M]: J({ modelPricing: null }) } }],
  ["pricing_array_dropped", { files: { [M]: J({ modelPricing: [1] }) } }],
  ["pricing_multiplier_bounds", { files: { [M]: J({ modelPricing: { multiplier: 10 } }), [D("1.json")]: J({ modelPricing: { multiplier: 10.5 } }) } }],
  ["pricing_multiplier_zero_dropped", { files: { [M]: J({ modelPricing: { multiplier: 0 } }) } }],
  ["pricing_multiplier_negative_dropped", { files: { [M]: J({ modelPricing: { multiplier: -1 } }) } }],
  ["pricing_multiplier_string_dropped", { files: { [M]: J({ modelPricing: { multiplier: "0.8" } }) } }],
  ["pricing_multiplier_tiny_kept", { files: { [M]: J({ modelPricing: { multiplier: 1e-9 } }) } }],
  ["pricing_multiplier_later_invalid_keeps_earlier", { files: { [M]: J({ modelPricing: { multiplier: 0.5 } }), [D("a.json")]: J({ modelPricing: { multiplier: -3 } }) } }],
  ["pricing_overrides_rows", {
    files: {
      [M]: J({
        modelPricing: {
          extra: 1,
          overrides: {
            ok: { cacheWrite: 4, cacheRead: 3, output: 2, input: 1, note: "x" },
            zero: row(0),
            max: row(10000),
            over: row(10001),
            neg: { ...row(1), input: -1 },
            missing: { input: 1, output: 1, cacheRead: 1 },
            str: { ...row(1), output: "2" },
            notobj: 5,
          },
          multiplier: 2,
        },
      }),
    },
  }],
  ["pricing_overrides_array_dropped", { files: { [M]: J({ modelPricing: { multiplier: 1, overrides: [row(1)] } }) } }],
  ["pricing_overrides_null_dropped", { files: { [M]: J({ modelPricing: { overrides: null } }) } }],
  ["pricing_overrides_empty_object", { files: { [M]: J({ modelPricing: { overrides: {} } }) } }],
  ["pricing_deep_merge_across_docs", {
    files: {
      [M]: J({ modelPricing: { overrides: { a: row(1), b: row(2) } } }),
      [D("a.json")]: J({ modelPricing: { multiplier: 3, overrides: { b: row(5), c: row(6) } } }),
      [D("b.json")]: J({ modelPricing: { overrides: { a: { ...row(9), input: 20000 } } } }),
    },
  }],
  ["pricing_later_invalid_keeps_earlier", { files: { [M]: J({ modelPricing: { multiplier: 2 } }), [D("a.json")]: J({ modelPricing: "x" }) } }],
  ["all_three_keys", { files: { [M]: J({ modelPricing: { multiplier: 1.5 }, deniedModels: ["fable"], availableModelsMatch: "exact" }) } }],
  ["bad_sibling_keys_dont_drop_doc", { files: { [M]: J({ deniedModels: ["a"], permissions: 5, model: 3, hooks: "x", env: [1], apiKeyHelper: {} }) } }],
  ["drop_in_sort_order", {
    files: {
      // Code-unit order puts "Z" before "a" (locale order wouldn't). Names
      // differ by more than case so the case stays valid on case-insensitive
      // filesystems.
      [D("a.json")]: J({ availableModelsMatch: "prefix" }),
      [D("Z.json")]: J({ availableModelsMatch: "exact" }),
      [D("10.json")]: J({ deniedModels: ["ten"] }),
      [D("9.json")]: J({ deniedModels: ["nine"] }),
      [D("\u00e9.json")]: J({ deniedModels: ["accent"] }),
      [D("y.json")]: J({ deniedModels: ["y"] }),
    },
  }],
  ["drop_in_ignores_dotfiles_and_other_ext", {
    files: {
      [D(".hidden.json")]: J({ deniedModels: ["hidden"] }),
      [D("notes.txt")]: J({ deniedModels: ["txt"] }),
      [D("x.JSON")]: J({ deniedModels: ["upper"] }),
      [D("y.json")]: J({ deniedModels: ["y"] }),
    },
  }],
  ["drop_in_directory_named_json_skipped", { dirs: [D("dir.json")], files: { [D("a.json")]: J({ deniedModels: ["a"] }) } }],
  ["drop_in_symlink_followed", { files: { "target.txt": J({ deniedModels: ["linked"] }) }, symlinks: { [D("l.json")]: "../target.txt" } }],
  ["drop_in_dangling_symlink_skipped", { symlinks: { [D("l.json")]: "../missing.txt" }, files: { [D("m.json")]: J({ deniedModels: ["m"] }) } }],
  ["drop_in_dir_is_a_file", { files: { "managed-settings.d": J({ deniedModels: ["no"] }), [M]: J({ deniedModels: ["yes"] }) } }],
  ["main_file_is_a_directory", { dirs: [M], files: { [D("a.json")]: J({ deniedModels: ["a"] }) } }],
  ["bad_json_skipped", { files: { [M]: "{bad", [D("a.json")]: J({ deniedModels: ["a"] }) } }],
  ["comments_not_allowed", { files: { [M]: '{"deniedModels":["c"] // x\n}' } }],
  ["trailing_comma_not_allowed", { files: { [M]: '{"deniedModels":["c"],}' } }],
  ["non_object_roots_skipped", { files: { [M]: '["a"]', [D("a.json")]: '"x"', [D("b.json")]: "null", [D("c.json")]: "5", [D("d.json")]: J({ deniedModels: ["d"] }) } }],
  ["empty_and_blank_files", { files: { [M]: "", [D("a.json")]: " \n\t", [D("b.json")]: "\ufeff", [D("c.json")]: J({ deniedModels: ["c"] }) } }],
  ["bom_stripped", { files: { [M]: '\ufeff{"deniedModels":["bom"]}' } }],
  ["leading_whitespace_ok", { files: { [M]: '\n  {"deniedModels":["ws"]}  \n' } }],
  ["duplicate_keys_last_wins", { files: { [M]: '{"deniedModels":["first"],"deniedModels":["second"]}' } }],
  ["huge_number_is_infinity", { files: { [M]: '{"deniedModels":["x",1e400],"availableModelsMatch":-1e400,"modelPricing":{"multiplier":1e400,"overrides":{"r":{"input":1,"output":1,"cacheRead":1,"cacheWrite":1e999}}},"other":1e309}' } }],
  ["huge_number_elsewhere_keeps_doc", { files: { [M]: '{"deniedModels":["kept"],"cleanupPeriodDays":1e400}' } }],
  ["tiny_number_underflows_to_zero", { files: { [M]: '{"modelPricing":{"overrides":{"r":{"input":1e-400,"output":0,"cacheRead":0,"cacheWrite":0}}}}' } }],
  ["js_number_forms_and_integer_keys", { files: { [M]: '{"modelPricing":{"multiplier":2.0,"overrides":{"b":{"input":1e2,"output":1,"cacheRead":1,"cacheWrite":1},"10":{"input":1.0,"output":0.0,"cacheRead":-0,"cacheWrite":1.50},"2":{"input":1,"output":1,"cacheRead":1,"cacheWrite":1}}}}' } }],
  ["unicode_model_names", { files: { [M]: J({ deniedModels: ["cl\u00e5ude-\u00f8", "\u0000", "\ud83d\ude00"] }) } }],
  // 0.3.327 copies a document only 64 levels deep (deeper containers are cut:
  // left out when they hold nothing, else null). That keeps a value's
  // void-ness, so tier ranks don't move; these pin it.
  ["deep_nesting_cut_value_stays_authored", { plists: { device: { json: { modelPricing: {} } } }, files: { [M]: J({ other: nest(70, { a: 1 }) }) } }],
  ["deep_nesting_void_stays_void", { plists: { device: { json: { modelPricing: {} } } }, files: { [M]: J({ other: nest(70, {}) }) } }],
  ["deep_nesting_in_denied_models", { files: { [M]: J({ deniedModels: ["a", nest(70, ["b"]), "c"], modelPricing: { overrides: { r: { ...row(1), deep: nest(70, 1) } } } }) } }],
  // MDM plist tier (macOS). `user` is <root>/<user>/..., `device` <root>/....
  ["mdm_device_only", { plists: { device: { json: { deniedModels: ["d"], availableModelsMatch: "exact" } } } }],
  // A profile's `Settings` key, and texts only JSON.parse reads (GF166).
  ["mdm_settings_dict", { plists: { device: { json: { Settings: { deniedModels: ["in"], availableModelsMatch: "exact" } } } } }],
  ["mdm_settings_text", { plists: { device: { json: { Settings: J({ deniedModels: ["in"], modelPricing: { multiplier: 2 } }) } } } }],
  ["mdm_settings_own_key_wins", { plists: { device: { json: { Settings: { deniedModels: ["in"], modelPricing: { multiplier: 2 } }, deniedModels: ["own"] } } } }],
  ["mdm_settings_not_an_object", { plists: { device: { json: { Settings: "not json", deniedModels: ["own"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_settings_empty_file_used", { plists: { device: { json: { Settings: {} } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_settings_cleanup_keys", { plists: { device: { json: { Settings: { cleanupPeriodDays: 5, desktopSessionCleanupPeriodDays: 6, deniedModels: ["in"] }, cleanupPeriodDays: 9 } } } }],
  ["mdm_settings_only_cleanup", { plists: { device: { json: { Settings: { cleanupPeriodDays: 5 } } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["file_settings_key_stays", { files: { [M]: J({ Settings: { deniedModels: ["in"] }, model: "x" }) } }],
  ["file_lone_surrogate", { files: { [M]: '{"deniedModels":["d"],"model":"a\\ud800"}' } }],
  ["file_200_levels", { files: { [M]: J({ deniedModels: ["d"], other: nest(200, { a: 1 }) }) } }],
  ["file_number_past_f64", { files: { [M]: '{"deniedModels":["d"],"cleanupPeriodDays":1e400}' } }],
  ["mdm_binary_plist", { plists: { device: { binary: { deniedModels: ["bin"], modelPricing: { multiplier: 2.5 } } } } }],
  ["mdm_user_over_device", { plists: { user: { json: { deniedModels: ["u"] } }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_user_empty_dict_hides_device", { plists: { user: { json: {} }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_user_only_behavior_hides_device", { plists: { user: { json: { managedSourcesBehavior: "merge" } }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_user_invalid_value_hides_device_file_used", { plists: { user: { json: { deniedModels: "x" } }, device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_user_garbage_hides_device_file_used", { plists: { user: { raw: "not a plist" }, device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_user_date_unreadable_device_used", { plists: { user: { xml: '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0"><dict><key>deniedModels</key><array><string>u</string></array><key>when</key><date>2026-01-01T00:00:00Z</date></dict></plist>\n' }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_user_no_permission_device_used", { plists: { user: { json: { deniedModels: ["u"] }, mode: 0o000 }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_user_path_is_directory_device_used", { plists: { user: { dir: true }, device: { json: { deniedModels: ["d"] } } } }],
  ["mdm_device_data_value_file_used", { plists: { device: { xml: '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>deniedModels</key><array><string>d</string></array><key>blob</key><data>AAEC</data></dict></plist>\n' } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_numbers_and_nesting", { plists: { device: { json: { modelPricing: { multiplier: 10, overrides: { "claude-x": row(3), "10": row(1.25), bad: { ...row(1), input: 20000 } } }, availableModelsMatch: "PREFIX" } } } }],
  ["mdm_over_file_first_wins", { plists: { device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"], availableModelsMatch: "exact", modelPricing: { multiplier: 2 } }) } }],
  ["mdm_substitute_loses_but_binds_exact", { plists: { device: { json: { availableModelsMatch: "bogus" } } }, files: { [M]: J({ deniedModels: ["f"], availableModelsMatch: "prefix" }) } }],
  ["mdm_substitute_binds_when_file_lacks_key", { plists: { device: { json: { availableModelsMatch: "bogus" } } }, files: { [M]: J({ deniedModels: ["f"], modelPricing: { multiplier: 2 } }) } }],
  ["mdm_void_loses_binds_nothing", { plists: { device: { json: { modelPricing: { multiplier: -1 } } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_authored_beats_file_substitute", { plists: { device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ availableModelsMatch: "bogus" }) } }],
  ["mdm_substitute_ties_file_substitute", { plists: { device: { json: { availableModelsMatch: "bogus" } } }, files: { [M]: J({ availableModelsMatch: "x2" }) } }],
  ["mdm_void_ties_file_void", { plists: { device: { json: { modelPricing: {} } } }, files: { [M]: J({ modelPricing: { overrides: {} } }) } }],
  ["mdm_void_loses_to_file_substitute_only", { plists: { device: { json: { modelPricing: {} } } }, files: { [M]: J({ availableModelsMatch: "x2" }) } }],
  ["mdm_substitute_plus_void_is_substitute_only", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {} } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_substitute_plus_filtered_array_is_authored", { plists: { device: { json: { availableModelsMatch: "bogus", deniedModels: [1] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_substitute_plus_other_key_is_authored", { plists: { device: { json: { availableModelsMatch: "bogus", model: "x" } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_other_key_only_wins_with_no_consumer_keys", { plists: { device: { json: { model: "x" } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["file_other_key_beats_void_mdm", { plists: { device: { json: { modelPricing: {} } } }, files: { [M]: J({ model: "x" }) } }],
  ["file_substitute_docs_tie_mdm_substitute", { plists: { device: { json: { availableModelsMatch: "bogus" } } }, files: { [M]: J({ availableModelsMatch: "x" }), [D("a.json")]: J({ modelPricing: {} }) } }],
  ["file_authored_doc_beats_mdm_substitute", { plists: { device: { json: { availableModelsMatch: "bogus" } } }, files: { [M]: J({ availableModelsMatch: "x" }), [D("a.json")]: J({ deniedModels: ["late"] }) } }],
  ["mdm_merge", {
    plists: { device: { json: { managedSourcesBehavior: "merge", deniedModels: ["d", "x"], modelPricing: { overrides: { a: row(1) } } } } },
    files: { [M]: J({ deniedModels: ["x", "f"], availableModelsMatch: "exact", modelPricing: { multiplier: 2, overrides: { a: row(9), b: row(8) } } }) },
  }],
  ["mdm_merge_exact_from_either_side", { plists: { device: { json: { managedSourcesBehavior: "merge", availableModelsMatch: "prefix" } } }, files: { [M]: J({ availableModelsMatch: "exact" }) } }],
  ["mdm_merge_drops_prefix_only_lower_tiers_set", { plists: { device: { json: { managedSourcesBehavior: "merge", deniedModels: ["d"] } } }, files: { [M]: J({ availableModelsMatch: "prefix", deniedModels: ["f"] }) } }],
  ["mdm_merge_with_drop_ins", { plists: { device: { json: { managedSourcesBehavior: "merge", deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["a"] }), [D("x.json")]: J({ deniedModels: ["b", "d"] }) } }],
  ["mdm_merge_without_file_tier", { plists: { device: { json: { managedSourcesBehavior: "merge", deniedModels: ["d"] } } } }],
  ["file_merge_ignored_when_mdm_primary", { plists: { device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ managedSourcesBehavior: "merge", deniedModels: ["f"] }) } }],
  ["mdm_first_wins_explicit", { plists: { device: { json: { managedSourcesBehavior: "first-wins", deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["mdm_invalid_behavior_is_first_wins", { plists: { device: { json: { managedSourcesBehavior: "bogus", deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["losing_mdm_declares_merge", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {}, managedSourcesBehavior: "merge" } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["losing_mdm_invalid_behavior_file_merge", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {}, managedSourcesBehavior: 5 } } }, files: { [M]: J({ managedSourcesBehavior: "merge", deniedModels: ["f"] }) } }],
  ["losing_mdm_invalid_string_behavior_file_merge", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {}, managedSourcesBehavior: "Merge" } } }, files: { [M]: J({ managedSourcesBehavior: "merge", deniedModels: ["f"] }) } }],
  ["losing_mdm_first_wins_overrides_file_merge", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {}, managedSourcesBehavior: "first-wins" } } }, files: { [M]: J({ managedSourcesBehavior: "merge", deniedModels: ["f"] }) } }],
  ["file_merge_with_losing_mdm", { plists: { device: { json: { availableModelsMatch: "bogus", modelPricing: {} } } }, files: { [M]: J({ managedSourcesBehavior: "merge", deniedModels: ["f"], modelPricing: { multiplier: 3 } }) } }],
  // The SDK's managed-file reader (`i0e`): encoding sniffing, lossy UTF-8,
  // the 2 MiB cap.
  ["file_utf16le_bom_decoded", { files: { [M]: { base64: Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(J({ deniedModels: ["wide", "\u00fc"] }), "utf16le")]).toString("base64") } } }],
  ["file_utf16le_odd_trailing_byte_dropped", { files: { [M]: { base64: Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(J({ deniedModels: ["odd"] }), "utf16le"), Buffer.from([0x41])]).toString("base64") } } }],
  ["file_utf16be_bom_not_decoded", { files: { [M]: { base64: Buffer.concat([Buffer.from([0xfe, 0xff]), Buffer.from(J({ deniedModels: ["be"] }), "utf16le").swap16()]).toString("base64") }, [D("a.json")]: J({ deniedModels: ["fallback"] }) } }],
  ["file_invalid_utf8_read_lossily", { files: { [M]: { base64: Buffer.concat([Buffer.from('{"deniedModels":["a'), Buffer.from([0xff, 0xc3]), Buffer.from('","b"]}')]).toString("base64") } } }],
  ["file_exactly_2mib_read", { files: { [M]: { text: J({ deniedModels: ["max"] }), padTo: 2 * 1024 * 1024 } } }],
  ["file_over_2mib_skipped", { files: { [M]: { text: J({ deniedModels: ["big"] }), padTo: 2 * 1024 * 1024 + 1 }, [D("a.json")]: J({ deniedModels: ["small"] }) } }],
  // Windows registry (the SDK's win32 branch, emulated; see the header).
  ...registryCases(),
  // WSL: Windows policy read through /mnt/c (emulated; see the header).
  ...wslCases(),
  // The WSL check itself, cowork cloud entrypoints included.
  ...wslDetectionCases(),
  // Remote (server-managed) tier: the SDK reads <config>/remote-settings.json
  // only when `zo().eligible === true`, and nothing in the SDK library ever
  // sets it (only the CLI does). So a seeded, well-formed cache is ignored
  // by the resolveSettings call Claudius makes. Pinned here so an SDK bump
  // that changes this shows up as a fixture diff.
  ["remote_cache_ignored_alone", { remote: J({ deniedModels: ["r"], availableModelsMatch: "exact", modelPricing: { multiplier: 2 } }) }],
  ["remote_cache_ignored_over_file", { remote: J({ deniedModels: ["r"] }), files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["remote_cache_substitute_does_not_bind", { remote: J({ availableModelsMatch: "bogus" }), files: { [M]: J({ deniedModels: ["f"] }) } }],
  ["remote_cache_ignored_over_mdm", { remote: J({ deniedModels: ["r"] }), plists: { device: { json: { deniedModels: ["d"] } } } }],
  ["remote_cache_merge_ignored", { remote: J({ managedSourcesBehavior: "merge", deniedModels: ["r"] }), plists: { device: { json: { deniedModels: ["d"] } } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
];
/** Captured `reg query` outputs: a `Settings` value, or a missing key. */
function regHelpers() {
  const value = (data, type = "REG_SZ", name = "Settings") => ({
    out: `\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\ClaudeCode\r\n    ${name}    ${type}    ${data}\r\n\r\n`,
  });
  const v = (o) => value(J(o));
  // reg.exe reports a missing key or value on stderr, exit 1: the SDK counts
  // that as answered.
  const missing = { err: "ERROR: The system was unable to find the specified registry key or value.\r\n", code: 1 };
  // The same answer from a German reg.exe: the SDK doesn't know its text.
  const fehlt = { err: "FEHLER: Der angegebene Registrierungsschl\u00fcssel bzw. Wert wurde nicht gefunden.\r\n", code: 1 };
  return { value, v, missing, fehlt, big: 2 * 1024 * 1024 };
}

function registryCases() {
  const { value, v, missing, fehlt, big } = regHelpers();
  return [
    ["reg_hklm_only", { registry: { hklm: v({ deniedModels: ["h"], availableModelsMatch: "exact" }) } }],
    ["reg_hkcu_only", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"], modelPricing: { multiplier: 3 } }) } }],
    ["reg_lone_surrogate", { registry: { hklm: value('{"deniedModels":["h"],"model":"\\ud800"}'), hkcu: missing } }],
    ["reg_hklm_over_hkcu", { registry: { hklm: v({ deniedModels: ["h"] }), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_beats_file", { registry: { hklm: v({ deniedModels: ["h"] }) }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_substitute_loses_to_file_but_binds", { registry: { hklm: v({ availableModelsMatch: "bogus" }) }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_merge_with_file", { registry: { hklm: v({ managedSourcesBehavior: "merge", deniedModels: ["h"] }) }, files: { [M]: J({ deniedModels: ["f"], modelPricing: { multiplier: 2 } }) } }],
    ["reg_file_beats_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_empty_object_hkcu_used", { registry: { hklm: v({}), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_behavior_only_hkcu_used", { registry: { hklm: v({ managedSourcesBehavior: "merge" }), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_invalid_value_shuts_hkcu", { registry: { hklm: v({ deniedModels: "x" }), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_bad_json_shuts_hkcu", { registry: { hklm: value("{bad"), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_bad_json_file_still_used", { registry: { hklm: value("{bad") }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_non_object_shuts_hkcu", { registry: { hklm: value("[1]"), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_overflow_shuts_hkcu", { registry: { hklm: { ...v({ deniedModels: ["h"] }), pad: big }, hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_overflow_file_still_used", { registry: { hklm: { ...v({ deniedModels: ["h"] }), pad: big } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_just_under_buffer_read", { registry: { hklm: { ...v({ deniedModels: ["h"] }), pad: big - v({ deniedModels: ["h"] }).out.length } } }],
    ["reg_hklm_missing_hkcu_used", { registry: { hklm: missing, hkcu: v({ availableModelsMatch: "exact" }) } }],
    ["reg_hklm_dword_shuts_hkcu", { registry: { hklm: value("0x1", "REG_DWORD"), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_multi_sz_shuts_hkcu", { registry: { hklm: value(J({ deniedModels: ["m"] }), "REG_MULTI_SZ"), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_expand_sz_case_insensitive", { registry: { hklm: value(J({ deniedModels: ["e"] }), "reg_expand_sz", "settings") } }],
    ["reg_value_runs_to_end_of_output", { registry: { hklm: { out: `\r\nHKEY\r\n    Settings    REG_SZ    ${J({ deniedModels: ["h"] })}\r\nEnd of search\r\n` }, hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_value_after_other_values", { registry: { hklm: { out: `\r\nHKEY\r\n    Other    REG_SZ    x\r\n\tSettings\tREG_SZ\t${J({ deniedModels: ["t"] })}  \r\n` } } }],
    ["reg_long_s_not_case_folded", { registry: { hklm: value(J({ deniedModels: ["s"] }), "REG_SZ", "\u017fettings"), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hkcu_overflow_ignored", { registry: { hklm: missing, hkcu: { ...v({ deniedModels: ["u"] }), pad: big } } }],
    ["reg_hkcu_bad_json_ignored", { registry: { hklm: missing, hkcu: value("{bad") }, files: {} }],
    ["reg_hkcu_drops_composition_keys", { registry: { hklm: missing, hkcu: v({ managedSourcesBehavior: "merge", wslInheritsWindowsSettings: true, deniedModels: ["u"] }) } }],
    ["reg_hkcu_substitute", { registry: { hklm: missing, hkcu: v({ availableModelsMatch: "bogus" }) } }],
    ["reg_hkcu_admin_only_keys_dropped", { registry: { hklm: missing, hkcu: v({ managedMcpServers: { a: { command: "x" } }, isolation: {}, prependPlugins: ["p"], enabledPlugins: { "a@m": true, "b@builtin": false } }) } }],
    ["reg_hkcu_disabling_plugin_kept", { registry: { hklm: missing, hkcu: v({ enabledPlugins: { "c@m": false }, deniedModels: ["u"] }) } }],
    // 0.3.312 adds `attributionProjectPolicy` to the admin-only keys, so an
    // HKCU value holding only that is no managed source at all.
    ["reg_hkcu_attribution_project_policy_dropped", { registry: { hklm: missing, hkcu: v({ attributionProjectPolicy: { default: "claude_proj_x" } }) } }],
    // `lockedEffortLevel` (0.3.358): an admin source's only.
    ["reg_hkcu_locked_effort_level_dropped", { registry: { hklm: missing, hkcu: v({ lockedEffortLevel: "high" }) } }],
    ["reg_hklm_locked_effort_level_kept", { registry: { hklm: v({ lockedEffortLevel: "high" }), hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hkcu_admin_only_keys_only_dropped", { registry: { hklm: missing, hkcu: v({ managedMcpServers: {}, isolation: {}, appendPlugins: ["p"] }) } }],
    ["reg_hklm_attribution_project_policy_kept", { registry: { hklm: v({ attributionProjectPolicy: { default: "claude_proj_x" } }), hkcu: v({ deniedModels: ["u"] }) } }],
    // VWe: a file tier that binds shuts HKCU out at load time.
    ["reg_file_bad_json_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: "{bad" } }],
    ["reg_file_blank_keeps_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: " \n" } }],
    ["reg_file_invalid_value_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: J({ deniedModels: "x" }) } }],
    ["reg_file_behavior_only_keeps_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: J({ managedSourcesBehavior: "merge" }) } }],
    ["reg_file_drop_in_bad_json_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [D("z.json")]: "nope" } }],
    ["reg_file_dot_drop_in_ignored", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [D(".z.json")]: "nope", [D("z.txt")]: "nope" } }],
    ["reg_file_main_is_directory_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, dirs: [M] }],
    ["reg_file_dangling_drop_in_keeps_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, symlinks: { [D("l.json")]: "../missing.json" } }],
    // VWe reads with `tt` (ENOENT only): ENOTDIR on a file binds, but the
    // drop-in dir itself uses `_w`, so ENOTDIR there reads as missing.
    ["reg_file_enotdir_main_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { f: "x" }, symlinks: { [M]: "f/x" } }],
    ["reg_file_enotdir_drop_in_dir_keeps_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { f: "x" }, symlinks: { "managed-settings.d": "f/x" } }],
    ["reg_file_enotdir_drop_in_entry_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { f: "x" }, symlinks: { [D("l.json")]: "../f/x" } }],
    // A drop-in folder that can't be listed (ELOOP, not ENOENT/ENOTDIR) binds.
    ["reg_file_drop_in_dir_loop_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: J({ managedSourcesBehavior: "merge" }) }, symlinks: { "managed-settings.d": "managed-settings.d" } }],
    ["reg_file_too_big_shuts_hkcu", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: { text: J({ deniedModels: ["big"] }), padTo: big + 1 } } }],
    ["reg_file_utf16_counts", { registry: { hklm: missing, hkcu: v({ deniedModels: ["u"] }) }, files: { [M]: { base64: Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(J({ deniedModels: ["w"] }), "utf16le")]).toString("base64") } } }],
    // `machinePolicy.didNotLoad` (0.3.323): "registry" when HKLM's query may
    // have missed a value (`qy`: a timeout, a signal, an exit code other than
    // 1), or when the registry source didn't load (see the overflow and bad
    // JSON cases above). Exit 1 (no such key) and a reg.exe that can't be
    // started don't count. HKCU's query never does.
    ["reg_hklm_exit_2_unanswered", { registry: { hklm: { err: "ERROR: Access is denied.\r\n", code: 2 }, hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hklm_exit_1_without_message", { registry: { hklm: { code: 1 }, hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_exit_1_in_another_language", { registry: { hklm: fehlt, hkcu: fehlt } }],
    ["reg_hklm_killed_unanswered", { registry: { hklm: { signal: "KILL" } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_timeout_unanswered", { registry: { hklm: { sleep: 6 }, hkcu: v({ deniedModels: ["u"] }) } }],
    ["reg_hkcu_exit_2_ignored", { registry: { hklm: missing, hkcu: { code: 2 } }, files: { [M]: J({ deniedModels: ["f"] }) } }],
    ["reg_hklm_unanswered_and_file_bad_json", { registry: { hklm: { code: 5 } }, files: { [M]: "{bad" } }],
    ["reg_tool_missing", { registry: {}, regMissing: true, files: { [M]: J({ deniedModels: ["f"] }) } }],
  ];
}

// Under WSL the SDK reads the Windows policy only once an admin source arms
// `wslInheritsWindowsSettings`. `local` is /etc/claude-code (the managed
// dir); `win` is the Windows managed folder under /mnt/c. These run on
// emulated Linux with WSL_DISTRO_NAME set, so the SDK's own check says WSL.
function wslCases() {
  const { value, v, big } = regHelpers();
  const W = (spec) => ({ linux: { env: { WSL_DISTRO_NAME: "Ubuntu" } }, registry: {}, ...spec });
  const arm = { wslInheritsWindowsSettings: true };
  const local = { [M]: J({ deniedModels: ["l"] }) };
  const winDenied = (o = {}) => ({ files: { [M]: J({ deniedModels: ["w"], ...o }) } });
  const utf16 = (o) => ({ base64: Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(J(o), "utf16le")]).toString("base64") });
  return [
    ["wsl_nothing", W({})],
    ["wsl_local_file_alone", W({ files: local })],
    // Unarmed: Windows sources don't count.
    ["wsl_unarmed_hklm_ignored", W({ registry: { hklm: v({ deniedModels: ["h"] }) } })],
    ["wsl_unarmed_hklm_keeps_local_file", W({ registry: { hklm: v({ deniedModels: ["h"] }) }, files: local })],
    ["wsl_unarmed_windows_file_ignored", W({ win: winDenied(), files: local })],
    ["wsl_unarmed_hkcu_ignored", W({ registry: { hkcu: v({ ...arm, deniedModels: ["u"] }) } })],
    // HKLM's flag (`BT`: true / "true" arm; false / "false" / null don't; others can't be read).
    ["wsl_hklm_armed", W({ registry: { hklm: v({ ...arm, deniedModels: ["h"] }) }, files: local })],
    ["wsl_hklm_armed_by_string_true", W({ registry: { hklm: v({ wslInheritsWindowsSettings: "true", deniedModels: ["h"] }) } })],
    ["wsl_hklm_flag_false", W({ registry: { hklm: v({ wslInheritsWindowsSettings: false, deniedModels: ["h"] }) }, files: local })],
    ["wsl_hklm_flag_string_false", W({ registry: { hklm: v({ wslInheritsWindowsSettings: "false", deniedModels: ["h"] }) }, files: local })],
    ["wsl_hklm_flag_null", W({ registry: { hklm: v({ wslInheritsWindowsSettings: null, deniedModels: ["h"] }) }, files: local })],
    ["wsl_hklm_flag_uppercase_unreadable_with_content", W({ registry: { hklm: v({ wslInheritsWindowsSettings: "TRUE", deniedModels: ["h"] }) }, files: local })],
    ["wsl_hklm_flag_unreadable_only_binds_empty", W({ registry: { hklm: v({ wslInheritsWindowsSettings: 1 }) }, files: local })],
    ["wsl_hklm_flag_only_reads_local_file", W({ registry: { hklm: v(arm) }, files: local })],
    ["wsl_hklm_flag_only_windows_file_wins", W({ registry: { hklm: v(arm) }, win: winDenied(), files: local })],
    ["wsl_hklm_armed_ties_windows_file", W({ registry: { hklm: v({ ...arm, deniedModels: ["h"] }) }, win: winDenied() })],
    ["wsl_hklm_armed_merges_windows_file", W({ registry: { hklm: v({ ...arm, managedSourcesBehavior: "merge", deniedModels: ["h"] }) }, win: winDenied() })],
    ["wsl_hklm_armed_substitute_binds_beside_windows_file", W({ registry: { hklm: v({ ...arm, availableModelsMatch: "bogus" }) }, win: winDenied() })],
    ["wsl_hklm_unreadable_windows_armed", W({ registry: { hklm: v({ wslInheritsWindowsSettings: 5 }) }, win: winDenied(arm) })],
    ["wsl_hklm_false_windows_armed", W({ registry: { hklm: v({ wslInheritsWindowsSettings: false }) }, win: winDenied(arm) })],
    // The Windows folder's flag (`qWe`).
    ["wsl_windows_file_arms", W({ win: winDenied(arm), files: local })],
    ["wsl_windows_file_flag_only_reads_local", W({ win: { files: { [M]: J(arm) } }, files: local })],
    ["wsl_windows_drop_in_arms", W({ win: { files: { [D("a.json")]: J(arm), [D("b.json")]: J({ deniedModels: ["b"] }) } } })],
    ["wsl_windows_unreadable_then_armed_drop_in", W({ win: { files: { [M]: J({ wslInheritsWindowsSettings: "x" }), [D("z.json")]: J({ ...arm, deniedModels: ["z"] }) } } })],
    ["wsl_windows_unreadable_flag_with_content", W({ win: winDenied({ wslInheritsWindowsSettings: "maybe" }), files: local })],
    ["wsl_windows_unreadable_flag_only", W({ win: { files: { [M]: J({ wslInheritsWindowsSettings: 2 }) } }, files: local })],
    ["wsl_windows_dot_and_txt_drop_ins_skipped", W({ win: { files: { [D(".a.json")]: J(arm), [D("a.txt")]: J(arm) } }, files: local })],
    ["wsl_windows_utf16_flag_arms", W({ win: { files: { [M]: utf16({ ...arm, deniedModels: ["w16"] }) } } })],
    // A Windows source that fails to load binds, even unarmed: /etc/claude-code is shut out.
    ["wsl_windows_bad_json_shuts_local", W({ win: { files: { [M]: "{bad" } }, files: local })],
    ["wsl_windows_blank_file_keeps_local", W({ win: { files: { [M]: " \n" } }, files: local })],
    ["wsl_windows_dangling_drop_in_keeps_local", W({ win: { symlinks: { [D("l.json")]: "../missing.json" } }, files: local })],
    ["wsl_windows_enotdir_main_keeps_local", W({ win: { files: { f: "x" }, symlinks: { [M]: "f/x" } }, files: local })],
    ["wsl_windows_drop_in_symlink_to_dir_shuts_local", W({ win: { dirs: ["sub"], symlinks: { [D("x.json")]: "../sub" } }, files: local })],
    ["wsl_windows_main_is_directory_shuts_local", W({ win: { dirs: [M] }, files: local })],
    ["wsl_hklm_overflow_shuts_local", W({ registry: { hklm: { ...v({ deniedModels: ["h"] }), pad: big } }, files: local })],
    ["wsl_hklm_bad_json_shuts_local", W({ registry: { hklm: value("{bad") }, files: local })],
    ["wsl_hklm_overflow_windows_armed", W({ registry: { hklm: { ...v({ deniedModels: ["h"] }), pad: big } }, win: winDenied(arm), files: local })],
    ["wsl_hklm_armed_windows_bad_json", W({ registry: { hklm: v(arm) }, win: { files: { [M]: "{bad" } }, files: local })],
    // HKCU must arm the flag itself, and is shut out by a binding file tier (`VWe`).
    ["wsl_hkcu_needs_its_own_flag", W({ registry: { hklm: v(arm), hkcu: v({ deniedModels: ["u"] }) } })],
    ["wsl_hkcu_armed_used", W({ registry: { hklm: v(arm), hkcu: v({ ...arm, deniedModels: ["u"] }) } })],
    ["wsl_hkcu_string_true_used", W({ registry: { hklm: v(arm), hkcu: v({ wslInheritsWindowsSettings: "true", deniedModels: ["u"] }) } })],
    ["wsl_hkcu_with_windows_flag_file", W({ win: { files: { [M]: J(arm) } }, registry: { hkcu: v({ ...arm, deniedModels: ["u"] }) } })],
    ["wsl_hkcu_shut_out_by_windows_file", W({ win: winDenied(arm), registry: { hkcu: v({ ...arm, deniedModels: ["u"] }) } })],
    ["wsl_hkcu_shut_out_by_local_file", W({ registry: { hklm: v(arm), hkcu: v({ ...arm, deniedModels: ["u"] }) }, files: local })],
    ["wsl_hkcu_shut_out_by_windows_bad_drop_in", W({ registry: { hklm: v(arm), hkcu: v({ ...arm, deniedModels: ["u"] }) }, win: { files: { [D("z.json")]: "nope" } } })],
    ["wsl_hklm_unreadable_windows_flag_arms_hkcu", W({ registry: { hklm: v({ wslInheritsWindowsSettings: 5 }), hkcu: v({ ...arm, deniedModels: ["u"] }) }, win: { files: { [M]: J(arm) } } })],
    ["wsl_windows_main_armed_beats_unreadable_drop_in", W({ registry: { hkcu: v({ ...arm, deniedModels: ["u"] }) }, win: { files: { [M]: J(arm), [D("a.json")]: J({ wslInheritsWindowsSettings: "x" }) } } })],
    ["wsl_windows_drop_in_unreadable_flag_only", W({ win: { files: { [D("a.json")]: J({ wslInheritsWindowsSettings: 2 }) } }, files: local })],
    ["wsl_windows_dot_drop_in_doesnt_arm_hkcu", W({ registry: { hkcu: v({ ...arm, deniedModels: ["u"] }) }, win: { files: { [D(".a.json")]: J(arm), [D("a.txt")]: J(arm) } } })],
    ["wsl_windows_drop_in_dir_loop_shuts_local", W({ win: { symlinks: { "managed-settings.d": "managed-settings.d" } }, files: local })],
    ["wsl_hkcu_drops_composition_keys", W({ registry: { hklm: v(arm), hkcu: v({ ...arm, managedSourcesBehavior: "merge", deniedModels: ["u"] }) } })],
    ["wsl_hkcu_attribution_project_policy_dropped", W({ registry: { hklm: v(arm), hkcu: v({ ...arm, attributionProjectPolicy: { default: "claude_proj_x" } }) } })],
    // `machinePolicy.didNotLoad` under WSL: an unanswered HKLM query, armed or not.
    ["wsl_hklm_exit_2_unarmed", W({ registry: { hklm: { code: 2 } }, files: local })],
    ["wsl_hklm_exit_2_windows_armed", W({ registry: { hklm: { code: 2 } }, win: winDenied(arm), files: local })],
  ];
}

// The SDK's WSL check on emulated Linux: a non-empty WSL_DISTRO_NAME,
// unless CLAUDE_CODE_ENTRYPOINT is a cowork cloud one, else a /proc/version
// that mentions Microsoft or WSL in any case. WSL_INTEROP alone doesn't
// count here (the platform class behind the file tier's choice takes it,
// which changes nothing when no registry was read). HKLM arms the flag and
// denies "h", so a passing check shows as `hklm`. The cowork cases stage no
// /etc/claude-code files: the SDK would hold those (see the header).
function wslDetectionCases() {
  const { v } = regHelpers();
  const arm = { wslInheritsWindowsSettings: true };
  const L = (env, procVersion, extra = {}) => ({
    linux: { env, ...(procVersion !== undefined && { procVersion }) },
    registry: { hklm: v({ ...arm, deniedModels: ["h"] }) },
    ...extra,
  });
  const local = { files: { [M]: J({ deniedModels: ["l"] }) } };
  const wsl2 = "Linux version 5.15.153.1-microsoft-standard-WSL2 (root@x) (gcc) #1 SMP\n";
  const wsl1 = "Linux version 4.4.0-19041-Microsoft (Microsoft@Microsoft.com) (gcc version 5.4.0) #1-Microsoft\n";
  const plain = "Linux version 6.1.0-18-amd64 (debian-kernel@lists.debian.org) (gcc-12) #1 SMP\n";
  const cowork = "remote_cowork";
  return [
    ["linux_distro_name_is_wsl", L({ WSL_DISTRO_NAME: "Ubuntu" })],
    ["linux_distro_name_with_plain_proc_is_wsl", L({ WSL_DISTRO_NAME: "Ubuntu" }, plain)],
    ["linux_proc_wsl2_is_wsl", L({}, wsl2)],
    ["linux_proc_wsl1_is_wsl", L({}, wsl1)],
    ["linux_proc_uppercase_wsl_is_wsl", L({}, "Linux version 6.6.0-WSL (gcc)")],
    ["linux_plain_proc_not_wsl", L({}, plain, local)],
    ["linux_empty_distro_name_not_wsl", L({ WSL_DISTRO_NAME: "" }, plain, local)],
    ["linux_no_proc_version_not_wsl", L({}, undefined, local)],
    ["linux_proc_version_directory_not_wsl", L({}, { dir: true }, local)],
    ["linux_wsl_interop_alone_not_wsl", L({ WSL_INTEROP: "/run/WSL/1_interop" }, plain, local)],
    ["linux_other_entrypoint_distro_name_counts", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: "sdk-ts" })],
    ["linux_entrypoint_match_is_case_sensitive", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: "Remote_Cowork" })],
    ["linux_entrypoint_match_is_exact", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: "remote_cowork " })],
    // A cowork cloud entrypoint: WSL_DISTRO_NAME no longer counts, /proc/version still does.
    ["cowork_distro_name_not_wsl", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: cowork })],
    ["cowork_trigger_distro_name_not_wsl", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: "remote_cowork_trigger" })],
    ["cowork_distro_name_plain_proc_not_wsl", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: cowork }, plain)],
    ["cowork_proc_is_wsl", L({ CLAUDE_CODE_ENTRYPOINT: cowork }, wsl2)],
    ["cowork_trigger_proc_is_wsl", L({ CLAUDE_CODE_ENTRYPOINT: "remote_cowork_trigger" }, wsl1)],
    ["cowork_proc_and_distro_name_is_wsl", L({ WSL_DISTRO_NAME: "Ubuntu", CLAUDE_CODE_ENTRYPOINT: cowork }, wsl1)],
    // Nothing is withheld on a real WSL host (`whereAsked` needs the
    // registry tool to be held, and /mnt/c never is): HKCU and the Windows
    // folder still count.
    ["cowork_proc_hkcu_armed", { ...L({ CLAUDE_CODE_ENTRYPOINT: cowork }, wsl2), registry: { hklm: v(arm), hkcu: v({ ...arm, deniedModels: ["u"] }) } }],
    ["cowork_proc_windows_file", { ...L({ CLAUDE_CODE_ENTRYPOINT: cowork }, wsl2), registry: { hklm: v(arm) }, win: { files: { [M]: J({ deniedModels: ["w"], modelPricing: { multiplier: 2 } }) } } }],
  ];
}

// 0.3.327's OS-policy re-read: sequences of resolveSettings() calls in one
// process, on a fake clock (`at`, in ms). Re-reads come every 30 min, at
// once after an unanswered read (then every 60 s while 2-4 in a row went
// unanswered), every 30 s while a loss is pending. A reading is taken only
// if the hives answered and it loaded cleanly (unless nothing is in force,
// off WSL), and a loss of policy only when seen twice in a row.
function sequenceCases() {
  const { value, v, missing, fehlt, big } = regHelpers();
  const MIN = 60000;
  const HALF = 30 * MIN;
  const LOSS = 30000;
  const deny = (...names) => v({ deniedModels: names });
  const arm = { wslInheritsWindowsSettings: true };
  const reg = (hklm, hkcu = missing) => ({ hklm, hkcu });
  const W = (steps) => ({ linux: { env: { WSL_DISTRO_NAME: "Ubuntu" } }, steps });
  const local = { files: { [M]: J({ deniedModels: ["l"] }) } };
  const plist = (o) => ({ json: o });
  const dateXml =
    '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>deniedModels</key><array><string>d</string></array><key>when</key><date>2026-01-01T00:00:00Z</date></dict></plist>\n';
  return [
    // Registry (the SDK's win32 branch on the fake reg.exe).
    ["seq_steady_rereads_every_30_min", {
      steps: [
        { at: 0, registry: reg(deny("a")) },
        { at: MIN, registry: reg(deny("b")) },
        { at: HALF - 1 },
        { at: HALF },
        { at: HALF + 1 },
        { at: 2 * HALF },
      ],
    }],
    ["seq_unanswered_first_read_recovers_at_once", {
      steps: [{ at: 0, once: { hklm: { code: 2 } }, registry: reg(deny("h")) }, { at: 1 }],
    }],
    ["seq_unanswered_burst_then_every_30_min", {
      steps: [
        { at: 0, registry: reg({ code: 2 }, deny("u")) },
        { at: MIN - 1 },
        { at: MIN, registry: reg({ signal: "KILL" }, deny("u")) },
        { at: 2 * MIN },
        { at: 3 * MIN },
        { at: 4 * MIN },
        { at: 3 * MIN + HALF - 1 },
        { at: 3 * MIN + HALF, registry: reg(deny("h"), deny("u")) },
        { at: 3 * MIN + HALF + 1 },
      ],
    }],
    ["seq_loss_must_be_seen_twice", {
      steps: [
        { at: 0, registry: reg(deny("h")) },
        { at: HALF, registry: reg(missing) },
        { at: HALF + LOSS - 1 },
        { at: HALF + LOSS },
        { at: HALF + LOSS + 1 },
      ],
    }],
    ["seq_loss_seen_once_then_policy_back", {
      steps: [
        { at: 0, registry: reg(deny("h")) },
        { at: HALF, registry: reg(missing) },
        { at: HALF + LOSS, registry: reg(deny("h2")) },
        { at: HALF + 2 * LOSS },
      ],
    }],
    ["seq_hkcu_loss_must_be_seen_twice", {
      steps: [{ at: 0, registry: reg(missing, deny("u")) }, { at: HALF, registry: reg(missing) }, { at: HALF + LOSS }, { at: HALF + LOSS + 1 }],
    }],
    ["seq_hkcu_unanswered_not_taken", {
      steps: [
        { at: 0, registry: reg(missing, deny("u")) },
        { at: HALF, registry: reg(missing, { code: 2 }) },
        { at: HALF },
        { at: HALF + MIN, registry: reg(missing, deny("u2")) },
        { at: HALF + MIN + 1 },
      ],
    }],
    ["seq_hkcu_unanswered_taken_when_it_cannot_matter", {
      steps: [
        { at: 0, registry: reg(deny("h")) },
        { at: HALF, registry: reg(deny("h2"), { code: 2 }) },
        { at: 2 * HALF, registry: reg(missing) },
        { at: 2 * HALF + LOSS, registry: reg(missing, { code: 2 }) },
      ],
    }],
    ["seq_exit_1_without_message_taken_until_answered", {
      steps: [
        { at: 0, registry: reg({ code: 1 }, deny("u")) },
        { at: MIN },
        { at: 2 * MIN },
        { at: 3 * MIN },
        { at: 4 * MIN },
        { at: 3 * MIN + HALF, registry: reg(missing, deny("u2")) },
        { at: 3 * MIN + HALF + 1 },
        { at: 3 * MIN + 2 * HALF, registry: reg({ code: 1 }, deny("u3")) },
        { at: 3 * MIN + 2 * HALF },
      ],
    }],
    // No key in either hive, said in another language: a burst as for any
    // read without an answer, then one every 6 hours as for a missing key.
    ["seq_exit_1_in_another_language_every_6_hours", {
      steps: [
        { at: 0, registry: reg(fehlt, fehlt) },
        { at: MIN },
        { at: 2 * MIN },
        { at: 3 * MIN },
        { at: 3 * MIN + HALF },
        { at: 3 * MIN + 12 * HALF - 1 },
        { at: 3 * MIN + 12 * HALF },
      ],
    }],
    ["seq_spawn_failure", {
      steps: [
        { at: 0, regMissing: true },
        { at: MIN, regMissing: true },
        { at: 2 * MIN, registry: reg(deny("h")) },
        { at: 2 * MIN + 1 },
        { at: 2 * MIN + HALF, regMissing: true },
        { at: 2 * MIN + HALF, regMissing: true },
        { at: 3 * MIN + HALF, regMissing: true },
      ],
    }],
    ["seq_errors_block_warnings_do_not", {
      steps: [
        { at: 0, registry: reg(deny("h")) },
        { at: HALF, registry: reg(value("{bad")) },
        { at: HALF },
        { at: HALF + MIN, registry: reg(v({ deniedModels: "x", availableModelsMatch: "exact" })) },
        { at: HALF + MIN + 1 },
      ],
    }],
    ["seq_errors_taken_when_nothing_in_force", {
      steps: [{ at: 0, registry: reg(missing) }, { at: HALF, registry: reg(value("{bad")) }, { at: HALF + 1 }],
    }],
    // Something in force: a binding MDM tier (even one that didn't load),
    // or HKCU's settings. Then a reading with errors isn't taken.
    ["seq_errors_not_taken_over_a_failed_load", {
      steps: [{ at: 0, registry: reg(value("{bad")) }, { at: HALF }, { at: HALF }, { at: HALF + MIN, registry: reg(deny("h")) }, { at: HALF + MIN + 1 }],
    }],
    ["seq_errors_not_taken_over_hkcu", {
      steps: [
        { at: 0, registry: reg(missing, deny("u")) },
        { at: HALF, registry: reg(value("{bad"), deny("u")) },
        { at: HALF },
        { at: HALF + MIN, registry: reg(missing, deny("u2")) },
        { at: HALF + MIN + 1 },
      ],
    }],
    // A pending loss ends when a re-read isn't taken; a loss seen inside an
    // unanswered burst counts as one more unanswered read, and is pending
    // only once the burst is over.
    ["seq_loss_pending_then_unanswered", {
      steps: [
        { at: 0, registry: reg(deny("h")) },
        { at: HALF, registry: reg(missing) },
        { at: HALF + LOSS, registry: reg({ code: 2 }) },
        { at: HALF + LOSS, registry: reg(missing) },
        { at: HALF + LOSS + MIN },
        { at: HALF + LOSS + 2 * MIN },
        { at: HALF + LOSS + 3 * MIN },
        { at: HALF + LOSS + 3 * MIN + HALF },
        { at: HALF + 2 * LOSS + 3 * MIN + HALF },
      ],
    }],
    ["seq_overflow_rereads", {
      steps: [{ at: 0, registry: reg({ ...deny("h"), pad: big }, deny("u")) }, { at: MIN, registry: reg(deny("h2"), deny("u")) }, { at: MIN + 1 }],
    }],
    // WSL (emulated Linux): the inheriting loss, and no shortcut for errors.
    ["seq_wsl_loses_inheriting", W([
      { at: 0, registry: reg(v({ ...arm, deniedModels: ["h"] })), managedDir: local },
      { at: HALF, registry: reg(missing) },
      { at: HALF + LOSS, registry: reg(v(arm)) },
      { at: HALF + 2 * LOSS },
      { at: HALF + 2 * LOSS + 1 },
    ])],
    ["seq_wsl_inheriting_loss_alone", W([
      { at: 0, registry: reg(missing), win: { files: { [M]: J(arm) } }, managedDir: local },
      { at: HALF, win: {} },
      { at: HALF + LOSS },
      { at: HALF + LOSS + 1 },
    ])],
    ["seq_wsl_errors_not_taken_with_nothing_in_force", W([
      { at: 0, registry: reg(missing) },
      { at: HALF, win: { files: { [M]: "{bad" } } },
      { at: HALF },
      { at: HALF + MIN, win: {} },
    ])],
    ["seq_wsl_unreadable_flag_record", W([
      { at: 0, registry: reg(v({ ...arm, deniedModels: ["h"] })) },
      { at: HALF, registry: reg(v({ wslInheritsWindowsSettings: 5 })) },
      { at: HALF, win: { files: { [M]: J({ deniedModels: ["w"] }) } } },
      { at: HALF + 1 },
    ])],
    // macOS plists (real plutil).
    ["seq_plist_per_user_loss", {
      steps: [
        { at: 0, plists: { user: plist({ deniedModels: ["u"] }), device: plist({ deniedModels: ["d"] }) } },
        { at: HALF, plists: { device: plist({ deniedModels: ["d"] }) } },
        { at: HALF + LOSS },
        { at: HALF + LOSS + 1 },
      ],
    }],
    ["seq_plist_unconvertible_rereads", {
      steps: [
        { at: 0, plists: { device: plist({ deniedModels: ["d"] }) } },
        { at: HALF, plists: { device: { xml: dateXml } } },
        { at: HALF },
        { at: HALF + MIN, plists: { device: plist({ deniedModels: ["d2"] }) } },
        { at: HALF + MIN + 1 },
      ],
    }],
    ["seq_plist_unconvertible_first_read", {
      steps: [{ at: 0, plists: { device: { xml: dateXml } } }, { at: MIN }, { at: 2 * MIN, plists: { device: plist({ deniedModels: ["d"] }) } }, { at: 2 * MIN + 1 }],
    }],
    ["seq_plist_unreadable_with_errno_is_answered", {
      steps: [
        { at: 0, plists: { user: { json: { deniedModels: ["u"] }, mode: 0o000 } } },
        { at: 1 },
        { at: HALF, plists: { user: plist({ deniedModels: ["u"] }) } },
        { at: HALF + 1 },
      ],
    }],
  ];
}
const sequences = sequenceCases();

for (const [, spec] of cases) {
  if (spec.plists) {
    spec.plists = Object.fromEntries(Object.entries(spec.plists).map(([role, p]) => [role, plistFile(p)]));
  }
}
for (const [, spec] of sequences) {
  for (const step of spec.steps) {
    if (step.plists) step.plists = Object.fromEntries(Object.entries(step.plists).map(([role, p]) => [role, plistFile(p)]));
  }
}
if (process.platform !== "darwin" && [...cases, ...sequences].some(([, spec]) => spec.plists || spec.steps?.some((s) => s.plists))) {
  throw new Error("the MDM plist cases need macOS (plutil, and the SDK only reads plists on darwin)");
}

// The TS consumers, over a sources list holding just this managed source.
function policyOf(settings) {
  const out = { deniedModels: null, availableModelsMatch: "prefix" };
  if (Array.isArray(settings?.deniedModels)) {
    out.deniedModels = settings.deniedModels.filter((m) => typeof m === "string");
  }
  if (settings?.availableModelsMatch === "exact") out.availableModelsMatch = "exact";
  return out;
}
const pricingOf = (settings) => (settings?.modelPricing ? settings.modelPricing : null);

const runWorker = (sdk, spec) => runWorkerFull(sdk, spec).src;
const runWorkerFull = (sdk, spec) =>
  JSON.parse(
    execFileSync(process.execPath, [self, "--worker", sdk, J(spec)], {
      encoding: "utf8",
      env: { PATH: process.env.PATH, HOME: process.env.HOME, TMPDIR: process.env.TMPDIR },
    }),
  );

const out = [];
const sequenceOut = [];
let regCalls = null;
// `--sequences-only` records just the sequences (for checking the recorder).
const sequencesOnly = argv.includes("--sequences-only");
try {
  for (const [name, spec] of sequences) {
    const steps = JSON.parse(
      execFileSync(process.execPath, [self, "--sequence-worker", sdkFile, J(spec)], {
        encoding: "utf8",
        env: { PATH: process.env.PATH, HOME: process.env.HOME, TMPDIR: process.env.TMPDIR },
      }),
    );
    for (const step of steps) {
      if (step.origin !== null && !["file", "plist", "hklm", "hkcu"].includes(step.origin)) throw new Error(`${name}: policyOrigin ${step.origin}`);
    }
    sequenceOut.push({ name, ...spec, steps: spec.steps.map((s, i) => ({ ...s, ...steps[i] })) });
  }
  if (sequencesOnly) cases.length = 0;
  const control = runWorker(sdkEligibleFile, { remote: J({ deniedModels: ["r"] }), files: { [M]: J({ deniedModels: ["f"] }) } });
  if (control?.policyOrigin !== "remote" || J(control.settings.deniedModels) !== J(["r"])) {
    throw new Error(`remote control case didn't read the seeded cache: ${J(control)}`);
  }
  // Control: with a cowork cloud entrypoint the SDK asks the organization,
  // and holds a managed document this process can write (every one the
  // recorder stages): it may only restrict, so `modelPricing` goes and the
  // default `availableModelsMatch` is dropped. Without the entrypoint the
  // same file reads as written, which is what every case below relies on.
  const writable = { deniedModels: ["l"], availableModelsMatch: "prefix", modelPricing: { multiplier: 2 } };
  const project = (settings) => Object.fromEntries(KEYS.filter((k) => Object.hasOwn(settings ?? {}, k)).map((k) => [k, settings[k]]));
  const asWritten = runWorker(sdkFile, { files: { [M]: J(writable) } });
  const held = runWorker(sdkFile, { files: { [M]: J(writable) }, env: { CLAUDE_CODE_ENTRYPOINT: coworkEntrypoints[0] } });
  if (J(project(asWritten?.settings)) !== J(project(writable)) || J(project(held?.settings)) !== J({ deniedModels: ["l"] })) {
    throw new Error(`cowork control: ${J(asWritten)} / ${J(held)}; re-derive the held-document path`);
  }
  for (const [name, spec] of cases) {
    const { src, calls, wsl, machinePolicy } = runWorkerFull(sdkFile, spec);
    if (spec.linux && typeof wsl !== "boolean") throw new Error(`${name}: the WSL check never ran`);
    // How many times the SDK queried both hives: an unanswered first read
    // makes it read again at once (its OS-policy re-read).
    let regReads;
    if (calls) {
      const both = J([["query", "HKCU\\SOFTWARE\\Policies\\ClaudeCode", "/v", "Settings"], ["query", "HKLM\\SOFTWARE\\Policies\\ClaudeCode", "/v", "Settings"]]);
      // Off WSL the Linux loader never runs reg.exe.
      const want = (spec.linux && !wsl) || spec.regMissing ? "[]" : both;
      const once = calls.filter((c, i) => i === 0 || J(c) !== J(calls[i - 1]));
      regReads = once.length === 0 ? 0 : calls.length / once.length;
      if (want === both) regCalls ??= once;
      const even = once.every((c) => calls.filter((d) => J(d) === J(c)).length === regReads);
      if (J(once) !== want || !even || (want === both && J(once) !== J(regCalls))) throw new Error(`${name}: unexpected reg.exe calls ${J(calls)}`);
    }
    const origins = spec.registry ? ["file", "hklm", "hkcu"] : ["file", "plist"];
    if (src && !origins.includes(src.policyOrigin)) {
      throw new Error(`${name}: policyOrigin ${src.policyOrigin}; a tier outside the fixture leaked in`);
    }
    const settings = src?.settings;
    let managed = null;
    for (const k of KEYS) {
      if (settings && Object.hasOwn(settings, k)) (managed ??= {})[k] = settings[k];
    }
    out.push({
      name,
      ...spec,
      ...(spec.linux && { wsl }),
      managed,
      origin: src?.policyOrigin ?? null,
      policy: policyOf(settings),
      pricing: pricingOf(settings),
      machinePolicy,
      ...(regReads !== undefined && { regReads }),
    });
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}

const file = flag("--out") ?? join(rustDir, "crates/claudius-core/tests/fixtures/managed_settings_golden.json");
writeFileSync(file, JSON.stringify({ sdkVersion, regCalls, coworkEntrypoints, systemRoot, cases: out, sequences: sequenceOut }, null, 2) + "\n");
console.log(`wrote ${out.length} cases and ${sequenceOut.length} sequences to ${file}`);
