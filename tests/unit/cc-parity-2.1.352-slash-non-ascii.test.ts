import { describe, expect, test } from "vitest";

import {
  descriptionWordPrefixScore,
  findListedSlashCommand,
  findSlashCommand,
  foldSlashText,
  fuzzySlashMatchIndices,
  isConfidentSlashMatch,
  isSlashCommandHead,
} from "@/lib/shared/slash-commands";

/**
 * CC 2.1.352 — "Fixed the `/` menu closing when typing a command or skill name
 * with accented, Japanese, Chinese, Korean or Cyrillic letters".
 *
 * Claudius's composer had its own copy of this bug: the dispatch check was
 * ASCII-only (`/обзор` went out as prose), and the picker lowercased only the
 * query and never NFC-folded, so a capitalised Cyrillic name or an NFD-stored
 * accented / Hangul name matched nothing and the menu closed.
 */
describe("isSlashCommandHead — non-ASCII names", () => {
  test.each(["обзор", "レビュー", "审查", "리뷰", "café", "cafe\u0301", "plugin:обзор", "my-skill_2"])("%s is a command head", (head) => {
    expect(isSlashCommandHead(head)).toBe(true);
  });

  test.each(["usr/bin/x", "--flag", "é/x", "-обзор", ""])("%s is still not a command head", (head) => {
    expect(isSlashCommandHead(head)).toBe(false);
  });

  test("an unknown non-ASCII head is command-shaped like an unknown ASCII one", () => {
    expect(isSlashCommandHead("нетакой")).toBe(isSlashCommandHead("lkjasdf"));
    expect(findSlashCommand("нетакой")).toBeUndefined();
  });
});

describe("picker matching folds NFC + case", () => {
  const nfdCafe = "cafe\u0301";
  const nfdReview = "리뷰".normalize("NFD");

  test("foldSlashText composes and lowercases", () => {
    expect(foldSlashText(nfdCafe)).toBe("café");
    expect(foldSlashText("Обзор")).toBe("обзор");
  });

  test("an NFD name is matched by an NFC query", () => {
    expect(fuzzySlashMatchIndices("caf\u00e9", nfdCafe)).toEqual([0, 1, 2, 3]);
    expect(fuzzySlashMatchIndices("리", nfdReview)).toEqual([0]);
    expect(isConfidentSlashMatch({ name: nfdCafe }, "café")).toBe(true);
  });

  test("a capitalised Cyrillic name is matched by a lowercase query, and vice versa", () => {
    expect(fuzzySlashMatchIndices("об", "Обзор")).toEqual([0, 1]);
    expect(isConfidentSlashMatch({ name: "Обзор" }, "об")).toBe(true);
    expect(isConfidentSlashMatch({ name: "обзор" }, "Об")).toBe(true);
    expect(isConfidentSlashMatch({ name: "x", aliases: ["Ревью"] }, "рев")).toBe(true);
  });

  test("Japanese / accented description words match by prefix", () => {
    expect(descriptionWordPrefixScore("レビュー", "コード レビュー を実行")).toBe(10);
    expect(descriptionWordPrefixScore("résu", "Écrire un résumé")).toBe(10);
    expect(descriptionWordPrefixScore("обз", "Сделать обзор кода")).toBe(10);
  });

  test("ASCII behaviour is unchanged", () => {
    expect(isConfidentSlashMatch({ name: "review", aliases: ["code-review"] }, "code")).toBe(true);
    expect(descriptionWordPrefixScore("bra", "Review the current branch")).toBe(10);
    expect(descriptionWordPrefixScore("ran", "Review the current branch")).toBe(0);
  });
});

describe("findListedSlashCommand — dispatch of an NFC-typed head", () => {
  test("returns the SDK's NFD spelling for an NFC head", () => {
    expect(findListedSlashCommand(["compact", "cafe\u0301-notes"], "caf\u00e9-notes")).toBe("cafe\u0301-notes");
  });
  test("stays case-sensitive and misses unknown names", () => {
    expect(findListedSlashCommand(["Обзор"], "обзор")).toBeUndefined();
    expect(findListedSlashCommand(["compact"], "nope")).toBeUndefined();
  });
});

describe("/code-review catalog row (CC 2.1.352)", () => {
  test("a short hint plus --stack / --comment in the description", () => {
    const row = findSlashCommand("code-review");
    expect(row?.argsHint).toBe("[level] [target | --stack] [flags] | ultra");
    expect(row?.description).toContain("--stack");
    expect(row?.description).toContain("--comment");
  });
});
