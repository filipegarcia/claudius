import { EventEmitter } from "node:events";

import { afterEach, describe, expect, test, vi } from "vitest";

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

const hang = () => new Promise<void>(() => {});
const pipes = (proc: FakeProc) => proc.stdio.slice(1);

describe("teardownPackaged", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  test("SIGKILLs the app's whole process group when it hasn't closed within the bound", async () => {
    vi.useFakeTimers();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(hang);
    const done = teardownPackaged(launched);
    await vi.advanceTimersByTimeAsync(19_999);
    expect(kill).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    // proc.kill() would set proc.killed and stop Playwright's own group kill.
    expect(proc.kill).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("pid 4242 still running"));
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("SIGKILLing process group 4242"));
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("boot log tail"));
    proc.emit("close", null, "SIGKILL");
    await done;
    for (const s of pipes(proc)) expect(s?.destroy).not.toHaveBeenCalled();
  });

  test("still kills the group when the main pid exited but its pipes stay open", async () => {
    // The orphaned next-server holds fds 3/4 after Electron itself exits:
    // close() hangs because `close` never fires, though exitCode is set.
    vi.useFakeTimers();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.exitCode = 0;
      await hang();
    });
    const done = teardownPackaged(launched);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(kill).toHaveBeenCalledWith(-4242, "SIGKILL");
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("pid 4242 exited (code 0) but its stdio is still open"));
    proc.emit("close", 0, null);
    await done;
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
    const done = teardownPackaged(launched);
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
    const done = teardownPackaged(launched);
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
    const done = teardownPackaged(launched);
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
    const done = teardownPackaged(launched);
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
    await teardownPackaged(launched);
    expect(kill).not.toHaveBeenCalled();
    expect(proc.kill).not.toHaveBeenCalled();
  });

  test("doesn't kill when close() throws because the process already closed", async () => {
    const kill = vi.spyOn(process, "kill").mockImplementation(() => true);
    const { launched, proc } = fakeLaunched(async (p) => {
      p.emit("close", 1, null);
      throw new Error("Target closed");
    });
    await teardownPackaged(launched);
    expect(kill).not.toHaveBeenCalled();
    expect(proc.kill).not.toHaveBeenCalled();
  });
});
