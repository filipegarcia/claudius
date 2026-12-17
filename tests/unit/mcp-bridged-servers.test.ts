import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import { bridgedMcpServers, listConfigured } from "@/lib/server/mcp";

/**
 * MCP servers a session hands the engine because it would not load them on
 * its own: `claude mcp add` servers in the terminal CLI's `~/.claude.json`
 * (sessions under an account profile read the profile dir's `.claude.json`
 * instead), and Claudius's user/local scopes (settings files, which the
 * engine never reads `mcpServers` from). Regression: a server added with the
 * terminal `claude` never showed up in Claudius.
 */
describe("bridgedMcpServers", () => {
  let home: TmpHome;
  let cwd: string;
  let profileDir: string;
  let prevConfigPath: string | undefined;

  const http = (url: string) => ({ type: "http" as const, url });

  async function writeJson(path: string, value: unknown) {
    await fs.mkdir(join(path, ".."), { recursive: true });
    await fs.writeFile(path, JSON.stringify(value));
  }

  beforeEach(async () => {
    prevConfigPath = process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    delete process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    home = makeTempHome();
    cwd = await fs.mkdtemp(join(tmpdir(), "claudius-bridge-cwd-"));
    profileDir = join(home.home, ".claude", ".claudius", "profiles", "acc_test");
    await fs.mkdir(profileDir, { recursive: true });
  });
  afterEach(async () => {
    home.restore();
    await fs.rm(cwd, { recursive: true, force: true });
    if (prevConfigPath === undefined) delete process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    else process.env.CLAUDIUS_CLAUDE_CONFIG_PATH = prevConfigPath;
  });

  test("under a profile, ~/.claude.json user and local servers are bridged", async () => {
    await writeJson(join(home.home, ".claude.json"), {
      mcpServers: { everywhere: http("https://u.example/mcp") },
      projects: {
        [cwd]: { mcpServers: { here: http("https://l.example/mcp") } },
        "/somewhere/else": { mcpServers: { elsewhere: http("https://x.example/mcp") } },
      },
    });
    await writeJson(join(profileDir, ".claude.json"), { projects: { [cwd]: { mcpServers: {} } } });

    await expect(bridgedMcpServers(cwd, profileDir)).resolves.toEqual({
      everywhere: http("https://u.example/mcp"),
      here: http("https://l.example/mcp"),
    });
  });

  test("without a profile the engine reads ~/.claude.json itself, so nothing from it is bridged", async () => {
    await writeJson(join(home.home, ".claude.json"), {
      mcpServers: { everywhere: http("https://u.example/mcp") },
      projects: { [cwd]: { mcpServers: { here: http("https://l.example/mcp") } } },
    });
    await expect(bridgedMcpServers(cwd, undefined)).resolves.toEqual({});
    await expect(bridgedMcpServers(cwd, home.home)).resolves.toEqual({});
  });

  test("Claudius's settings.json and settings.local.json servers are bridged with or without a profile", async () => {
    await writeJson(join(home.home, ".claude", "settings.json"), { mcpServers: { u: http("https://u/mcp") } });
    await writeJson(join(cwd, ".claude", "settings.local.json"), { mcpServers: { l: http("https://l/mcp") } });
    const expected = { u: http("https://u/mcp"), l: http("https://l/mcp") };
    await expect(bridgedMcpServers(cwd, undefined)).resolves.toEqual(expected);
    await expect(bridgedMcpServers(cwd, profileDir)).resolves.toEqual(expected);
  });

  test("names the engine loads itself (.mcp.json, the profile's .claude.json) are left out", async () => {
    await writeJson(join(cwd, ".mcp.json"), { mcpServers: { proj: http("https://p/mcp") } });
    await writeJson(join(profileDir, ".claude.json"), {
      mcpServers: { mine: http("https://profile/mcp") },
    });
    await writeJson(join(home.home, ".claude.json"), {
      mcpServers: { mine: http("https://home/mcp"), other: http("https://o/mcp") },
      projects: { [cwd]: { mcpServers: { proj: http("https://home-local/mcp") } } },
    });
    await expect(bridgedMcpServers(cwd, profileDir)).resolves.toEqual({ other: http("https://o/mcp") });
  });

  test("local beats user for the same name", async () => {
    await writeJson(join(home.home, ".claude.json"), {
      mcpServers: { s: http("https://home-user/mcp") },
      projects: { [cwd]: { mcpServers: { s: http("https://home-local/mcp") } } },
    });
    await writeJson(join(home.home, ".claude", "settings.json"), { mcpServers: { t: http("https://settings-user/mcp") } });
    await writeJson(join(cwd, ".claude", "settings.local.json"), { mcpServers: { t: http("https://settings-local/mcp") } });
    await expect(bridgedMcpServers(cwd, profileDir)).resolves.toEqual({
      s: http("https://home-local/mcp"),
      t: http("https://settings-local/mcp"),
    });
  });

  test("a malformed config file is skipped, not thrown", async () => {
    await fs.writeFile(join(home.home, ".claude.json"), "{ nope");
    await writeJson(join(cwd, ".claude", "settings.local.json"), { mcpServers: { l: http("https://l/mcp") } });
    await fs.writeFile(join(profileDir, ".claude.json"), "{ also nope");
    await expect(bridgedMcpServers(cwd, profileDir)).resolves.toEqual({ l: http("https://l/mcp") });
  });
});

describe("listConfigured with ~/.claude.json", () => {
  let home: TmpHome;
  let cwd: string;
  let prevConfigPath: string | undefined;

  beforeEach(async () => {
    prevConfigPath = process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    delete process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    home = makeTempHome();
    cwd = await fs.mkdtemp(join(tmpdir(), "claudius-list-cwd-"));
  });
  afterEach(async () => {
    home.restore();
    await fs.rm(cwd, { recursive: true, force: true });
    if (prevConfigPath === undefined) delete process.env.CLAUDIUS_CLAUDE_CONFIG_PATH;
    else process.env.CLAUDIUS_CLAUDE_CONFIG_PATH = prevConfigPath;
  });

  test("lists claude CLI servers as read-only, after any same-named Claudius entry", async () => {
    await fs.writeFile(
      join(cwd, ".mcp.json"),
      JSON.stringify({ mcpServers: { shared: { type: "http", url: "https://p/mcp" } } }),
    );
    await fs.writeFile(
      join(home.home, ".claude.json"),
      JSON.stringify({
        mcpServers: { cliUser: { type: "http", url: "https://u/mcp" } },
        projects: {
          [cwd]: {
            mcpServers: {
              cliLocal: { command: "npx", args: ["x"] },
              shared: { type: "http", url: "https://home/mcp" },
            },
          },
        },
      }),
    );
    await expect(listConfigured(cwd)).resolves.toEqual([
      // CC 2.1.352 — unapproved project server.
      { scope: "project", name: "shared", config: { type: "http", url: "https://p/mcp" }, pendingApproval: true },
      { scope: "user", name: "cliUser", config: { type: "http", url: "https://u/mcp" }, source: "claude-json" },
      { scope: "local", name: "cliLocal", config: { command: "npx", args: ["x"] }, source: "claude-json" },
    ]);
  });
});
