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
