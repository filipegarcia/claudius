#!/usr/bin/env node
// Golden fixture for the Git page's U12b rules: the editor's stripes, line
// map, "was here before" lines and line count
// (components/git/FileEditor.tsx, over lib/shared/unified-diff.ts's
// parseUnifiedDiff), the context menu's mode label and
// position (components/git/ChangeContextMenu.tsx), the console's time
// (components/git/GitConsole.tsx), the page's shell quoting and "does this
// command change the repo" test (app/[workspaceId]/git/page.tsx), and the
// binary placeholder's size (components/files/BinaryFilePlaceholder.tsx).
//
//   node rust/scripts/git-u12b-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and TZ=UTC, twice; both recordings must agree byte for byte. The
// components are JSX, which the type stripper can't load, so their private
// helpers are cut out of the real source text (each must be declared
// exactly once) into a .ts module in the temp dir and imported from there.
// `runConsoleCommand`'s token test is an inline expression: it is copied
// here verbatim (`mutatesGit` below) over the cut-out set.
//
// Every section is a list of `{ args, out }`: `args` went through
// `JSON.stringify` / `JSON.parse` before the call, `out` is the result with
// `undefined` as `null` (a Set as its values, a Map as its entries, a NaN
// as `null`); the file is ASCII, every other code unit written as a `\u`
// escape.
//
// Written to rust/app/crates/claudius-git/tests/fixtures/git_u12b_golden.json
// and replayed by app/crates/claudius-git/tests/git_u12b_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-git/tests/fixtures/git_u12b_golden.json");

if (!process.env.GIT_U12B_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "git-u12b-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", GIT_U12B_GOLDEN_CHILD: root },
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

const ROOT_DIR = process.env.GIT_U12B_GOLDEN_CHILD;

// ------------------------------- the private helpers, cut out of the JSX

/** The one declaration `head` opens, through the first line that is `end`. */
function cut(file, head, end) {
  const src = readFileSync(join(repo, file), "utf8");
  const at = src.indexOf(`\n${head}`);
  if (at < 0 || src.indexOf(`\n${head}`, at + 1) >= 0) {
    throw new Error(`${file} no longer declares \`${head}\` exactly once: update the recorder`);
  }
  const stop = src.indexOf(`\n${end}\n`, at + 1);
  if (stop < 0) throw new Error(`${file}: \`${head}\` has no closing \`${end}\``);
  return src.slice(at + 1, stop + end.length + 1);
}

/** Throws unless `file` holds the line `text` (an import the cut code reads). */
function needLine(file, text) {
  if (!readFileSync(join(repo, file), "utf8").split("\n").includes(text)) {
    throw new Error(`${file} no longer has \`${text}\`: update the recorder`);
  }
}

const exported = (src) => (src.startsWith("export ") ? src : `export ${src}`);
const EDITOR = "components/git/FileEditor.tsx";
// The editor's stripes, line map and "was here before" lines read the shared
// hunk-aware parser (CC 2.1.335): the real module, imported by its path.
needLine(EDITOR, 'import { parseUnifiedDiff } from "@/lib/shared/unified-diff";');
const MENU = "components/git/ChangeContextMenu.tsx";
const CONSOLE = "components/git/GitConsole.tsx";
const PAGE = "app/[workspaceId]/git/page.tsx";
const PLACEHOLDER = "components/files/BinaryFilePlaceholder.tsx";
const extracted = [
  "// Cut out of components/git/*.tsx and the Git page by git-u12b-golden.mjs.",
  `import { parseUnifiedDiff } from ${JSON.stringify(join(repo, "lib/shared/unified-diff.ts"))};`,
  cut(EDITOR, "export function addedLineNumbers(", "}"),
  cut(EDITOR, "export function removedLineNumbers(", "}"),
  cut(EDITOR, "export function buildLineMap(", "}"),
  cut(EDITOR, "export function removedByNewLine(", "}"),
  exported(cut(EDITOR, "function countLines(", "}")),
  exported(cut(MENU, "function modeLabel(", "}")),
  exported(cut(MENU, "function clamp(", "}")),
  exported(cut(CONSOLE, "function pad(", "}")),
  exported(cut(CONSOLE, "function formatTime(", "}")),
  exported(cut(PAGE, "const MUTATING_GIT_SUBCOMMANDS = new Set([", "]);")),
  exported(cut(PAGE, "function shQuote(", "}")),
  exported(cut(PLACEHOLDER, "function formatSize(", "}")),
].join("\n\n");
const extractedPath = join(ROOT_DIR, "extracted.ts");
writeFileSync(extractedPath, extracted);

const x = await import(pathToFileURL(extractedPath).href);

// ------------------------------------------------------------------- cases

const sections = {};
// A Set as its values, a Map as its entries, NaN / Infinity as null.
const plain = (v) =>
  v instanceof Set ? [...v].map(plain) : v instanceof Map ? [...v].map(plain) : Array.isArray(v) ? v.map(plain) : v;
function record(name, fn, argsList) {
  sections[name] = argsList.map((a) => {
    const args = JSON.parse(JSON.stringify(a));
    const r = plain(fn(...args));
    return { args, out: r === undefined ? null : r };
  });
}
const one = (xs) => xs.map((v) => [v]);

// ---- the editor's stripes, line map and "was here before" lines

const DIFFS = [
  "",
  "\n",
  "diff --git a/x.ts b/x.ts\nindex 1b2c3d4..5e6f7a8 100644\n--- a/x.ts\n+++ b/x.ts\n@@ -1,3 +1,4 @@ fn main() {\n a\n-b\n+B\n+c\n d\n",
  "diff --git a/n.ts b/n.ts\nnew file mode 100644\n--- /dev/null\n+++ b/n.ts\n@@ -0,0 +1,3 @@\n+one\n+two\n+three\n\\ No newline at end of file\n",
  "diff --git a/d.ts b/d.ts\ndeleted file mode 100644\n--- a/d.ts\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-gone\n-too\n",
  "diff --git a/a.ts b/b.ts\nsimilarity index 90%\nrename from a.ts\nrename to b.ts\n@@ -10,2 +10,2 @@\n ctx\n-x\n+y\n",
  "Binary files a/i.png and b/i.png differ\n",
  // Two hunks, a pure insertion and a replacement.
  "@@ -5 +7 @@\n-a\n+b\n@@ -20,0 +23,2 @@ tail\n+z\n+zz\n",
  // The shared-array quirk: `-` lines after a `+` join the array that `+`
  // already holds.
  "@@ -1,4 +1,4 @@\n-a\n+A\n-b\n+B\n ctx\n-c\n+C\n",
  "@@ -3,3 +3,5 @@\n-one\n-two\n+uno\n+dos\n+tres\n ctx\n+tail\n",
  // A body line that looks like a header (`+++ ` / `--- ` / `index `)
  // is skipped by the stripes, not by the line map.
  "@@ -1,3 +1,3 @@\n--- old dashes\n++++ new pluses\n index here\n+++ also\n",
  "@@ bad header @@\n+x\n plain\n-y\n",
  "@@ -1,2 +1,2 @@\r\n a\r\n-b\r\n+c\r\n",
  "garbage line\n\n\n+orphan add\n-orphan del\n ctx\n",
  "@@ -1,1 +1,1 @@\n-caf\u00e9 \u{1F600}\n+caf\u00e9 \u{1F601}\n",
  "@@ -9007199254740993,1 +9007199254740993,2 @@\n-x\n+y\n+z\n",
  "@@ -01,1 +002,1 @@\n x\n",
  "@@ -1,2 +1,2 @@\n\\ No newline at end of file\n-a\n+b\n",
  // Removals only, then additions only, in one hunk with context between.
  "@@ -10,6 +10,6 @@\n ctx\n-r1\n-r2\n ctx2\n+a1\n+a2\n ctx3\n",
  "@@ -1,3 +1,3 @@\n+new first\n-old first\n ctx\n",
];
record("addedLineNumbers", x.addedLineNumbers, one(DIFFS));
record("removedLineNumbers", x.removedLineNumbers, one(DIFFS));
record("removedByNewLine", x.removedByNewLine, one(DIFFS));

const PROBES = [-5, 0, 0.5, 1, 1.9, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 15, 20, 22, 23, 24, 25, 30, 40, 100, 1e9, null];
const MAP_CASES = [
  [DIFFS[2], 4, 5],
  [DIFFS[3], 0, 3],
  [DIFFS[4], 2, 0],
  [DIFFS[7], 30, 32],
  [DIFFS[8], 4, 4],
  [DIFFS[9], 10, 12],
  [DIFFS[10], 3, 3],
  [DIFFS[18], 20, 20],
  ["", 1, 1],
  ["", 50, 80],
  ["@@ -40,3 +2,3 @@\n a\n b\n c\n", 50, 10],
  ["@@ -1,3 +1,3 @@\n a\n b\n c\n@@ -2,3 +30,3 @@\n d\n e\n", 20, 40],
];
record(
  "buildLineMap",
  (diff, oldCount, newCount, probes) => {
    const m = x.buildLineMap(diff, oldCount, newCount);
    const n = (v) => (Number.isFinite(v) ? v : null);
    return probes.map((l) => {
      const line = l === null ? NaN : l;
      return [n(m.oldToNew(line)), n(m.newToOld(line))];
    });
  },
  MAP_CASES.map(([d, o, nw]) => [d, o, nw, PROBES]),
);
record(
  "countLines",
  x.countLines,
  one(["", "a", "a\n", "a\nb", "\n\n\n", "a\r\nb\r\n", "caf\u00e9\n\u{1F600}\n", "no newline at all"]),
);

// The binary placeholder's size (a byte count: an integer).
record(
  "formatSize",
  x.formatSize,
  one([0, 1, 1023, 1024, 1075, 1076, 1126, 1127, 1177, 1178, 10239, 10240, 104857, 1048575, 1048576, 1101005, 1101006, 1153433, 1153434, 1258291, 1572864, 5767168, 1073741824, 9007199254740991]),
);

// ---- the context menu

record("modeLabel", x.modeLabel, one(["staged", "worktree", "untracked"]));
// No `window` under node: the TS's 1024 x 768 fallback viewport.
record(
  "clamp",
  x.clamp,
  [
    [0, 0, 288, 440],
    [100, 100, 288, 440],
    [900, 100, 288, 440],
    [100, 500, 288, 440],
    [1020, 760, 288, 440],
    [-50, -50, 288, 440],
    [500.5, 300.5, 288, 440],
    [728.4, 320.6, 288, 440],
    [728.5, 320.5, 288, 440],
    [100, 100, 2000, 2000],
    [3, 3, 10, 10],
    [8.5, 8.4, 10, 10],
  ],
);

// ---- the console

// `null` stands for NaN (an Invalid Date), as the line map's probes.
record(
  "formatTime",
  (ms) => x.formatTime(ms === null ? NaN : ms),
  one([0, 1, 999, 1000, 61_001, 3_600_000, 86_399_999, 1_764_201_600_123, 1_764_241_234_567, -1, -86_400_001, 1.9, null, 8.64e15, 8.64e15 + 1]),
);
record("shQuote", x.shQuote, one(["", "a", "a b", "it's", "''", "a'b'c", "$HOME", "x\ny", "caf\u00e9", "\\"]));

// `runConsoleCommand`'s refresh test, verbatim (page.tsx).
function mutatesGit(rawCommand) {
  const trimmed = rawCommand.trim();
  const [first, second] = trimmed.split(/\s+/);
  const mutatesGit =
    first === "git" && second != null && x.MUTATING_GIT_SUBCOMMANDS.has(second);
  return { trimmed, mutatesGit };
}
const COMMANDS = [
  "git status -sb",
  "git commit -m x",
  "  git   push  ",
  "git",
  "git ",
  "git\tadd .",
  "git\u00a0add .",
  "git\u3000merge main",
  "GIT add .",
  "\"git\" merge x",
  "git log --oneline | head",
  "git -C . commit",
  "git stash push -- 'a b'",
  "git worktree list",
  "git switch -c x",
  "git diff",
  "ls -la",
  "",
  "   ",
  "git\n\npull",
  "git branch-x",
  "gitk add",
  "git add\u200b",
  "\ufeffgit add .",
];
record("mutatesGit", mutatesGit, one([...COMMANDS, ...[...x.MUTATING_GIT_SUBCOMMANDS].map((s) => `git ${s}`)]));
record("mutatingSet", () => [...x.MUTATING_GIT_SUBCOMMANDS], [[]]);

// ------------------------------------------------------------------ write

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
