import { frontmatterError, frontmatterTooLarge, listAgents } from "./agents";
import { listSkills } from "./skills";
import { keybindingsPath, readKeybindings } from "./keybindings";
import { engineEnv } from "./engine-env";
import { otelEndpointNotices } from "@/lib/shared/telemetry-env";
import { memoryIndexLimitReason, memoryIndexLoadStatus } from "./auto-memory";
import { isAutoMemoryEnabledFor } from "./auto-memory-enabled";

/**
 * CC 2.1.327 parity — "Added a list in /status of broken agent, skill,
 * command and output style files, keybinding errors, …".
 *
 * Covers only what Claudius parses itself: agent `.md` and skill `SKILL.md`
 * frontmatter (user + project scope, via the same `listAgents`/`listSkills`
 * the Agents and Skills pages use) and `~/.claude/keybindings.json`. Command
 * files are read only as plain text by the prompt audit (no frontmatter
 * parse), and Claudius has no output-style file reader, so neither is
 * checked. Sandbox availability, hook matchers and ignored permission
 * settings are engine knowledge Claudius can't compute.
 *
 * CC 2.1.328 adds the engine's OpenTelemetry no-endpoint notice
 * (`kind: "telemetry"`, see `otelEndpointNotices`), so /status counts it
 * and /doctor lists it in the same section.
 *
 * CC 2.1.354 adds `kind: "memory"` — a project's auto-memory MEMORY.md over
 * the engine's 200-line / 25KB load limit (see `memoryIndexLoadStatus`), one
 * per project workspace with auto memory on. /status shows its text when it's
 * the overlay's own project; the chat's start-up notice fetches it per
 * workspace (`?workspaceId=…&kind=memory`).
 *
 * Shared by `GET /api/doctor` (the "Config files" section) and the light
 * `GET /api/doctor/files` the /status overlay polls, so the two never
 * disagree about what counts as a problem.
 */

export type ConfigFileKind = "agent" | "skill" | "keybindings" | "telemetry" | "memory";

export type ConfigFileProblem = {
  kind: ConfigFileKind;
  scope: "user" | "project";
  /** Agent/skill name, "keybindings.json", "OpenTelemetry", or "MEMORY.md". */
  name: string;
  /** The file, or for `telemetry` the dedupe key `env:OpenTelemetry`. */
  path: string;
  reason: string;
  /** Set for project-scope files: the workspace whose `.claude/` holds it. */
  workspace?: { id: string; name: string };
  /** `memory` only: the project root the MEMORY.md belongs to, so /status can match its own cwd. */
  projectRoot?: string;
};

export type ConfigFileWorkspace = {
  id: string;
  name: string;
  rootPath: string;
  /** Absent ⇒ "project" (the workspace store's default). */
  kind?: string;
};

/**
 * CC 2.1.354 — the over-limit MEMORY.md problem for one project workspace, or
 * null when it's within both limits, absent, unreadable, or auto memory is
 * off there (nothing is loaded, so nothing to warn about).
 */
export async function memoryIndexProblem(
  ws: ConfigFileWorkspace,
  env?: Record<string, string | undefined>,
): Promise<ConfigFileProblem | null> {
  if ((ws.kind ?? "project") !== "project") return null;
  try {
    if (!(await isAutoMemoryEnabledFor(ws.rootPath, env))) return null;
    const status = await memoryIndexLoadStatus(ws.rootPath);
    const reason = memoryIndexLimitReason(status);
    if (!status || !reason) return null;
    return {
      kind: "memory",
      scope: "project",
      name: "MEMORY.md",
      path: status.path,
      reason,
      workspace: { id: ws.id, name: ws.name },
      projectRoot: ws.rootPath,
    };
  } catch {
    return null;
  }
}

/** Agent and skill files in one scope whose frontmatter won't parse. */
export async function scopeFileProblems(
  scope: "user" | "project",
  projectCwd: string,
  workspace?: { id: string; name: string },
): Promise<ConfigFileProblem[]> {
  const out: ConfigFileProblem[] = [];
  // Each lister rethrows non-ENOENT readdir errors (EACCES, ENOTDIR) — one
  // unreadable directory must not take the whole report down.
  // CC 2.1.340 — the engine skips a project file whose frontmatter is over
  // 64 KB (user-scope files still load), so name it like a broken one.
  const problemOf = (raw: string) =>
    frontmatterError(raw) ?? (scope === "project" ? frontmatterTooLarge(raw) : null);
  const agents = await listAgents(scope, projectCwd).catch(() => []);
  for (const a of agents) {
    const reason = problemOf(a.raw);
    if (reason) out.push({ kind: "agent", scope, name: a.name, path: a.path, reason, workspace });
  }
  const skills = await listSkills(scope, projectCwd).catch(() => []);
  for (const s of skills) {
    const reason = problemOf(s.raw);
    if (reason) out.push({ kind: "skill", scope, name: s.name, path: s.path, reason, workspace });
  }
  return out;
}

/** `~/.claude/keybindings.json` problem, or null when it's fine or absent. */
export async function keybindingsProblem(): Promise<ConfigFileProblem | null> {
  try {
    const { path, exists, data } = await readKeybindings();
    if (!exists) return null;
    if (data === null || typeof data !== "object" || Array.isArray(data)) {
      return { kind: "keybindings", scope: "user", name: "keybindings.json", path, reason: "Expected a JSON object" };
    }
    return null;
  } catch (err) {
    const reason = (err instanceof Error ? err.message : String(err)).split("\n")[0].trim() || "Unreadable file";
    return { kind: "keybindings", scope: "user", name: "keybindings.json", path: keybindingsPath(), reason };
  }
}

/**
 * CC 2.1.328 — the env the engine checks its OpenTelemetry exporters
 * against: Claudius's process env (what `buildQueryEnv` forwards) with the
 * user-scope `settings.env` applied on top, as the engine applies it.
 * Project and local scopes are left out — the engine ignores OTEL keys there
 * (the 2.1.282 doctor check flags them). See `engineEnv`.
 */
export function telemetryEnv(): Promise<Record<string, string | undefined>> {
  return engineEnv();
}

/**
 * Every problem across the user scope, keybindings.json, and the project
 * scope of each given workspace. Deduped by path — a workspace rooted at
 * `$HOME` has the same `.claude/agents` as the user scope.
 *
 * `opts.env` (from {@link telemetryEnv}) adds the OpenTelemetry notice; it's
 * injected rather than read here so a caller's tests don't see the real env.
 */
export async function listConfigFileProblems(
  workspaces: ConfigFileWorkspace[],
  opts: { env?: Record<string, string | undefined>; only?: "memory" } = {},
): Promise<ConfigFileProblem[]> {
  const all: ConfigFileProblem[] = [];
  if (opts.only === "memory") {
    for (const ws of workspaces) {
      const p = await memoryIndexProblem(ws, opts.env);
      if (p) all.push(p);
    }
    return all;
  }
  if (opts.env) {
    for (const reason of otelEndpointNotices(opts.env)) {
      all.push({ kind: "telemetry", scope: "user", name: "OpenTelemetry", path: "env:OpenTelemetry", reason });
    }
  }
  // User-scope dirs ignore the cwd argument.
  all.push(...(await scopeFileProblems("user", "")));
  const kb = await keybindingsProblem();
  if (kb) all.push(kb);
  for (const ws of workspaces) {
    all.push(...(await scopeFileProblems("project", ws.rootPath, { id: ws.id, name: ws.name })));
    const memory = await memoryIndexProblem(ws, opts.env);
    if (memory) all.push(memory);
  }
  const seen = new Set<string>();
  return all.filter((p) => (seen.has(p.path) ? false : (seen.add(p.path), true)));
}

export type ConfigFileCheck = {
  id: string;
  label: string;
  status: "ok" | "warn";
  detail: string;
  link?: { href: string; label: string };
  category: "config-files";
};

function problemLink(p: ConfigFileProblem): { href: string; label: string } {
  if (p.kind === "keybindings") return { href: "/keybindings", label: "Open Keybindings" };
  if (p.kind === "telemetry") return { href: "/settings", label: "Open Settings → Environment" };
  if (p.kind === "memory") {
    return { href: p.workspace ? `/${p.workspace.id}/memory` : "/memory", label: "Open Memory" };
  }
  const page = p.kind === "agent" ? "agents" : "skills";
  const label = p.kind === "agent" ? "Open Agents" : "Open Skills";
  return { href: p.workspace ? `/${p.workspace.id}/${page}` : `/${page}`, label };
}

/**
 * Doctor checks for a problem list: one warn per broken file, plus an ok
 * row for whichever of "Agent and skill files" / "keybindings.json" is clean
 * so the section never looks empty.
 */
export function configFileChecks(problems: ConfigFileProblem[]): ConfigFileCheck[] {
  const checks: ConfigFileCheck[] = problems.map((p) => {
    if (p.kind === "telemetry") {
      // CC 2.1.328 — the engine's notice, verbatim.
      return {
        id: "config-file:telemetry",
        label: "OpenTelemetry exporter has no endpoint",
        status: "warn",
        detail: p.reason,
        link: problemLink(p),
        category: "config-files",
      };
    }
    if (p.kind === "memory") {
      // CC 2.1.354 — MEMORY.md over the engine's load limit.
      return {
        id: `config-file:memory:${p.workspace?.id ?? "user"}`,
        label: `MEMORY.md over its load limit — ${p.workspace?.name ?? "user"}`,
        status: "warn",
        detail: `${p.path} — ${p.reason}`,
        link: problemLink(p),
        category: "config-files",
      };
    }
    const where = p.workspace ? p.workspace.name : "user";
    const what = p.kind === "agent" ? "Broken agent" : p.kind === "skill" ? "Broken skill" : "Broken keybindings.json";
    return {
      id: `config-file:${p.kind}:${p.workspace?.id ?? "user"}:${p.name}`,
      label: p.kind === "keybindings" ? what : `${what} — ${p.name} (${where})`,
      status: "warn",
      detail: `${p.path} — ${p.reason}`,
      link: problemLink(p),
      category: "config-files",
    };
  });
  if (!problems.some((p) => p.kind === "agent" || p.kind === "skill")) {
    checks.push({
      id: "config-file:agents-skills",
      label: "Agent and skill files",
      status: "ok",
      detail: "No broken agent or skill files found.",
      category: "config-files",
    });
  }
  if (!problems.some((p) => p.kind === "keybindings")) {
    checks.push({
      id: "config-file:keybindings",
      label: "keybindings.json",
      status: "ok",
      detail: "No keybinding errors found.",
      category: "config-files",
    });
  }
  return checks;
}
