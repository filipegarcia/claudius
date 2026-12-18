// Self-test for rerecord-goldens.mjs (TODO T05b, T05c): the --changed-since
// mapping, the --deps check, and the PENDING_TS_RERECORD deferral, each on a
// throwaway repo with a copy of the script and fake recorders; plus --deps
// over this repo's real recorders.
//
//   node --test rust/scripts/rerecord-goldens.test.mjs      (node 22, git)
//
// The --check cases run recorders, which the script allows on node 22 only;
// on another node they are skipped.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const SCRIPT = join(here, "rerecord-goldens.mjs");
const node22 = process.versions.node.split(".")[0] === "22";

// Spawned git and scripts must not see a hook's GIT_DIR / GIT_INDEX_FILE.
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("GIT_")));

const roots = [];
after(() => {
  for (const r of roots) rmSync(r, { recursive: true, force: true });
});

/** A throwaway repo holding `files` and a copy of the script. */
function tree(files) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "rerecord-goldens-")));
  roots.push(root);
  write(root, files);
  cpSync(SCRIPT, join(root, "rust/scripts/rerecord-goldens.mjs"));
  return root;
}

function write(root, files) {
  for (const [rel, body] of Object.entries(files)) {
    if (body === null) {
      rmSync(join(root, rel), { force: true });
      continue;
    }
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), body);
  }
}

function git(root, ...args) {
  return execFileSync(
    "git",
    ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", ...args],
    { cwd: root, env, encoding: "utf8" },
  );
}

function commitAll(root, msg) {
  git(root, "add", "-A");
  git(root, "commit", "-q", "-m", msg);
}

/** Run the tree's copy of the script. */
function run(root, args, extraEnv = {}) {
  const r = spawnSync(process.execPath, [join(root, "rust/scripts/rerecord-goldens.mjs"), ...args], {
    cwd: root,
    env: { ...env, ...extraEnv },
    encoding: "utf8",
  });
  return { code: r.status, out: `${r.stdout}${r.stderr}` };
}

/** A fake recorder: writes `rust/crates/demo/tests/fixtures/<fixture>` from `body`'s `value`. */
function recorder(fixture, body) {
  return `// fake recorder\nimport { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const read = (p) => readFileSync(resolve(repo, p), "utf8").trim();
${body}
writeFileSync(resolve(repo, "rust/crates/demo/tests/fixtures/${fixture}"), JSON.stringify(doc, null, 1) + "\\n");
`;
}

const snapshotRs = (pending, tsPending) =>
  `// sdk_snapshot.rs, cut down\nconst PENDING_RERECORD: &[(&str, &str)] = &[${pending}];\n\n` +
  (tsPending === null ? "" : `const PENDING_TS_RERECORD: &[(&str, &str)] = &[${tsPending}];\n`);

// --------------------------------- mapping ---------------------------------

const MAP_FILES = {
  "rust/crates/claudius-agent/tests/sdk_snapshot.rs": snapshotRs("", ""),
  "lib/shared/alpha.ts": [
    'import { beta } from "@/lib/shared/beta";',
    'import type { T } from "./types";',
    'export type { U } from "./types-too";',
    'import { gamma } from "../client/gamma.js";',
    'export { delta } from "./delta";',
    'import "./side-effect";',
    'const lazy = () => import("./lazy");',
    'const req = require("./req");',
    'import { useState } from "react";',
    "export const alpha = beta + gamma;",
    "",
  ].join("\n"),
  "lib/shared/beta.ts": "export const beta = 1;\n",
  "lib/shared/types.ts": "export type T = 1;\n",
  "lib/shared/types-too.ts": "export type U = 1;\n",
  "lib/client/gamma.ts": "export const gamma = 1;\n",
  "lib/shared/delta/index.ts": "export const delta = 1;\n",
  "lib/shared/side-effect.ts": "globalThis.x = 1;\n",
  "lib/shared/lazy.tsx": "export default 1;\n",
  "lib/shared/req.ts": "module.exports = 1;\n",
  "lib/server/db.ts": "export const openDb = 1;\n",
  "lib/server/db-migrations/001_init.sql": "create table t (x);\n",
  "app/api/things/route.ts": "export const GET = 1;\n",
  "app/api/things/[id]/route.ts": "export const GET = 1;\n",
  "app/api/things/other/route.ts": "export const GET = 1;\n",
  "app/api/git/stage/route.ts": "export const POST = 1;\n",
  "app/api/git/commit/route.ts": "export const POST = 1;\n",
  "components/x/Widget.tsx": 'import { beta } from "../../lib/shared/beta";\nexport const W = beta;\n',
  "components/y/Other.tsx": "export const O = 1;\n",
  // The main process's TS (U19b1): electron/ is a source dir too.
  "electron/menu.ts": 'import { keys } from "./keys";\nexport const menu = keys;\n',
  "electron/keys.ts": "export const keys = 1;\n",
  "electron/ipc/updater.ts": "export const up = 1;\n",
  "rust/scripts/menu-golden.mjs": 'const menu = await import(join(repo, "electron/menu.ts"));\n',
  "rust/scripts/helper.mjs": "export const h = 1;\n",
  "rust/crates/demo/tests/fixtures/widget_golden.json": "{}\n",
  "rust/scripts/alpha-golden.mjs": `import "./helper.mjs";\n${recorder("alpha_golden.json", 'const doc = { value: read("lib/shared/alpha.ts") };')}`,
  "rust/scripts/routes-golden.mjs": [
    'const api = join(repo, "app/api/things");',
    'await import(join(api, "route.ts"));',
    'await import(join(api, "[id]/route.ts"));',
    "",
  ].join("\n"),
  "rust/scripts/git-route-golden.mjs": [
    'const ROUTES = ["stage"];',
    "for (const r of ROUTES) await import(join(repo, `app/api/git/${r}/route.ts`));",
    "",
  ].join("\n"),
  "rust/scripts/widget-golden.mjs": '// writes widget_golden.json\nawait import(join(repo, "components/x/Widget"));\n',
  "rust/scripts/db-golden.mjs": 'await import(join(repo, "lib/server/db.ts"));\n',
  // A directory named with no file under it named: all of it.
  "rust/scripts/migrations-golden.mjs": 'for (const f of readdirSync(join(repo, "lib/server/db-migrations"))) use(f);\n',
  "rust/scripts/sdk-golden.mjs": "const doc = { sdkVersion: '1.0.0' };\n",
  // Names no file: `<repo>/lib/` is prose, `rust/app/...` and a longer
  // path's tail aren't repo paths, and the case must match.
  "rust/scripts/prose-golden.mjs": [
    "// A resolve hook maps `@/lib/...` to `<repo>/lib/...`.",
    'const a = "rust/app/crates/x";',
    'const b = "/Users/demo/claudius/components/y/Other.tsx";',
    'const c = join(repo, "lib/shared/BETA.ts");',
    'const d = "SimpleURLLoaderWrapper.<anonymous> (node:electron/js2c/browser_init:2:81181)";',
    "",
  ].join("\n"),
};

/** The recorders `--changed-since HEAD` adds for these uncommitted edits. */
function addedFor(root, files) {
  write(root, files);
  const r = run(root, ["--list", "--changed-since", "HEAD"]);
  git(root, "checkout", "-q", "--", ".");
  git(root, "clean", "-fdq");
  assert.equal(r.code, 0, r.out);
  return r.out
    .split("\n")
    .filter((l) => l.includes("changed: "))
    .map((l) => l.split(" ")[0])
    .sort();
}

describe("--changed-since", () => {
  const root = tree(MAP_FILES);
  git(root, "init", "-q", "-b", "main");
  commitAll(root, "base");
  const edit = (rel) => ({ [rel]: `${readFileSync(join(root, rel), "utf8")}// edited\n` });

  test("follows @/, relative, extensionless, index, .js-for-.ts, dynamic and require imports", () => {
    for (const rel of [
      "lib/shared/alpha.ts",
      "lib/shared/beta.ts",
      "lib/client/gamma.ts",
      "lib/shared/delta/index.ts",
      "lib/shared/side-effect.ts",
      "lib/shared/lazy.tsx",
      "lib/shared/req.ts",
    ]) {
      const want = rel === "lib/shared/beta.ts" ? ["alpha-golden.mjs", "widget-golden.mjs"] : ["alpha-golden.mjs"];
      assert.deepEqual(addedFor(root, edit(rel)), want, rel);
    }
  });

  test("electron/ is a source dir: its files and their imports reach the recorders that read them", () => {
    assert.deepEqual(addedFor(root, edit("electron/menu.ts")), ["menu-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("electron/keys.ts")), ["menu-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("electron/ipc/updater.ts")), []);
  });

  test("ignores type-only imports, which never run", () => {
    assert.deepEqual(addedFor(root, edit("lib/shared/types.ts")), []);
    assert.deepEqual(addedFor(root, edit("lib/shared/types-too.ts")), []);
  });

  test("a named directory counts through the sub-paths the recorder names under it", () => {
    assert.deepEqual(addedFor(root, edit("app/api/things/[id]/route.ts")), ["routes-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("app/api/things/route.ts")), ["routes-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("app/api/things/other/route.ts")), []);
    assert.deepEqual(addedFor(root, edit("app/api/git/stage/route.ts")), ["git-route-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("app/api/git/commit/route.ts")), []);
  });

  test("db.ts reads its migrations at run time; an untracked one counts", () => {
    assert.deepEqual(addedFor(root, { "lib/server/db-migrations/002_new.sql": "alter table t add y;\n" }), [
      "db-golden.mjs",
      "migrations-golden.mjs",
    ]);
  });

  test("a recorder's own source, its helpers and its fixtures count", () => {
    assert.deepEqual(addedFor(root, edit("rust/scripts/git-route-golden.mjs")), ["git-route-golden.mjs"]);
    assert.deepEqual(addedFor(root, edit("rust/scripts/helper.mjs")), ["alpha-golden.mjs"]);
    assert.deepEqual(addedFor(root, { "rust/crates/demo/tests/fixtures/widget_golden.json": "{ }\n" }), [
      "widget-golden.mjs",
    ]);
  });

  test("prose, other trees' paths and a wrongly cased name map nothing", () => {
    assert.deepEqual(addedFor(root, edit("components/y/Other.tsx")), []);
    const r = run(root, ["--deps", "--all"]);
    assert.ok(!/^prose-golden\.mjs (lib|app|components|electron)\//m.test(r.out), r.out);
  });

  test("keeps every SDK-stamped recorder, and adds the rest only when reached", () => {
    write(root, edit("lib/shared/beta.ts"));
    const r = run(root, ["--list", "--changed-since", "HEAD"]);
    git(root, "checkout", "-q", "--", ".");
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /^sdk-golden\.mjs {2}\(node, sdk\)$/m);
    assert.match(r.out, /^alpha-golden\.mjs {2}\(node, changed: lib\/shared\/beta\.ts\)$/m);
    assert.match(r.out, /^3 recorders \(SDK-stamped \+ 2 reading files changed since HEAD\)$/m);
    assert.doesNotMatch(r.out, /routes-golden|db-golden|prose-golden/);
  });

  test("diffs from the merge base: the branch's commits, edits and new files, not the base's later commits", () => {
    git(root, "checkout", "-q", "-b", "pr");
    write(root, edit("lib/shared/beta.ts"));
    commitAll(root, "pr: beta");
    git(root, "checkout", "-q", "main");
    write(root, edit("app/api/git/stage/route.ts"));
    commitAll(root, "main moves on");
    git(root, "checkout", "-q", "pr");
    write(root, edit("app/api/things/route.ts"));
    write(root, { "lib/server/db-migrations/003_more.sql": "select 1;\n" });
    const r = run(root, ["--list", "--changed-since", "main"]);
    git(root, "checkout", "-q", "--", ".");
    git(root, "clean", "-fdq");
    assert.equal(r.code, 0, r.out);
    const added = r.out
      .split("\n")
      .filter((l) => l.includes("changed: "))
      .map((l) => l.split(" ")[0])
      .sort();
    assert.deepEqual(added, [
      "alpha-golden.mjs",
      "db-golden.mjs",
      "migrations-golden.mjs",
      "routes-golden.mjs",
      "widget-golden.mjs",
    ]);
    assert.match(r.out, /^changed since main \(merge base [0-9a-f]{12}\): 3 files$/m);
  });

  test("an unknown ref, or NAMEs with it, is a usage error", () => {
    const bad = run(root, ["--list", "--changed-since", "no-such-ref"]);
    assert.equal(bad.code, 2, bad.out);
    assert.match(bad.out, /--changed-since: no merge base of no-such-ref and HEAD/);
    const report = join(root, "report.txt");
    run(root, ["--changed-since", "no-such-ref", "--report", report]);
    assert.match(readFileSync(report, "utf8"), /no merge base of no-such-ref[\s\S]*FAILED/);
    const mixed = run(root, ["--changed-since", "main", "alpha"]);
    assert.equal(mixed.code, 2);
    assert.match(mixed.out, /--changed-since and NAMEs don't mix/);
  });
});

// ---------------------------------- --deps ---------------------------------

describe("--deps", () => {
  const files = {
    "rust/crates/claudius-agent/tests/sdk_snapshot.rs": snapshotRs("", ""),
    "lib/shared/x.ts": "export const x = 1;\n",
    "lib/server/db.ts": "export const openDb = 1;\n",
    "rust/scripts/x-golden.mjs": 'await import(join(repo, "lib/shared/x.ts"));\n',
    "electron/ipc/updater.ts": "export const up = 1;\n",
    "rust/scripts/self-update-golden.mjs": 'const up = await import(join(repo, "electron/ipc/updater.ts"));\n',
    "rust/scripts/sdk-golden.mjs": "const doc = { sdkVersion: '1.0.0' };\n",
    // The script's own tables name these.
    "rust/scripts/theme-golden.mjs": "// Tailwind\n",
    "rust/scripts/e2e-streams-golden.mjs": '// reads "lib/shared/x.ts" and the specs\n',
    "tests/e2e/x.spec.ts": 'import { x } from "@/lib/shared/x";\n',
    "rust/scripts/date-parse-golden.mjs": "// Date.parse\n",
    "rust/scripts/json-parse-golden.mjs": "// JSON.parse\n",
  };

  test("passes when every recorder is mapped, SDK-stamped or listed", () => {
    const root = tree(files);
    const r = run(root, ["--deps", "--all"]);
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /^x-golden\.mjs lib\/shared\/x\.ts$/m);
    // An electron/ read maps the recorder: no NO_TS_READS entry (U19b1).
    assert.match(r.out, /^self-update-golden\.mjs electron\/ipc\/updater\.ts$/m);
    assert.doesNotMatch(r.out, /^self-update-golden\.mjs \(no /m);
    // EXTRA_READS: theme reads every source file.
    assert.match(r.out, /^theme-golden\.mjs lib\/server\/db\.ts$/m);
    // ... and e2e-streams the Playwright specs (U21e).
    assert.match(r.out, /^e2e-streams-golden\.mjs tests\/e2e\/x\.spec\.ts$/m);
    assert.match(r.out, /^sdk-golden\.mjs \(no lib\/app\/components\/electron file; SDK-stamped/m);
    assert.match(r.out, /^date-parse-golden\.mjs \(no lib\/app\/components\/electron file: /m);
  });

  test("fails on a recorder that reads nothing it can see, and on a stale table entry", () => {
    const root = tree({
      ...files,
      "rust/scripts/lonely-golden.mjs": "const p = [dir, name].join('/');\n",
      "rust/scripts/json-parse-golden.mjs": '// now reads "lib/shared/x.ts"\n',
    });
    const r = run(root, ["--deps", "--all"]);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /^UNMAPPED: lonely-golden\.mjs reads no lib\/, app\/, components\/ or electron\/ file/m);
    assert.match(r.out, /^UNMAPPED: NO_TS_READS names json-parse-golden\.mjs, which reads lib\/shared\/x\.ts$/m);
    assert.match(r.out, /FAILED$/m);
  });

  test("this repo's recorders are all mapped", { skip: !existsSync(resolve(here, "../../lib")) }, () => {
    const r = spawnSync(process.execPath, [SCRIPT, "--deps", "--all"], { env, encoding: "utf8" });
    assert.equal(r.status, 0, `${r.stdout.split("\n").filter((l) => l.startsWith("UNMAPPED")).join("\n")}${r.stderr}`);
  });
});

// ------------------------------ the deferral -------------------------------

describe("PENDING_TS_RERECORD", { skip: !node22 && "the recorders run on node 22 only" }, () => {
  const FIX = "rust/crates/demo/tests/fixtures";
  const base = {
    "lib/shared/alpha.ts": "one\n",
    "rust/scripts/alpha-golden.mjs": recorder("alpha_golden.json", 'const doc = { value: read("lib/shared/alpha.ts") };'),
    // An SDK-stamped recorder whose content never changes.
    "rust/scripts/stamp-golden.mjs": recorder(
      "stamp_golden.json",
      'const doc = { sdkVersion: process.env.FAKE_SDK ?? "1.0.0", value: "same" };',
    ),
    "rust/scripts/flaky-golden.mjs": recorder("flaky_golden.json", "const doc = { value: process.hrtime.bigint().toString() };"),
    "rust/scripts/quiet-golden.mjs": `// names quiet_golden.json and writes nothing\n`,
    // Writes a deferred fixture and one that isn't, then dies when told to.
    "rust/scripts/pair-golden.mjs": recorder(
      "pair_golden.json",
      [
        'writeFileSync(resolve(repo, "rust/crates/demo/tests/fixtures/pair_side.json"), `${JSON.stringify({ v: process.env.SIDE ?? "0" })}\\n`);',
        'if (process.env.CRASH) throw new Error("the source moved");',
        'const doc = { value: process.env.PAIR ?? "0" };',
      ].join("\n"),
    ),
    [`${FIX}/alpha_golden.json`]: `${JSON.stringify({ value: "one" }, null, 1)}\n`,
    [`${FIX}/stamp_golden.json`]: `${JSON.stringify({ sdkVersion: "1.0.0", value: "same" }, null, 1)}\n`,
    [`${FIX}/flaky_golden.json`]: `${JSON.stringify({ value: "0" }, null, 1)}\n`,
    [`${FIX}/quiet_golden.json`]: "{}\n",
    [`${FIX}/pair_golden.json`]: `${JSON.stringify({ value: "0" }, null, 1)}\n`,
    [`${FIX}/pair_side.json`]: `${JSON.stringify({ v: "0" })}\n`,
  };
  const withLists = (pending, tsPending) => ({
    ...base,
    "rust/crates/claudius-agent/tests/sdk_snapshot.rs": snapshotRs(pending, tsPending),
  });
  const fixture = (root, name) => readFileSync(join(root, FIX, name), "utf8");

  test("without an entry, TS drift fails --check and the fixture is put back", () => {
    const root = tree({ ...withLists("", ""), "lib/shared/alpha.ts": "two\n" });
    const r = run(root, ["--check", "alpha"]);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /CHANGED versus the committed fixtures \(1\): 1 in content/);
    assert.match(r.out, /\.value: "one" -> "two"/);
    assert.match(r.out, /PENDING_TS_RERECORD when only the TS moved/);
    assert.equal(fixture(root, "alpha_golden.json"), base[`${FIX}/alpha_golden.json`]);
  });

  test("an entry defers the drift and keeps the committed fixture, with or without --check", () => {
    for (const args of [["--check", "alpha"], ["alpha"]]) {
      const root = tree({ ...withLists("", '\n    // T99: the alpha port\n    ("alpha_golden.json", "T99"),\n'), "lib/shared/alpha.ts": "two\n" });
      const r = run(root, args);
      assert.equal(r.code, 0, r.out);
      assert.match(r.out, /deferred TS drift \(T99, PENDING_TS_RERECORD\): crates\/demo\/tests\/fixtures\/alpha_golden\.json kept as committed/);
      assert.match(r.out, /\.value: "one" -> "two"/);
      assert.match(r.out, /no fixture changed/);
      assert.match(r.out, /rerecord-goldens: ok$/m);
      assert.equal(fixture(root, "alpha_golden.json"), base[`${FIX}/alpha_golden.json`]);
    }
  });

  test("an entry whose fixture re-records unchanged is stale and fails the run", () => {
    const root = tree(withLists("", '("alpha_golden.json", "T99")'));
    const r = run(root, ["alpha"]);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /STALE PENDING_TS_RERECORD entry \(T99\): alpha_golden\.json: it re-records with no change\. Remove the entry/);
  });

  test("so is one whose fixture changes only in its SDK stamp; the re-record stays to commit", () => {
    const root = tree(withLists("", '("stamp_golden.json", "T98")'));
    const r = run(root, ["stamp"], { FAKE_SDK: "2.0.0" });
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /STALE PENDING_TS_RERECORD entry \(T98\): stamp_golden\.json: it re-records with only its SDK stamp changed/);
    assert.match(fixture(root, "stamp_golden.json"), /"2\.0\.0"/);
    const checked = tree(withLists("", '("stamp_golden.json", "T98")'));
    assert.equal(run(checked, ["--check", "stamp"], { FAKE_SDK: "2.0.0" }).code, 1);
    assert.match(fixture(checked, "stamp_golden.json"), /"1\.0\.0"/);
  });

  test("and so is one whose recorder ran without writing it", () => {
    const root = tree(withLists("", '("quiet_golden.json", "T97")'));
    const r = run(root, ["quiet"]);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /quiet_golden\.json: quiet-golden\.mjs ran but didn't write it/);
  });

  test("an entry no recorder in the run writes is reported, not failed", () => {
    const root = tree({ ...withLists("", '("alpha_golden.json", "T99")'), "lib/shared/alpha.ts": "two\n" });
    const r = run(root, ["--check", "stamp"]);
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /PENDING_TS_RERECORD alpha_golden\.json \(T99\): not checked, no recorder in this run wrote it/);
  });

  test("nondeterminism only in deferred fixtures is deferred too; elsewhere it fails", () => {
    const root = tree(withLists("", '("flaky_golden.json", "T96")'));
    const r = run(root, ["--check", "flaky"]);
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /deferred TS drift \(T96, PENDING_TS_RERECORD\): flaky-golden\.mjs isn't deterministic \(crates\/demo\/tests\/fixtures\/flaky_golden\.json\)/);
    assert.doesNotMatch(r.out, /NONDETERMINISTIC/);
    assert.equal(fixture(root, "flaky_golden.json"), base[`${FIX}/flaky_golden.json`]);
    const bare = tree(withLists("", ""));
    const b = run(bare, ["--check", "flaky"]);
    assert.equal(b.code, 1, b.out);
    assert.match(b.out, /NONDETERMINISTIC \(the two runs differ\) flaky-golden\.mjs/);
  });

  test("a recorder the TS change broke is deferred only when all it names is", () => {
    const entry = '("pair_golden.json", "T93")';
    const crash = { CRASH: "1" };
    const one = tree(withLists("", entry));
    const r = run(one, ["--check", "pair"], crash);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /FAILED pair-golden\.mjs: exit 1/);
    const both = tree(withLists("", `${entry}, ("pair_side.json", "T93")`));
    const ok = run(both, ["--check", "pair"], crash);
    assert.equal(ok.code, 0, ok.out);
    assert.match(ok.out, /deferred TS drift \(T93, PENDING_TS_RERECORD\): pair-golden\.mjs failed \(exit 1\)/);
    assert.doesNotMatch(ok.out, /^ {2}FAILED|not checked|^rerecord-goldens: FAILED/m);
    // A run that passes still checks both: drift in the other one fails.
    const drift = run(one, ["--check", "pair"], { PAIR: "1", SIDE: "1" });
    assert.equal(drift.code, 1, drift.out);
    assert.match(drift.out, /deferred TS drift \(T93[^\n]*pair_golden\.json kept as committed/);
    assert.match(drift.out, /CHANGED versus the committed fixtures \(1\)[\s\S]*pair_side\.json/);
  });

  test("PENDING_RERECORD wins: the recorder doesn't run", () => {
    const entry = '("alpha_golden.json", "T95")';
    const root = tree({ ...withLists(entry, entry), "lib/shared/alpha.ts": "two\n" });
    const r = run(root, ["--check", "alpha"]);
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /not run, PENDING_RERECORD holds alpha_golden\.json \(T95\)/);
    assert.doesNotMatch(r.out, /PENDING_TS_RERECORD alpha/);
  });

  test("a tree from before T05b, without the second list, still runs", () => {
    const root = tree({ ...withLists("", null), "lib/shared/alpha.ts": "two\n" });
    const r = run(root, ["--check", "alpha"]);
    assert.equal(r.code, 1, r.out);
    assert.match(r.out, /CHANGED versus the committed fixtures \(1\)/);
  });

  test("lists parse with brackets in comments, on one line or many", () => {
    const pending = '\n    // see [T94] ("x.json", "T0") ];\n    ("alpha_golden.json", "T94"), // [sic]\n';
    const root = tree({ ...withLists(pending, ""), "lib/shared/alpha.ts": "two\n" });
    const r = run(root, ["--check", "alpha"]);
    assert.equal(r.code, 0, r.out);
    assert.match(r.out, /not run, PENDING_RERECORD holds alpha_golden\.json \(T94\)/);
    const none = tree({ ...withLists("", ""), "rust/crates/claudius-agent/tests/sdk_snapshot.rs": "// no lists\n" });
    const missing = run(none, ["--check", "alpha"]);
    assert.equal(missing.code, 2, missing.out);
    assert.match(missing.out, /no PENDING_RERECORD list/);
  });
});
