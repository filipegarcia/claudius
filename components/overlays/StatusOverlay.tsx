"use client";

import { useEffect, useState } from "react";
import Link from "next/link";
import type { PermissionMode } from "@anthropic-ai/claude-agent-sdk";
import { worktreeBadge } from "@/lib/client/worktree";
import { planModeModel, planModeNote } from "@/lib/shared/model-recognition";
import { Overlay } from "./Overlay";

type Props = {
  sessionId: string | null;
  cwd: string | null;
  /** The chat's workspace — matches the session's own MEMORY.md problem (CC 2.1.354). */
  workspaceId?: string | null;
  model: string | null;
  permissionMode: PermissionMode;
  ready: boolean;
  pending: boolean;
  toolCount: number;
  agentCount: number;
  skillCount: number;
  slashCount: number;
  /** Main-thread agent this session runs as (SDK Options.agent), or null for the default. */
  mainAgent: string | null;
  /** Agent's live effective cwd — differs from `cwd` when it's working in a git worktree. */
  agentCwd: string | null;
  /**
   * Account-switcher profile this session runs under (carried on the SDK
   * `ready` event — see `SessionReadyEvent.account` / `Session.resolveAccountProfile`).
   * Null when no account is configured (SDK using the ambient environment).
   * Claude Code parity, 2.1.275: "the signed-in account ... /status shows it."
   */
  account: { label: string; driftFromActive?: { label: string } } | null;
  onClose: () => void;
};

/**
 * CC 2.1.327 parity — "Added a list in /status of broken agent, skill …
 * files, keybinding errors". Counts what `GET /api/doctor/files` reports
 * across every workspace — the same set /doctor's Config files section
 * lists, so the count always matches what "Open /doctor" shows.
 *
 * CC 2.1.328 — "Added a notice in /status … when an OpenTelemetry exporter
 * has no endpoint and its data would likely be lost". That notice comes
 * back as a `telemetry` problem; its text is shown under the count, as the
 * engine's /status shows it.
 *
 * CC 2.1.354 — "Added … a /status line when auto memory's MEMORY.md is over
 * its 200-line or 25KB load limit". Comes back as a `memory` problem per
 * project; the count stays global (it matches /doctor), but the line is shown
 * only for this session's own project — the fetch covers every workspace, so
 * another project's MEMORY.md would otherwise read as this one's.
 */
type ProblemSummary = {
  count: number;
  notices: string[];
  memory: Array<{ projectRoot: string; reason: string; workspaceId: string | null }>;
};

function useConfigFileProblemCount(): ProblemSummary | null {
  const [count, setCount] = useState<ProblemSummary | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    fetch("/api/doctor/files", { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const data = (await res.json()) as {
          problems?: Array<{ kind?: unknown; reason?: unknown; projectRoot?: unknown; workspace?: { id?: unknown } | null }>;
        };
        const problems = Array.isArray(data.problems) ? data.problems : [];
        const notices = problems.flatMap((p) =>
          p && p.kind === "telemetry" && typeof p.reason === "string" ? [p.reason] : [],
        );
        const memory = problems.flatMap((p) =>
          p && p.kind === "memory" && typeof p.reason === "string" && typeof p.projectRoot === "string"
            ? [
                {
                  projectRoot: p.projectRoot,
                  reason: p.reason,
                  workspaceId: typeof p.workspace?.id === "string" ? p.workspace.id : null,
                },
              ]
            : [],
        );
        setCount({ count: problems.length, notices, memory });
      })
      .catch(() => {
        // Leave the row out rather than guess — /doctor still has the list.
      });
    return () => controller.abort();
  }, []);
  return count;
}

/**
 * CC 2.1.329 — "Fixed `/status` not naming the model that opusplan and haiku
 * use in plan mode". The session catalog (`GET /api/sessions/:id/model`)
 * names the Opus / Sonnet version; fetched only for a model that has a
 * plan-mode model. Until it answers (or if it can't), the note names the
 * family.
 */
function usePlanModeNote(sessionId: string | null, model: string | null): string | null {
  const wanted = sessionId !== null && planModeModel(model) !== null;
  const [catalog, setCatalog] = useState<{ key: string; models: Array<{ value: string; resolvedModel?: string }> } | null>(
    null,
  );
  const key = `${sessionId}:${model}`;
  useEffect(() => {
    if (!wanted) return;
    const controller = new AbortController();
    fetch(`/api/sessions/${sessionId}/model`, { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const data = (await res.json()) as { models?: Array<{ value: string; resolvedModel?: string }> };
        setCatalog({ key, models: Array.isArray(data.models) ? data.models : [] });
      })
      .catch(() => {
        // Name the family only.
      });
    return () => controller.abort();
  }, [wanted, sessionId, key]);
  return planModeNote(model, catalog?.key === key ? catalog.models : null);
}

/** Same directory, ignoring a trailing separator. */
function sameDir(a: string, b: string): boolean {
  const norm = (p: string) => (p.length > 1 ? p.replace(/[\\/]+$/, "") : p);
  return norm(a) === norm(b);
}

/**
 * Human-readable "kind" of the session — the browser analogue of Claude Code's
 * `/status` session-kind line. Every Claudius session is SDK-driven, so instead
 * of the TUI's interactive/print/sdk distinction we surface the launch context
 * that actually varies here: whether it runs as a named subagent, and whether
 * the agent has moved into a git worktree.
 */
function sessionKindLabel(mainAgent: string | null, cwd: string | null, agentCwd: string | null): string {
  const parts: string[] = [];
  parts.push(mainAgent ? `agent “${mainAgent}”` : "interactive");
  if (worktreeBadge(agentCwd, cwd)) parts.push("worktree");
  return parts.join(" · ");
}

export function StatusOverlay({
  sessionId,
  cwd,
  workspaceId,
  model,
  permissionMode,
  ready,
  pending,
  toolCount,
  agentCount,
  skillCount,
  slashCount,
  mainAgent,
  agentCwd,
  account,
  onClose,
}: Props) {
  const problems = useConfigFileProblemCount();
  const planNote = usePlanModeNote(sessionId, model);
  const problemCount = problems?.count ?? null;
  // The session's own project: by workspace id (also right for a /fork
  // worktree, whose cwd isn't the workspace root), else by directory.
  const memoryNotices = (problems?.memory ?? []).filter((m) =>
    workspaceId ? m.workspaceId === workspaceId : !!cwd && sameDir(m.projectRoot, cwd),
  );
  return (
    <Overlay title="Session status" subtitle="/status" onClose={onClose} width={520}>
      <dl className="divide-y divide-[var(--border)] text-sm">
        <Row label="Session id" value={<code className="font-mono">{sessionId ?? "—"}</code>} />
        <Row
          label="Account"
          value={
            account ? (
              <span data-testid="status-account">
                {account.label}
                {account.driftFromActive && (
                  <span className="ml-1 text-[var(--muted)]">
                    (switched default to “{account.driftFromActive.label}”)
                  </span>
                )}
              </span>
            ) : (
              <span className="text-[var(--muted)]">ambient environment</span>
            )
          }
        />
        <Row label="Kind" value={sessionKindLabel(mainAgent, cwd, agentCwd)} />
        <Row label="State" value={!ready ? "starting" : pending ? "working" : "idle"} />
        <Row
          label="Model"
          value={
            <>
              <code className="font-mono">{model ?? "—"}</code>
              {planNote && (
                <span
                  data-testid="status-plan-mode-model"
                  className={permissionMode === "plan" ? "text-[var(--accent)]" : "text-[var(--muted)]"}
                >
                  {` · ${planNote}`}
                </span>
              )}
            </>
          }
        />
        <Row label="Permission mode" value={<code className="font-mono">{permissionMode}</code>} />
        <Row label="Working directory" value={<code className="font-mono break-all">{cwd ?? "—"}</code>} />
        <Row
          label="Capabilities"
          value={`${toolCount} tools · ${slashCount} slash commands · ${agentCount} agents · ${skillCount} skills`}
        />
        {problemCount !== null && (
          <Row
            label="Problems"
            value={
              problemCount > 0 ? (
                <span data-testid="status-problems" className="text-amber-400">
                  {problemCount} {problemCount === 1 ? "problem" : "problems"}
                  <span className="text-[var(--muted)]"> · </span>
                  <Link
                    href="/doctor?section=config-files"
                    onClick={onClose}
                    data-testid="status-problems-link"
                    className="text-[var(--accent)] hover:underline"
                  >
                    Open /doctor
                  </Link>
                  {problems?.notices.map((n) => (
                    <span key={n} data-testid="status-notice" className="mt-1 block text-[var(--muted)]">
                      {n}
                    </span>
                  ))}
                  {memoryNotices.map((m) => (
                    <span key={m.reason} data-testid="status-memory-limit" className="mt-1 block text-[var(--muted)]">
                      {m.reason}
                    </span>
                  ))}
                </span>
              ) : (
                <span data-testid="status-problems" className="text-[var(--muted)]">
                  No problems
                </span>
              )
            }
          />
        )}
      </dl>
    </Overlay>
  );
}

function Row({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="grid grid-cols-[140px_1fr] gap-3 px-4 py-2">
      <dt className="text-[11px] uppercase tracking-wide text-[var(--muted)]">{label}</dt>
      <dd className="text-xs">{value}</dd>
    </div>
  );
}
