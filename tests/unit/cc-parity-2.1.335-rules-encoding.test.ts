import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { readRule, readRuleDetailed, writeRule } from "@/lib/server/rules";

/**
 * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
 * that isn't saved as UTF-8".
 *
 * The Rules pane on the Memory page edits `.claude/rules/*.md` next to
 * CLAUDE.md, and `rules.ts` used to read and write them as UTF-8
 * unconditionally — a Windows-1252 rule turned into U+FFFD on save and a
 * UTF-16LE one into garbage. Now an editable encoding round-trips (BOM kept)
 * and anything else is read-only: the overwrite is refused with 409 and the
 * file is left byte-identical.
 */

function utf16le(text: string): Buffer {
  return Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]);
}

describe("rule files keep their encoding", () => {
  let cwd: string;
  let rdir: string;

  beforeEach(async () => {
    cwd = await fs.mkdtemp(join(tmpdir(), "claudius-rules-enc-"));
    rdir = join(cwd, ".claude", "rules");
    await fs.mkdir(rdir, { recursive: true });
  });
  afterEach(async () => {
    await fs.rm(cwd, { recursive: true, force: true });
  });

  test("a Windows-1252 rule reads as a read-only preview and an overwrite is refused (409), bytes untouched", async () => {
    const path = join(rdir, "legacy.md");
    const original = Buffer.from("# R\xe8gles\n\nCaf\xe9 \x97 au lait\n", "latin1");
    await fs.writeFile(path, original);

    const read = await readRuleDetailed("project", "legacy.md", cwd);
    expect(read).toMatchObject({ content: "# Règles\n\nCafé — au lait\n", editable: false });
    expect(read?.readOnlyReason).toBe(
      "Read-only: this file's encoding (likely Windows-1252, Shift-JIS or GBK) isn't UTF-8, and saving would convert it.",
    );
    // The plain string API (used by /doctor) gets the same preview, not U+FFFD.
    expect(await readRule("project", "legacy.md", cwd)).toBe("# Règles\n\nCafé — au lait\n");

    const res = await writeRule("project", "legacy.md", "# Règles\n\nedited\n", cwd, true);
    expect(res).toEqual({ ok: false, status: 409, error: read?.readOnlyReason });
    expect((await fs.readFile(path)).equals(original)).toBe(true);
  });

  test("a UTF-16LE + BOM rule decodes properly and is saved back as UTF-16LE (BOM kept)", async () => {
    const path = join(rdir, "style.md");
    await fs.writeFile(path, utf16le("# Style\n\nUse café ☕ tone.\n"));

    const read = await readRuleDetailed("project", "style.md", cwd);
    expect(read).toEqual({ content: "# Style\n\nUse café ☕ tone.\n", editable: true });

    const res = await writeRule("project", "style.md", "# Style\n\nUse café ☕ tone.\n- Added\n", cwd, true);
    expect(res.ok).toBe(true);
    expect((await fs.readFile(path)).equals(utf16le("# Style\n\nUse café ☕ tone.\n- Added\n"))).toBe(true);
    expect(await readRule("project", "style.md", cwd)).toBe("# Style\n\nUse café ☕ tone.\n- Added\n");
  });

  test("a UTF-8 rule with a BOM keeps its BOM on save", async () => {
    const path = join(rdir, "bom.md");
    await fs.writeFile(path, Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from("héllo\n")]));
    expect(await readRule("project", "bom.md", cwd)).toBe("héllo\n");
    expect((await writeRule("project", "bom.md", "héllo\nworld\n", cwd, true)).ok).toBe(true);
    expect((await fs.readFile(path)).equals(Buffer.from("﻿héllo\nworld\n", "utf8"))).toBe(true);
  });

  test("a new rule is created as plain UTF-8", async () => {
    expect((await writeRule("project", "new.md", "née\n", cwd)).ok).toBe(true);
    expect((await fs.readFile(join(rdir, "new.md"))).equals(Buffer.from("née\n", "utf8"))).toBe(true);
  });
});
