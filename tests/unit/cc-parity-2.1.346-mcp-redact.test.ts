import { describe, expect, test } from "vitest";
import { MCP_REDACTED, redactMcpConfigSecrets, redactMcpServerList } from "@/lib/shared/mcp-redact";

/**
 * CC 2.1.346 — "Changed `claude mcp get` to hide secret header and
 * environment values, such as Authorization tokens; scripts that read them
 * now get [REDACTED]". GET /api/mcp runs every configured / live-status
 * server config through these before it reaches the browser.
 */
describe("redactMcpConfigSecrets", () => {
  test("uses the CLI's wording", () => {
    expect(MCP_REDACTED).toBe("[REDACTED]");
  });

  test("http: every header value is redacted, keys and other fields kept", () => {
    const cfg = {
      type: "http",
      url: "https://example.com/mcp",
      headers: { Authorization: "Bearer sk-secret-123", "X-Team": "eng" },
      alwaysLoad: true,
    };
    expect(redactMcpConfigSecrets(cfg)).toEqual({
      type: "http",
      url: "https://example.com/mcp",
      headers: { Authorization: "[REDACTED]", "X-Team": "[REDACTED]" },
      alwaysLoad: true,
    });
  });

  test("stdio: every env value is redacted, command/args kept", () => {
    const cfg = { command: "npx", args: ["-y", "srv"], env: { API_KEY: "secret", DEBUG: "1" } };
    expect(redactMcpConfigSecrets(cfg)).toEqual({
      command: "npx",
      args: ["-y", "srv"],
      env: { API_KEY: "[REDACTED]", DEBUG: "[REDACTED]" },
    });
  });

  test("non-string values are redacted too", () => {
    const cfg = { command: "x", env: { A: 1, B: null } };
    expect(redactMcpConfigSecrets(cfg)).toEqual({ command: "x", env: { A: "[REDACTED]", B: "[REDACTED]" } });
  });

  test("empty records stay empty", () => {
    expect(redactMcpConfigSecrets({ type: "sse", url: "u", headers: {} })).toEqual({
      type: "sse",
      url: "u",
      headers: {},
    });
  });

  test("headersHelper (a command) is left as-is", () => {
    const cfg = { type: "http", url: "u", headersHelper: "/usr/local/bin/get-token", headers: { A: "b" } };
    expect(redactMcpConfigSecrets(cfg)).toEqual({
      type: "http",
      url: "u",
      headersHelper: "/usr/local/bin/get-token",
      headers: { A: "[REDACTED]" },
    });
  });

  test("configs without secret records pass through by identity", () => {
    const proxy = { type: "claudeai-proxy", url: "https://mcp.example", id: "abc" };
    expect(redactMcpConfigSecrets(proxy)).toBe(proxy);
    const sdk = { type: "sdk", name: "claudius_goal" };
    expect(redactMcpConfigSecrets(sdk)).toBe(sdk);
  });

  test("non-object input passes through", () => {
    expect(redactMcpConfigSecrets(null)).toBeNull();
    expect(redactMcpConfigSecrets(undefined)).toBeUndefined();
    expect(redactMcpConfigSecrets("str")).toBe("str");
    const arr = [1, 2];
    expect(redactMcpConfigSecrets(arr)).toBe(arr);
  });

  test("a headers/env field that isn't a plain object is left alone", () => {
    const cfg = { command: "x", env: ["A=1"], headers: "Authorization: x" };
    expect(redactMcpConfigSecrets(cfg)).toBe(cfg);
  });

  test("does not mutate its input", () => {
    const cfg = { type: "http", url: "u", headers: { Authorization: "Bearer t" } };
    const snapshot = JSON.parse(JSON.stringify(cfg));
    const out = redactMcpConfigSecrets(cfg);
    expect(cfg).toEqual(snapshot);
    expect(out).not.toBe(cfg);
    expect(out.headers).not.toBe(cfg.headers);
  });
});

describe("redactMcpServerList", () => {
  test("redacts each entry's config, keeping the rest of the entry", () => {
    const list = [
      {
        scope: "project",
        name: "a",
        config: { type: "http", url: "u", headers: { Authorization: "Bearer sk-secret-123" } },
        warnings: ['header value for "Authorization" has leading/trailing whitespace'],
      },
      { name: "b", status: "connected", config: { command: "c", env: { K: "v" } } },
      { name: "c", status: "connected" },
    ];
    const out = redactMcpServerList(list);
    expect(out).toEqual([
      {
        scope: "project",
        name: "a",
        config: { type: "http", url: "u", headers: { Authorization: "[REDACTED]" } },
        warnings: ['header value for "Authorization" has leading/trailing whitespace'],
      },
      { name: "b", status: "connected", config: { command: "c", env: { K: "[REDACTED]" } } },
      { name: "c", status: "connected" },
    ]);
    expect(JSON.stringify(out)).not.toContain("sk-secret-123");
    expect(list[0].config?.headers?.Authorization).toBe("Bearer sk-secret-123");
  });

  test("null / non-array passes through", () => {
    expect(redactMcpServerList(null)).toBeNull();
    expect(redactMcpServerList(undefined)).toBeUndefined();
  });
});
