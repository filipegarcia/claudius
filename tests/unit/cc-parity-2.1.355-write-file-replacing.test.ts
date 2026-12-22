import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import {
  chmodSync,
  linkSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  promises as fsp,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ShortWriteError, writeFileReplacing } from "@/lib/server/write-file-replacing";

/**
 * CC 2.1.354 — "Fixed saves over sshfs emptying or corrupting a file when the
 * server could not store the new content; the save now fails and the old
 * file is kept". Claudius's own savers (file editor, CLAUDE.md, rules,
 * agents, skills, memories) go through `writeFileReplacing`.
 */

const isRoot = typeof process.getuid === "function" && process.getuid() === 0;
let dir: string;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "claudius-replace-"));
});

afterEach(() => {
  vi.restoreAllMocks();
  try {
    chmodSync(dir, 0o755);
  } catch {}
  rmSync(dir, { recursive: true, force: true });
});

/** Files in `dir` other than the ones the test made: leftover temp files. */
const strays = (keep: string[]) => readdirSync(dir).filter((n) => !keep.includes(n));

/** Make the next temp-file write fail the way a full remote disk does. */
function failNextTempWrite(code: string, partial: string) {
  const realOpen = fsp.open.bind(fsp);
  vi.spyOn(fsp, "open").mockImplementationOnce(async (...args: Parameters<typeof fsp.open>) => {
    const handle = await realOpen(...args);
    vi.spyOn(handle, "writeFile").mockImplementationOnce(async () => {
      await handle.write(partial);
      throw Object.assign(new Error(`${code}: write failed`), { code });
    });
    return handle;
  });
}

describe("writeFileReplacing", () => {
  test("creates a new file and replaces an existing one, leaving no temp file", async () => {
    const p = join(dir, "notes.md");
    await writeFileReplacing(p, "first");
    expect(readFileSync(p, "utf8")).toBe("first");
    await writeFileReplacing(p, new TextEncoder().encode("second"));
    expect(readFileSync(p, "utf8")).toBe("second");
    expect(strays(["notes.md"])).toEqual([]);
  });

  test("a write that fails partway keeps the old file and removes the temp file", async () => {
    const p = join(dir, "CLAUDE.md");
    writeFileSync(p, "the old, complete content\n");
    failNextTempWrite("ENOSPC", "the new con");
    await expect(writeFileReplacing(p, "the new content, which never fully lands\n")).rejects.toMatchObject({
      code: "ENOSPC",
    });
    expect(readFileSync(p, "utf8")).toBe("the old, complete content\n");
    expect(strays(["CLAUDE.md"])).toEqual([]);
  });

  test("a store the file system acknowledged but cut short fails the save", async () => {
    const p = join(dir, "skill.md");
    writeFileSync(p, "old");
    const realOpen = fsp.open.bind(fsp);
    vi.spyOn(fsp, "open").mockImplementationOnce(async (...args: Parameters<typeof fsp.open>) => {
      const handle = await realOpen(...args);
      const realStat = handle.stat.bind(handle);
      vi.spyOn(handle, "stat").mockImplementationOnce((async () => ({ ...(await realStat()), size: 2 })) as never);
      return handle;
    });
    const err = await writeFileReplacing(p, "brand new").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ShortWriteError);
    expect((err as Error).message).toMatch(/stored 2 of 9 bytes\. The old file was kept\./);
    expect(readFileSync(p, "utf8")).toBe("old");
    expect(strays(["skill.md"])).toEqual([]);
  });

  test("keeps an executable script executable", async () => {
    const p = join(dir, "run.sh");
    writeFileSync(p, "#!/bin/sh\necho old\n");
    chmodSync(p, 0o750);
    await writeFileReplacing(p, "#!/bin/sh\necho new\n");
    expect(statSync(p).mode & 0o777).toBe(0o750);
    expect(readFileSync(p, "utf8")).toContain("echo new");
  });

  test("a symlinked CLAUDE.md stays a link; the file it points at is replaced", async () => {
    const real = join(dir, "AGENTS.md");
    const link = join(dir, "CLAUDE.md");
    writeFileSync(real, "old rules\n");
    symlinkSync("AGENTS.md", link);
    await writeFileReplacing(link, "new rules\n");
    expect(lstatSync(link).isSymbolicLink()).toBe(true);
    expect(readFileSync(real, "utf8")).toBe("new rules\n");
    expect(strays(["AGENTS.md", "CLAUDE.md"])).toEqual([]);
  });

  test("a dangling link is written through, creating its target", async () => {
    const link = join(dir, "memo.md");
    symlinkSync("target.md", link);
    await writeFileReplacing(link, "made\n");
    expect(lstatSync(link).isSymbolicLink()).toBe(true);
    expect(readFileSync(join(dir, "target.md"), "utf8")).toBe("made\n");
  });

  test("a hard-linked file keeps both names in step", async () => {
    const a = join(dir, "a.md");
    const b = join(dir, "b.md");
    writeFileSync(a, "old");
    linkSync(a, b);
    await writeFileReplacing(a, "new");
    expect(readFileSync(b, "utf8")).toBe("new");
  });

  test("with `within`, a path that resolves outside the base is refused before any write", async () => {
    const base = join(dir, "ws");
    mkdirSync(base);
    await expect(writeFileReplacing("../escape.md", "x", { within: base })).rejects.toThrow(/escapes/);
    expect(readdirSync(dir)).toEqual(["ws"]);
    await writeFileReplacing("notes/../ok.md", "fine", { within: base });
    expect(readFileSync(join(base, "ok.md"), "utf8")).toBe("fine");
  });

  test("a rename refused by a lock falls back to the in-place write, logged, with no temp left", async () => {
    const p = join(dir, "locked-by-av.md");
    writeFileSync(p, "old");
    vi.spyOn(fsp, "rename").mockRejectedValueOnce(Object.assign(new Error("EBUSY"), { code: "EBUSY" }));
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    await writeFileReplacing(p, "new");
    expect(readFileSync(p, "utf8")).toBe("new");
    expect(strays(["locked-by-av.md"])).toEqual([]);
    expect(warn).toHaveBeenCalledWith(expect.stringMatching(/rename was refused \(EBUSY\).*in place/));
  });

  test("overlapping saves to one file leave one complete version and no temp files", async () => {
    const p = join(dir, "race.md");
    writeFileSync(p, "seed");
    const versions = Array.from({ length: 8 }, (_, i) => `version ${i} `.repeat(2_000));
    await Promise.all(versions.map((v) => writeFileReplacing(p, v)));
    expect(versions).toContain(readFileSync(p, "utf8"));
    expect(strays(["race.md"])).toEqual([]);
  });

  test.skipIf(isRoot)("a read-only file is still refused, as the in-place write refused it", async () => {
    const p = join(dir, "locked.md");
    writeFileSync(p, "keep me");
    chmodSync(p, 0o444);
    await expect(writeFileReplacing(p, "overwrite")).rejects.toMatchObject({ code: "EACCES" });
    expect(readFileSync(p, "utf8")).toBe("keep me");
  });

  test.skipIf(isRoot)("a folder that won't take a temp file falls back to the in-place write", async () => {
    const sub = join(dir, "ro");
    mkdirSync(sub);
    const p = join(sub, "MEMORY.md");
    writeFileSync(p, "old index");
    chmodSync(sub, 0o555);
    try {
      await writeFileReplacing(p, "new index");
      expect(readFileSync(p, "utf8")).toBe("new index");
      expect(readdirSync(sub)).toEqual(["MEMORY.md"]);
    } finally {
      chmodSync(sub, 0o755);
    }
  });
});
