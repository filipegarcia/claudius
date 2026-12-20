import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

/**
 * CC 2.1.348 parity — "Fixed a session rename or automatic title sometimes
 * reverting to the old name".
 *
 * `Session.sendFreshTitle` runs on every SSE subscribe: it awaits the stored
 * title and then the SDK's session info, and assigns + broadcasts whatever it
 * read. A rename that landed during those awaits used to be overwritten with
 * the old name it had just replaced. A title sequence now marks such a lookup
 * stale.
 */

const sdk = vi.hoisted(() => ({
  info: null as null | { resolve: (v: unknown) => void; promise: Promise<unknown> },
}));

vi.mock("@anthropic-ai/claude-agent-sdk", async (importOriginal) => {
  const real = await importOriginal<typeof import("@anthropic-ai/claude-agent-sdk")>();
  return {
    ...real,
    renameSession: async () => {},
    getSessionInfo: () => sdk.info?.promise ?? Promise.resolve(null),
  };
});

import { Session } from "@/lib/server/session";
import { openDb } from "@/lib/server/db";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

const CWD = "/tmp/fake-session-title-race-cwd";
const ID = "6b1f0a3e-2c4d-4e5f-9a7b-1c2d3e4f5a6b";

let tmp: TmpHome;

beforeEach(async () => {
  tmp = makeTempHome();
  let resolve!: (v: unknown) => void;
  const promise = new Promise<unknown>((r) => (resolve = r));
  sdk.info = { resolve, promise };
  await openDb(CWD);
});

afterEach(() => {
  tmp.restore();
});

type Evt = { type: string; title?: string };
type Internals = {
  title?: string;
  sendFreshTitle(fn: (e: Evt) => void): Promise<void>;
  broadcast(e: Evt): void;
};

describe("Session title lookup vs. rename (CC 2.1.348)", () => {
  test("a lookup that started before a rename doesn't revert it", async () => {
    const s = new Session({ id: ID, cwd: CWD });
    const internals = s as unknown as Internals;
    internals.title = "Old name";
    const broadcasts: Evt[] = [];
    internals.broadcast = (e) => broadcasts.push(e);
    const echoed: Evt[] = [];

    // Subscribe-time lookup starts; the SDK still has the old custom title.
    const lookup = internals.sendFreshTitle((e) => echoed.push(e));
    await expect(s.rename("New name")).resolves.toEqual({ ok: true });
    sdk.info!.resolve({ sessionId: ID, customTitle: "Old name", summary: "Old name" });
    await lookup;

    expect(internals.title).toBe("New name");
    // Only the rename's broadcast — no revert to the old name.
    expect(broadcasts.filter((e) => e.type === "session_title").map((e) => e.title)).toEqual(["New name"]);
    // The subscriber still gets the current name.
    expect(echoed).toEqual([{ type: "session_title", title: "New name" }]);
  });

  test("with no rename in between, a newer SDK title still moves the title", async () => {
    const s = new Session({ id: ID, cwd: CWD });
    const internals = s as unknown as Internals;
    internals.title = "Old name";
    const broadcasts: Evt[] = [];
    internals.broadcast = (e) => broadcasts.push(e);

    const lookup = internals.sendFreshTitle(() => {});
    sdk.info!.resolve({ sessionId: ID, customTitle: "Renamed in the TUI", summary: "x" });
    await lookup;

    expect(internals.title).toBe("Renamed in the TUI");
    expect(broadcasts).toEqual([{ type: "session_title", title: "Renamed in the TUI" }]);
  });
});
