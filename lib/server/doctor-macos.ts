/**
 * CC 2.1.352 parity — "Added warnings to /doctor and claude doctor when
 * macOS's file-watching service uses too much memory or your shell is slow to
 * start even without its startup files".
 *
 * Two darwin-only checks for `GET /api/doctor`:
 *
 *  - `fseventsd-memory`: reads fseventsd's MEM column from
 *    `/usr/bin/top -l 1 -stats command,mem` (the same command and line regex
 *    the engine uses) and warns above {@link FSEVENTSD_WARN_BYTES}.
 *  - `shell-start`: times `$SHELL` starting with its startup files skipped
 *    (`zsh -f`, `bash --norc --noprofile`, else `/bin/sh`), keeps the fastest
 *    of {@link SHELL_START_RUNS} runs, warns above {@link SHELL_START_WARN_MS}.
 *
 * Parsing/classification is pure (unit-tested in
 * tests/unit/cc-parity-2.1.352-doctor-macos.test.ts); {@link macosDoctorChecks}
 * does the process spawning. Every failure (top missing, timeout, unparseable
 * output) omits the row — these checks must never break /doctor.
 */

import { execFile } from "node:child_process";
import { basename } from "node:path";
import { performance } from "node:perf_hooks";
import { promisify } from "node:util";

const execFileP = promisify(execFile);

export type MacosDoctorCheck = {
  id: "fseventsd-memory" | "shell-start";
  label: string;
  status: "ok" | "warn";
  detail: string;
};

// CC 2.1.352 parity — the engine's regex is `^fseventsd +(\d+)([BKMG])`; the
// optional `\+?` (top's "grew since last sample" marker) is harmless because
// the pattern isn't end-anchored, and documents the `1234M+` shape.
const FSEVENTSD_RE = /^fseventsd +(\d+)([BKMG])\+?/m;

/**
 * CC 2.1.352 parity — the engine's fseventsd threshold is a numeric constant
 * compiled into its bytecode and could not be recovered from the binary's
 * strings (only the regex, `/usr/bin/top` and the copy are visible), so this
 * 1 GB value is a Claudius-chosen default.
 */
export const FSEVENTSD_WARN_BYTES = 1024 ** 3;

/**
 * CC 2.1.352 parity — from the engine's own copy: "That command normally
 * takes under 150 ms."
 */
export const SHELL_START_WARN_MS = 150;
export const SHELL_START_RUNS = 3;

const TOP_TIMEOUT_MS = 5_000;
export const SHELL_RUN_TIMEOUT_MS = 2_000;

// CC 2.1.352 parity — the engine's copy, adapted to Claudius's doctor rows:
// plain text (the detail renders as text, so no backticks), and "restart
// Claudius" — its own file watching goes through fseventsd too.
const FSEVENTSD_PREFIX = "Memory used by macOS's file-watching service (fseventsd): ";
const FSEVENTSD_FIX =
  "Restart this Mac, or run sudo killall fseventsd to restart only that service, then restart Claudius so it " +
  "and its sessions pick up file changes again.";
const SHELL_PREFIX = "Shell start, without startup files: ";
const SHELL_FIX =
  `That normally takes under ${SHELL_START_WARN_MS} ms; slow starts delay the commands and hooks Claude Code ` +
  "runs. A common cause is security software that scans every new process — if it stays slow when the machine " +
  "is idle, show this to your IT team.";

const UNIT_BYTES: Record<string, number> = { B: 1, K: 1024, M: 1024 ** 2, G: 1024 ** 3 };

/** fseventsd's memory in bytes from `top -l 1 -stats command,mem` output, or null. */
export function parseFseventsdBytes(topOutput: string): number | null {
  const m = FSEVENTSD_RE.exec(topOutput);
  if (!m) return null;
  return Number(m[1]) * UNIT_BYTES[m[2]];
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes >= 1024 ** 2) return `${Math.round(bytes / 1024 ** 2)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}

export function classifyFseventsd(bytes: number): MacosDoctorCheck {
  const over = bytes > FSEVENTSD_WARN_BYTES;
  return {
    id: "fseventsd-memory",
    label: "macOS file watching (fseventsd)",
    status: over ? "warn" : "ok",
    detail: `${FSEVENTSD_PREFIX}${formatBytes(bytes)}${over ? `. ${FSEVENTSD_FIX}` : ""}`,
  };
}

/**
 * The command that starts `shellPath` without its startup files: zsh `-f`,
 * bash `--norc --noprofile`, anything else (or unset) → `/bin/sh -c exit`.
 */
export function shellStartArgs(shellPath: string | undefined): { file: string; args: string[] } {
  const name = shellPath ? basename(shellPath) : "";
  if (shellPath && name === "zsh") return { file: shellPath, args: ["-f", "-c", "exit"] };
  if (shellPath && name === "bash") return { file: shellPath, args: ["--norc", "--noprofile", "-c", "exit"] };
  return { file: "/bin/sh", args: ["-c", "exit"] };
}

/**
 * `timedOut` — a run was killed at {@link SHELL_RUN_TIMEOUT_MS}: that's a
 * measurement (the very slow start this check exists for), not a probe
 * failure, so it warns as "over N ms" rather than dropping the row.
 */
export function classifyShellStart(
  fastestMs: number,
  command: string,
  runs: number = SHELL_START_RUNS,
  timedOut = false,
): MacosDoctorCheck {
  const slow = timedOut || fastestMs > SHELL_START_WARN_MS;
  const timing = timedOut
    ? `over ${SHELL_RUN_TIMEOUT_MS} ms (${command} timed out)`
    : `${Math.round(fastestMs)} ms (fastest of ${runs}, ${command})`;
  return {
    id: "shell-start",
    label: "Shell start",
    status: slow ? "warn" : "ok",
    detail: `${SHELL_PREFIX}${timing}${slow ? `. ${SHELL_FIX}` : ""}`,
  };
}

async function fseventsdCheck(): Promise<MacosDoctorCheck | null> {
  try {
    const { stdout } = await execFileP("/usr/bin/top", ["-l", "1", "-stats", "command,mem"], {
      timeout: TOP_TIMEOUT_MS,
      maxBuffer: 4 * 1024 * 1024,
    });
    const bytes = parseFseventsdBytes(stdout);
    return bytes == null ? null : classifyFseventsd(bytes);
  } catch {
    return null;
  }
}

async function shellStartCheck(): Promise<MacosDoctorCheck | null> {
  const { file, args } = shellStartArgs(process.env.SHELL);
  let fastest = Infinity;
  // Sequential on purpose: concurrent runs contend for CPU and skew "fastest".
  const command = `${basename(file)} ${args.join(" ")}`;
  for (let i = 0; i < SHELL_START_RUNS; i++) {
    const t0 = performance.now();
    try {
      await execFileP(file, args, { timeout: SHELL_RUN_TIMEOUT_MS });
    } catch (err) {
      // Killed by our timeout → the shell is very slow, even if an earlier
      // run was fast (an intermittent stall is the scanner symptom): warn.
      // Anything else (ENOENT, non-zero exit) is a probe failure → omit.
      if ((err as { killed?: boolean }).killed) {
        return classifyShellStart(SHELL_RUN_TIMEOUT_MS, command, i, true);
      }
      return null;
    }
    fastest = Math.min(fastest, performance.now() - t0);
  }
  return classifyShellStart(fastest, command);
}

/** CC 2.1.352 parity — the two macOS checks, run concurrently; [] off darwin. */
export async function macosDoctorChecks(platform: NodeJS.Platform = process.platform): Promise<MacosDoctorCheck[]> {
  if (platform !== "darwin") return [];
  const results = await Promise.all([fseventsdCheck(), shellStartCheck()]);
  return results.filter((c): c is MacosDoctorCheck => c !== null);
}
