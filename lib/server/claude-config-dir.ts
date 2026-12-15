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
