/**
 * CC 2.1.346 parity — "Fixed the @ list attaching the wrong file, or none, for
 * some names with non-English letters, symbols or spaces".
 *
 * Two halves:
 *  - the composer quotes a picked / dropped path that isn't plain ASCII
 *    (`@"my file.ts"`), so the engine doesn't read `@my file.ts` as `@my`;
 *  - the @ search compares names in NFC, so a typed `café` finds a
 *    decomposed (NFD) `café.md` on disk, and vice versa.
 */
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import {
  atMentionBody,
  atMentionToken,
  itemToken,
  normalizeFileMentionQuery,
} from "@/components/chat/at-mention";
import { listFs } from "@/lib/server/fs-list";
import { normalizePathArg } from "@/lib/shared/slash-path-arg";

describe("atMentionToken", () => {
  test("plain ASCII paths stay unquoted", () => {
    expect(atMentionToken("lib/foo.ts")).toBe("@lib/foo.ts");
    expect(atMentionToken("src/my_file-2.test.ts")).toBe("@src/my_file-2.test.ts");
    expect(atMentionToken("/abs/path/x.md")).toBe("@/abs/path/x.md");
    expect(atMentionToken("docs/")).toBe("@docs/");
  });

  test("spaces are quoted, so the engine reads the whole name", () => {
    expect(atMentionToken("my file.ts")).toBe('@"my file.ts"');
    expect(atMentionToken("/Users/me/My Docs/notes.md")).toBe('@"/Users/me/My Docs/notes.md"');
  });

  test("non-English letters and symbols are quoted", () => {
    expect(atMentionToken("café.md")).toBe('@"café.md"');
    expect(atMentionToken("文档/说明.md")).toBe('@"文档/说明.md"');
    expect(atMentionToken("a&b(1).ts")).toBe('@"a&b(1).ts"');
    expect(atMentionToken("C:\\Users\\me\\x.ts")).toBe('@"C:\\Users\\me\\x.ts"');
  });

  test("a path with a double quote can't be quoted: spaces are backslash-escaped instead", () => {
    expect(atMentionToken('say "hi".txt')).toBe('@say\\ "hi".txt');
    expect(atMentionToken('a"b.txt')).toBe('@a"b.txt');
  });

  test("in the unquoted form a literal backslash is doubled so it isn't read as an escape", () => {
    expect(atMentionToken('a\\ "b".ts')).toBe('@a\\\\\\ "b".ts');
  });

  test("atMentionBody is the token without the @", () => {
    expect(atMentionBody("my file.ts")).toBe('"my file.ts"');
    expect(atMentionBody("lib/foo.ts")).toBe("lib/foo.ts");
  });
});

describe("itemToken (picker → insertAtMention body)", () => {
  test("file rows are quoted when needed", () => {
    expect(itemToken({ kind: "file", relPath: "my file.ts", type: "file" })).toBe('"my file.ts"');
    expect(itemToken({ kind: "file", relPath: "docs/naïve/", type: "dir" })).toBe('"docs/naïve/"');
    // composed like insertAtMention: `@<body> `
    expect(`@${itemToken({ kind: "file", relPath: "my file.ts", type: "file" })} `).toBe('@"my file.ts" ');
  });

  test("agent rows are never quoted, even with a plugin namespace colon", () => {
    expect(itemToken({ kind: "agent", name: "plugin:reviewer" })).toBe("agent-plugin:reviewer");
  });
});

describe("normalizeFileMentionQuery strips the quotes of a reopened token", () => {
  test('`"café.md"` searches for café.md', () => {
    expect(normalizeFileMentionQuery('"café.md"')).toBe("café.md");
    expect(normalizeFileMentionQuery('"caf')).toBe("caf");
    expect(normalizeFileMentionQuery("lib/foo")).toBe("lib/foo");
  });
});

describe("dropped quoted token still works as a /add-dir argument", () => {
  test("normalizePathArg round-trips atMentionToken", () => {
    for (const p of ["/tmp/My Dir", "/tmp/café", "/tmp/plain"]) {
      expect(normalizePathArg(atMentionToken(p))).toBe(p);
    }
    expect(normalizePathArg(atMentionToken('/tmp/say "hi"'))).toBe('/tmp/say "hi"');
  });
});

describe("searchFs matches names in NFC", () => {
  let cwd: string;
  beforeEach(() => {
    cwd = mkdtempSync(join(tmpdir(), "fs-list-nfc-"));
  });
  afterEach(() => {
    rmSync(cwd, { recursive: true, force: true });
  });

  test("an NFC query finds a decomposed (NFD) file name", async () => {
    writeFileSync(join(cwd, "cafe\u0301.md"), "");
    const onDisk = readdirSync(cwd)[0];
    const paths = (await listFs({ cwd, query: "caf\u00e9" })).map((e) => e.relPath);
    // The real on-disk name comes back, whatever form the filesystem kept.
    expect(paths).toEqual([onDisk]);
  });

  test("an NFD query finds a composed (NFC) file name", async () => {
    writeFileSync(join(cwd, "caf\u00e9.md"), "");
    const onDisk = readdirSync(cwd)[0];
    const paths = (await listFs({ cwd, query: "cafe\u0301" })).map((e) => e.relPath);
    expect(paths).toEqual([onDisk]);
  });

  test("case-insensitive on non-ASCII letters too", async () => {
    writeFileSync(join(cwd, "\u00c9t\u00e9.txt"), "");
    const paths = (await listFs({ cwd, query: "e\u0301te\u0301" })).map((e) => e.relPath);
    expect(paths).toHaveLength(1);
  });
});
