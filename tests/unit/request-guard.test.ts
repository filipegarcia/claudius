import { describe, expect, it } from "vitest";
import {
  ACCESS_COOKIE,
  accessCookieValue,
  configuredAccessToken,
  decide,
  hostnameOf,
  isLoopbackHostname,
  type GuardRequest,
} from "@/lib/server/request-guard";

// A dummy 32-char token (built, not a literal, so secret scanners stay quiet).
const TOKEN = "test-token-".padEnd(32, "x");

function req(over: Partial<GuardRequest> = {}): GuardRequest {
  return {
    method: "GET",
    pathname: "/api/workspaces",
    host: "localhost:3000",
    origin: null,
    secFetchSite: null,
    authorization: null,
    cookie: null,
    queryToken: null,
    ...over,
  };
}

describe("hostnameOf / isLoopbackHostname", () => {
  it("splits host:port, including bracketed IPv6", () => {
    expect(hostnameOf("localhost:3000")).toBe("localhost");
    expect(hostnameOf("127.0.0.1")).toBe("127.0.0.1");
    expect(hostnameOf("[::1]:3000")).toBe("[::1]");
    expect(hostnameOf("Example.COM:80")).toBe("example.com");
    expect(hostnameOf(null)).toBeNull();
  });

  it("accepts only names that can mean this machine", () => {
    for (const h of ["localhost", "app.localhost", "127.0.0.1", "127.1.2.3", "[::1]", "LOCALHOST."]) {
      expect(isLoopbackHostname(h), h).toBe(true);
    }
    for (const h of ["192.168.0.5", "0.0.0.0", "evil.example", "localhost.evil.example", "128.0.0.1", "", null]) {
      expect(isLoopbackHostname(h), String(h)).toBe(false);
    }
  });
});

describe("configuredAccessToken", () => {
  it("ignores unset, blank and too-short tokens", () => {
    expect(configuredAccessToken({} as NodeJS.ProcessEnv)).toBeNull();
    expect(configuredAccessToken({ CLAUDIUS_ACCESS_TOKEN: "  " } as unknown as NodeJS.ProcessEnv)).toBeNull();
    expect(configuredAccessToken({ CLAUDIUS_ACCESS_TOKEN: "short" } as unknown as NodeJS.ProcessEnv)).toBeNull();
    expect(configuredAccessToken({ CLAUDIUS_ACCESS_TOKEN: ` ${TOKEN} ` } as unknown as NodeJS.ProcessEnv)).toBe(TOKEN);
  });
});

describe("decide — local mode (no token)", () => {
  it("allows same-origin and header-less local requests", () => {
    expect(decide(req(), null)).toEqual({ kind: "allow" });
    expect(decide(req({ origin: "http://localhost:3000", secFetchSite: "same-origin" }), null).kind).toBe("allow");
    expect(decide(req({ host: "127.0.0.1:3000" }), null).kind).toBe("allow");
    expect(decide(req({ host: "[::1]:3000" }), null).kind).toBe("allow");
  });

  it("allows a loopback origin on another port (Electron proxy, previews)", () => {
    const d = decide(req({ host: "127.0.0.1:51000", origin: "https://127.0.0.1:52000", secFetchSite: "same-site" }), null);
    expect(d.kind).toBe("allow");
  });

  it("refuses DNS rebinding: the Host header names the attacker's domain", () => {
    const d = decide(req({ host: "evil.example:3000", origin: "http://evil.example:3000", secFetchSite: "same-origin" }), null);
    expect(d).toMatchObject({ kind: "deny", status: 403, code: "lan-needs-token" });
  });

  it("refuses LAN requests and explains how to enable them", () => {
    const d = decide(req({ host: "192.168.0.185:3000", pathname: "/" }), null);
    expect(d).toMatchObject({ kind: "deny", status: 403, code: "lan-needs-token" });
    if (d.kind === "deny") expect(d.message).toContain("CLAUDIUS_ACCESS_TOKEN");
  });

  it("refuses cross-site API calls: Sec-Fetch-Site, foreign Origin, or Origin: null", () => {
    expect(decide(req({ method: "POST", secFetchSite: "cross-site" }), null)).toMatchObject({ code: "cross-site", status: 403 });
    expect(decide(req({ method: "POST", origin: "https://evil.example" }), null)).toMatchObject({ code: "cross-site" });
    expect(decide(req({ method: "POST", origin: "null" }), null)).toMatchObject({ code: "cross-site" });
    expect(decide(req({ method: "POST", origin: "not a url" }), null)).toMatchObject({ code: "cross-site" });
    expect(decide(req({ pathname: "/api", secFetchSite: "cross-site" }), null)).toMatchObject({ code: "cross-site" });
  });

  it("compares the Origin with X-Forwarded-Host behind a front door (the Rust server)", () => {
    const viaRust = req({
      method: "POST",
      host: "127.0.0.1:3000",
      forwardedHost: "192.168.0.185:3100",
      origin: "http://192.168.0.185:3100",
      secFetchSite: "same-origin",
    });
    expect(decide(viaRust, null).kind).toBe("allow");
    expect(decide({ ...viaRust, forwardedHost: "192.168.0.185:3100, 10.0.0.1" }, null).kind).toBe("allow");
    expect(decide({ ...viaRust, origin: "https://evil.example" }, null)).toMatchObject({ code: "cross-site" });
    // Without the header the same Origin is cross-site.
    expect(decide({ ...viaRust, forwardedHost: null }, null)).toMatchObject({ code: "cross-site" });
  });

  it("lets cross-site navigations reach pages (links into Claudius still work)", () => {
    expect(decide(req({ pathname: "/wks_0123456789ab/git", secFetchSite: "cross-site", origin: null }), null).kind).toBe("allow");
  });

  it("ignores ?token= when no token is configured", () => {
    expect(decide(req({ queryToken: "anything" }), null).kind).toBe("allow");
  });
});

describe("decide — token mode", () => {
  it("requires the token even for a loopback Host (a LAN client can fake it)", () => {
    expect(decide(req(), TOKEN)).toMatchObject({ kind: "deny", status: 401, code: "token-required" });
    expect(decide(req({ host: "192.168.0.185:3000" }), TOKEN)).toMatchObject({ status: 401 });
  });

  it("accepts a bearer token or the derived cookie", () => {
    expect(decide(req({ authorization: `Bearer ${TOKEN}` }), TOKEN).kind).toBe("allow");
    expect(decide(req({ authorization: `bearer   ${TOKEN}` }), TOKEN).kind).toBe("allow");
    const cookie = `other=1; ${ACCESS_COOKIE}=${accessCookieValue(TOKEN)}; x=y`;
    expect(decide(req({ host: "192.168.0.185:3000", cookie }), TOKEN).kind).toBe("allow");
  });

  it("rejects wrong tokens and a cookie holding the raw token", () => {
    expect(decide(req({ authorization: "Bearer nope-nope-nope-nope" }), TOKEN).kind).toBe("deny");
    expect(decide(req({ cookie: `${ACCESS_COOKIE}=${TOKEN}` }), TOKEN).kind).toBe("deny");
    expect(decide(req({ cookie: `${ACCESS_COOKIE}=` }), TOKEN).kind).toBe("deny");
  });

  it("logs in with a valid ?token= on GET, never on POST or with a wrong value", () => {
    expect(decide(req({ pathname: "/", queryToken: TOKEN }), TOKEN)).toEqual({
      kind: "login",
      cookieValue: accessCookieValue(TOKEN),
    });
    expect(decide(req({ method: "POST", queryToken: TOKEN }), TOKEN).kind).toBe("deny");
    expect(decide(req({ queryToken: "wrong" }), TOKEN).kind).toBe("deny");
  });

  it("still refuses cross-site API calls from an authenticated browser", () => {
    const cookie = `${ACCESS_COOKIE}=${accessCookieValue(TOKEN)}`;
    expect(decide(req({ method: "POST", cookie, origin: "https://evil.example" }), TOKEN)).toMatchObject({ code: "cross-site" });
  });

  it("allows the LAN page's own same-origin API calls", () => {
    const cookie = `${ACCESS_COOKIE}=${accessCookieValue(TOKEN)}`;
    const d = decide(
      req({ host: "192.168.0.185:3000", origin: "http://192.168.0.185:3000", secFetchSite: "same-origin", cookie }),
      TOKEN,
    );
    expect(d.kind).toBe("allow");
  });
});
