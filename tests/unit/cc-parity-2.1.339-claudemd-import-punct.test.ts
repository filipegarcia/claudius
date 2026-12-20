import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, test } from "vitest";
import { importPathFromLine, resolveContent } from "@/lib/server/claudemd";

/**
 * CC 2.1.339 parity — "Fixed CLAUDE.md imports of Markdown files not loading
 * when a comma or period follows". Claudius's own resolver (memory viewer,
 * /doctor) kept the punctuation and reported the import "(missing)".
 */
describe("importPathFromLine", () => {
  test("strips a trailing period or comma after .md", () => {
    expect(importPathFromLine("@notes.md.")).toBe("notes.md");
    expect(importPathFromLine("@notes.md,")).toBe("notes.md");
    expect(importPathFromLine("  @docs/a.MD.,  ")).toBe("docs/a.MD");
  });

  test("leaves other paths alone", () => {
    expect(importPathFromLine("@notes.md")).toBe("notes.md");
    expect(importPathFromLine("@config.txt.")).toBe("config.txt.");
    expect(importPathFromLine("see @notes.md.")).toBeNull();
  });

  test("resolveContent loads the import instead of reporting it missing", async () => {
    const dir = mkdtempSync(join(tmpdir(), "claudemd-punct-"));
    writeFileSync(join(dir, "a.md"), "imported body");
    const segs = await resolveContent("top\n@a.md.\n@a.md,", dir);
    expect(segs.some((s) => s.source.includes("(missing)"))).toBe(false);
    expect(segs.filter((s) => s.content === "imported body").length).toBeGreaterThanOrEqual(1);
  });
});
