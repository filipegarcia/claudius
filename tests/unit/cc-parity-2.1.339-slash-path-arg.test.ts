import { describe, expect, test } from "vitest";
import { normalizePathArg } from "@/lib/shared/slash-path-arg";

/**
 * CC 2.1.339 parity — "Fixed `/add-dir`, `/cd` and `/export` not accepting a
 * quoted or dragged-in path". Claudius's `/add-dir` stored the raw argument.
 */
describe("normalizePathArg", () => {
  test("plain paths pass through trimmed", () => {
    expect(normalizePathArg("  /tmp/proj  ")).toBe("/tmp/proj");
  });

  test("strips one pair of matching quotes", () => {
    expect(normalizePathArg('"/tmp/My Dir"')).toBe("/tmp/My Dir");
    expect(normalizePathArg("'/tmp/My Dir'")).toBe("/tmp/My Dir");
    expect(normalizePathArg("\"/tmp/x'")).toBe("\"/tmp/x'");
  });

  test("unescapes shell backslashes on POSIX paths", () => {
    expect(normalizePathArg("/tmp/My\\ Dir")).toBe("/tmp/My Dir");
    expect(normalizePathArg("/tmp/a\\(1\\)")).toBe("/tmp/a(1)");
  });

  test("keeps backslashes inside single quotes and in Windows paths", () => {
    expect(normalizePathArg("'/tmp/a\\b'")).toBe("/tmp/a\\b");
    expect(normalizePathArg("C:\\Users\\me\\proj")).toBe("C:\\Users\\me\\proj");
    expect(normalizePathArg('"C:\\Program Files\\x"')).toBe("C:\\Program Files\\x");
    expect(normalizePathArg("\\\\server\\share")).toBe("\\\\server\\share");
  });

  test("strips the composer's @ drop token", () => {
    expect(normalizePathArg("@/Users/me/My Dir")).toBe("/Users/me/My Dir");
    expect(normalizePathArg('@"/Users/me/My Dir"')).toBe("/Users/me/My Dir");
  });

  test("decodes file:// URLs", () => {
    expect(normalizePathArg("file:///tmp/My%20Dir")).toBe("/tmp/My Dir");
    expect(normalizePathArg("file:///C:/Users/me")).toBe("C:/Users/me");
  });

  test("empty input stays empty", () => {
    expect(normalizePathArg("   ")).toBe("");
    expect(normalizePathArg('""')).toBe("");
  });
});
