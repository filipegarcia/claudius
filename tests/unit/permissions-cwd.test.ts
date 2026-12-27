import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

/**
 * U13g2 — the Permissions page sends the active workspace's root, as the
 * Settings page does (`useSettings(cwd)`): `?cwd=` on the rules read and
 * `cwd` in every Project / Local save's body, so those files are that
 * workspace's and not the server's own directory's. The Account (user)
 * scope is `~/.claude/settings.json` whatever the workspace, so its saves
 * send no `cwd` (CC 2.1.354). `null` (the workspace list still loading)
 * reads and writes nothing.
 *
 * The hook runs on a stand-in for React's hooks (no DOM here): `useState`
 * hands back the initial value, `useEffect` runs its effect once, at once,
 * `useRef` is a plain box and `useCallback` returns the function. That is enough to see what the
 * hook fetches.
 */
vi.mock("react", () => ({
  useState: <T,>(init: T | (() => T)) => [
    typeof init === "function" ? (init as () => T)() : init,
    () => {},
  ],
  useEffect: (effect: () => unknown) => {
    effect();
  },
  useCallback: <F,>(fn: F) => fn,
  useRef: <T,>(current: T) => ({ current }),
}));

const { permissionsBody, permissionsUrl, usePermissions } = await import("@/lib/client/usePermissions");

type Call = { url: string; method: string; body: unknown };

let calls: Call[] = [];

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push({
        url,
        method: init?.method ?? "GET",
        body: typeof init?.body === "string" ? JSON.parse(init.body) : undefined,
      });
      return new Response(JSON.stringify({ ok: true, user: {}, project: {}, local: {} }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const ROOT = "/Users/me/src/my app";

describe("usePermissions(cwd)", () => {
  test("reads the rules for the workspace's root", () => {
    usePermissions(ROOT);
    expect(calls).toEqual([
      { url: "/api/settings/permissions?cwd=%2FUsers%2Fme%2Fsrc%2Fmy%20app", method: "GET", body: undefined },
    ]);
  });

  test("no workspace (`\"\"`) sends no ?cwd=, as useSettings", () => {
    usePermissions("");
    expect(calls.map((c) => c.url)).toEqual(["/api/settings/permissions"]);
  });

  test("waits while the workspace list loads (null)", async () => {
    const hook = usePermissions(null);
    expect(calls).toEqual([]);
    await hook.updateRules("project", "allow", ["Bash(ls)"], { add: ["Bash(ls)"] });
    await hook.updateDenyInsteadOfPrompting(true);
    expect(calls).toEqual([]);
  });

  test("every Project / Local save names the root after the scope; Account saves don't", async () => {
    const hook = usePermissions(ROOT);
    calls = [];
    await hook.updateRules("project", "deny", ["Bash(rm *)"], { add: ["Bash(rm *)"] });
    await hook.updateRules("local", "allow", [], { remove: ["Read"] });
    await hook.updateRules("user", "ask", ["WebFetch"]);
    await hook.updateBlockReadsOutsideWorkingDirectories("project", true);
    await hook.updateBlockWritesOutsideWorkingDirectories("local", false);
    await hook.updateDenyInsteadOfPrompting(true);
    expect(calls.map((c) => [c.method, c.url])).toEqual(
      Array.from({ length: 6 }, () => ["POST", "/api/settings/permissions"]),
    );
    expect(calls.map((c) => c.body)).toEqual([
      { scope: "project", cwd: ROOT, ruleDelta: { kind: "deny", add: ["Bash(rm *)"] } },
      { scope: "local", cwd: ROOT, ruleDelta: { kind: "allow", remove: ["Read"] } },
      { scope: "user", patch: { ask: ["WebFetch"] } },
      { scope: "project", cwd: ROOT, patch: { blockReadsOutsideWorkingDirectories: true } },
      { scope: "local", cwd: ROOT, patch: { blockWritesOutsideWorkingDirectories: false } },
      { scope: "user", patch: { denyInsteadOfPrompting: true } },
    ]);
  });
});

describe("the request shapes", () => {
  test("permissionsUrl", () => {
    expect(permissionsUrl("")).toBe("/api/settings/permissions");
    expect(permissionsUrl("/a b/c?d")).toBe("/api/settings/permissions?cwd=%2Fa%20b%2Fc%3Fd");
  });

  test("permissionsBody keeps the key order the Rust port sends: scope, cwd, change", () => {
    expect(permissionsBody("project", "/w", { ruleDelta: { kind: "allow", add: ["Read"] } })).toBe(
      '{"scope":"project","cwd":"/w","ruleDelta":{"kind":"allow","add":["Read"]}}',
    );
    expect(permissionsBody("user", "/w", { patch: { denyInsteadOfPrompting: false } })).toBe(
      '{"scope":"user","patch":{"denyInsteadOfPrompting":false}}',
    );
    // No workspace: no `cwd`, so the route keeps its own fallback.
    expect(permissionsBody("local", "", { patch: { blockReadsOutsideWorkingDirectories: true } })).toBe(
      '{"scope":"local","patch":{"blockReadsOutsideWorkingDirectories":true}}',
    );
  });
});
