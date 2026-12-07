#!/usr/bin/env node
// Golden fixture for the Agents page's isolation toggle (U13d, U13d3):
// lib/client/agent-frontmatter.ts's hasIsolationWorktree and
// setIsolationWorktree over a corpus of edge cases (line terminators, CRLF,
// a lone `\r`, the closing `---` mid-line, U+2028, JS whitespace vs NEL, a
// BOM, non-ASCII, the template's commented-out isolation line).
//
//   node rust/scripts/agent-frontmatter-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types`, twice, and each run
// imports the real TS module (it has no imports of its own); both
// recordings must agree byte for byte. Each row is `{ raw, has, on, off }`:
// `hasIsolationWorktree(raw)`, `setIsolationWorktree(raw, true)` and
// `setIsolationWorktree(raw, false)`. The file is ASCII: every other
// character is a \u escape.
//
// Written to
// rust/app/crates/claudius-agents-page/tests/fixtures/agent_frontmatter.json
// and replayed by app/crates/claudius-agents-page/tests/frontmatter.rs.
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const source = join(repo, "lib/client/agent-frontmatter.ts");
const out = join(rustDir, "app/crates/claudius-agents-page/tests/fixtures/agent_frontmatter.json");

if (!process.env.AGENT_FRONTMATTER_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const r = spawnSync(
      process.execPath,
      ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: repo,
        encoding: "utf8",
        maxBuffer: 1 << 24,
        env: { PATH: process.env.PATH, AGENT_FRONTMATTER_GOLDEN_CHILD: "1" },
      },
    );
    if (r.status !== 0) {
      process.stderr.write(r.stderr);
      process.exit(r.status ?? 1);
    }
    return r.stdout;
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  console.log(`wrote ${out.slice(repo.length + 1)} (stable): ${JSON.parse(runs[0]).length} rows`);
  process.exit(0);
}

const { hasIsolationWorktree, setIsolationWorktree } = await import(pathToFileURL(source).href);

// The head of the agent template (app/[workspaceId]/agents/page.tsx), whose
// commented-out `# isolation: worktree` line must not count as enabled.
const TEMPLATE_HEAD =
  "---\nname: my-agent\nmodel: x\n# isolation: worktree         # run the agent\n---\n\nYou are a focused subagent.\n";

const CORPUS = [
  // The TS unit test's inputs (tests/unit/agent-frontmatter-isolation.test.ts).
  "---\nname: a\nisolation: worktree\n---\nBody\n",
  "---\nname: a\n---\nBody\n",
  "no frontmatter here\n",
  "---\n# isolation: worktree\n---\n",
  "---\nisolation: none\n---\n",
  // Spacing around the value.
  "---\nisolation:worktree\n---\n",
  "---\nisolation:   worktree   \n---\n",
  "---\nisolation: worktree # comment\n---\n",
  "---\nisolation:\n  worktree\n---\n",
  // CRLF, and blocks the boundary regex doesn't take.
  "---\r\nname: a\r\nisolation: worktree\r\n---\r\nB\r\n",
  "---\nname: a\n----\nrest",
  "---\n---\n",
  "---\n\n---\nbody",
  "---\nisolation: worktree",
  "\ufeff---\nisolation: worktree\n---\n",
  "---\nname: a\n---",
  "---\nname: a\n---\rX",
  // Line terminators: U+2028 and a lone CR end a line for `m`, NEL doesn't;
  // NBSP and a BOM are JS whitespace for `\s`.
  "---\nname: a\u2028isolation: worktree\n---\n",
  "---\nname: a\risolation: worktree\n---\n",
  "---\nisolation: worktree\u00a0\n---\n",
  "---\nisolation: worktree\u0085\n---\n",
  "---\nisolation: worktree\ufeff\n---\n",
  "---\nisolation: worktreeX\n---\n",
  // Replacing and stripping in place.
  "---\nisolation: none\nname: a\n---\nB\n",
  "---\nname: a\nisolation: worktree\n---\nB\n",
  "---\nisolation: worktree\n---\nB\n",
  "---\nisolation: a\nisolation: b\n---\nB\n",
  "---\r\nisolation: x\r\nname: a\r\n---\r\nB",
  "---\nname: a\r\nmodel: b\n---\nB",
  "body\r\nmore",
  "",
  "---\nkey: v\n---\n---\nsecond\n---\n",
  "---\n  isolation: worktree\n---\n",
  "---\nname: a\n---\nisolation: worktree\n",
  "---\nisolation: worktree\r\n---\n",
  "---\nname: a\nisolation: worktree\r---\nB",
  "---\nisolation:\u2028worktree\n---\n",
  "---\nisolation: worktree\n\n---\nB",
  "---\nname: a\nisolation: x\r\rmore: y\n---\nB",
  "---\nisolation: x\u2028tail\n---\nB",
  "--\nname: a\n---\n",
  "---\r\rname: a\n---\n",
  // Non-ASCII, and the body after the block.
  "---\nname: \u00e9t\u00e9 \u{1F600}\nisolation: worktree\n---\n\u00fcber\n",
  "---\nname: a\n---\n\n",
  "---\nname: a\n---\r\n\r\nB",
  TEMPLATE_HEAD,
];

const seen = new Set();
const rows = CORPUS.map((raw) => {
  if (seen.has(raw)) throw new Error(`duplicate case ${JSON.stringify(raw)}`);
  seen.add(raw);
  return {
    raw,
    has: hasIsolationWorktree(raw),
    on: setIsolationWorktree(raw, true),
    off: setIsolationWorktree(raw, false),
  };
});

const ascii = (s) =>
  s.replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
process.stdout.write(ascii("[\n" + rows.map((r) => JSON.stringify(r)).join(",\n") + "\n]\n"));
