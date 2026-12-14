import { promises as fs } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import {
  autoMemoryDir,
  patchMemoryFile,
  readMemoryFileWithStat,
  STALE_MEMORY_ERROR,
  writeMemoryFile,
} from "@/lib/server/auto-memory";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.347 parity — "Fixed Claude overwriting saved memories that it hadn't
 * read". Claudius's memory editor saves through `patchMemoryFile`, which used
 * to write the client's body with no staleness check, so a memory Claude (or
 * another session) rewrote after the form opened was silently clobbered. The
 * editor now sends back the mtime it loaded (`expectedModifiedMs`), and a
 * mismatch is refused with 409 `code: "stale"` before anything is written.
 */
describe("auto-memory stale-save guard (CC 2.1.347)", () => {
  let tmp: TmpHome;
  const cwd = "/tmp/some-project";

  beforeEach(async () => {
    tmp = makeTempHome();
    const r = await writeMemoryFile(cwd, {
      filename: "notes.md",
      type: "user",
      name: "Notes",
      description: "Some notes",
      body: "original body",
    });
    expect(r.ok).toBe(true);
  });

  afterEach(() => {
    tmp.restore();
  });

  const target = () => join(autoMemoryDir(cwd), "notes.md");

  test("readMemoryFileWithStat returns the content and the file's mtime", async () => {
    const read = await readMemoryFileWithStat(cwd, "notes.md");
    expect(read).not.toBeNull();
    expect(read!.content).toContain("original body");
    expect(read!.modifiedMs).toBe((await fs.stat(target())).mtimeMs);
  });

  test("readMemoryFileWithStat rejects names that aren't a plain *.md filename", async () => {
    expect(await readMemoryFileWithStat(cwd, "../notes.md")).toBeNull();
    expect(await readMemoryFileWithStat(cwd, "missing.md")).toBeNull();
  });

  test("a stale expectedModifiedMs is refused with 409 and the file is left untouched", async () => {
    const opened = await readMemoryFileWithStat(cwd, "notes.md");
    // Out-of-band rewrite (Claude's Write tool, another session) after the
    // editor opened the file; push the mtime forward so it differs on any fs.
    const outOfBand = "---\nname: Notes\ndescription: Some notes\ntype: user\n---\n\nwritten by Claude\n";
    await fs.writeFile(target(), outOfBand);
    const later = new Date(Date.now() + 5_000);
    await fs.utimes(target(), later, later);
    const before = await fs.readFile(target());

    const r = await patchMemoryFile(cwd, {
      filename: "notes.md",
      body: "user edit from the stale form",
      expectedModifiedMs: opened!.modifiedMs,
    });
    expect(r.ok).toBe(false);
    if (!r.ok) {
      expect(r.status).toBe(409);
      expect(r.code).toBe("stale");
      expect(r.error).toBe(STALE_MEMORY_ERROR);
    }
    expect((await fs.readFile(target())).equals(before)).toBe(true);
  });

  test("the stale copy warns that Reload discards the unsaved edits", () => {
    // CC 2.1.347 — Reload remounts the form from disk, so the notice must not
    // suggest the user's draft survives it.
    expect(STALE_MEMORY_ERROR).toMatch(/changed on disk since you opened it/);
    expect(STALE_MEMORY_ERROR).toMatch(/Reload/);
    expect(STALE_MEMORY_ERROR).toMatch(/unsaved edits will be discarded/);
    expect(STALE_MEMORY_ERROR).not.toMatch(/before saving/);
  });

  test("a matching expectedModifiedMs lets the write through", async () => {
    const opened = await readMemoryFileWithStat(cwd, "notes.md");
    const r = await patchMemoryFile(cwd, {
      filename: "notes.md",
      body: "edited body",
      expectedModifiedMs: opened!.modifiedMs,
    });
    expect(r.ok).toBe(true);
    expect((await readMemoryFileWithStat(cwd, "notes.md"))!.content).toContain("edited body");
  });

  test("omitting expectedModifiedMs keeps the old last-writer-wins behaviour", async () => {
    const later = new Date(Date.now() + 5_000);
    await fs.utimes(target(), later, later);
    const r = await patchMemoryFile(cwd, { filename: "notes.md", body: "no token" });
    expect(r.ok).toBe(true);
  });

  test("a stale check against a deleted memory is 404, not a recreate", async () => {
    const opened = await readMemoryFileWithStat(cwd, "notes.md");
    await fs.unlink(target());
    const r = await patchMemoryFile(cwd, {
      filename: "notes.md",
      body: "x",
      expectedModifiedMs: opened!.modifiedMs,
    });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.status).toBe(404);
    await expect(fs.access(target())).rejects.toThrow();
  });
});
