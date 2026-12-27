import { promises as fs, mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { execFile } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { PermissionMode } from "@anthropic-ai/claude-agent-sdk";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.354 — "Changed /rewind to keep the current permission mode when you
 * pick a prompt from before a resume or /branch; a plan mode prompt still
 * turns plan mode on".
 *
 * A Claudius rewind forks the session up to the chosen prompt and resumes
 * the fork. The fresh fork id had no live session and no mode record, so the
 * resume only saw the truncated transcript: a user-picked Manual source came
 * back in the workspace default (auto), and a source in plan rewound to a
 * pre-plan prompt lost plan. The fork route now records the mode to keep.
 */

type LiveSource = { cwd: string; agent?: string; getPermissionMode: () => string };
const live = new Map<string, LiveSource>();
vi.mock("@/lib/server/session-manager", () => ({
  sessionManager: { get: (id: string) => live.get(id), create: vi.fn() },
}));

const { openDb } = await import("@/lib/server/db");
const { encodeProjectDir } = await import("@/lib/server/auto-memory");
const { getSessionGoal, getSessionState, mergeSessionState, setGoalAchieved, setSessionGoal } = await import("@/lib/server/sessions-db");
const { lastRecordedPermissionModeAt, resumePermissionMode } = await import("@/lib/server/session-resume");
const { createForkWorktree, forkWorktreeCwd } = await import("@/lib/server/fork-worktrees");
const { permissionModeRecord } = await import("@/lib/shared/permission-mode-record");
const { POST: forkPOST } = await import("@/app/api/sessions/fork/route");

const execFileP = promisify(execFile);

const SRC = "11111111-2222-3333-4444-555555555354";
// Prompt / reply uuids, in transcript order: u1 (default) → u2 (plan) → u3 (auto).
const U1 = "aaaaaaaa-0000-4000-8000-000000000001";
const A1 = "aaaaaaaa-0000-4000-8000-000000000002";
const U2 = "aaaaaaaa-0000-4000-8000-000000000003";
const A2 = "aaaaaaaa-0000-4000-8000-000000000004";
const U3 = "aaaaaaaa-0000-4000-8000-000000000005";
const A3 = "aaaaaaaa-0000-4000-8000-000000000006";

let CWD = "";
let tmp: TmpHome;
let prevConfigDir: string | undefined;
const repos: string[] = [];

beforeEach(async () => {
  tmp = makeTempHome();
  prevConfigDir = process.env.CLAUDE_CONFIG_DIR;
  process.env.CLAUDE_CONFIG_DIR = join(tmp.home, ".claude");
  mkdirSync(join(tmp.home, "proj"));
  CWD = realpathSync(join(tmp.home, "proj"));
  await openDb(CWD);
  live.clear();
});

afterEach(async () => {
  if (prevConfigDir === undefined) delete process.env.CLAUDE_CONFIG_DIR;
  else process.env.CLAUDE_CONFIG_DIR = prevConfigDir;
  tmp.restore();
  for (const r of repos.splice(0)) await fs.rm(r, { recursive: true, force: true });
});

/** A source transcript whose prompts were stamped default → plan → auto, an hour ago. */
function writeTranscript(id: string, cwd: string = CWD, modes: string[] = ["default", "plan", "auto"]): void {
  const base = { sessionId: id, cwd, isSidechain: false, userType: "external", version: "2.1.354" };
  const t0 = Date.now() - 3_600_000;
  const ids = [
    [U1, A1],
    [U2, A2],
    [U3, A3],
  ];
  const rows: object[] = [];
  let parent: string | null = null;
  modes.forEach((mode, i) => {
    const [u, a] = ids[i];
    rows.push({
      ...base,
      type: "user",
      uuid: u,
      parentUuid: parent,
      permissionMode: mode,
      timestamp: new Date(t0 + i * 60_000).toISOString(),
      message: { role: "user", content: `prompt ${i + 1}` },
    });
    rows.push({
      ...base,
      type: "assistant",
      uuid: a,
      parentUuid: u,
      timestamp: new Date(t0 + i * 60_000 + 1_000).toISOString(),
      message: {
        id: `msg_${i + 1}`,
        role: "assistant",
        model: "claude-sonnet-4-6",
        type: "message",
        content: [{ type: "text", text: `reply ${i + 1}` }],
        stop_reason: "end_turn",
        usage: { input_tokens: 10, output_tokens: 10 },
      },
    });
    parent = a;
  });
  const dir = join(tmp.home, ".claude", "projects", encodeProjectDir(cwd));
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, `${id}.jsonl`), rows.map((r) => JSON.stringify(r)).join("\n") + "\n");
}

async function fork(body: Record<string, unknown>): Promise<string> {
  const res = await forkPOST(
    new Request("http://localhost/api/sessions/fork", {
      method: "POST",
      body: JSON.stringify(body),
      headers: { "content-type": "application/json" },
    }),
  );
  expect(res.status).toBe(200);
  return ((await res.json()) as { sessionId: string }).sessionId;
}

/** Rewind `SRC` to `upTo`, then resume the fork the way `POST /api/sessions` does. */
async function rewindAndResume(
  upTo: string,
  workspaceDefault: PermissionMode = "auto",
): Promise<string | undefined> {
  const forkId = await fork({ sessionId: SRC, upToMessageId: upTo, dir: CWD });
  return resumePermissionMode(forkId, CWD, workspaceDefault);
}

/** Record a mode switch on the source, as `Session.setPermissionMode` does. */
async function recordSourceSwitch(mode: string, userPicked: boolean, cwd: string = CWD): Promise<void> {
  await mergeSessionState(cwd, SRC, permissionModeRecord(mode, Date.now(), userPicked));
}

describe("CC 2.1.354 — rewind keeps the current permission mode", () => {
  test("the fork ends at the chosen prompt, keeping its dated stamp; nothing carried → no record", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    const forkId = await fork({ sessionId: SRC, upToMessageId: U1, dir: CWD });
    const stamp = await lastRecordedPermissionModeAt(forkId, CWD);
    expect(stamp?.mode).toBe("default");
    expect(stamp?.at).not.toBeNull();
    expect(await getSessionState(CWD, forkId)).not.toHaveProperty("permissionMode");
  });

  test("a plan-stamped chosen prompt turns plan on, even from a source now in Manual", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", true);
    expect(await rewindAndResume(U2)).toBe("plan");
  });

  test("a plan-stamped chosen prompt turns plan on from a source now in auto", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    expect(await rewindAndResume(U2)).toBe("plan");
  });

  test("source currently in plan, rewound to a pre-plan prompt → stays in plan", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "plan" });
    expect(await rewindAndResume(U1)).toBe("plan");
  });

  test("a reaped source whose plan is only in its persisted record still carries plan", async () => {
    writeTranscript(SRC);
    await recordSourceSwitch("plan", true);
    expect(await rewindAndResume(U1)).toBe("plan");
  });

  test("source the user put in Manual, with an auto workspace default → Manual", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", true);
    // U3 is stamped auto: without the carried record the fork resumed in auto.
    expect(await rewindAndResume(U3)).toBe("default");
    expect(await rewindAndResume(U1)).toBe("default");
  });

  test("a reaped source with a user-picked Manual record → Manual", async () => {
    writeTranscript(SRC);
    await recordSourceSwitch("default", true);
    expect(await rewindAndResume(U3)).toBe("default");
  });

  test("a narrower workspace default still wins over a carried Manual", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", true);
    const forkId = await fork({ sessionId: SRC, upToMessageId: U3, dir: CWD });
    expect(await resumePermissionMode(forkId, CWD, "dontAsk")).toBe("dontAsk");
  });

  test("source in auto → the workspace default, unchanged", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    expect(await rewindAndResume(U1, "acceptEdits")).toBe("acceptEdits");
    expect(await rewindAndResume(U3, "acceptEdits")).toBe("acceptEdits");
  });

  test("acceptEdits / bypass are not carried", async () => {
    writeTranscript(SRC);
    for (const mode of ["acceptEdits", "bypassPermissions"]) {
      live.set(SRC, { cwd: CWD, getPermissionMode: () => mode });
      await recordSourceSwitch(mode, true);
      expect(await rewindAndResume(U1)).toBe("auto");
    }
  });

  test("a host-forced default (not user-picked) → the workspace default", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", false);
    expect(await rewindAndResume(U3)).toBe("auto");
  });

  test("leaving plan in the fork afterwards is not overridden by the carried plan", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    const forkId = await fork({ sessionId: SRC, upToMessageId: U2, dir: CWD });
    expect(await resumePermissionMode(forkId, CWD, "auto")).toBe("plan");
    // The user switches the resumed fork out of plan before sending anything.
    await new Promise((r) => setTimeout(r, 5));
    await mergeSessionState(CWD, forkId, permissionModeRecord("acceptEdits", Date.now(), true));
    expect(await resumePermissionMode(forkId, CWD, "auto")).toBe("auto");
  });

  // CC 2.1.354 — "[VSCode] Fixed plan mode being lost on a rewind or fork":
  // a plain `/fork` (no upToMessageId) carries the mode too.
  test("a /fork of a source now in plan keeps plan", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "plan" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await resumePermissionMode(forkId, CWD, "auto")).toBe("plan");
  });

  // The last prompt was sent in plan, then the user picked Manual and sent
  // nothing: the transcript's last stamp is plan, but the newer state-bag
  // record says Manual. A plain /fork keeps Manual (the plan-stamp override
  // is for a rewind's chosen prompt only).
  test("a /fork after picking Manual with no later prompt keeps Manual", async () => {
    writeTranscript(SRC, CWD, ["default", "auto", "plan"]);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", true);
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await resumePermissionMode(forkId, CWD, "auto")).toBe("default");
  });

  test("a /fork of a source in auto writes no mode record", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await getSessionState(CWD, forkId)).not.toHaveProperty("permissionMode");
  });

  // CC 2.1.354 — "[VSCode] Fixed … rewind or fork just after /compact losing
  // skills and /goal": Claudius's native goal lives in its own DB row.
  test("a rewind or /fork carries a still-active goal, not an ended one", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD, getPermissionMode: () => "auto" });
    await setSessionGoal(CWD, SRC, "Ship the billing refactor");
    const rewound = await fork({ sessionId: SRC, upToMessageId: U1, dir: CWD });
    expect((await getSessionGoal(CWD, rewound)).goal).toBe("Ship the billing refactor");
    const forked = await fork({ sessionId: SRC, dir: CWD });
    expect((await getSessionGoal(CWD, forked)).achieved).toBe(false);
    expect((await getSessionGoal(CWD, forked)).goal).toBe("Ship the billing refactor");

    await setGoalAchieved(CWD, SRC, "done");
    const afterEnd = await fork({ sessionId: SRC, dir: CWD });
    expect((await getSessionGoal(CWD, afterEnd)).goal).toBeNull();
  });

  test("a source with no readable mode (mock without getPermissionMode) still forks", async () => {
    writeTranscript(SRC);
    live.set(SRC, { cwd: CWD } as LiveSource);
    const forkId = await fork({ sessionId: SRC, upToMessageId: U1, dir: CWD });
    expect(forkId).not.toBe(SRC);
  });

  test("a worktree source: the record is keyed by the worktree cwd the resume reads", async () => {
    const repo = await fs.mkdtemp(join(tmpdir(), "claudius-rewind-mode-repo-"));
    repos.push(repo);
    await execFileP("git", ["-C", repo, "init", "-q"]);
    await execFileP("git", ["-C", repo, "config", "user.email", "t@t.co"]);
    await execFileP("git", ["-C", repo, "config", "user.name", "T"]);
    await fs.writeFile(join(repo, "README.md"), "hi\n");
    await execFileP("git", ["-C", repo, "add", "-A"]);
    await execFileP("git", ["-C", repo, "commit", "-q", "-m", "init"]);
    const repoCwd = realpathSync(repo);

    writeTranscript(SRC, repoCwd);
    const created = await createForkWorktree(repoCwd, SRC);
    expect(created.ok).toBe(true);
    const wtCwd = created.ok ? created.worktree.path : "";
    expect(wtCwd).not.toBe(repoCwd);

    // The live source runs in its worktree and recorded the Manual pick there.
    live.set(SRC, { cwd: wtCwd, getPermissionMode: () => "default" });
    await recordSourceSwitch("default", true, wtCwd);
    const forkId = await fork({ sessionId: SRC, upToMessageId: U3, dir: repoCwd });
    // `POST /api/sessions` resumes the rewound fork under the inherited worktree.
    const wt = await forkWorktreeCwd(forkId);
    expect(wt?.cwd).toBe(wtCwd);
    expect(await resumePermissionMode(forkId, wt!.cwd, "auto")).toBe("default");

    // A plan-stamped chosen prompt also lands under the worktree key, though
    // the fork's JSONL sits in the source repo's project dir.
    live.set(SRC, { cwd: wtCwd, getPermissionMode: () => "auto" });
    await recordSourceSwitch("auto", true, wtCwd);
    const planFork = await fork({ sessionId: SRC, upToMessageId: U2, dir: repoCwd });
    expect(await resumePermissionMode(planFork, wtCwd, "auto")).toBe("plan");
  });
});
