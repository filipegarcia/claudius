import type { NotificationRow } from "./notifications";

/**
 * Where a notification row's jump lands, as `NotificationsProvider.jumpTo`
 * carries it out. Pure (no window, no router) so the branches are
 * unit-testable; the provider does the `select` POST, the mark-read and the
 * navigation itself.
 */

type JumpRow = Pick<NotificationRow, "workspaceId" | "sessionId" | "kind" | "jobId" | "runId">;

/** A finished scheduled run's row with both ids: it points at its run. */
function isRunRow(row: JumpRow): row is JumpRow & { jobId: string; runId: string } {
  return row.kind === "scheduled_run_finished" && !!row.jobId && !!row.runId;
}

/**
 * The bare path a row points at. A finished run opens the Schedule page on
 * that job's run (`?job=&run=`, read by `app/[workspaceId]/schedule/page.tsx`;
 * the TS has no run page of its own); a session row its chat.
 */
export function notificationPath(row: JumpRow): string {
  if (isRunRow(row)) return `/schedule?job=${row.jobId}&run=${row.runId}`;
  if (row.sessionId) return `/?session=${row.sessionId}`;
  return "/";
}

const CHAT_ROUTE_RE = /^\/(wks_[a-f0-9]{12})(?:\/chat)?\/?$/;

/**
 * The workspace whose chat `pathname` mounts: `/<wks_id>` (the main chat) or
 * `/<wks_id>/chat` (the detached chat window); `null` on every other page
 * (Settings, `/<wks_id>/git`, the customization chat, …), where no
 * `ChatSurface` of a workspace listens for `claudius:jump-to-session`.
 */
export function chatRouteWorkspace(pathname: string | null | undefined): string | null {
  const m = CHAT_ROUTE_RE.exec(pathname ?? "");
  return m ? m[1] : null;
}

export type NotificationJump =
  /** The mounted chat takes the session in place (`claudius:jump-to-session`). */
  | { kind: "in-place"; sessionId: string }
  /** A client-side route change (`router.push`): the store already holds the row's workspace. */
  | { kind: "push"; url: string }
  /**
   * A new document (`window.location.assign`): a finished run, or another
   * workspace than the store's (its cwd is server-side state, so a workspace
   * switch is a document load, as `useWorkspaces().select` does).
   */
  | { kind: "assign"; url: string }
  /** Nothing to go to. */
  | { kind: "none" };

/**
 * What `jumpTo(row)` does once the `select` POST (sent when the row's
 * workspace isn't the store's, `activeId`) has settled.
 *
 * A session row is taken in place only by the chat of the row's own
 * workspace (`pathname`'s): another workspace's chat never binds it (another
 * client may have deleted the chat's workspace or selected another one, so
 * the store's workspace can differ from the route's). That includes the
 * route's own workspace after another client deleted it, where the `select`
 * answers 404. Anywhere else the row's chat is navigated to:
 * `/<workspace>?session=<id>`, client-side when the store already holds that
 * workspace (off the chat: Settings, Git, another workspace's kept chat), a
 * new document when it doesn't. rust/TODO.md U21p6i15, U21p6i18.
 */
export function notificationJump(
  row: JumpRow,
  ctx: { activeId: string | null; pathname: string | null | undefined },
): NotificationJump {
  if (isRunRow(row)) return { kind: "assign", url: notificationPath(row) };
  if (row.sessionId) {
    if (row.workspaceId === chatRouteWorkspace(ctx.pathname)) {
      return { kind: "in-place", sessionId: row.sessionId };
    }
    const url = `/${row.workspaceId}?session=${row.sessionId}`;
    return row.workspaceId === ctx.activeId ? { kind: "push", url } : { kind: "assign", url };
  }
  if (row.workspaceId !== ctx.activeId) return { kind: "assign", url: notificationPath(row) };
  return { kind: "none" };
}
