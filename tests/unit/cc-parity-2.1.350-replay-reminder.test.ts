import { describe, expect, test, vi } from "vitest";

import { SessionManager } from "@/lib/server/session-manager";
import { takePendingReminders } from "@/lib/server/system-reminders";

/**
 * CC 2.1.349 parity — "Fixed a resumed session sometimes running a command or
 * edit again after Claude Code was killed or crashed in the middle of a reply:
 * Claude is now told that it may have run already".
 *
 * Claudius's thinking-replay recovery rewinds past the poisoned turn and
 * re-sends its prompt. `recoverInPlace` queues a reminder naming the dropped
 * tool calls on the NEW session, and carries earlier attempts' calls forward,
 * because each rewind also drops the previous attempt and its reminder.
 */
type Fake = { id: string; getRebuildOpts: () => object; sendInput: (t: string) => void; reminders: string[] };

function harness() {
  const mgr = new SessionManager();
  const created: Fake[] = [];
  const internals = mgr as unknown as { sessions: Map<string, Fake> };
  const make = (): Fake => {
    const f: Fake = {
      id: "s1",
      getRebuildOpts: () => ({}),
      reminders: [],
      // Drain like Session.sendInput does, so the test sees what rode the prompt.
      sendInput: () => {
        f.reminders.push(takePendingReminders(f) ?? "");
      },
    };
    return f;
  };
  internals.sessions.set("s1", make());
  vi.spyOn(mgr, "remove").mockImplementation(async (id: string) => {
    internals.sessions.delete(id);
  });
  vi.spyOn(mgr, "create").mockImplementation(async () => {
    const f = make();
    created.push(f);
    internals.sessions.set("s1", f);
    return f as never;
  });
  return { mgr, created };
}

describe("recoverInPlace replayed-turn reminder", () => {
  test("rides the re-sent prompt on the rebuilt session, naming the dropped calls", async () => {
    const { mgr, created } = harness();
    await mgr.recoverInPlace("s1", { resumeAt: "a0", replayPrompt: "go", droppedToolUses: ["Edit /a.ts"] });
    expect(created).toHaveLength(1);
    expect(created[0].reminders[0]).toContain("<system-reminder>");
    expect(created[0].reminders[0]).toContain("- Edit /a.ts");
  });

  test("a repeat recovery still mentions the first attempt's calls; success clears them", async () => {
    const { mgr, created } = harness();
    await mgr.recoverInPlace("s1", { resumeAt: "a0", replayPrompt: "go", droppedToolUses: ["Edit /a.ts"] });
    await mgr.recoverInPlace("s1", { resumeAt: "a0", replayPrompt: "go", droppedToolUses: ["Bash: npm test", "Edit /a.ts"] });
    const second = created[1].reminders[0];
    expect(second).toContain("- Edit /a.ts");
    expect(second).toContain("- Bash: npm test");
    expect(second.match(/Edit \/a\.ts/g)).toHaveLength(1);

    mgr.noteThinkingRecoverySuccess("s1");
    await mgr.recoverInPlace("s1", { resumeAt: "a0", replayPrompt: "go", droppedToolUses: [] });
    expect(created[2].reminders[0]).toBe("");
  });
});
