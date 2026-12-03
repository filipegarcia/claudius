import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, test } from "vitest";
import { hooksHaveCommand, isOfferableOption, offerableOptions, parseUserConfig } from "@/lib/shared/plugin-config";
import { enrichInstalled } from "@/lib/server/plugins";

/**
 * CC 2.1.336 — "Improved `/plugin` to stop offering Configure options for
 * plugin options whose one choice is already the default, unless the plugin
 * has command hooks".
 */
const MANIFEST = {
  name: "demo",
  userConfig: {
    region: { type: "string", options: ["us"], default: "us", title: "Region" },
    tier: { type: "string", options: ["free", "pro"], default: "free" },
    token: { type: "string" },
  },
};

describe("isOfferableOption", () => {
  const [region, tier, token] = parseUserConfig(MANIFEST);
  test("a single choice that is already the default is not offered", () => {
    expect(isOfferableOption(region, { hasCommandHooks: false })).toBe(false);
  });
  test("…unless the plugin has command hooks", () => {
    expect(isOfferableOption(region, { hasCommandHooks: true })).toBe(true);
  });
  test("real choices and free-form options are still offered", () => {
    expect(isOfferableOption(tier, { hasCommandHooks: false })).toBe(true);
    expect(isOfferableOption(token, { hasCommandHooks: false })).toBe(true);
  });
  test("a single choice with no default, or another default, is offered", () => {
    expect(isOfferableOption({ name: "a", type: "enum", options: ["us"] }, { hasCommandHooks: false })).toBe(true);
    expect(
      isOfferableOption({ name: "a", type: "enum", options: ["us"], default: "eu" }, { hasCommandHooks: false }),
    ).toBe(true);
  });
  test("offerableOptions filters a list", () => {
    expect(offerableOptions(parseUserConfig(MANIFEST), false).map((o) => o.name)).toEqual(["tier", "token"]);
    expect(offerableOptions(parseUserConfig(MANIFEST), true).map((o) => o.name)).toEqual(["region", "tier", "token"]);
    expect(offerableOptions(undefined, undefined)).toEqual([]);
  });
});

describe("hooksHaveCommand", () => {
  test("finds a command hook in the hooks.json shape", () => {
    expect(
      hooksHaveCommand({
        hooks: { PreToolUse: [{ matcher: "Bash", hooks: [{ type: "command", command: "./check.sh" }] }] },
      }),
    ).toBe(true);
  });
  test("prompt-only hooks and junk are not command hooks", () => {
    expect(hooksHaveCommand({ hooks: { Stop: [{ hooks: [{ type: "prompt", prompt: "x" }] }] } })).toBe(false);
    expect(hooksHaveCommand(null)).toBe(false);
    expect(hooksHaveCommand("command")).toBe(false);
    expect(hooksHaveCommand({ type: "command" })).toBe(false);
  });
});

describe("enrichInstalled hasCommandHooks", () => {
  const dirs: string[] = [];
  afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
  });
  function plugin(files: Record<string, unknown>): string {
    const root = mkdtempSync(join(tmpdir(), "cc2336-plugin-"));
    dirs.push(root);
    for (const [rel, body] of Object.entries(files)) {
      mkdirSync(join(root, rel, ".."), { recursive: true });
      writeFileSync(join(root, rel), typeof body === "string" ? body : JSON.stringify(body));
    }
    return root;
  }

  test("reads hooks/hooks.json (with a BOM)", async () => {
    const root = plugin({
      ".claude-plugin/plugin.json": MANIFEST,
      "hooks/hooks.json": "﻿" + JSON.stringify({ hooks: { Stop: [{ hooks: [{ type: "command", command: "x" }] }] } }),
    });
    const [info] = await enrichInstalled([{ name: "demo", path: root }]);
    expect(info.hasCommandHooks).toBe(true);
  });

  test("reads a hooks file the manifest names, and inline hooks", async () => {
    const named = plugin({
      ".claude-plugin/plugin.json": { ...MANIFEST, hooks: "./config/my-hooks.json" },
      "config/my-hooks.json": { hooks: { Stop: [{ hooks: [{ type: "command", command: "x" }] }] } },
    });
    const inline = plugin({
      ".claude-plugin/plugin.json": {
        ...MANIFEST,
        hooks: { PostToolUse: [{ hooks: [{ type: "command", command: "y" }] }] },
      },
    });
    const [a, b] = await enrichInstalled([
      { name: "named", path: named },
      { name: "inline", path: inline },
    ]);
    expect(a.hasCommandHooks).toBe(true);
    expect(b.hasCommandHooks).toBe(true);
  });

  test("no hooks, or a hooks path outside the plugin, reads as none", async () => {
    const outside = plugin({ "x.json": { hooks: { Stop: [{ hooks: [{ type: "command", command: "z" }] }] } } });
    const root = plugin({ ".claude-plugin/plugin.json": { ...MANIFEST, hooks: `${outside}/x.json` } });
    const bare = plugin({ ".claude-plugin/plugin.json": MANIFEST });
    const [a, b] = await enrichInstalled([
      { name: "escape", path: root },
      { name: "bare", path: bare },
    ]);
    expect(a.hasCommandHooks).toBeUndefined();
    expect(b.hasCommandHooks).toBeUndefined();
  });
});

describe("2.1.336 follow-ups", () => {
  const [region] = parseUserConfig(MANIFEST);
  test("a saved value that isn't the default keeps the option, so it can be reset", () => {
    expect(isOfferableOption(region, { hasCommandHooks: false, values: { region: "eu-west-1" } })).toBe(true);
    expect(isOfferableOption(region, { hasCommandHooks: false, values: { region: "us" } })).toBe(false);
    expect(isOfferableOption(region, { hasCommandHooks: false, values: {} })).toBe(false);
  });
  test("inline hooks inside an array are found", () => {
    expect(hooksHaveCommand(["./hooks/a.json", { Stop: [{ hooks: [{ type: "command", command: "x" }] }] }])).toBe(
      true,
    );
  });
});
