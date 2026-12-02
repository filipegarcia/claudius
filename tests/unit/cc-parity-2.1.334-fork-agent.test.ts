import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { forkAgentRecord, pickResumeAgent, readForkAgentRecord } from "@/lib/shared/fork-agent";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.334 parity — "Fixed a branch made with /branch under --agent losing
 * the agent when resumed".
 *
 * The SDK's `forkSession` writes nothing about the main-thread agent, and the
 * fork was opened via `POST /api/sessions { resume }`, which took the agent
 * only from the request or the workspace default. The fork route now records
 * the source's agent in the fork's state bag, and the resume paths read it
 * back ahead of the workspace default.
 */

// The live source session the fork route asks for its agent, and the create
// call `getOrResumeSession` makes for a reaped fork.
const live = new Map<string, { agent?: string }>();
const create = vi.fn(async (opts: { resume: string; agent?: string; permissionMode?: string }) => ({
  id: opts.resume,
  agent: opts.agent,
  getPermissionMode: () => opts.permissionMode ?? "default",
  setPermissionMode: async () => {},
}));
vi.mock("@/lib/server/session-manager", () => ({
  sessionManager: { get: (id: string) => live.get(id), create },
}));

const { openDb } = await import("@/lib/server/db");
const { encodeProjectDir } = await import("@/lib/server/auto-memory");
const { getSessionState, mergeSessionState } = await import("@/lib/server/sessions-db");
const { forkAgentStateCwd, getOrResumeSession, persistedForkAgent, recordSessionAgent, resumeAgent } = await import(
  "@/lib/server/session-resume"
);
const { POST: forkPOST } = await import("@/app/api/sessions/fork/route");

const SRC = "11111111-2222-3333-4444-555555555334";
let CWD = "";
let tmp: TmpHome;
let prevConfigDir: string | undefined;

beforeEach(async () => {
  tmp = makeTempHome();
  // Keep the SDK's session readers/writers (forkSession, getSessionInfo) in
  // the temp home too.
  prevConfigDir = process.env.CLAUDE_CONFIG_DIR;
  process.env.CLAUDE_CONFIG_DIR = join(tmp.home, ".claude");
  mkdirSync(join(tmp.home, "proj"));
  CWD = realpathSync(join(tmp.home, "proj"));
  await openDb(CWD);
  live.clear();
  create.mockClear();
});

afterEach(() => {
  if (prevConfigDir === undefined) delete process.env.CLAUDE_CONFIG_DIR;
  else process.env.CLAUDE_CONFIG_DIR = prevConfigDir;
  tmp.restore();
});

function projectDir(): string {
  return join(tmp.home, ".claude", "projects", encodeProjectDir(CWD));
}

function writeTranscript(id: string): void {
  const base = { sessionId: id, cwd: CWD, isSidechain: false, userType: "external", version: "2.1.334" };
  const now = Date.now();
  const rows = [
    {
      ...base,
      type: "user",
      uuid: `${id}-u1`,
      parentUuid: null,
      timestamp: new Date(now - 60_000).toISOString(),
      message: { role: "user", content: "review the diff" },
    },
    {
      ...base,
      type: "assistant",
      uuid: `${id}-a1`,
      parentUuid: `${id}-u1`,
      timestamp: new Date(now - 59_000).toISOString(),
      message: {
        id: "msg_1",
        role: "assistant",
        model: "claude-sonnet-4-6",
        type: "message",
        content: [{ type: "text", text: "Looks good." }],
        stop_reason: "end_turn",
        usage: { input_tokens: 10, output_tokens: 10 },
      },
    },
  ];
  mkdirSync(projectDir(), { recursive: true });
  writeFileSync(join(projectDir(), `${id}.jsonl`), rows.map((r) => JSON.stringify(r)).join("\n") + "\n");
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

describe("pickResumeAgent", () => {
  test("explicit request > recorded > workspace default", () => {
    expect(pickResumeAgent({ requested: "a", recorded: "b", fallback: "c" })).toBe("a");
    expect(pickResumeAgent({ requested: undefined, recorded: "b", fallback: "c" })).toBe("b");
    expect(pickResumeAgent({ requested: undefined, recorded: undefined, fallback: "c" })).toBe("c");
    expect(pickResumeAgent({ requested: undefined, recorded: undefined, fallback: undefined })).toBeUndefined();
  });

  test("an explicitly cleared agent (null) beats the workspace default but not a request", () => {
    expect(pickResumeAgent({ requested: undefined, recorded: null, fallback: "c" })).toBeUndefined();
    expect(pickResumeAgent({ requested: "a", recorded: null, fallback: "c" })).toBe("a");
  });
});

describe("forkAgentRecord / readForkAgentRecord", () => {
  test("round-trips; ignores missing, blank and non-string values", () => {
    expect(readForkAgentRecord(forkAgentRecord("reviewer"))).toBe("reviewer");
    expect(readForkAgentRecord({})).toBeUndefined();
    expect(readForkAgentRecord({ agent: "  " })).toBeUndefined();
    expect(readForkAgentRecord({ agent: 42 })).toBeUndefined();
  });

  test("a cleared agent round-trips as null", () => {
    expect(forkAgentRecord(null)).toEqual({ agent: null });
    expect(forkAgentRecord("  ")).toEqual({ agent: null });
    expect(readForkAgentRecord(forkAgentRecord(null))).toBeNull();
  });
});

describe("a /fork keeps the source session's agent", () => {
  test("the fork route records the live source's agent in the fork's state bag", async () => {
    writeTranscript(SRC);
    live.set(SRC, { agent: "reviewer" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(forkId).not.toBe(SRC);
    expect(await forkAgentStateCwd(forkId)).toBe(CWD);
    expect(await getSessionState(CWD, forkId)).toMatchObject({ agent: "reviewer" });
  });

  test("a resume of the fork runs as that agent unless the request names one", async () => {
    writeTranscript(SRC);
    live.set(SRC, { agent: "reviewer" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await resumeAgent(forkId, undefined, "ws-default")).toBe("reviewer");
    expect(await resumeAgent(forkId, "explicit", "ws-default")).toBe("explicit");
  });

  test("a reaped fork rebuilt by getOrResumeSession keeps the agent", async () => {
    writeTranscript(SRC);
    live.set(SRC, { agent: "reviewer" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    const session = await getOrResumeSession(forkId);
    expect(session).not.toBeNull();
    expect(create).toHaveBeenCalledWith(expect.objectContaining({ resume: forkId, agent: "reviewer" }));
  });

  test("a fork of a reaped fork carries the recorded agent forward", async () => {
    writeTranscript(SRC);
    await mergeSessionState(CWD, SRC, forkAgentRecord("planner"));
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await persistedForkAgent(forkId)).toBe("planner");
  });

  test("no agent on the source records nothing — the workspace default still applies", async () => {
    writeTranscript(SRC);
    live.set(SRC, {});
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await getSessionState(CWD, forkId)).not.toHaveProperty("agent");
    expect(await resumeAgent(forkId, undefined, "ws-default")).toBe("ws-default");
  });

  test("a worktree fork's record is read from the SOURCE repo's DB", async () => {
    const forkId = "22222222-3333-4444-5555-666666666334";
    const wtDir = join(tmp.home, ".claude", ".claudius", "fork-worktrees", "wt-334");
    mkdirSync(wtDir, { recursive: true });
    writeFileSync(
      join(tmp.home, ".claude", ".claudius", "fork-worktrees", "index.json"),
      JSON.stringify({ version: 1, forks: { [forkId]: { cwd: wtDir, branch: "fork/334", sourceCwd: CWD } } }),
    );
    expect(await forkAgentStateCwd(forkId)).toBe(CWD);
    await mergeSessionState(CWD, forkId, forkAgentRecord("reviewer"));
    expect(await persistedForkAgent(forkId)).toBe("reviewer");
  });

  test("a loaded source with its agent cleared doesn't fall back to a stale record", async () => {
    writeTranscript(SRC);
    // SRC was itself forked with "reviewer"; the user then cleared it live.
    await mergeSessionState(CWD, SRC, forkAgentRecord("reviewer"));
    live.set(SRC, {});
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    expect(await getSessionState(CWD, forkId)).not.toHaveProperty("agent");
  });

  test("switching or clearing the agent keeps the record current for the next resume", async () => {
    writeTranscript(SRC);
    live.set(SRC, { agent: "reviewer" });
    const forkId = await fork({ sessionId: SRC, dir: CWD });
    await recordSessionAgent(forkId, "planner");
    expect(await resumeAgent(forkId, undefined, "ws-default")).toBe("planner");
    await recordSessionAgent(forkId, null);
    expect(await resumeAgent(forkId, undefined, "ws-default")).toBeUndefined();
  });
});
