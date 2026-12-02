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
 */
export function userClaudeDir(): string {
  const override = process.env.CLAUDE_CONFIG_DIR;
  if (override && override.trim().length > 0) return resolve(override);
  return join(homedir(), ".claude");
}
