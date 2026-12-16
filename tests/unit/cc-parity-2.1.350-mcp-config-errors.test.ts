import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import {
  describeJsonSyntaxError,
  findConfigShapeErrors,
  listConfigured,
  listConfiguredWithErrors,
} from "@/lib/server/mcp";

/**
 * CC 2.1.349 parity — "[VSCode] Fixed the MCP servers dialog giving no reason
 * when a server didn't load because of a mistake in its config, such as a
 * missing `type` or invalid JSON in `.mcp.json`". Claudius's /mcp page had the
 * same gap: an unparseable `.mcp.json` 500'd the whole list, and an entry with
 * a `url` but no `type` rendered as `[?]` with no reason.
 */
describe("findConfigShapeErrors", () => {
  test("well-formed stdio / http / sse entries have no errors", () => {
    expect(findConfigShapeErrors({ command: "npx", args: ["x"] })).toEqual([]);
    expect(findConfigShapeErrors({ type: "stdio", command: "npx" })).toEqual([]);
    expect(findConfigShapeErrors({ type: "http", url: "https://e.x/mcp" })).toEqual([]);
    expect(findConfigShapeErrors({ type: "sse", url: "https://e.x/sse" })).toEqual([]);
  });

  test("a url without a type names the missing type", () => {
    expect(findConfigShapeErrors({ url: "https://e.x/mcp" })).toEqual([
      'missing "type" — a server with a "url" needs "type": "http" (or "sse")',
    ]);
  });

  test("missing command / url and unknown types are reported", () => {
    expect(findConfigShapeErrors({ args: ["x"] })[0]).toMatch(/missing "command"/);
    expect(findConfigShapeErrors({ type: "stdio" })[0]).toMatch(/missing "command"/);
    expect(findConfigShapeErrors({ type: "http" })[0]).toMatch(/missing "url"/);
    expect(findConfigShapeErrors({ type: "htp", url: "https://e.x" })[0]).toMatch(/unknown "type" "htp"/);
    expect(findConfigShapeErrors("npx foo")[0]).toMatch(/isn't a JSON object/);
  });
});

describe("listConfiguredWithErrors", () => {
  let home: TmpHome;
  let cwd: string;

  beforeEach(async () => {
    home = makeTempHome();
    cwd = await fs.mkdtemp(join(tmpdir(), "claudius-mcp-cfg-err-"));
  });
  afterEach(async () => {
    home.restore();
    await fs.rm(cwd, { recursive: true, force: true });
  });

  test("invalid JSON in .mcp.json is reported by file and other files still list", async () => {
    await fs.writeFile(join(cwd, ".mcp.json"), '{ "mcpServers": { "a": { "command": "x" }, } }');
    await fs.mkdir(join(home.home, ".claude"), { recursive: true });
    await fs.writeFile(join(home.home, ".claude", "mcp.json"), '{"mcpServers":{"u":{"command":"echo"}}}');

    const { servers, fileErrors } = await listConfiguredWithErrors(cwd);
    expect(servers.map((s) => s.name)).toEqual(["u"]);
    expect(fileErrors).toHaveLength(1);
    expect(fileErrors[0].displayPath).toBe(".mcp.json");
    expect(fileErrors[0].reason).toMatch(/^invalid JSON at position \d+ \(line 1 column \d+\)$/);
    // The plain list no longer throws over it either.
    await expect(listConfigured(cwd)).resolves.toHaveLength(1);
  });

  test("top-level servers and a non-object mcpServers are file errors", async () => {
    await fs.writeFile(join(cwd, ".mcp.json"), '{"fs":{"command":"npx"}}');
    let r = await listConfiguredWithErrors(cwd);
    expect(r.fileErrors[0].reason).toMatch(/top level/);

    await fs.writeFile(join(cwd, ".mcp.json"), '{"mcpServers":[]}');
    r = await listConfiguredWithErrors(cwd);
    expect(r.fileErrors[0].reason).toMatch(/must be an object/);
  });

  test("a malformed entry is listed with its config errors", async () => {
    await fs.writeFile(
      join(cwd, ".mcp.json"),
      '{"mcpServers":{"remote":{"url":"https://e.x/mcp"},"ok":{"command":"echo"},"bad":"npx foo"}}',
    );
    const { servers, fileErrors } = await listConfiguredWithErrors(cwd);
    expect(fileErrors).toEqual([]);
    const byName = Object.fromEntries(servers.map((s) => [s.name, s]));
    expect(byName.remote.configErrors?.[0]).toMatch(/missing "type"/);
    expect(byName.ok.configErrors).toBeUndefined();
    expect(byName.bad.configErrors?.[0]).toMatch(/isn't a JSON object/);
  });
});

describe("describeJsonSyntaxError", () => {
  test("keeps the position but never V8's quoted excerpt of the file", () => {
    const parse = (t: string) => {
      try {
        JSON.parse(t);
      } catch (e) {
        return e as SyntaxError;
      }
      throw new Error("parsed");
    };
    const secret = '{"mcpServers":{"x":{"headers":{"Authorization":"Bearer sk-SECRET"}} oops';
    const reason = describeJsonSyntaxError(parse(secret));
    expect(reason).toMatch(/^invalid JSON/);
    expect(reason).not.toContain("sk-SECRET");
    expect(describeJsonSyntaxError(parse("{ nope"))).not.toContain("nope");
  });
});
