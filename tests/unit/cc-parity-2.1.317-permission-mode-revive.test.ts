import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { PermissionMode, PermissionResult } from "@anthropic-ai/claude-agent-sdk";

import { encodeProjectDir } from "@/lib/server/auto-memory";
import { openDb } from "@/lib/server/db";
import { Session } from "@/lib/server/session";
import { sessionManager } from "@/lib/server/session-manager";
import {
  lastRecordedPermissionModeAt,
  persistedPermissionMode,
  resumePermissionMode,
} from "@/lib/server/session-resume";
import { getSessionState, mergeSessionState } from "@/lib/server/sessions-db";
import {
  permissionModeRecord,
  pickRecordedPermissionMode,
  readPermissionModeRecord,
} from "@/lib/shared/permission-mode-record";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.317 — "Fixed a background session sometimes losing a just-made
 * change of permission mode when it was upgraded or retired".
 *
 * An SDK host's mode switch never reaches the transcript (the engine writes a
 * `permission-mode` line only for the terminal UI), so a switch with no prompt
 * after it was lost when the idle reaper retired the session or Claudius
 * restarted. `Session` now records each committed switch in the state bag,
 * and a revive uses the newer of that record and the transcript's last stamp.
 */

const CWD = "/tmp/claudius-cc-parity-317-mode-revive";
const T0 = Date.parse("2026-11-03T10:00:00.000Z");

let tmp: TmpHome;

beforeEach(async () => {
  tmp = makeTempHome();
  await openDb(CWD);
});

afterEach(() => {
  tmp.restore();
});

function writeTranscript(id: string, entries: object[]): void {
  const dir = join(tmp.home, ".claude", "projects", encodeProjectDir(CWD));
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, `${id}.jsonl`), entries.map((e) => JSON.stringify(e)).join("\n") + "\n");
}

const prompt = (mode: string, at: number | null) => ({
  type: "user",
  permissionMode: mode,
  message: { role: "user", content: "hi" },
  ...(at === null ? {} : { timestamp: new Date(at).toISOString() }),
});

describe("pickRecordedPermissionMode", () => {
  test("a switch persisted after the last prompt wins", () => {
    expect(pickRecordedPermissionMode({ mode: "default", at: T0 }, { mode: "plan", at: T0 + 1 })).toBe("plan");
  });

  test("a prompt sent after the persisted switch wins", () => {
    expect(pickRecordedPermissionMode({ mode: "plan", at: T0 + 1 }, { mode: "default", at: T0 })).toBe("plan");
    expect(pickRecordedPermissionMode({ mode: "default", at: T0 + 1 }, { mode: "plan", at: T0 })).toBe("default");
  });

  test("the transcript wins a tie", () => {
    expect(pickRecordedPermissionMode({ mode: "default", at: T0 }, { mode: "plan", at: T0 })).toBe("default");
  });

  test("an undated transcript stamp (CLI-written) can't be ordered, so plan wins if either side says plan", () => {
    expect(pickRecordedPermissionMode({ mode: "default", at: null }, { mode: "plan", at: T0 })).toBe("plan");
    expect(pickRecordedPermissionMode({ mode: "plan", at: null }, { mode: "acceptEdits", at: T0 })).toBe("plan");
    expect(pickRecordedPermissionMode({ mode: "acceptEdits", at: null }, { mode: "default", at: T0 })).toBe("acceptEdits");
  });

  test("either side alone is used; nothing recorded is null", () => {
    expect(pickRecordedPermissionMode(null, { mode: "plan", at: T0 })).toBe("plan");
    expect(pickRecordedPermissionMode({ mode: "acceptEdits", at: T0 }, null)).toBe("acceptEdits");
    expect(pickRecordedPermissionMode(null, null)).toBeNull();
  });
});

describe("permissionModeRecord / readPermissionModeRecord", () => {
  test("round-trips, and ignores malformed bags", () => {
    expect(readPermissionModeRecord(permissionModeRecord("plan", T0))).toEqual({ mode: "plan", at: T0 });
    expect(readPermissionModeRecord({})).toBeNull();
    expect(readPermissionModeRecord({ permissionMode: "plan" })).toBeNull();
    expect(readPermissionModeRecord({ permissionMode: "plan", permissionModeAt: "x" })).toBeNull();
    expect(readPermissionModeRecord({ permissionMode: "", permissionModeAt: T0 })).toBeNull();
  });
});

describe("lastRecordedPermissionModeAt", () => {
  test("returns the last stamp's mode and timestamp", async () => {
    writeTranscript("s-dated", [prompt("plan", T0), { type: "assistant" }, prompt("default", T0 + 5)]);
    expect(await lastRecordedPermissionModeAt("s-dated", CWD)).toEqual({ mode: "default", at: T0 + 5 });
  });

  test("an undated permission-mode line reports at: null, not an earlier line's stamp", async () => {
    writeTranscript("s-undated", [
      prompt("default", T0 + 5),
      { type: "assistant", timestamp: new Date(T0 + 50).toISOString() },
      { type: "permission-mode", permissionMode: "acceptEdits", sessionId: "s-undated" },
    ]);
    expect(await lastRecordedPermissionModeAt("s-undated", CWD)).toEqual({ mode: "acceptEdits", at: null });
  });

  test("a dated prompt after an undated line dates the record again", async () => {
    writeTranscript("s-redated", [
      { type: "permission-mode", permissionMode: "plan", sessionId: "s-redated" },
      prompt("default", T0 + 9),
    ]);
    expect(await lastRecordedPermissionModeAt("s-redated", CWD)).toEqual({ mode: "default", at: T0 + 9 });
  });

  test("a transcript with no timestamps reports at: null", async () => {
    writeTranscript("s-legacy", [prompt("plan", null)]);
    expect(await lastRecordedPermissionModeAt("s-legacy", CWD)).toEqual({ mode: "plan", at: null });
  });
});

describe("resumePermissionMode — a reaped or restarted session", () => {
  test("the repro: switched to plan after the last prompt, then reaped → revives in plan", async () => {
    writeTranscript("s-repro", [prompt("default", T0)]);
    await mergeSessionState(CWD, "s-repro", permissionModeRecord("plan", T0 + 60_000));
    expect(await resumePermissionMode("s-repro", CWD, "default")).toBe("plan");
  });

  test("the reverse: plan accepted (acceptEdits) after the last plan-mode prompt → not plan", async () => {
    writeTranscript("s-accepted", [prompt("plan", T0)]);
    await mergeSessionState(CWD, "s-accepted", permissionModeRecord("acceptEdits", T0 + 60_000));
    expect(await resumePermissionMode("s-accepted", CWD, "default")).toBe("default");
  });

  test("a switch older than the last prompt loses to the prompt's stamp", async () => {
    // acceptEdits, not default: since CC 2.1.352 Manual (default) is carried
    // over like plan, so it can't stand in for "a mode that isn't kept".
    writeTranscript("s-older", [prompt("acceptEdits", T0 + 60_000)]);
    await mergeSessionState(CWD, "s-older", permissionModeRecord("plan", T0));
    expect(await resumePermissionMode("s-older", CWD, "auto")).toBe("auto");
  });

  test("nothing persisted keeps the 2.1.292 transcript-only behaviour", async () => {
    writeTranscript("s-plain", [prompt("plan", T0)]);
    expect(await resumePermissionMode("s-plain", CWD, "default")).toBe("plan");
  });

  test("only plan is carried over — a newer persisted bypass still falls back", async () => {
    writeTranscript("s-bypass", [prompt("default", T0)]);
    await mergeSessionState(CWD, "s-bypass", permissionModeRecord("bypassPermissions", T0 + 60_000));
    expect(await resumePermissionMode("s-bypass", CWD, "default")).toBe("default");
    expect(await resumePermissionMode("s-bypass", CWD, undefined)).toBeUndefined();
  });

  test("session also used from the terminal CLI: a CLI Shift+Tab into plan (undated) is not lost to an older-looking Claudius record", async () => {
    // Claudius: prompt in default, switch to acceptEdits (recorded at T1).
    // Terminal: `claude --resume`, Shift+Tab into plan, quit with no prompt —
    // the CLI appends an undated permission-mode line.
    writeTranscript("s-cli-plan", [
      prompt("default", T0),
      { type: "permission-mode", permissionMode: "plan", sessionId: "s-cli-plan" },
    ]);
    await mergeSessionState(CWD, "s-cli-plan", permissionModeRecord("acceptEdits", T0 + 60_000));
    expect(await resumePermissionMode("s-cli-plan", CWD, "default")).toBe("plan");
  });

  test("a switch persisted before the session's first prompt (no transcript yet) still counts", async () => {
    await mergeSessionState(CWD, "s-nofile", permissionModeRecord("plan", T0));
    expect(await persistedPermissionMode("s-nofile", CWD)).toEqual({ mode: "plan", at: T0 });
    expect(await resumePermissionMode("s-nofile", CWD, "default")).toBe("plan");
  });

  // CC 2.1.352 — "[VSCode] Fixed a session leaving Manual mode when reloaded
  // or reopened". A Manual (`default`) the user picked is carried over like
  // plan — never over a narrower workspace default, never a host-forced one.
  test("a user-picked Manual after the last prompt revives in Manual over an auto default", async () => {
    writeTranscript("s-manual", [prompt("auto", T0)]);
    await mergeSessionState(CWD, "s-manual", permissionModeRecord("default", T0 + 60_000, true));
    expect(await persistedPermissionMode("s-manual", CWD)).toEqual({ mode: "default", at: T0 + 60_000, userPicked: true });
    expect(await resumePermissionMode("s-manual", CWD, "auto")).toBe("default");
  });

  test("a host-forced drop to default (not picked) still yields to the default", async () => {
    writeTranscript("s-forced", [prompt("auto", T0)]);
    await mergeSessionState(CWD, "s-forced", permissionModeRecord("default", T0 + 60_000, false));
    expect(await resumePermissionMode("s-forced", CWD, "auto")).toBe("auto");
  });

  test("a narrower workspace default (plan, dontAsk) wins over a picked Manual", async () => {
    writeTranscript("s-narrow", [prompt("auto", T0)]);
    await mergeSessionState(CWD, "s-narrow", permissionModeRecord("default", T0 + 60_000, true));
    expect(await resumePermissionMode("s-narrow", CWD, "plan")).toBe("plan");
    expect(await resumePermissionMode("s-narrow", CWD, "dontAsk")).toBe("dontAsk");
  });

  test("a live session the user put in Manual keeps it (tab-switch wake POST)", async () => {
    const internals = sessionManager as unknown as { sessions: Map<string, Session> };
    await mergeSessionState(CWD, "s-live-manual", permissionModeRecord("default", T0, true));
    internals.sessions.set("s-live-manual", { getPermissionMode: () => "default" } as unknown as Session);
    try {
      expect(await resumePermissionMode("s-live-manual", CWD, "auto")).toBe("default");
    } finally {
      internals.sessions.delete("s-live-manual");
    }
  });
});

type SessionInternals = Pick<Session, "id" | "setPermissionMode" | "getPermissionMode" | "resolvePlan"> & {
  query: { setPermissionMode: (m: PermissionMode) => Promise<void>; supportedModels: () => Promise<unknown[]> } | null;
  pendingPlans: Map<string, { requestId: string; toolUseId: string; plan: string; resolve: (r: PermissionResult) => void }>;
};

function makeSession(id: string, mode: PermissionMode, engine: (m: PermissionMode) => Promise<void> = async () => {}): SessionInternals {
  const session = new Session({ id, cwd: CWD, permissionMode: mode }) as unknown as SessionInternals;
  session.query = { setPermissionMode: engine, supportedModels: async () => [] };
  return session;
}

/** `mergeSessionState` is fire-and-forget from Session; wait for it to land. */
async function settledState(id: string, key: string): Promise<Record<string, unknown>> {
  for (let i = 0; i < 50; i++) {
    const state = await getSessionState(CWD, id);
    if (key in state) return state;
    await new Promise((r) => setTimeout(r, 10));
  }
  return getSessionState(CWD, id);
}

describe("Session records committed mode switches", () => {
  test("CC 2.1.352 — only a switch from the mode selector is recorded as user-picked", async () => {
    const session = makeSession("s-picked", "auto");
    await session.setPermissionMode("default", { userPicked: true });
    expect(readPermissionModeRecord(await settledState("s-picked", "permissionMode"))?.userPicked).toBe(true);
    const host = makeSession("s-host", "auto");
    await host.setPermissionMode("default", { skipAutoExitReminder: true });
    const rec = readPermissionModeRecord(await settledState("s-host", "permissionMode"));
    expect(rec?.mode).toBe("default");
    expect(rec?.userPicked).toBeUndefined();
  });

  test("an accepted switch is persisted with a timestamp", async () => {
    const session = makeSession("s-switch", "default");
    const before = Date.now();
    await session.setPermissionMode("plan");
    const record = readPermissionModeRecord(await settledState("s-switch", "permissionMode"));
    expect(record?.mode).toBe("plan");
    expect(record!.at).toBeGreaterThanOrEqual(before);
  });

  test("a switch the engine refuses is not persisted", async () => {
    const session = makeSession("s-refused", "default", async () => {
      throw new Error("set_permission_mode:bypassPermissions rejected — disabled by settings");
    });
    await session.setPermissionMode("bypassPermissions");
    expect(session.getPermissionMode()).toBe("default");
    await new Promise((r) => setTimeout(r, 50));
    expect(readPermissionModeRecord(await getSessionState(CWD, "s-refused"))).toBeNull();
  });

  test("accepting a plan records acceptEdits alongside the prior plan", async () => {
    const session = makeSession("s-plan", "plan");
    let result: PermissionResult | undefined;
    session.pendingPlans.set("req-1", {
      requestId: "req-1",
      toolUseId: "tool-1",
      plan: "1. do the thing",
      resolve: (r) => {
        result = r;
      },
    });
    expect(await session.resolvePlan("req-1", { kind: "accept" })).toBe(true);
    expect(result?.behavior).toBe("allow");
    const state = await settledState("s-plan", "permissionMode");
    expect(readPermissionModeRecord(state)?.mode).toBe("acceptEdits");
    expect(state.priorPlan).toBe("1. do the thing");
  });

  test("a switch raced by plan acceptance records the mode in use (acceptEdits), not the requested one", async () => {
    let release!: () => void;
    const session = makeSession("s-race", "plan", () => new Promise<void>((r) => (release = r)));
    session.pendingPlans.set("req-2", { requestId: "req-2", toolUseId: "tool-2", plan: "p", resolve: () => {} });
    const switching = session.setPermissionMode("plan");
    await new Promise((r) => setTimeout(r, 0));
    await session.resolvePlan("req-2", { kind: "accept" });
    release();
    await switching;
    await new Promise((r) => setTimeout(r, 50));
    expect(session.getPermissionMode()).toBe("acceptEdits");
    expect(readPermissionModeRecord(await getSessionState(CWD, "s-race"))?.mode).toBe("acceptEdits");
  });

  test("concurrent state merges keep each other's keys", async () => {
    // Warm both cached handles so the merges interleave the way they do in a
    // long-running server (the old read went through the read-only handle
    // across awaits, so every merge read the bag before any wrote).
    await mergeSessionState(CWD, "s-merge", {});
    await getSessionState(CWD, "s-merge");
    await Promise.all([
      mergeSessionState(CWD, "s-merge", permissionModeRecord("plan", T0)),
      mergeSessionState(CWD, "s-merge", { todosClearedAt: T0 }),
      mergeSessionState(CWD, "s-merge", { priorPlan: "x" }),
    ]);
    const state = await getSessionState(CWD, "s-merge");
    expect(readPermissionModeRecord(state)).toEqual({ mode: "plan", at: T0 });
    expect(state.todosClearedAt).toBe(T0);
    expect(state.priorPlan).toBe("x");
  });

  test("end to end: switch to plan with no prompt after it, then a revive keeps plan", async () => {
    writeTranscript("s-e2e", [prompt("default", Date.now() - 60_000)]);
    const session = makeSession("s-e2e", "default");
    await session.setPermissionMode("plan");
    await settledState("s-e2e", "permissionMode");
    // The session is not in the manager's map — as after the reaper or a restart.
    expect(await resumePermissionMode("s-e2e", CWD, "default")).toBe("plan");
  });
});
