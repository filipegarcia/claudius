import { NextResponse } from "next/server";
import { promises as fs, constants as fsConstants } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { listWorkspaces } from "@/lib/server/workspaces-store";
import { resolveHierarchy } from "@/lib/server/claudemd";
import { readSettings } from "@/lib/server/settings";
import { listRules, readRule } from "@/lib/server/rules";
import { ignoredAttachmentsEnvKeys, ignoredTelemetryEnvKeys } from "@/lib/shared/telemetry-env";
import {
  auditWorkspacePrompts,
  type PromptAuditFinding,
  type PromptAuditStalePath,
  type PromptAuditStaleCommand,
  type PromptAuditContradiction,
} from "@/lib/server/prompt-audit";
import { configFileChecks, listConfigFileProblems, telemetryEnv } from "@/lib/server/config-file-problems";
import { macosDoctorChecks } from "@/lib/server/doctor-macos";
import { sandboxDoctorChecks } from "@/lib/server/doctor-sandbox";
import { configDirTilde } from "@/lib/server/claude-config-dir";
import { getActiveProfile } from "@/lib/server/accounts-store";
import { engineEnv } from "@/lib/server/engine-env";
import { promptCachingOff, promptCachingOffDetail } from "@/lib/shared/prompt-caching-env";

const execFileP = promisify(execFile);

export const runtime = "nodejs";

type Status = "ok" | "warn" | "fail";

type Check = {
  id: string;
  label: string;
  status: Status;
  detail?: string;
  /**
   * True when this check has a corresponding `POST /api/doctor/fix` action
   * (see that route for the fixed allowlist of ids). Only offered for checks
   * that are pure, local, non-destructive filesystem fixes against fixed
   * paths derived from `homedir()` — never for auth, package installs, or
   * anything that would require running an external command.
   */
  fixable?: boolean;
  /**
   * Optional navigation affordance for checks that need a human/model
   * judgment call rather than a mechanical fix (see `claudeMdSizeChecks`
   * below) — the Doctor page renders this as a link button instead of a
   * "Fix" button.
   */
  link?: { href: string; label: string };
  /**
   * CC 2.1.283 parity — tags the `/doctor prompt-audit` checks so the
   * Doctor page can group them under their own section and the
   * `/doctor prompt-audit` slash-command deep link (`?section=prompt-audit`)
   * has something stable to scroll to, independent of the general
   * environment checks above.
   *
   * CC 2.1.327 parity — `config-files` tags the broken agent/skill file and
   * keybindings.json checks (see `lib/server/config-file-problems.ts`), shown
   * in their own "Config files" section that /status links to.
   */
  category?: "prompt-audit" | "config-files";
};

/**
 * CC 2.1.206 parity: "/doctor ... proposes trimming checked-in CLAUDE.md
 * files by cutting content Claude could derive from the codebase." Upstream
 * does this with a model call inside an interactive session; this route is a
 * fast, deterministic, session-less GET probe (every other check here is a
 * sync/fs heuristic), so trimming which lines to cut isn't something to do
 * here — instead we flag checked-in CLAUDE.md files that have grown past a
 * size where that kind of review is worth doing, and link to the existing
 * per-workspace Memory editor where a human (or a chat turn) can actually
 * do the trim.
 *
 * 300 lines is a Claudius-chosen heuristic, not scraped from upstream —
 * upstream's own version is that in-session model call proposing specific
 * cuts, not a fixed line count, and a no-session diagnostic like this has no
 * model call to substitute. Flagged in the run-notes risk section for
 * review.
 */
const CLAUDE_MD_TRIM_THRESHOLD_LINES = 300;

async function claudeMdSizeChecks(): Promise<Check[]> {
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>>;
  try {
    workspaces = await listWorkspaces();
  } catch {
    return [];
  }

  const checks: Check[] = [];
  for (const ws of workspaces) {
    // Skip "customization" workspaces (Claudius's own dogfood/demo
    // workspaces, not a user's project) — CLAUDE.md size only matters for
    // real project checkouts. `kind` is absent on older records, which
    // `?? "project"` treats as a project (matches the store's own
    // documented default).
    if ((ws.kind ?? "project") !== "project") continue;

    // CC 2.1.281 (H2) — count the COMBINED instruction context, not just the
    // raw project CLAUDE.md files: resolve `@`-imports inline and include the
    // user/project/project-claude/local scopes (via resolveHierarchy) plus the
    // `.claude/rules` files (user + project). This matches the large-CLAUDE.md
    // notice upstream, which sums all instruction files together.
    const contents: string[] = [];
    let sourceCount = 0;
    const hierarchy = await resolveHierarchy(ws.rootPath);
    for (const sc of hierarchy.scopes) {
      if (!sc.exists) continue;
      sourceCount += 1; // the scope file itself; its @-imports fold into it
      for (const seg of sc.segments) contents.push(seg.content);
    }
    for (const scope of ["project", "user"] as const) {
      let ruleFiles;
      try {
        ruleFiles = await listRules(scope, ws.rootPath);
      } catch {
        continue;
      }
      for (const rf of ruleFiles) {
        // CC 2.1.345 — one unreadable rule (e.g. a link to a chmod-000 file →
        // EACCES) must not reject the whole GET /api/doctor nor drop the
        // other rules from the size count: skip just that file.
        let c: string | null;
        try {
          c = await readRule(scope, rf.name, ws.rootPath);
        } catch {
          continue;
        }
        if (c != null) {
          contents.push(c);
          sourceCount += 1;
        }
      }
    }
    if (contents.length === 0) continue;

    // `.split("\n").length` overcounts by one for the (near-universal) case
    // of a trailing newline — subtract it so a file with exactly N lines
    // and a trailing "\n" reports N, not N+1, matching `wc -l`.
    const lineCount = (content: string): number => {
      const parts = content.split("\n").length;
      return content.endsWith("\n") ? parts - 1 : parts;
    };
    const totalLines = contents.reduce((n, c) => n + lineCount(c), 0);
    if (totalLines <= CLAUDE_MD_TRIM_THRESHOLD_LINES) continue;

    const totalBytes = contents.reduce((n, c) => n + Buffer.byteLength(c, "utf8"), 0);
    checks.push({
      id: `claude-md-size:${ws.id}`,
      label: `CLAUDE.md size — ${ws.name}`,
      status: "warn",
      detail:
        `${totalLines} lines (~${Math.round(totalBytes / 1024)} KB) across ${sourceCount} ` +
        `instruction file${sourceCount > 1 ? "s" : ""} (CLAUDE.md scopes incl. @-imports and ` +
        `.claude/rules) — Claude can usually re-derive routine info (file layout, tech stack, ` +
        `build commands) from the codebase itself; consider trimming content it doesn't need ` +
        `spelled out, or moving procedures into a skill.`,
      link: { href: `/${ws.id}/memory`, label: "Review in Memory" },
    });
  }
  return checks;
}

/**
 * CC 2.1.283 parity — "Added `/doctor prompt-audit` (also `/checkup
 * prompt-audit`) to audit your CLAUDE.md files, skills, agents and commands
 * for prompting patterns written for older models." One check per project
 * workspace that has at least one CLAUDE.md/skill/agent/command source —
 * `ok` (green) when nothing stale is found, `warn` otherwise — unlike
 * `claudeMdSizeChecks` above (which stays silent below its threshold), so
 * the `/doctor prompt-audit` deep link always has something to land on
 * rather than looking broken for a clean workspace.
 */
/**
 * "Review in Memory" only makes sense when at least one finding came from a
 * CLAUDE.md source — a workspace whose only stale prompting lives in a skill
 * or agent should link to the editor that actually owns that file, not the
 * unrelated Memory page. CLAUDE.md takes priority when it's present at all,
 * matching the "leads the report" ordering above. Commands have no dedicated
 * Claudius browser yet (`.claude/commands/*.md` is SDK-loaded, file-only —
 * see `lib/server/prompt-audit.ts`), so a commands-only finding gets no link.
 *
 * CC 2.1.354 — saved memories (`memory` sources) live on the same Memory
 * page, so they link there too, after CLAUDE.md.
 */
function pickPromptAuditLink(
  workspaceId: string,
  findings: PromptAuditFinding[],
  stalePaths: PromptAuditStalePath[],
  staleCommands: PromptAuditStaleCommand[],
  contradictions: PromptAuditContradiction[],
): { href: string; label: string } | undefined {
  const kinds = new Set([
    ...findings.map((x) => x.source.kind),
    ...stalePaths.map((x) => x.source.kind),
    ...staleCommands.map((x) => x.source.kind),
    ...contradictions.flatMap((x) => x.sources.map((s) => s.kind)),
  ]);
  if (kinds.has("claude-md") || kinds.has("memory")) {
    return { href: `/${workspaceId}/memory`, label: "Review in Memory" };
  }
  if (kinds.has("skill")) return { href: `/${workspaceId}/skills`, label: "Review in Skills" };
  if (kinds.has("agent")) return { href: `/${workspaceId}/agents`, label: "Review in Agents" };
  return undefined;
}

async function promptAuditChecks(): Promise<Check[]> {
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>>;
  try {
    workspaces = await listWorkspaces();
  } catch {
    return [];
  }

  const checks: Check[] = [];
  for (const ws of workspaces) {
    if ((ws.kind ?? "project") !== "project") continue;

    let report: Awaited<ReturnType<typeof auditWorkspacePrompts>>;
    try {
      report = await auditWorkspacePrompts(ws.rootPath);
    } catch {
      continue;
    }
    if (!report.hadSources) continue;

    const { findings, stalePaths, staleCommands, contradictions } = report;
    if (
      findings.length === 0 &&
      stalePaths.length === 0 &&
      staleCommands.length === 0 &&
      contradictions.length === 0
    ) {
      checks.push({
        id: `prompt-audit:${ws.id}`,
        label: `Prompt audit — ${ws.name}`,
        status: "ok",
        detail: "No broken references, contradicting instructions, or stale prompting patterns found.",
        category: "prompt-audit",
      });
      continue;
    }

    // CC 2.1.283: "stale paths, stale commands and contradicting instruction
    // files now lead the report" — in that order, ahead of the older-model
    // prompting patterns, in both the summary and the examples.
    const parts: string[] = [];
    if (stalePaths.length > 0) {
      parts.push(`${stalePaths.length} path reference${stalePaths.length === 1 ? "" : "s"} to a missing file`);
    }
    if (staleCommands.length > 0) {
      parts.push(`${staleCommands.length} reference${staleCommands.length === 1 ? "" : "s"} to an unknown /command`);
    }
    if (contradictions.length > 0) {
      parts.push(`${contradictions.length} contradicting instruction${contradictions.length === 1 ? "" : "s"}`);
    }
    // CC 2.1.354 — writing-style rules aren't "stale" (they hurt any model),
    // so they're counted under their own name.
    const writingStyle = findings.filter((f) => f.pattern === "writing-style").length;
    const stale = findings.length - writingStyle;
    if (writingStyle > 0) {
      parts.push(
        `${writingStyle} writing-style rule${writingStyle === 1 ? " that makes" : "s that make"} Claude's writing worse`,
      );
    }
    if (stale > 0) {
      parts.push(`${stale} stale prompting pattern${stale === 1 ? "" : "s"}`);
    }
    const examples = [
      ...stalePaths.slice(0, 2).map((p) => `${p.source.kind}:${p.source.name} — references missing \`${p.path}\``),
      ...staleCommands.slice(0, 2).map((c) => `${c.source.kind}:${c.source.name} — unknown command \`/${c.command}\``),
      ...contradictions.slice(0, 2).map((c) => `\`${c.token}\` — contradicting directives across ${c.sources.map((s) => `${s.kind}:${s.name}`).join(" vs ")}`),
      ...findings.slice(0, 2).map((f) => `${f.source.kind}:${f.source.name} — ${f.note} ("${f.snippet}")`),
    ];
    checks.push({
      id: `prompt-audit:${ws.id}`,
      label: `Prompt audit — ${ws.name}`,
      status: "warn",
      detail: `${parts.join(" · ")}. ${examples.join("; ")}`,
      link: pickPromptAuditLink(ws.id, findings, stalePaths, staleCommands, contradictions),
      category: "prompt-audit",
    });
  }
  return checks;
}

/**
 * CC 2.1.282 (H13) — flag OpenTelemetry env vars set in a workspace's project
 * or local settings. The engine ignores telemetry export/content vars at those
 * scopes (only user/managed are honored), so one set there is silently inert —
 * the doctor says so, pointing at the user-scope env editor instead.
 *
 * CC 2.1.290 — same for `CLAUDE_CODE_DISABLE_ATTACHMENTS`, which a
 * repository's settings can no longer set. Claudius passes only its own
 * process env to the CLI (`buildQueryEnv`), so a project-scope value reaches
 * the engine solely through settings.json — where it is now ignored.
 */
async function ignoredProjectEnvChecks(): Promise<Check[]> {
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>>;
  try {
    workspaces = await listWorkspaces();
  } catch {
    return [];
  }
  const checks: Check[] = [];
  for (const ws of workspaces) {
    if ((ws.kind ?? "project") !== "project") continue;
    const ignored = new Set<string>();
    const attachments = new Set<string>();
    for (const scope of ["project", "local"] as const) {
      try {
        const settings = await readSettings(scope, ws.rootPath);
        const env = settings.env as Record<string, string> | undefined;
        for (const k of ignoredTelemetryEnvKeys(env)) ignored.add(k);
        for (const k of ignoredAttachmentsEnvKeys(env)) attachments.add(k);
      } catch {
        // best-effort — a settings read failure shouldn't block the doctor.
      }
    }
    if (ignored.size > 0) {
      const keys = [...ignored].sort();
      checks.push({
        id: `telemetry-env:${ws.id}`,
        label: `Ignored telemetry env — ${ws.name}`,
        status: "warn",
        detail:
          `${keys.length} telemetry env var${keys.length === 1 ? "" : "s"} (${keys.join(", ")}) ` +
          `set in this workspace's project/local settings are IGNORED — Claude Code only honors ` +
          `telemetry export/content vars from user or managed settings. Move them to your user-scope ` +
          `env for them to take effect.`,
        link: { href: `/settings`, label: "Open Settings → Environment" },
      });
    }
    if (attachments.size > 0) {
      checks.push({
        id: `attachments-env:${ws.id}`,
        label: `Ignored attachments env — ${ws.name}`,
        status: "warn",
        detail:
          `${[...attachments].sort().join(", ")} is set in this workspace's project/local settings, ` +
          `which Claude Code ignores since 2.1.290 — a repository's settings can no longer turn ` +
          `attachments off. Set it in your user-scope env (or your shell) for it to take effect.`,
        link: { href: `/settings`, label: "Open Settings → Environment" },
      });
    }
  }
  return checks;
}

/**
 * CC 2.1.327 parity — broken agent/skill frontmatter and keybindings.json
 * errors, across every workspace. Unlike the checks above this doesn't skip
 * customization workspaces: the engine loads their agents and skills too.
 */
async function configFilesChecks(): Promise<Check[]> {
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>>;
  try {
    workspaces = await listWorkspaces();
  } catch {
    workspaces = [];
  }
  // CC 2.1.328 — plus the OpenTelemetry no-endpoint notice.
  return configFileChecks(await listConfigFileProblems(workspaces, { env: await telemetryEnv() }));
}

async function exists(path: string): Promise<boolean> {
  try {
    await fs.access(path);
    return true;
  } catch {
    return false;
  }
}

async function writable(path: string): Promise<boolean> {
  try {
    await fs.access(path, fsConstants.W_OK);
    return true;
  } catch {
    return false;
  }
}

async function gitVersion(): Promise<string | null> {
  try {
    const { stdout } = await execFileP("git", ["--version"], { timeout: 1500 });
    return stdout.trim();
  } catch {
    return null;
  }
}

export async function GET() {
  const checks: Check[] = [];

  // CC 2.1.352 parity — fseventsd memory + shell start time (darwin only;
  // [] elsewhere). Started first so `top -l 1` (~1 s) and the shell timings
  // overlap the checks below instead of adding to them. Never breaks /doctor.
  const macosP = macosDoctorChecks().catch(() => []);

  // Node version
  const node = process.versions.node;
  const major = Number(node.split(".")[0] ?? "0");
  checks.push({
    id: "node",
    label: "Node.js",
    status: major >= 20 ? "ok" : major >= 18 ? "warn" : "fail",
    detail: `v${node}`,
  });

  // Anthropic SDK present
  let sdkVer: string | null = null;
  try {
    const pkg = await fs.readFile(
      join(process.cwd(), "node_modules", "@anthropic-ai", "claude-agent-sdk", "package.json"),
      "utf8",
    );
    sdkVer = (JSON.parse(pkg) as { version?: string; claudeCodeVersion?: string }).version ?? null;
    const ccv = (JSON.parse(pkg) as { claudeCodeVersion?: string }).claudeCodeVersion;
    checks.push({
      id: "agent-sdk",
      label: "@anthropic-ai/claude-agent-sdk",
      status: "ok",
      detail: ccv ? `${sdkVer} (Claude Code ${ccv})` : (sdkVer ?? "(unknown)"),
    });
  } catch {
    checks.push({
      id: "agent-sdk",
      label: "@anthropic-ai/claude-agent-sdk",
      status: "fail",
      detail: "package not found — npm install",
    });
  }

  // Auth: env or credentials file
  const hasEnv = !!process.env.ANTHROPIC_API_KEY;
  const credsPath = join(homedir(), ".claude", ".credentials.json");
  const hasCreds = await exists(credsPath);
  const provider =
    process.env.CLAUDE_CODE_USE_BEDROCK === "1"
      ? "Bedrock"
      : process.env.CLAUDE_CODE_USE_VERTEX === "1"
      ? "Vertex"
      : process.env.CLAUDE_CODE_USE_FOUNDRY === "1"
      ? "Foundry"
      : "Anthropic";
  checks.push({
    id: "auth",
    label: "Auth",
    status: hasEnv || hasCreds || provider !== "Anthropic" ? "ok" : "warn",
    detail:
      provider !== "Anthropic"
        ? `Provider: ${provider} (uses external credentials)`
        : hasEnv
        ? "ANTHROPIC_API_KEY set"
        : hasCreds
        ? "OAuth credentials file present"
        : "No API key or OAuth credentials found",
  });

  // ~/.claude writable
  const claudeDir = join(homedir(), ".claude");
  const claudeOk = (await exists(claudeDir)) && (await writable(claudeDir));
  checks.push({
    id: "claude-dir",
    label: "~/.claude",
    status: claudeOk ? "ok" : "warn",
    detail: claudeDir,
    // Only offer the Fix action when the directory is simply missing — an
    // existing-but-read-only directory needs a permissions change we won't
    // make on the user's behalf.
    fixable: !claudeOk && !(await exists(claudeDir)),
  });

  // Sessions / projects directory writable
  const projectsDir = join(homedir(), ".claude", "projects");
  const projectsOk = (await exists(projectsDir)) && (await writable(projectsDir));
  checks.push({
    id: "projects-dir",
    label: "~/.claude/projects",
    status: projectsOk ? "ok" : "warn",
    detail: projectsOk ? "writable" : "missing or read-only — sessions can't persist",
    fixable: !projectsOk && !(await exists(projectsDir)),
  });

  // git available
  const git = await gitVersion();
  checks.push({
    id: "git",
    label: "git",
    status: git ? "ok" : "warn",
    detail: git ?? "git not on PATH — worktrees won't work",
  });

  // Prompt caching disabled. CC 2.1.354 — also the per-model variables
  // (DISABLE_PROMPT_CACHING_OPUS, …), read from the env the engine sees
  // (process env + user settings.env). See `lib/shared/prompt-caching-env.ts`.
  const cachingOff = promptCachingOff(await engineEnv());
  if (cachingOff) {
    checks.push({
      id: "prompt-caching",
      label: "Prompt caching",
      status: "warn",
      detail: promptCachingOffDetail(cachingOff),
      link: { href: "/settings", label: "Open Settings → Environment" },
    });
  }

  // CC 2.1.352 parity — "Added a warning at startup when CLAUDE_CONFIG_DIR
  // starts with ~: it isn't expanded, so each project gets its own config
  // folder". Claudius passes the variable to the engine unchanged. Not while
  // an account profile is active: its sessions get their own absolute dir.
  const tilde = configDirTilde();
  if (tilde && !(await getActiveProfile().catch(() => null))) {
    checks.push({
      id: "config-dir-tilde",
      label: "CLAUDE_CONFIG_DIR",
      status: "warn",
      detail:
        `${tilde.value} starts with ~, which isn't expanded, so each project gets its own config folder. ` +
        `Set it to a full path${tilde.suggested ? ` (e.g. ${tilde.suggested})` : ""} and restart Claudius.`,
    });
  }

  // CC 2.1.352 parity — see `lib/server/doctor-macos.ts`.
  checks.push(...(await macosP));

  // CC 2.1.353 parity — Windows-style sandbox paths in your own settings and
  // a managed `sandbox.enabled: false` overriding your own `true` (macOS and
  // Linux). See `lib/server/doctor-sandbox.ts`.
  checks.push(...(await sandboxDoctorChecks()));

  // Checked-in CLAUDE.md files that have grown large enough to be worth
  // trimming (CC 2.1.206 parity — see `claudeMdSizeChecks` above).
  checks.push(...(await claudeMdSizeChecks()));

  // CC 2.1.283 parity — see `promptAuditChecks` above.
  checks.push(...(await promptAuditChecks()));

  // CC 2.1.282 + 2.1.290 parity — see `ignoredProjectEnvChecks` above.
  checks.push(...(await ignoredProjectEnvChecks()));

  // CC 2.1.327 parity — broken agent/skill files and keybindings.json.
  checks.push(...(await configFilesChecks()));

  return NextResponse.json({
    runtime: { node, platform: process.platform, arch: process.arch },
    sdk: { version: sdkVer },
    checks,
  });
}
