/**
 * The chat context a request belongs to: the workspace or customization the
 * page is showing (from its URL), as opposed to the shared active-context
 * cookie, which every window and tab of the browser / Electron session
 * shares and which can point somewhere else.
 */
export type ChatContextRef = { kind: "workspace" | "customization"; id: string };

/**
 * `/api/sessions/open-tabs` scoped to `ctx`, so the saved tab strip is read
 * from and written to the page's own context. No context → the unscoped URL,
 * which the server resolves from the cookie (the old behaviour).
 */
export function openTabsUrl(ctx: ChatContextRef | null | undefined): string {
  if (!ctx || !ctx.id) return "/api/sessions/open-tabs";
  const key = ctx.kind === "customization" ? "customizationId" : "workspaceId";
  return `/api/sessions/open-tabs?${key}=${encodeURIComponent(ctx.id)}`;
}
