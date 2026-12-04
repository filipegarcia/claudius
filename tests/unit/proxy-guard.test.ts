import { afterEach, describe, expect, it } from "vitest";
import { NextRequest } from "next/server";
import { unstable_doesMiddlewareMatch } from "next/experimental/testing/server";
import { config, proxy } from "@/proxy";
import { ACCESS_COOKIE, accessCookieValue } from "@/lib/server/request-guard";

// A dummy 32-char token (built, not a literal, so secret scanners stay quiet).
const TOKEN = "test-token-".padEnd(32, "x");

function request(url: string, init: { method?: string; headers?: Record<string, string> } = {}) {
  const u = new URL(url);
  return new NextRequest(url, {
    method: init.method ?? "GET",
    headers: { host: u.host, ...init.headers },
  });
}

afterEach(() => {
  delete process.env.CLAUDIUS_ACCESS_TOKEN;
});

describe("proxy matcher", () => {
  it("runs on /api (including dotted paths) and pages, not on Next's build output", () => {
    for (const url of ["/api/workspaces", "/api/assets/a.png", "/", "/wks_0123456789ab/git", "/favicon.ico"]) {
      expect(unstable_doesMiddlewareMatch({ config, url }), url).toBe(true);
    }
    for (const url of ["/_next/static/chunks/app.js", "/_next/image?url=%2Fx.png&w=64&q=75"]) {
      expect(unstable_doesMiddlewareMatch({ config, url }), url).toBe(false);
    }
  });
});

describe("proxy guard", () => {
  it("passes a same-origin local API call through", () => {
    const res = proxy(request("http://localhost:3000/api/workspaces", { headers: { "sec-fetch-site": "same-origin" } }));
    expect(res.status).toBe(200);
    expect(res.headers.get("x-middleware-next")).toBe("1");
  });

  it("answers a cross-site POST with JSON 403", async () => {
    const res = proxy(
      request("http://localhost:3000/api/settings/permissions", {
        method: "POST",
        headers: { origin: "https://evil.example", "sec-fetch-site": "cross-site" },
      }),
    );
    expect(res.status).toBe(403);
    expect(await res.json()).toMatchObject({ code: "cross-site" });
  });

  it("answers a rebinding / LAN page request with escaped HTML", async () => {
    const res = proxy(request("http://evil.example:3000/"));
    expect(res.status).toBe(403);
    expect(res.headers.get("content-type")).toContain("text/html");
    const html = await res.text();
    expect(html).toContain("&lt;this-computer&gt;");
    expect(html).not.toContain("evil.example");
  });

  it("token mode: ?token= sets the cookie and strips the param; the cookie then works", () => {
    process.env.CLAUDIUS_ACCESS_TOKEN = TOKEN;
    const login = proxy(request(`http://192.168.0.185:3000/wks_0123456789ab/git?x=1&token=${TOKEN}`));
    expect(login.status).toBe(303);
    const location = new URL(login.headers.get("location")!);
    expect(location.pathname).toBe("/wks_0123456789ab/git");
    expect(location.searchParams.get("token")).toBeNull();
    expect(location.searchParams.get("x")).toBe("1");
    const setCookie = login.headers.get("set-cookie") ?? "";
    expect(setCookie).toContain(`${ACCESS_COOKIE}=${accessCookieValue(TOKEN)}`);
    expect(setCookie.toLowerCase()).toContain("httponly");
    expect(setCookie).not.toContain(TOKEN);

    const after = proxy(
      request("http://192.168.0.185:3000/api/workspaces", {
        headers: { cookie: `${ACCESS_COOKIE}=${accessCookieValue(TOKEN)}` },
      }),
    );
    expect(after.status).toBe(200);
  });

  it("token mode: no credentials → 401, even with Host: localhost", () => {
    process.env.CLAUDIUS_ACCESS_TOKEN = TOKEN;
    expect(proxy(request("http://localhost:3000/api/workspaces")).status).toBe(401);
  });

  it("keeps the workspace cookie sync for workspace URLs", () => {
    const res = proxy(request("http://localhost:3000/wks_0123456789ab/git"));
    expect(res.headers.get("set-cookie") ?? "").toContain("claudius.workspace=wks_0123456789ab");
  });

  it("doesn't run the workspace redirect for API or dotted paths", () => {
    const res = proxy(
      request("http://localhost:3000/api/git/status", { headers: { cookie: "claudius.workspace=wks_0123456789ab" } }),
    );
    expect(res.status).toBe(200);
    expect(res.headers.get("location")).toBeNull();
  });
});
