import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

/**
 * The user's Claude config dir — what the engine reads user-level files
 * (CLAUDE.md, settings, …) from when Claudius spawns it with no account
 * profile active, since `buildQueryEnv` passes the host env (including
 * `CLAUDE_CONFIG_DIR`) straight through.
 *
 * CC 2.1.334 parity — "Fixed /memory naming ~/.claude/CLAUDE.md when
 * CLAUDE_CONFIG_DIR points elsewhere."
 *
 * Read at call time (never cached at module load) so tests and env changes
 * take effect. Empty / whitespace-only values count as unset, matching the
 * engine's own fallback to `~/.claude`.
 *
 * CC 2.1.347 parity — "Changed (breaking) CLAUDE_CONFIG_DIR: when it's set,
 * ~/.claude instructions stop loading … link its rules to ~/.claude/rules".
 * User rules (`rulesDir("user")` in rules.ts → `<this dir>/rules`) follow it
 * too, so the Memory page and /doctor list the rules the engine loads.
 *
 * Scope: only the Memory page's user CLAUDE.md and user rules (plus /doctor's
 * rule-size check, which reads them through rules.ts) use this. The account-profile
 * mirror (`realClaudeDir` in accounts-store.ts) and the other Claudius
 * readers of `~/.claude` (settings, agents, skills, projects/) still use the
 * default dir; switching the mirror would re-point every profile's
 * `projects/`, settings and agents away from where Claudius reads them.
 */
export function userClaudeDir(): string {
  const override = process.env.CLAUDE_CONFIG_DIR;
  if (override && override.trim().length > 0) return resolve(override);
  return join(homedir(), ".claude");
}

async function realOrResolved(p: string): Promise<string> {
  try {
    return await fs.realpath(p);
  } catch {
    return resolve(p);
  }
}

/**
 * CC 2.1.349 parity — "[VSCode] Added a one-time notice when
 * ~/.claude/CLAUDE.md no longer loads because CLAUDE_CONFIG_DIR is set".
 *
 * Since CC 2.1.347 the engine stops loading `~/.claude` instructions when
 * `CLAUDE_CONFIG_DIR` points elsewhere. The Memory page already follows the
 * override (it shows `<override>/CLAUDE.md`), but nothing told the user that
 * the files still sitting in `~/.claude` are now ignored. Returns the
 * `~`-relative labels of those stranded files (`~/.claude/CLAUDE.md`,
 * `~/.claude/rules/`), or `[]` when the override is unset, resolves to the
 * same folder (also through a symlink), or there's nothing left behind.
 * Constant paths only — no user input reaches `fs` here.
 */
export async function strandedDefaultInstructions(): Promise<string[]> {
  const override = process.env.CLAUDE_CONFIG_DIR;
  if (!override || override.trim().length === 0) return [];
  const defaultDir = join(homedir(), ".claude");
  const overrideDir = userClaudeDir();
  if ((await realOrResolved(overrideDir)) === (await realOrResolved(defaultDir))) return [];
  // A file the user already linked (or copied the link of) into the override
  // folder loads again — following the notice's own advice must clear it.
  const linked = async (name: string) =>
    (await realOrResolved(join(overrideDir, name))) === (await realOrResolved(join(defaultDir, name)));

  const out: string[] = [];
  try {
    const st = await fs.stat(join(defaultDir, "CLAUDE.md"));
    if (st.isFile() && !(await linked("CLAUDE.md"))) out.push("~/.claude/CLAUDE.md");
  } catch {
    // missing — nothing stranded
  }
  try {
    const entries = await fs.readdir(join(defaultDir, "rules"), { recursive: true });
    if (entries.some((e) => String(e).toLowerCase().endsWith(".md")) && !(await linked("rules"))) {
      out.push("~/.claude/rules/");
    }
  } catch {
    // missing — nothing stranded
  }
  return out;
}
