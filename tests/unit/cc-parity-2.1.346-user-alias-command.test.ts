import { describe, expect, test } from "vitest";
import {
  SLASH_COMMANDS,
  mergeSuggestions,
  userCommandOwnsAlias,
  type SdkSlashCommandInfo,
} from "@/lib/shared/slash-commands";

/**
 * CC 2.1.346 (FIX) — "Fixed typing /review or /new running a built-in command
 * instead of your own command of that name". `/new` is a registry alias of the
 * native `/clear`; per the SDK contract a typed alias runs a command that has
 * it as its name when one exists, so a user-defined `/new` must win — both on
 * send (forwarded to the SDK) and in the picker (the user's row is listed).
 */
describe("userCommandOwnsAlias (CC 2.1.346)", () => {
  test("a user command named like a registry alias owns it", () => {
    expect(userCommandOwnsAlias("new", [{ name: "new", description: "mine" }])).toBe(true);
    expect(userCommandOwnsAlias("reset", [{ name: "reset" }])).toBe(true);
  });

  test("a marked (built-in) row of that name does not count", () => {
    expect(userCommandOwnsAlias("new", [{ name: "new", builtin: true }])).toBe(false);
  });

  test("an older CC listing the name twice runs the marked row", () => {
    const sdk: SdkSlashCommandInfo[] = [{ name: "new" }, { name: "new", builtin: true }];
    expect(userCommandOwnsAlias("new", sdk)).toBe(false);
  });

  test("primary-name collisions keep current behaviour (bundled skills are unmarked)", () => {
    const sdk: SdkSlashCommandInfo[] = [{ name: "clear" }, { name: "review" }, { name: "schedule" }];
    expect(userCommandOwnsAlias("clear", sdk)).toBe(false);
    expect(userCommandOwnsAlias("review", sdk)).toBe(false);
    expect(userCommandOwnsAlias("schedule", sdk)).toBe(false);
  });

  test("a non-registry name, or no SDK list, is not an owned alias", () => {
    expect(userCommandOwnsAlias("deploy", [{ name: "deploy" }])).toBe(false);
    expect(userCommandOwnsAlias("new", undefined)).toBe(false);
    expect(userCommandOwnsAlias("new", [])).toBe(false);
    expect(userCommandOwnsAlias("new", [{ name: "other" }])).toBe(false);
  });
});

describe("mergeSuggestions with a user-owned alias (CC 2.1.346)", () => {
  const clearEntry = SLASH_COMMANDS.find((c) => c.id === "clear")!;

  test("the user's /new row is listed and the registry /clear row loses the alias", () => {
    const rich: SdkSlashCommandInfo[] = [{ name: "new", description: "My new command" }];
    const out = mergeSuggestions(["new"], [], rich);
    const news = out.filter((c) => c.name === "new");
    expect(news).toHaveLength(1);
    expect(news[0].source).toBe("sdk");
    expect(news[0].handler).toBe("sdk");
    expect(news[0].description).toBe("My new command");

    const clear = out.find((c) => c.id === "clear")!;
    expect(clear.source).toBe("registry");
    expect(clear.handler).toBe("native");
    expect(clear.aliases).toEqual(["reset"]);
    // The static registry itself is never mutated.
    expect(clearEntry.aliases).toEqual(["reset", "new"]);
  });

  test("owning every alias of an entry drops the aliases key", () => {
    const rich: SdkSlashCommandInfo[] = [{ name: "new" }, { name: "reset" }];
    const clear = mergeSuggestions([], [], rich).find((c) => c.id === "clear")!;
    expect(clear.aliases).toBeUndefined();
  });

  test("a name only in the init list (no builtin info) stays claimed by the registry", () => {
    const out = mergeSuggestions(["new"], [], []);
    expect(out.some((c) => c.name === "new")).toBe(false);
    expect(out.find((c) => c.id === "clear")!.aliases).toEqual(["reset", "new"]);
  });

  test("a marked built-in row of that name stays claimed by the registry", () => {
    const out = mergeSuggestions([], [], [{ name: "new", builtin: true }]);
    expect(out.some((c) => c.name === "new")).toBe(false);
    expect(out.find((c) => c.id === "clear")!.aliases).toEqual(["reset", "new"]);
  });

  test("registry rows are unchanged when no alias is owned", () => {
    const out = mergeSuggestions([], [], [{ name: "deploy" }]);
    for (const cmd of SLASH_COMMANDS) {
      expect(out.find((c) => c.id === cmd.id)).toEqual({ ...cmd, source: "registry" });
    }
  });
});
