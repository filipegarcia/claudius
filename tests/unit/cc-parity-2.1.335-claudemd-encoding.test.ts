import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import { ClaudeMdEncodingError, readScope, writeScope } from "@/lib/server/claudemd";
import {
  appendMemoryIndex,
  autoMemoryDir,
  deleteMemoryFile,
  patchMemoryFile,
  readMemoryFile,
  writeMemoryFile,
} from "@/lib/server/auto-memory";

/**
 * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
 * that isn't saved as UTF-8".
 *
 * Claudius's Memory page saves CLAUDE.md through `writeScope`, and the
 * auto-memory helpers rewrite MEMORY.md whole on every index edit. Both used
 * to read and write UTF-8 unconditionally, so a UTF-16LE file came back as
 * U+FFFD soup and a Windows-1252 `é` (0xE9) became `ef bf bd` on save. Now a
 * UTF-16LE / UTF-8-with-BOM file round-trips in its own encoding, and one we
 * can't write back (Windows-1252, Shift-JIS, UTF-16BE, …) is read-only.
 */

function utf16le(text: string): Buffer {
  return Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]);
}

describe("CLAUDE.md encoding (readScope / writeScope)", () => {
  let dir: string;

  beforeEach(async () => {
    dir = await fs.mkdtemp(join(tmpdir(), "claudius-claudemd-enc-"));
  });
  afterEach(async () => {
    await fs.rm(dir, { recursive: true, force: true });
  });

  test("UTF-16LE with BOM decodes properly and is saved back as UTF-16LE (BOM kept)", async () => {
    const path = join(dir, "CLAUDE.md");
    await fs.writeFile(path, utf16le("# Règles\n\nUse café ☕ style.\n"));

    const file = await readScope("project", dir);
    expect(file.content).toBe("# Règles\n\nUse café ☕ style.\n");
    expect(file).toMatchObject({ encoding: "utf-16le", encodingLabel: "UTF-16LE", editable: true });
    expect(file.readOnlyReason).toBeUndefined();

    const edited = file.content.replace("style.", "style.\n- Added line");
    await writeScope("project", dir, edited);
    const bytes = await fs.readFile(path);
    expect(bytes.equals(utf16le("# Règles\n\nUse café ☕ style.\n- Added line\n"))).toBe(true);
  });

  test("UTF-8 with BOM keeps its BOM on save", async () => {
    const path = join(dir, "CLAUDE.local.md");
    await fs.writeFile(path, Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from("héllo\n")]));
    const file = await readScope("local", dir);
    expect(file).toMatchObject({ content: "héllo\n", encoding: "utf-8-bom", editable: true });
    await writeScope("local", dir, "héllo\nworld\n");
    expect((await fs.readFile(path)).equals(Buffer.from("﻿héllo\nworld\n", "utf8"))).toBe(true);
  });

  test("Windows-1252 / Latin-1 opens read-only and a save is refused with the bytes untouched", async () => {
    const path = join(dir, "CLAUDE.md");
    const original = Buffer.from("# Notes\n\nCaf\xe9 au lait\n", "latin1");
    await fs.writeFile(path, original);

    const file = await readScope("project", dir);
    expect(file.editable).toBe(false);
    expect(file.encoding).toBe("unsupported");
    // Best-effort preview, not U+FFFD.
    expect(file.content).toBe("# Notes\n\nCafé au lait\n");
    expect(file.readOnlyReason).toBe(
      "This CLAUDE.md isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK). Claudius opens it read-only so saving can't corrupt it.",
    );

    await expect(writeScope("project", dir, file.content + "more\n")).rejects.toBeInstanceOf(ClaudeMdEncodingError);
    expect((await fs.readFile(path)).equals(original)).toBe(true);
  });

  test("UTF-16BE names the encoding in the read-only reason", async () => {
    await fs.mkdir(join(dir, ".claude"));
    const be = Buffer.from(utf16le("hi\n").subarray(2)).swap16();
    await fs.writeFile(join(dir, ".claude", "CLAUDE.md"), Buffer.concat([Buffer.from([0xfe, 0xff]), be]));
    const file = await readScope("project-claude", dir);
    expect(file).toMatchObject({ content: "hi\n", editable: false, encodingLabel: "UTF-16BE" });
    expect(file.readOnlyReason).toBe(
      "This CLAUDE.md is saved as UTF-16BE. Claudius opens it read-only so saving can't corrupt it.",
    );
  });

  test("the AGENTS.md fallback is detected on the path it writes to", async () => {
    const path = join(dir, "AGENTS.md");
    await fs.writeFile(path, utf16le("agents\n"));
    const file = await readScope("project", dir);
    expect(file).toMatchObject({ usingAgentsFallback: true, content: "agents\n", encoding: "utf-16le" });
    await writeScope("project", dir, "agents v2\n");
    expect((await fs.readFile(path)).equals(utf16le("agents v2\n"))).toBe(true);
  });

  test("a missing file reads as editable UTF-8 and is created as plain UTF-8", async () => {
    const file = await readScope("local", dir);
    expect(file).toMatchObject({ exists: false, encoding: "utf-8", editable: true });
    await writeScope("local", dir, "née\n");
    expect((await fs.readFile(join(dir, "CLAUDE.local.md"))).equals(Buffer.from("née\n", "utf8"))).toBe(true);
  });
});

describe("MEMORY.md / memory files keep their encoding", () => {
  let tmp: TmpHome;
  const cwd = "/tmp/claudius-enc-project";
  let mdir: string;
  let indexPath: string;

  beforeEach(async () => {
    tmp = makeTempHome();
    mdir = autoMemoryDir(cwd);
    indexPath = join(mdir, "MEMORY.md");
    await fs.mkdir(mdir, { recursive: true });
  });
  afterEach(() => {
    tmp.restore();
  });

  test("appendMemoryIndex appends to a UTF-16LE MEMORY.md in UTF-16LE", async () => {
    await fs.writeFile(indexPath, utf16le("- [Café](cafe.md) — préféré\n"));
    expect(await appendMemoryIndex(cwd, "tea.md", "Thé", "vert")).toEqual({ ok: true });
    const bytes = await fs.readFile(indexPath);
    expect(bytes.equals(utf16le("- [Café](cafe.md) — préféré\n- [Thé](tea.md) — vert\n"))).toBe(true);
  });

  test("replace / remove index lines keep UTF-16LE", async () => {
    await writeMemoryFile(cwd, { filename: "a.md", type: "user", name: "A", description: "first", body: "x" });
    // Convert the index to UTF-16LE, then add a second entry, patch and delete.
    const text = await fs.readFile(indexPath, "utf8");
    await fs.writeFile(indexPath, utf16le(text + "- [B](b.md) — second\n"));

    const patched = await patchMemoryFile(cwd, { filename: "a.md", description: "première" });
    expect(patched.ok).toBe(true);
    expect((await fs.readFile(indexPath)).equals(utf16le("- [A](a.md) — première\n- [B](b.md) — second\n"))).toBe(true);

    expect(await deleteMemoryFile(cwd, "a.md")).toEqual({ ok: true });
    expect((await fs.readFile(indexPath)).equals(utf16le("- [B](b.md) — second\n"))).toBe(true);
  });

  test("a Windows-1252 MEMORY.md refuses new memories (409) — nothing is written, the index untouched", async () => {
    const original = Buffer.from("- [Caf\xe9](cafe.md) \x97 old\n", "latin1");
    await fs.writeFile(indexPath, original);

    const res = await writeMemoryFile(cwd, { filename: "new.md", type: "user", name: "New", description: "d", body: "b" });
    expect(res).toMatchObject({ ok: false, status: 409 });
    expect(!res.ok && res.error).toMatch(/^Read-only: .*Windows-1252/);
    // No memory file was created (it could never be indexed, so Claude would never see it)…
    expect(await readMemoryFile(cwd, "new.md")).toBeNull();
    await expect(fs.access(join(mdir, "new.md"))).rejects.toMatchObject({ code: "ENOENT" });
    // …and the index is byte-for-byte untouched.
    expect((await fs.readFile(indexPath)).equals(original)).toBe(true);

    const appended = await appendMemoryIndex(cwd, "other.md", "Other", "d");
    expect(appended).toMatchObject({ ok: false, status: 409 });
    expect((await fs.readFile(indexPath)).equals(original)).toBe(true);
  });

  test("with a Windows-1252 MEMORY.md, editing a description or deleting is refused (409) before the memory changes", async () => {
    const original = Buffer.from("- [Caf\xe9](cafe.md) \x97 old\n", "latin1");
    await fs.writeFile(indexPath, original);
    const memPath = join(mdir, "cafe.md");
    const mem = Buffer.from("---\nname: Café\ndescription: old\ntype: user\n---\n\nbody\n", "utf8");
    await fs.writeFile(memPath, mem);

    const patched = await patchMemoryFile(cwd, { filename: "cafe.md", description: "new" });
    expect(patched).toMatchObject({ ok: false, status: 409 });
    expect(!patched.ok && patched.error).toMatch(/^Read-only: /);
    expect((await fs.readFile(memPath)).equals(mem)).toBe(true);

    const deleted = await deleteMemoryFile(cwd, "cafe.md");
    expect(deleted).toMatchObject({ ok: false, status: 409 });
    expect((await fs.readFile(memPath)).equals(mem)).toBe(true);
    expect((await fs.readFile(indexPath)).equals(original)).toBe(true);

    // A body-only edit doesn't touch the index, so it still goes through.
    const bodyOnly = await patchMemoryFile(cwd, { filename: "cafe.md", body: "body v2\n" });
    expect(bodyOnly.ok).toBe(true);
    expect(await readMemoryFile(cwd, "cafe.md")).toContain("body v2");
    expect((await fs.readFile(indexPath)).equals(original)).toBe(true);
    // A missing file is still a 404, not masked by the index check.
    expect(await deleteMemoryFile(cwd, "ghost.md")).toMatchObject({ ok: false, status: 404 });
  });

  test("patching a Windows-1252 memory file is refused (409) and leaves it untouched", async () => {
    const path = join(mdir, "legacy.md");
    const original = Buffer.from("---\nname: Legacy\ndescription: d\ntype: user\n---\n\nCaf\xe9\n", "latin1");
    await fs.writeFile(path, original);
    const res = await patchMemoryFile(cwd, { filename: "legacy.md", body: "Café edited\n" });
    expect(res).toMatchObject({ ok: false, status: 409 });
    expect((await fs.readFile(path)).equals(original)).toBe(true);
    // Shown as a readable preview rather than U+FFFD.
    expect(await readMemoryFile(cwd, "legacy.md")).toContain("Café");
  });
});
