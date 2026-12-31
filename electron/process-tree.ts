/**
 * The processes a launch leaves behind, for the smokes: electron/smoke.ts and
 * tests/electron-packaged/launch.ts. The app itself doesn't use this.
 */
import { spawnSync } from "node:child_process";

export type Proc = {
  pid: number;
  ppid: number;
  pgid: number;
  /** `ps`'s state column; `Z…` has exited and only waits to be reaped. */
  stat: string;
  command: string;
};

/** Lines of `ps -o pid=,ppid=,pgid=,stat=,command=`. */
export function parsePs(out: string): Proc[] {
  return out.split("\n").flatMap((line) => {
    const m = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(line);
    return m
      ? [{ pid: Number(m[1]), ppid: Number(m[2]), pgid: Number(m[3]), stat: m[4], command: m[5] }]
      : [];
  });
}

/** Every live process but the `ps` that lists them. Windows has no `ps`: none. */
export function listProcesses(): Proc[] {
  if (process.platform === "win32") return [];
  const ps = spawnSync("ps", ["-A", "-o", "pid=,ppid=,pgid=,stat=,command="], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (ps.error || ps.status !== 0) {
    throw new Error(`could not list processes: ${ps.error?.message ?? ps.stderr}`);
  }
  return parsePs(ps.stdout).filter((p) => p.pid !== ps.pid && !p.stat.startsWith("Z"));
}

/** The children of `root`, and theirs. */
export function descendantsOf(procs: Proc[], root: number): Proc[] {
  const found: Proc[] = [];
  const parents = [root];
  for (let parent = parents.pop(); parent !== undefined; parent = parents.pop()) {
    for (const p of procs) {
      if (p.ppid !== parent || p.pid === root || found.includes(p)) continue;
      found.push(p);
      parents.push(p.pid);
    }
  }
  return found;
}

/** One line per process, for an error message. */
export function describeProcs(procs: Proc[]): string {
  return procs.map((p) => `  pid ${p.pid} (parent ${p.ppid}): ${p.command.slice(0, 200)}`).join("\n");
}
