import { readSettings, type SettingsScope } from "./settings";
import { engineEnv } from "./engine-env";
import { effectiveAutoMemory } from "@/lib/shared/auto-memory-setting";

/**
 * Whether the engine runs auto memory for a project — the gate for the
 * CC 2.1.354 checks that read saved memories (the MEMORY.md load-limit
 * problem and the prompt audit's `memory` source). A project with auto
 * memory off has nothing loaded, so neither should warn about it.
 *
 * Off when `CLAUDE_CODE_DISABLE_AUTO_MEMORY` is truthy in the engine's env
 * (Claudius's process env plus user `settings.env`, see `engineEnv`), or when
 * the settings files resolve `autoMemoryEnabled` to `false` (local > project
 * > user, absent ⇒ on — `effectiveAutoMemory`). A settings file that doesn't
 * parse counts as setting nothing. The workspace record's own
 * `autoMemoryEnabled` isn't consulted: no session forwards it to the engine.
 *
 * `env` is injectable for tests.
 */
export async function isAutoMemoryEnabledFor(
  projectCwd: string,
  env?: Record<string, string | undefined>,
): Promise<boolean> {
  const e = env ?? (await engineEnv());
  const disabled = (e.CLAUDE_CODE_DISABLE_AUTO_MEMORY ?? "").toLowerCase().trim();
  if (["1", "true", "yes", "on"].includes(disabled)) return false;
  const scopes: { scope: SettingsScope; settings: object }[] = [];
  for (const scope of ["user", "project", "local"] as const) {
    try {
      scopes.push({ scope, settings: await readSettings(scope, projectCwd) });
    } catch {
      scopes.push({ scope, settings: {} });
    }
  }
  const local = scopes.find((s) => s.scope === "local")?.settings as Record<string, unknown> | undefined;
  return effectiveAutoMemory("local", scopes, local?.autoMemoryEnabled);
}

/**
 * Whether the CC 2.1.354 memory checks (the MEMORY.md load-limit problem and
 * the prompt audit's `memory` source) should read this project's memories:
 * auto memory is on AND neither the user nor the local scope moves it with
 * `autoMemoryDirectory`. The engine ignores that key in the checked-in
 * project `.claude/settings.json` ("Ignored if set in projectSettings … for
 * security", sdk.d.ts), so a project-scope value doesn't skip the checks.
 * Claudius reads memories from the default
 * `~/.claude/projects/<cwd>/memory` (`autoMemoryDir`); with a custom
 * directory the engine loads a different MEMORY.md, so a warning about the
 * default one would be about a file that isn't loaded. Skipped rather than
 * guessed.
 */
export async function autoMemoryChecksApply(
  projectCwd: string,
  env?: Record<string, string | undefined>,
): Promise<boolean> {
  if (!(await isAutoMemoryEnabledFor(projectCwd, env))) return false;
  for (const scope of ["user", "local"] as const) {
    let dir: unknown;
    try {
      dir = ((await readSettings(scope, projectCwd)) as Record<string, unknown>).autoMemoryDirectory;
    } catch {
      continue;
    }
    if (typeof dir === "string" && dir.trim()) return false;
  }
  return true;
}
