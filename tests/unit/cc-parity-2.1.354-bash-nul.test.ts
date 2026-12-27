import { describe, expect, test } from "vitest";
import { cleanBashOutput, formatBashIOBlock } from "@/lib/server/pending-bash-output";

/**
 * CC 2.1.354 — "Fixed every later message failing behind some gateways after
 * a command printed NUL bytes, as `find -print0` does". Claudius runs `!`
 * commands itself and prepends their output to the next prompt, so a NUL in
 * it rode along on every later request.
 */
describe("`!` command output with NUL bytes", () => {
  test("NULs become newlines, so -print0 paths stay apart", () => {
    expect(cleanBashOutput("./a.ts\u0000./b.ts\u0000")).toBe("./a.ts\n./b.ts\n");
  });

  test("ANSI escapes are still stripped", () => {
    expect(cleanBashOutput("\u001b[31mred\u001b[0m\u0000")).toBe("red\n");
  });

  test("the block sent to the model carries no NUL", () => {
    const block = formatBashIOBlock("find . -print0", { stdout: "./a\u0000./b\u0000", stderr: "x\u0000" });
    expect(block).not.toContain("\u0000");
    expect(block).toContain("<bash-stdout>./a\n./b\n</bash-stdout>");
    expect(block).toContain("<bash-stderr>x\n</bash-stderr>");
  });
});
