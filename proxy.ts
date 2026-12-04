import { NextResponse, type NextRequest } from "next/server";
import {
  ACCESS_COOKIE,
  TOKEN_QUERY_PARAM,
  configuredAccessToken,
  decide,
  type GuardDecision,
} from "@/lib/server/request-guard";

/**
 * URL ↔ workspace cookie plumbing.
 *
 * Workspace-scoped routes live under `/<wks_xxxxxxxxxxxx>/...` (see
 * `app/[workspaceId]/`). The cookie is the server's source of truth for
 * "which workspace is active" — read by `resolveActiveWorkspace` in
 * route handlers and server components. Two jobs run here:
 *
 *  1. **Cookie sync.** When the request path starts with a workspace
 *     id, write that id back to the `claudius.workspace` cookie so the
 *     cookie can never lag behind the URL (e.g. a bookmark to
 *     `/wks_aaa/git` arriving while the cookie still says `wks_bbb`).
 *     Server components can't mutate cookies, so this has to live in
 *     proxy.
 *
 *  2. **Bare-path redirect.** When the path is a bare workspace-scoped
 *     route (e.g. `/git`) and the cookie identifies an active workspace,
 *     307 the browser to `/<id>/git`. Keeps old bookmarks / muscle
 *     memory working and standardises the canonical URL shape.
 *
 * IDs are minted as `wks_<12 hex>` (see `lib/server/workspaces-store.ts`).
 * We match that exact shape so a literal page named e.g. `wkstest` can't
 * be mistaken for an id.
 */
const WORKSPACE_COOKIE = "claudius.workspace";
const WORKSPACE_ID_RE = /^wks_[a-f0-9]{12}$/;

/**
 * Top-level segments that live under `app/[workspaceId]/`. Kept in sync
 * with the actual app router layout — adding a new workspace-scoped
 * route means a new entry here AND a new redirect stub in `app/<name>/`.
 * Static routes that aren't workspace-scoped (settings, plugins,
 * customize, community, usage, doctor, release-notes, updater) are NOT
 * listed and pass through.
 */
const SCOPED_ROUTES = new Set<string>([
  "agents",
  "assets",
  "cost",
  "database",
  "dev",
  "docker",
  "files",
  "git",
  "hooks",
  "keybindings",
  "mcp",
  "memory",
  "notebooks",
  "permissions",
  "pipeline",
  "schedule",
  "sessions",
  "skills",
  "tracker",
  "workspace",
]);

/**
 * Who may reach the server at all — cross-site requests, DNS rebinding and
 * LAN access. Runs first, on every route including `/api`. See
 * lib/server/request-guard.ts for the rules.
 */
function guard(req: NextRequest): NextResponse | null {
  const decision = decide(
    {
      method: req.method,
      pathname: req.nextUrl.pathname,
      host: req.headers.get("host"),
      forwardedHost: req.headers.get("x-forwarded-host"),
      origin: req.headers.get("origin"),
      secFetchSite: req.headers.get("sec-fetch-site"),
      authorization: req.headers.get("authorization"),
      cookie: req.headers.get("cookie"),
      queryToken: req.nextUrl.searchParams.get(TOKEN_QUERY_PARAM),
    },
    configuredAccessToken(),
  );
  if (decision.kind === "allow") return null;
  if (decision.kind === "login") {
    // Drop the token from the URL so it doesn't linger in history / the bar.
    const url = req.nextUrl.clone();
    url.searchParams.delete(TOKEN_QUERY_PARAM);
    const res = NextResponse.redirect(url, 303);
    res.cookies.set(ACCESS_COOKIE, decision.cookieValue, {
      httpOnly: true,
      sameSite: "lax",
      secure: url.protocol === "https:",
      path: "/",
      maxAge: 60 * 60 * 24 * 365,
    });
    return res;
  }
  return denied(req, decision);
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function denied(req: NextRequest, d: Extract<GuardDecision, { kind: "deny" }>): NextResponse {
  if (req.nextUrl.pathname === "/api" || req.nextUrl.pathname.startsWith("/api/")) {
    return NextResponse.json({ error: d.message, code: d.code }, { status: d.status });
  }
  // Static text only — nothing from the request is echoed back.
  const body = `<!doctype html><meta charset="utf-8"><title>Claudius</title>
<body style="font:15px/1.5 system-ui;max-width:40rem;margin:4rem auto;padding:0 1rem;color:#ddd;background:#0a0a0a">
<h1 style="font-size:1.2rem">Claudius isn't reachable from here</h1><p>${escapeHtml(d.message)}</p></body>`;
  return new NextResponse(body, {
    status: d.status,
    headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" },
  });
}

/**
 * The paths the workspace cookie plumbing below applies to: what the proxy
 * matched before the guard widened the matcher (no `/api/`, no `/_next/`, no
 * dotted asset paths).
 */
function isWorkspaceRoutable(pathname: string): boolean {
  return !pathname.startsWith("/api/") && !pathname.startsWith("/_next/") && !pathname.includes(".");
}

export function proxy(req: NextRequest) {
  const blocked = guard(req);
  if (blocked) return blocked;

  const { pathname } = req.nextUrl;
  if (!isWorkspaceRoutable(pathname)) return NextResponse.next();
  const first = pathname.split("/")[1] ?? "";

  // Job 1: cookie sync when the URL already carries a workspace id.
  if (WORKSPACE_ID_RE.test(first)) {
    const existing = req.cookies.get(WORKSPACE_COOKIE)?.value;
    if (existing === first) return NextResponse.next();
    const res = NextResponse.next();
    res.cookies.set(WORKSPACE_COOKIE, first, {
      httpOnly: false,
      sameSite: "lax",
      path: "/",
      maxAge: 60 * 60 * 24 * 365,
    });
    return res;
  }

  // Job 2: bare workspace-scoped path → prefix with the cookie's id.
  //
  // The literal "/" (chat root) is intentionally NOT handled here —
  // it's routed to `app/page.tsx`, a server component that validates
  // the cookie against the workspace store *and* falls back to the
  // store's `activeId` hint when the cookie points at a deleted
  // workspace. Letting the proxy redirect "/" cookie-blindly would
  // produce a loop: an invalid cookie sends the user to `/<bad-id>`,
  // the workspace layout redirects back to `/`, the proxy re-reads
  // the same bad cookie, ... With "/" off the table the loop can't
  // form: invalid `/<bad-id>` paths redirect to `/`, which then
  // resolves via the store hint and 307s onward.
  if (SCOPED_ROUTES.has(first)) {
    const cookieId = req.cookies.get(WORKSPACE_COOKIE)?.value;
    if (cookieId && WORKSPACE_ID_RE.test(cookieId)) {
      const url = req.nextUrl.clone();
      url.pathname = `/${cookieId}${pathname}`;
      return NextResponse.redirect(url, 307);
    }
    // No cookie — fall through to the route's redirect stub, which
    // resolves the active workspace from the store hint and 307s. That
    // gives bare paths a path forward on first boot before any cookie
    // has been written.
  }

  return NextResponse.next();
}

export const config = {
  // Everything except Next's build output (public JS/CSS chunks and the
  // image optimizer): the guard has to see `/api` and every page. The
  // workspace cookie logic narrows itself back down via
  // `isWorkspaceRoutable`.
  matcher: ["/((?!_next/static/|_next/image).*)"],
};
