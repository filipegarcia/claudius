/**
 * CC 2.1.354 — "Added a notice when you resume a conversation in a terminal
 * while it's still open in the desktop app or another terminal, because the
 * two can't see each other's work."
 *
 * Claudius's resume (`POST /api/sessions` with `resume`) checks the Claude
 * Code session registry (`~/.claude/sessions/<pid>.json`) before it spawns,
 * and returns what it found as `openElsewhere`. The chat shows the notice
 * built here. It doesn't block the resume — the CLI only warns too.
 */

/** A still-running process that has the conversation open. */
export type OpenElsewhereInfo = {
  pid: number;
  /** The registry's display name for the session, when it has one. */
  name: string | null;
  /** The registry's `entrypoint` (`cli`, `claude-desktop`, `claude-vscode`, `sdk-ts`, …). */
  entrypoint: string | null;
};

/** Where the other copy is open, in words. */
export function openElsewhereWhere(entrypoint: string | null): string {
  switch (entrypoint) {
    case "cli":
      return "a terminal";
    case "claude-desktop":
      return "the Claude desktop app";
    case "claude-vscode":
      return "VS Code";
    case "claude-jetbrains":
      return "a JetBrains IDE";
    case "sdk-ts":
    case "sdk-py":
      return "another app";
    default:
      return "another app or terminal";
  }
}

/**
 * The notice text shown in the chat after such a resume. Names the
 * conversation when the registry has a name; the pid goes in the strip's
 * tooltip (`openElsewhereTitle`), not the sentence.
 */
export function openElsewhereNotice(info: OpenElsewhereInfo): string {
  const which = info.name ? `This conversation (${info.name})` : "This conversation";
  return (
    `${which} is still open in ${openElsewhereWhere(info.entrypoint)}. ` +
    "Claude in each copy won't see the other's turns — close one before continuing, or replies may interleave."
  );
}

/** Tooltip for the notice: which process holds the conversation. */
export function openElsewhereTitle(info: OpenElsewhereInfo): string {
  return `Open in process ${info.pid}`;
}

/** Validates the `openElsewhere` field of a session-create response. */
export function parseOpenElsewhere(raw: unknown): OpenElsewhereInfo | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.pid !== "number" || !Number.isSafeInteger(r.pid) || r.pid <= 0) return null;
  return {
    pid: r.pid,
    name: typeof r.name === "string" && r.name ? r.name : null,
    entrypoint: typeof r.entrypoint === "string" && r.entrypoint ? r.entrypoint : null,
  };
}
