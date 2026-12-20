import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import { listConfigured, removeServer, upsertServer } from "@/lib/server/mcp";

/**
 * CC 2.1.334 parity — "Fixed files that start with a UTF-8 byte-order mark
 * being misread: `.mcp.json` …". A BOM-prefixed `.mcp.json` (Windows
 * Notepad's default) made `JSON.parse` throw, so GET /api/mcp 500'd and
 * add/remove into that file failed.
 */
const BOM = "﻿";

describe("BOM-prefixed .mcp.json", () => {
  let home: TmpHome;
  let cwd: string;

  beforeEach(async () => {
    home = makeTempHome();
    cwd = await fs.mkdtemp(join(tmpdir(), "claudius-bom-mcp-"));
  });
  afterEach(async () => {
    home.restore();
    await fs.rm(cwd, { recursive: true, force: true });
  });

  test("a project .mcp.json with a BOM lists its servers", async () => {
    await fs.writeFile(join(cwd, ".mcp.json"), `${BOM}{"mcpServers":{"x":{"command":"echo"}}}`);
    await expect(listConfigured(cwd)).resolves.toEqual([
      // CC 2.1.352 — unapproved project server.
      { scope: "project", name: "x", config: { command: "echo" }, pendingApproval: true },
    ]);
  });

  test("a user mcp.json with a BOM lists its servers", async () => {
    await fs.mkdir(join(home.home, ".claude"), { recursive: true });
    await fs.writeFile(join(home.home, ".claude", "mcp.json"), `${BOM}{"mcpServers":{"u":{"command":"echo"}}}`);
    const listed = await listConfigured(cwd);
    expect(listed.map((s) => s.name)).toEqual(["u"]);
  });

  test("adding into a BOM-prefixed file keeps the existing server and writes no BOM", async () => {
    const file = join(cwd, ".mcp.json");
    await fs.writeFile(file, `${BOM}{"mcpServers":{"x":{"command":"echo"}}}`);
    await upsertServer("project", cwd, "fs", { command: "npx", args: ["fs-mcp"] });
    const raw = await fs.readFile(file, "utf8");
    expect(raw.charCodeAt(0)).not.toBe(0xfeff);
    expect(Object.keys(JSON.parse(raw).mcpServers).sort()).toEqual(["fs", "x"]);
  });

  test("removing from a BOM-prefixed file works", async () => {
    await fs.writeFile(join(cwd, ".mcp.json"), `${BOM}{"mcpServers":{"x":{"command":"echo"}}}`);
    await expect(removeServer("project", cwd, "x")).resolves.toBe(true);
  });

  test("a BOM-only file reads as empty", async () => {
    await fs.writeFile(join(cwd, ".mcp.json"), BOM);
    await expect(listConfigured(cwd)).resolves.toEqual([]);
  });
});
