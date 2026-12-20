import { createHash, timingSafeEqual } from "node:crypto";

/**
 * Who may talk to this server: the decision `proxy.ts` makes before any page
 * or `/api` route runs.
 *
 * Claudius drives Claude Code with filesystem and shell access, and it has no
 * login. Before this guard, three things could reach it:
 *
 *  1. **Any web page you visit (cross-site requests).** Next.js doesn't gate
 *     request processing on origin, so a page on evil.example could
 *     `fetch("http://localhost:3000/api/…", {method: "POST", body})` with a
 *     `text/plain` body (no CORS preflight) and the route would run it. The
 *     response is unreadable cross-origin, but the side effect happens.
 *  2. **DNS rebinding.** A page on evil.example re-points its own hostname at
 *     127.0.0.1. The browser then treats the server as same-origin with the
 *     attacker's page and lets it read responses. The only tell is the `Host`
 *     header, which still says evil.example.
 *  3. **Other machines on the LAN**, whenever the server listened on more
 *     than loopback (`next dev` / `next start` default to every interface).
 *
 * The rules, in order:
 *
 *  - **Token mode** (`CLAUDIUS_ACCESS_TOKEN` set, for LAN access): every
 *    request needs the token, as an `Authorization: Bearer` header or the
 *    `claudius.access` cookie. Opening any page with `?token=<token>` once
 *    sets the cookie and redirects to the same URL without it. The Host header
 *    isn't trusted here: a LAN client can send `Host: localhost`.
 *  - **Local mode** (no token): the `Host` header must name a loopback
 *    address. That rejects DNS rebinding (Host is the attacker's name) and any
 *    LAN request that does get through, with a message on how to enable LAN
 *    access. The server binds 127.0.0.1 by default, so the bind is the real
 *    boundary and this is the second line.
 *  - **Both modes, `/api/*` only:** reject cross-site requests, i.e.
 *    `Sec-Fetch-Site: cross-site`, an opaque `Origin: null`, or an `Origin`
 *    whose hostname is neither loopback nor the request's own Host. Requests
 *    with neither header (curl, scripts, the native client) pass. Pages are
 *    exempt so links from elsewhere still open Claudius; Server Functions
 *    posted to pages get Next's own Origin check.
 *
 * Origins are compared by hostname (against `X-Forwarded-Host` when a front
 * door like the Rust server set one), not host:port: the Electron shell serves
 * the renderer from an HTTP/2 proxy on a different port than the Next server
 * (electron/proxy.ts), and customization previews run on their own ports.
 *
 * Mirrored by the Rust server's guard (rust/crates/claudius-server); keep the
 * two in sync.
 */

export const ACCESS_TOKEN_ENV = "CLAUDIUS_ACCESS_TOKEN";
export const ACCESS_COOKIE = "claudius.access";
export const TOKEN_QUERY_PARAM = "token";
/** Shorter tokens are ignored (treated as unset), so LAN access stays off. */
export const MIN_TOKEN_LENGTH = 16;

export type GuardRequest = {
  method: string;
  pathname: string;
  /** The `Host` header, e.g. `localhost:3000` or `[::1]:3000`. */
  host: string | null;
  /**
   * `X-Forwarded-Host`, set by a front door that rewrites `Host` (the Rust
   * server proxies unported routes here with `Host: 127.0.0.1:3000`).
   */
  forwardedHost?: string | null;
  origin: string | null;
  secFetchSite: string | null;
  authorization: string | null;
  cookie: string | null;
  /** The `?token=` query value, if present. */
  queryToken: string | null;
};

export type DenyCode = "token-required" | "lan-needs-token" | "cross-site";

export type GuardDecision =
  | { kind: "allow" }
  /** A valid `?token=` on a GET: set the cookie, redirect without the param. */
  | { kind: "login"; cookieValue: string }
  | { kind: "deny"; status: 401 | 403; code: DenyCode; message: string };

/**
 * The configured token, or null when unset or too short to be safe. Read at
 * request time through a computed key so the bundler can't inline a
 * build-time value.
 */
export function configuredAccessToken(env: NodeJS.ProcessEnv = process.env): string | null {
  const key = ACCESS_TOKEN_ENV;
  const raw = env[key]?.trim();
  if (!raw || raw.length < MIN_TOKEN_LENGTH) return null;
  return raw;
}

/** Hostname part of a Host header (`[::1]:3000` → `[::1]`), lowercased. */
export function hostnameOf(host: string | null): string | null {
  if (!host) return null;
  const h = host.trim().toLowerCase();
  if (h.startsWith("[")) {
    const end = h.indexOf("]");
    return end > 0 ? h.slice(0, end + 1) : null;
  }
  const colon = h.lastIndexOf(":");
  return colon >= 0 ? h.slice(0, colon) : h;
}

const IPV4_LOOPBACK = /^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$/;

/**
 * True for names that can only mean this machine: `localhost` and its
 * subdomains (browsers hard-wire `*.localhost` to loopback, so DNS can't
 * rebind them), 127.0.0.0/8, and `[::1]`.
 */
export function isLoopbackHostname(hostname: string | null): boolean {
  if (!hostname) return false;
  const h = hostname.toLowerCase().replace(/\.$/, "");
  return (
    h === "localhost" ||
    h.endsWith(".localhost") ||
    IPV4_LOOPBACK.test(h) ||
    h === "[::1]" ||
    h === "::1"
  );
}

function isApiPath(pathname: string): boolean {
  return pathname === "/api" || pathname.startsWith("/api/");
}

function isCrossSite(req: GuardRequest): boolean {
  if (req.secFetchSite?.toLowerCase() === "cross-site") return true;
  if (req.origin == null) return false;
  if (req.origin === "null") return true;
  let originHost: string;
  try {
    originHost = new URL(req.origin).hostname.toLowerCase();
  } catch {
    return true;
  }
  if (isLoopbackHostname(originHost)) return false;
  // Compare against the host the browser addressed: a front door's
  // X-Forwarded-Host when there is one (as Next's own Server Action origin
  // check does). A cross-site page can't add that header without a CORS
  // preflight, which this guard refuses; a DNS-rebinding page is already
  // stopped by the plain Host check in `decide`.
  const addressed = req.forwardedHost?.split(",")[0]?.trim() || req.host;
  return originHost !== hostnameOf(addressed);
}

function digest(value: string): Buffer {
  return createHash("sha256").update(value).digest();
}

/** Constant-time string equality (hashing first evens out the lengths). */
function safeEqual(a: string, b: string): boolean {
  return timingSafeEqual(digest(a), digest(b));
}

/**
 * The cookie holds a value derived from the token rather than the token
 * itself, so a copied cookie doesn't reveal what to type on another device.
 */
export function accessCookieValue(token: string): string {
  return createHash("sha256").update(`claudius.access:${token}`).digest("hex");
}

function cookieValue(cookieHeader: string | null, name: string): string | null {
  if (!cookieHeader) return null;
  for (const part of cookieHeader.split(";")) {
    const eq = part.indexOf("=");
    if (eq < 0) continue;
    if (part.slice(0, eq).trim() === name) return part.slice(eq + 1).trim();
  }
  return null;
}

function bearerToken(authorization: string | null): string | null {
  if (!authorization) return null;
  const m = /^bearer\s+(\S+)\s*$/i.exec(authorization);
  return m ? m[1] : null;
}

const LAN_NEEDS_TOKEN =
  "Claudius only answers requests addressed to this computer (localhost / 127.0.0.1). " +
  "To use it from another device, set CLAUDIUS_ACCESS_TOKEN (16+ characters) and open " +
  "http://<this-computer>:<port>/?token=<your token> once on that device.";
const TOKEN_REQUIRED =
  "This Claudius server requires an access token. Open any page once with ?token=<token> " +
  "(the link `make up` prints), or send Authorization: Bearer <token>.";
const CROSS_SITE =
  "Cross-site request refused: Claudius' API only accepts requests from its own pages.";

export function decide(req: GuardRequest, token: string | null): GuardDecision {
  if (token) {
    if (req.queryToken != null) {
      const method = req.method.toUpperCase();
      if ((method === "GET" || method === "HEAD") && safeEqual(req.queryToken, token)) {
        return { kind: "login", cookieValue: accessCookieValue(token) };
      }
      return { kind: "deny", status: 401, code: "token-required", message: TOKEN_REQUIRED };
    }
    const bearer = bearerToken(req.authorization);
    const cookie = cookieValue(req.cookie, ACCESS_COOKIE);
    const authed =
      (bearer != null && safeEqual(bearer, token)) ||
      (cookie != null && safeEqual(cookie, accessCookieValue(token)));
    if (!authed) {
      return { kind: "deny", status: 401, code: "token-required", message: TOKEN_REQUIRED };
    }
  } else if (!isLoopbackHostname(hostnameOf(req.host))) {
    return { kind: "deny", status: 403, code: "lan-needs-token", message: LAN_NEEDS_TOKEN };
  }

  if (isApiPath(req.pathname) && isCrossSite(req)) {
    return { kind: "deny", status: 403, code: "cross-site", message: CROSS_SITE };
  }
  return { kind: "allow" };
}
