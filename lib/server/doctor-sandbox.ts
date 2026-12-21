import { homedir } from "node:os";
import { resolveSettings } from "@anthropic-ai/claude-agent-sdk";
import { pathFor, readSettings } from "./settings";
import { listWorkspaces } from "./workspaces-store";

/**
 * CC 2.1.353 parity — "Added `claude doctor` warnings on macOS and Linux for
 * Windows-style sandbox paths in your own settings, and for a managed
 * `sandbox.enabled: false` that turns off your own sandbox setting".
 *
 * Claudius ports `claude doctor` as `GET /api/doctor` (the /doctor page), so
 * both warnings are rows there. "Your own settings" are the files a person
 * edits: user settings, plus each project workspace's `.claude/settings.json`
 * and `.claude/settings.local.json`. Wording follows the bundled CLI's.
 *
 * Pure helpers are exported for unit tests; {@link sandboxDoctorChecks} does
 * the reads and never throws.
 */

export type SandboxDoctorCheck = {
  id: string;
  label: string;
  status: "warn";
  detail: string;
};

/** A settings file someone edits, and what it holds. */
export type OwnSettingsFile = { file: string; settings: Record<string, unknown> };

/** `C:\…`, `C:/…` or a UNC `\\server\share` path. */
const WINDOWS_PATH = /^(?:[A-Za-z]:[\\/]|\\\\)/;

/**
 * Path-list keys of `sandbox.filesystem` (legacy string lists and rule lists).
 * CC 2.1.354 — "Added `sandbox.filesystem.ask`": a third rule list, same
 * entry shapes as `allow` / `deny`.
 */
const FS_STRING_LISTS = ["allowWrite", "denyWrite", "allowRead", "denyRead"] as const;
const FS_RULE_LISTS = ["allow", "ask", "deny"] as const;

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

/** Every Windows-style path in a settings object's `sandbox.filesystem` rules. */
export function windowsStyleSandboxPaths(settings: unknown): string[] {
  const fsRules = asRecord(asRecord(asRecord(settings)?.sandbox)?.filesystem);
  if (!fsRules) return [];
  const out: string[] = [];
  const consider = (p: unknown) => {
    if (typeof p === "string" && WINDOWS_PATH.test(p)) out.push(p);
  };
  for (const key of FS_STRING_LISTS) {
    const list = fsRules[key];
    if (Array.isArray(list)) list.forEach(consider);
  }
  for (const key of FS_RULE_LISTS) {
    const list = fsRules[key];
    if (!Array.isArray(list)) continue;
    for (const entry of list) {
      if (typeof entry === "string") {
        consider(entry);
        continue;
      }
      const path = asRecord(entry)?.path;
      if (Array.isArray(path)) path.forEach(consider);
      else consider(path);
    }
  }
  return out;
}

/** The Windows-paths row, or null when no own settings file has one. */
export function windowsSandboxPathsCheck(files: readonly OwnSettingsFile[]): SandboxDoctorCheck | null {
  const hits = files
    .map((f) => ({ file: f.file, paths: windowsStyleSandboxPaths(f.settings) }))
    .filter((h) => h.paths.length > 0);
  if (hits.length === 0) return null;
  const listed = hits.map((h) => `${h.paths.join(", ")} (in ${h.file})`).join("; ");
  return {
    id: "sandbox-windows-paths",
    label: "Sandbox paths",
    status: "warn",
    detail:
      `Sandbox paths written for Windows name no folder on this computer: ${listed}. ` +
      `Write them as paths on this computer, such as ~/project or /Users/you/project.`,
  };
}

/**
 * The managed-off row: managed settings set `sandbox.enabled: false` while
 * one of your own files sets it to `true`, which then does nothing.
 *
 * Claudius adds its own source: the workspace settings page's sandbox toggle
 * (`defaults.sandboxEnabled`), which the session forwards as
 * `sandbox.enabled: true` and which a managed `false` overrides the same way.
 * `sandboxWorkspaces` names the workspaces with it on.
 */
export function managedSandboxOffCheck(
  managedEnabled: unknown,
  files: readonly OwnSettingsFile[],
  sandboxWorkspaces: readonly string[] = [],
): SandboxDoctorCheck | null {
  if (managedEnabled !== false) return null;
  const on = files.filter((f) => asRecord(f.settings.sandbox)?.enabled === true).map((f) => f.file);
  if (on.length === 0 && sandboxWorkspaces.length === 0) return null;
  const parts: string[] = [];
  if (on.length > 0) parts.push(`sandbox.enabled: true in ${on.join(", ")}`);
  if (sandboxWorkspaces.length > 0) {
    const names = sandboxWorkspaces.map((n) => `"${n}"`).join(", ");
    parts.push(`the sandbox setting of workspace${sandboxWorkspaces.length === 1 ? "" : "s"} ${names}`);
  }
  const stop = [
    on.length > 0 ? "removing sandbox.enabled from your own settings" : null,
    sandboxWorkspaces.length > 0 ? "turning the sandbox off in workspace settings" : null,
  ]
    .filter(Boolean)
    .join(" and ");
  return {
    id: "sandbox-managed-off",
    label: "Sandbox",
    status: "warn",
    detail:
      `Managed settings turn the sandbox off, so ${parts.join(" and ")} ${parts.length > 1 ? "have" : "has"} no effect. ` +
      `Your admin can remove sandbox.enabled from managed settings, which leaves the choice to each person. ` +
      `${stop.charAt(0).toUpperCase()}${stop.slice(1)} stops this warning.`,
  };
}

/** `sandbox.enabled` from the managed tier, or undefined. Best-effort. */
async function managedSandboxEnabled(): Promise<unknown> {
  try {
    const resolved = await resolveSettings({ cwd: homedir() });
    for (let i = resolved.sources.length - 1; i >= 0; i--) {
      const src = resolved.sources[i];
      if (src?.source !== "managed") continue;
      const enabled = asRecord(asRecord(src.settings)?.sandbox)?.enabled;
      if (enabled !== undefined) return enabled;
    }
  } catch {
    // resolveSettings is alpha / may be unavailable — no managed value.
  }
  return undefined;
}

/**
 * User settings plus each project workspace's project and local files, and
 * the names of workspaces whose own sandbox setting is on.
 */
async function ownSandboxSources(): Promise<{ files: OwnSettingsFile[]; sandboxWorkspaces: string[] }> {
  const out: OwnSettingsFile[] = [];
  const sandboxWorkspaces: string[] = [];
  const seen = new Set<string>();
  const add = async (scope: "user" | "project" | "local", cwd: string) => {
    const file = pathFor(scope, cwd);
    if (seen.has(file)) return;
    seen.add(file);
    try {
      out.push({ file, settings: (await readSettings(scope, cwd)) as Record<string, unknown> });
    } catch {
      // unreadable — the config-files checks report broken JSON separately.
    }
  };
  await add("user", "");
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>> = [];
  try {
    workspaces = await listWorkspaces();
  } catch {
    // no workspace list — user settings only.
  }
  for (const ws of workspaces) {
    if (ws.defaults?.sandboxEnabled === true) sandboxWorkspaces.push(ws.name);
    if ((ws.kind ?? "project") !== "project") continue;
    await add("project", ws.rootPath);
    await add("local", ws.rootPath);
  }
  return { files: out, sandboxWorkspaces };
}

/** Both rows, macOS and Linux only (as in Claude Code). Never throws. */
export async function sandboxDoctorChecks(platform: NodeJS.Platform = process.platform): Promise<SandboxDoctorCheck[]> {
  if (platform === "win32") return [];
  try {
    const [{ files, sandboxWorkspaces }, managedEnabled] = await Promise.all([
      ownSandboxSources(),
      managedSandboxEnabled(),
    ]);
    return [
      windowsSandboxPathsCheck(files),
      managedSandboxOffCheck(managedEnabled, files, sandboxWorkspaces),
    ].filter(
      (c): c is SandboxDoctorCheck => c !== null,
    );
  } catch {
    return [];
  }
}
