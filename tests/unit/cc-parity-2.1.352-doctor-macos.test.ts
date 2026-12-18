import { describe, expect, test } from "vitest";
import {
  FSEVENTSD_WARN_BYTES,
  SHELL_RUN_TIMEOUT_MS,
  SHELL_START_WARN_MS,
  classifyFseventsd,
  classifyShellStart,
  macosDoctorChecks,
  parseFseventsdBytes,
  shellStartArgs,
} from "@/lib/server/doctor-macos";

/**
 * CC 2.1.352 parity — "Added warnings to /doctor and claude doctor when
 * macOS's file-watching service uses too much memory or your shell is slow to
 * start even without its startup files".
 */

const TOP_OUTPUT = [
  "Processes: 712 total, 3 running, 709 sleeping, 4120 threads",
  "2026/12/17 10:00:00",
  "PhysMem: 31G used (3954M wired, 2104M compressor), 452M unused.",
  "",
  "COMMAND          MEM",
  "launchd          26M  ",
  "fseventsd        11M  ",
  "WindowServer     1452M+",
].join("\n");

describe("parseFseventsdBytes", () => {
  test("reads the fseventsd row out of real multi-line top output", () => {
    expect(parseFseventsdBytes(TOP_OUTPUT)).toBe(11 * 1024 ** 2);
  });

  test('"fseventsd 1234M+" — trailing growth marker', () => {
    expect(parseFseventsdBytes("fseventsd 1234M+")).toBe(1234 * 1024 ** 2);
  });

  test('"fseventsd 3G"', () => {
    expect(parseFseventsdBytes("fseventsd 3G")).toBe(3 * 1024 ** 3);
  });

  test("B and K units", () => {
    expect(parseFseventsdBytes("fseventsd 512B")).toBe(512);
    expect(parseFseventsdBytes("fseventsd 900K")).toBe(900 * 1024);
  });

  test("no fseventsd row (or a non-line-start match) → null", () => {
    expect(parseFseventsdBytes("launchd 26M\nWindowServer 1G")).toBeNull();
    expect(parseFseventsdBytes("notfseventsd 5G")).toBeNull();
    expect(parseFseventsdBytes("")).toBeNull();
  });
});

describe("classifyFseventsd", () => {
  test("at or under the 1 GB threshold is ok, with the memory and no fix copy", () => {
    const c = classifyFseventsd(FSEVENTSD_WARN_BYTES);
    expect(c).toMatchObject({ id: "fseventsd-memory", status: "ok" });
    expect(c.detail).toBe("Memory used by macOS's file-watching service (fseventsd): 1.0 GB");
    expect(classifyFseventsd(11 * 1024 ** 2).detail).toContain("11 MB");
  });

  test("over the threshold warns with the engine's restart copy", () => {
    const c = classifyFseventsd(3 * 1024 ** 3);
    expect(c.status).toBe("warn");
    expect(c.label).toBe("macOS file watching (fseventsd)");
    expect(c.detail).toContain("3.0 GB");
    expect(c.detail).toContain("Restart this Mac, or run sudo killall fseventsd");
    expect(c.detail).toContain("restart Claudius");
    expect(c.detail).not.toContain("`");
  });
});

describe("shellStartArgs", () => {
  test("zsh skips startup files with -f", () => {
    expect(shellStartArgs("/bin/zsh")).toEqual({ file: "/bin/zsh", args: ["-f", "-c", "exit"] });
  });
  test("bash skips them with --norc --noprofile", () => {
    expect(shellStartArgs("/opt/homebrew/bin/bash")).toEqual({
      file: "/opt/homebrew/bin/bash",
      args: ["--norc", "--noprofile", "-c", "exit"],
    });
  });
  test("other or unset shells fall back to /bin/sh -c exit", () => {
    expect(shellStartArgs("/opt/homebrew/bin/fish")).toEqual({ file: "/bin/sh", args: ["-c", "exit"] });
    expect(shellStartArgs(undefined)).toEqual({ file: "/bin/sh", args: ["-c", "exit"] });
  });
});

describe("classifyShellStart", () => {
  test(`fastest run at or under ${SHELL_START_WARN_MS} ms is ok`, () => {
    const c = classifyShellStart(SHELL_START_WARN_MS, "zsh -f -c exit");
    expect(c).toMatchObject({ id: "shell-start", label: "Shell start", status: "ok" });
    expect(c.detail).toBe("Shell start, without startup files: 150 ms (fastest of 3, zsh -f -c exit)");
  });

  test("slower warns with the security-software copy", () => {
    const c = classifyShellStart(612.4, "zsh -f -c exit");
    expect(c.status).toBe("warn");
    expect(c.detail).toContain("612 ms (fastest of 3");
    expect(c.detail).toContain("That normally takes under 150 ms");
    expect(c.detail).toContain("security software that scans every new process");
  });

  test("a run killed by the timeout warns as 'over N ms' instead of being dropped", () => {
    const c = classifyShellStart(SHELL_RUN_TIMEOUT_MS, "zsh -f -c exit", 0, true);
    expect(c.status).toBe("warn");
    expect(c.detail).toContain(`over ${SHELL_RUN_TIMEOUT_MS} ms (zsh -f -c exit timed out)`);
    expect(c.detail).toContain("That normally takes under 150 ms");
  });
});

describe("macosDoctorChecks", () => {
  test("omitted off darwin", async () => {
    await expect(macosDoctorChecks("linux")).resolves.toEqual([]);
    await expect(macosDoctorChecks("win32")).resolves.toEqual([]);
  });

  test.runIf(process.platform === "darwin")("on darwin returns only ok/warn rows, never throws", async () => {
    const checks = await macosDoctorChecks("darwin");
    for (const c of checks) {
      expect(["fseventsd-memory", "shell-start"]).toContain(c.id);
      expect(["ok", "warn"]).toContain(c.status);
    }
  }, 20_000);
});
