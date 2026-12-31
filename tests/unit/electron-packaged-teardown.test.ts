import { EventEmitter } from "node:events";

import { afterEach, describe, expect, test, vi } from "vitest";

import type { Proc } from "@/electron/process-tree";
import { teardownPackaged, type LaunchedPackaged } from "../electron-packaged/launch";

// teardownPackaged used to `await app.close()` with no bound. When the packaged
// app wouldn't quit, the 150 s test timeout fired inside `afterEach` and the
// Linux AppImage smoke went red (flaky) even though every assertion had passed.
//
// The bound's SIGKILL then hit only the main pid. On Linux the orphaned
// next-server kept Playwright's stdio pipes open, the process never emitted
// `close`, and Playwright's worker teardown hung for 150 s instead
// (v0.3.332.0, v0.3.332.2). So teardown kills the whole process group and
// makes sure `close` fires. It keys on `close` itself, because the main pid can
// exit, and close() can return, while the pipes are still held open.
//
// It also fails the test when anything is left after the quit. It used to only
// warn, so a backend that every quit left running passed for 11 days.

type FakeProc = EventEmitter & {
  pid: number;
  exitCode: number | null;
  signalCode: string | null;
  kill: ReturnType<typeof vi.fn>;
  stdio: ({ destroy: ReturnType<typeof vi.fn> } | null)[];
};

function fakeLaunched(close: (proc: FakeProc) => Promise<void>) {
  const proc: FakeProc = Object.assign(new EventEmitter(), {
    pid: 4242,
    exitCode: null,
    signalCode: null,
    kill: vi.fn(),
    stdio: [null, { destroy: vi.fn() }, { destroy: vi.fn() }, { destroy: vi.fn() }, { destroy: vi.fn() }],
  });
  const launched = {
    app: { close: () => close(proc), process: () => proc },
    readLogs: () => "boot log tail",
    // Same tracking as launchPackaged.
    processClosed: new Promise<void>((resolve) => proc.once("close", () => resolve())),
  } as unknown as LaunchedPackaged;
  return { launched, proc };
}

const none = (): Proc[] => [];
const proc4242 = (over: Partial<Proc>): Proc => ({
  pid: 5000,
  ppid: 4242,
  pgid: 4242,
  stat: "S",
  command: "next-server",
  ...over,
});
/** What a rejected teardown said; it must reject. */
const failure = (done: Promise<void>) =>
  done.then(
    () => {
      throw new Error("teardown should have failed");
    },
    (e: Error) => e.message,
  );

const hang = () => new Promise<void>(() => {});
const pipes = (proc: FakeProc) => proc.stdio.slice(1);

describe("teardownPackaged", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  test("SIGKILLs the app's whole process group when it hasn't closed within the bound", async () => {
    vi.useFakeTimers();
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(hang);
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(19_999);
    expect(kill).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    // proc.kill() would set proc.killed and stop Playwright's own group kill.
    expect(proc.kill).not.toHaveBeenCalled();
    proc.emit("close", null, "SIGKILL");
    const said = await done;
    expect(said).toContain("pid 4242 still running");
    expect(said).toContain("SIGKILLing process group 4242");
    expect(said).toContain("boot log tail");
    for (const s of pipes(proc)) expect(s?.destroy).not.toHaveBeenCalled();
  });

  test("still kills the group when the main pid exited but its pipes stay open", async () => {
    // The orphaned next-server holds fds 3/4 after Electron itself exits:
    // close() hangs because `close` never fires, though exitCode is set.
    vi.useFakeTimers();
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.exitCode = 0;
      await hang();
    });
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(20_000);
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    proc.emit("close", 0, null);
    expect(await done).toContain("pid 4242 exited (code 0) but its stdio is still open");
  });

  test("still reaps when close() returns but the process never closed", async () => {
    // Playwright's client turns a dropped connection ("Target closed") into a
    // normal return, so close() settling proves nothing about the pipes.
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.signalCode = "SIGSEGV";
    });
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(20_000);
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    proc.emit("close", null, "SIGSEGV");
    await done;
  });

  test("destroys every stdio pipe when close never fires after the kill, and says if it still doesn't", async () => {
    vi.useFakeTimers();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(hang);
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(20_000 + 10_000);
    // Node counts one close per piped fd, so stdout/stderr alone isn't enough.
    for (const s of pipes(proc)) expect(s?.destroy).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000);
    await done;
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("still not closed after its pipes were destroyed"));
  });

  test("doesn't warn twice when destroying the pipes lets close fire", async () => {
    vi.useFakeTimers();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(hang);
    proc.stdio[1]?.destroy.mockImplementation(() => proc.emit("close", null, "SIGKILL"));
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(20_000 + 10_000);
    await done;
    expect(warn).not.toHaveBeenCalledWith(expect.stringContaining("still not closed"));
  });

  test.each(["EPERM", "ESRCH"])("falls back to killing the pid when the group kill throws %s", async (code) => {
    vi.useFakeTimers();
    vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(process, "kill").mockImplementation(() => {
      throw Object.assign(new Error(`kill ${code}`), { code });
    });
    const { launched, proc } = fakeLaunched(hang);
    const done = failure(teardownPackaged(launched, none));
    await vi.advanceTimersByTimeAsync(20_000);
    expect(proc.kill).toHaveBeenCalledWith("SIGKILL");
    proc.emit("close", null, "SIGKILL");
    await done;
  });

  test("doesn't kill an app that closes normally", async () => {
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.exitCode = 0;
      p.emit("close", 0, null);
    });
    await teardownPackaged(launched, none);
    expect(kill).not.toHaveBeenCalled();
    expect(proc.kill).not.toHaveBeenCalled();
  });

  test("doesn't kill when close() throws because the process already closed", async () => {
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.emit("close", 1, null);
      throw new Error("Target closed");
    });
    await teardownPackaged(launched, none);
    expect(kill).not.toHaveBeenCalled();
    expect(proc.kill).not.toHaveBeenCalled();
  });

  // On macOS an orphaned server doesn't hold the pipes: `close` fires anyway.
  test("fails when the app closed but a process it started stays", async () => {
    vi.useFakeTimers();
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched } = fakeLaunched(async (p) => {
      p.exitCode = 0;
      p.emit("close", 0, null);
    });
    let quit = false;
    const orphans = [
      proc4242({ pid: 5000 }),
      // Its own group: only the list from before the quit knows it.
      proc4242({ pid: 5001, pgid: 5001, command: "claudius --port 1" }),
    ];
    const list = () => {
      const now = quit
        ? orphans.map((p) => ({ ...p, ppid: 1 }))
        : [proc4242({ pid: 4242, ppid: 1, command: "Claudius" }), ...orphans];
      quit = true;
      return [...now, proc4242({ pid: 6000, ppid: 1, pgid: 6000, command: "unrelated" })];
    };
    const done = failure(teardownPackaged(launched, list));
    await vi.advanceTimersByTimeAsync(11_000);
    const said = await done;
    expect(said).toContain("pid 5000 (parent 1): next-server");
    expect(said).toContain("pid 5001 (parent 1): claudius --port 1");
    expect(said).not.toContain("unrelated");
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    expect(kill).toHaveBeenCalledWith(5001, "SIGKILL");
    expect(kill).not.toHaveBeenCalledWith(6000, expect.anything());
  });

  test("passes when the processes it started go a moment after it", async () => {
    vi.useFakeTimers();
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched } = fakeLaunched(async (p) => {
      p.exitCode = 0;
      p.emit("close", 0, null);
    });
    let calls = 0;
    const done = teardownPackaged(launched, () => (++calls < 5 ? [proc4242({})] : []));
    await vi.advanceTimersByTimeAsync(3_000);
    await done;
    expect(kill).not.toHaveBeenCalled();
  });
});
