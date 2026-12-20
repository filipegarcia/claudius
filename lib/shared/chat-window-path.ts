/**
 * URL shapes for the detached single-chat window ("pop out" a tab).
 *
 *   workspace:      /<wks_id>/chat?session=<id>
 *   customization:  /customize/<cust_id>/chat/window?session=<id>
 *
 * Kept in `lib/shared` so the session hook's `?session=` URL writer, the
 * routes and the unit tests agree on one definition. `electron/ipc/chat-window.ts`
 * mirrors the path test (the Electron main process compiles on its own and
 * can't import from here) — keep the two in sync.
 */

export type ChatContextKind = "workspace" | "customization";

/** Path (no query) of the detached chat window for a workspace/customization. */
export function chatWindowPath(kind: ChatContextKind, contextId: string): string {
  const id = encodeURIComponent(contextId);
  return kind === "customization" ? `/customize/${id}/chat/window` : `/${id}/chat`;
}

/** Full relative URL of the detached chat window bound to `sessionId`. */
export function chatWindowUrl(kind: ChatContextKind, contextId: string, sessionId: string): string {
  return `${chatWindowPath(kind, contextId)}?session=${encodeURIComponent(sessionId)}`;
}

/** Relative URL of the main chat (tab strip + rails) resuming `sessionId`. */
export function mainChatUrl(kind: ChatContextKind, contextId: string, sessionId: string): string {
  const id = encodeURIComponent(contextId);
  const base = kind === "customization" ? `/customize/${id}/chat` : `/${id}`;
  return `${base}?session=${encodeURIComponent(sessionId)}`;
}

const WORKSPACE_CHAT_ROOT = /^\/wks_[a-f0-9]+\/?$/;
const CUSTOMIZATION_CHAT_ROOT = /^\/customize\/cust_[a-f0-9]+\/chat\/?$/;
const WORKSPACE_CHAT_WINDOW = /^\/wks_[a-f0-9]+\/chat\/?$/;
const CUSTOMIZATION_CHAT_WINDOW = /^\/customize\/cust_[a-f0-9]+\/chat\/window\/?$/;

/** True for the detached-chat-window path. */
export function isChatWindowPath(pathname: string | null | undefined): boolean {
  const p = pathname ?? "";
  return WORKSPACE_CHAT_WINDOW.test(p) || CUSTOMIZATION_CHAT_WINDOW.test(p);
}

/**
 * True for any path whose page is a chat that reflects its bound session as
 * `?session=` — the bare root, the workspace / customization chat, and the
 * detached chat window. Deeper paths (`/<wks>/git`, `/settings`, …) are other
 * surfaces and must never get a session query appended.
 */
export function isSessionUrlPath(pathname: string | null | undefined): boolean {
  const p = pathname ?? "";
  return (
    p === "/" ||
    WORKSPACE_CHAT_ROOT.test(p) ||
    CUSTOMIZATION_CHAT_ROOT.test(p) ||
    isChatWindowPath(p)
  );
}
