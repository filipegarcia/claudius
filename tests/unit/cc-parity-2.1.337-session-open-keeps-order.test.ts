/**
 * CC 2.1.337 parity — "[VSCode] Fixed sessions jumping to the top of the
 * session list when you click them".
 *
 * A titled session with no JSONL yet is listed by its DB `last_seen_at`.
 * Opening it runs `Session.start()` → `upsertSession`, which used to bump that
 * column, so the clicked row jumped above newer ones. Opening (and a model
 * switch, which also upserts) now leaves it; a finished turn (`touchSession`)
 * still moves it.
 */
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { listIndexedSessions, setSessionTitle, touchSession, upsertSession } from "@/lib/server/sessions-db";
import { openDb } from "@/lib/server/db";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

let tmp: TmpHome;
const CWD = "/tmp/fake-claudius-session-open-order";

beforeEach(async () => {
  tmp = makeTempHome();
  await openDb(CWD);
});

afterEach(() => {
  vi.useRealTimers();
  tmp.restore();
});

async function lastSeen(id: string): Promise<number | undefined> {
  return (await listIndexedSessions(CWD)).find((r) => r.id === id)?.last_seen_at;
}

describe("opening a session keeps its place in the list", () => {
  test("a second upsert (resume / model switch) does not bump last_seen_at", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000);
    await upsertSession({ id: "older", cwd: CWD });
    await setSessionTitle(CWD, "older", "Older session");
    vi.setSystemTime(2_000);
    await upsertSession({ id: "newer", cwd: CWD });
    await setSessionTitle(CWD, "newer", "Newer session");

    vi.setSystemTime(3_000);
    await upsertSession({ id: "older", cwd: CWD, model: "claude-opus-4-7" });

    expect(await lastSeen("older")).toBe(1_000);
    expect(await lastSeen("newer")).toBe(2_000);
    // The model update still lands.
    expect((await listIndexedSessions(CWD)).find((r) => r.id === "older")?.model).toBe("claude-opus-4-7");
  });

  test("a new row still gets a timestamp, and a finished turn still moves it", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(5_000);
    await upsertSession({ id: "s", cwd: CWD });
    expect(await lastSeen("s")).toBe(5_000);

    vi.setSystemTime(9_000);
    await touchSession(CWD, "s");
    expect(await lastSeen("s")).toBe(9_000);
  });
});
