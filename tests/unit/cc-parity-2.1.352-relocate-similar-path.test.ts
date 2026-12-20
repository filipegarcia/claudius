import { mkdirSync, realpathSync } from "node:fs";
import { promises as fs } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { encodeProjectDir } from "@/lib/server/auto-memory";
import { closeAll, openDb } from "@/lib/server/db";
import {
  __setRelocatePlatformForTest,
  listWorkspaceSessionIds,
  relocateWorkspaceSessions,
} from "@/lib/server/workspace-relocate";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.352 parity — "Fixed `claude purge` deleting the sessions of another
 * project with a similar path, such as `my_app` when purging `my-app`".
 *
 * Claudius' equivalent bulk operation is moving a workspace's sessions to a
 * new root. `/x/my-app` and `/x/my_app` encode to the same
 * `~/.claude/projects/<encoded>/` folder, so the move must check each
 * transcript's recorded cwd and leave the sibling's transcripts, DB rows and
 * assets where they are.
 */

const MINE = "11111111-1111-4111-8111-111111111111";
const THEIRS = "22222222-2222-4222-8222-222222222222";
// Moved into my-app by an earlier relocate: first-line cwd is elsewhere,
// the tail stamp says my-app.
const ADOPTED = "33333333-3333-4333-8333-333333333333";
const MINE_DB_ONLY = "44444444-4444-4444-8444-444444444444";
const THEIRS_DB_ONLY = "55555555-5555-4555-8555-555555555555";

let tmp: TmpHome;
let myApp: string;
let myUnderscoreApp: string;
let newRoot: string;
let prevConfigDir: string | undefined;

function projectDir(root: string): string {
  return join(tmp.home, ".claude", "projects", encodeProjectDir(root));
}

function transcript(sessionId: string, cwd: string, prompt: string): string {
  const lines = [
    // Lines without a cwd commonly come first.
    { type: "file-history-snapshot", messageId: "m0", snapshot: {} },
    {
      parentUuid: null,
      isSidechain: false,
      type: "user",
      message: { role: "user", content: prompt },
      uuid: `${sessionId.slice(0, 8)}-0000-4000-8000-000000000001`,
      timestamp: "2026-12-01T10:00:00.000Z",
      cwd,
      sessionId,
    },
  ];
  return lines.map((l) => JSON.stringify(l)).join("\n") + "\n";
}

beforeEach(async () => {
  tmp = makeTempHome();
  prevConfigDir = process.env.CLAUDE_CONFIG_DIR;
  delete process.env.CLAUDE_CONFIG_DIR;
  const parent = join(realpathSync(tmp.home), "a");
  myApp = join(parent, "my-app");
  myUnderscoreApp = join(parent, "my_app");
  newRoot = join(parent, "moved");
  for (const d of [myApp, myUnderscoreApp, newRoot]) mkdirSync(d, { recursive: true });
  expect(projectDir(myApp)).toBe(projectDir(myUnderscoreApp));

  const dir = projectDir(myApp);
  mkdirSync(join(dir, MINE, "subagents"), { recursive: true });
  mkdirSync(join(dir, THEIRS, "subagents"), { recursive: true });
  await fs.writeFile(join(dir, `${MINE}.jsonl`), transcript(MINE, myApp, "mine"));
  await fs.writeFile(join(dir, MINE, "subagents", "agent-a.jsonl"), "{}\n");
  await fs.writeFile(join(dir, `${THEIRS}.jsonl`), transcript(THEIRS, myUnderscoreApp, "theirs"));
  await fs.writeFile(join(dir, THEIRS, "subagents", "agent-b.jsonl"), "{}\n");
  await fs.writeFile(
    join(dir, `${ADOPTED}.jsonl`),
    transcript(ADOPTED, "/somewhere/else", "adopted") +
      JSON.stringify({ type: "relocated", sessionId: ADOPTED, relocatedCwd: myApp }) +
      "\n",
  );
  mkdirSync(join(dir, "assets", "ab"), { recursive: true });
  await fs.writeFile(join(dir, "assets", "ab", "mine.png"), "png-mine");
  await fs.writeFile(join(dir, "assets", "ab", "theirs.png"), "png-theirs");

  // Both roots open the same shared .claudius.db.
  const db = await openDb(myApp);
  const ins = db.prepare(
    "INSERT INTO sessions(id, cwd, title, model, created_at, updated_at, last_seen_at) VALUES (?, ?, ?, NULL, 1, 1, 1)",
  );
  ins.run(MINE, myApp, "My title");
  ins.run(MINE_DB_ONLY, myApp, "My DB-only");
  ins.run(THEIRS, myUnderscoreApp, "Their title");
  ins.run(THEIRS_DB_ONLY, myUnderscoreApp, "Their DB-only");
  const draft = db.prepare("INSERT INTO prompt_drafts(session_id, text, updated_at) VALUES (?, ?, 1)");
  draft.run(MINE, "my draft");
  draft.run(THEIRS, "their draft");
  const commit = db.prepare("INSERT INTO commit_drafts(cwd, message, updated_at) VALUES (?, ?, 1)");
  commit.run(myApp, "my commit");
  commit.run(myUnderscoreApp, "their commit");
  const asset = db.prepare(
    "INSERT INTO assets(hash, media_type, size_bytes, first_seen_ms, last_seen_ms) VALUES (?, 'image/png', 3, 1, 1)",
  );
  asset.run("mine-hash");
  asset.run("theirs-hash");
  const use = db.prepare(
    "INSERT INTO asset_uses(asset_hash, session_id, message_uuid, ordinal, occurred_ms) VALUES (?, ?, 'u', 0, 1)",
  );
  use.run("mine-hash", MINE);
  use.run("theirs-hash", THEIRS);
  db.prepare(
    "INSERT INTO loop_ticks(session_id, tool_use_id, prompt, fired_at, created_at) VALUES (?, 't', 'p', 1, 1)",
  ).run(THEIRS);
  db.prepare("INSERT INTO ui_state(key, value) VALUES ('open_tabs', ?)").run(JSON.stringify([THEIRS]));
  // Workspace-wide state with no session/cwd owner.
  db.prepare("INSERT INTO db_agents(name, definition_json, updated_at) VALUES ('reviewer', '{}', 1)").run();
  db.prepare("INSERT INTO mcp_needs_auth_notified(server_name, notified_at) VALUES ('linear', 1)").run();
  db.prepare(
    "INSERT INTO notifications(id, session_id, kind, title, created_at) VALUES ('n-global', NULL, 'info', 'hi', 1)",
  ).run();
});

afterEach(() => {
  __setRelocatePlatformForTest(null);
  closeAll();
  if (prevConfigDir === undefined) delete process.env.CLAUDE_CONFIG_DIR;
  else process.env.CLAUDE_CONFIG_DIR = prevConfigDir;
  tmp.restore();
});

describe("CC 2.1.352 parity: relocating sessions skips a similar-path project", () => {
  test("the move-sessions count only includes the workspace's own sessions", async () => {
    expect((await listWorkspaceSessionIds(myApp)).sort()).toEqual([MINE, ADOPTED, MINE_DB_ONLY].sort());
    expect((await listWorkspaceSessionIds(myUnderscoreApp)).sort()).toEqual([THEIRS, THEIRS_DB_ONLY].sort());
  });

  test("moves my-app's transcripts and leaves my_app's unmoved and unstamped", async () => {
    const theirsBefore = await fs.readFile(join(projectDir(myApp), `${THEIRS}.jsonl`), "utf8");

    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result).toEqual({ moved: 2, skipped: 1, failed: [] });

    const oldDir = projectDir(myApp);
    const newDir = projectDir(newRoot);

    // Sibling: byte-identical, still in place, sidecar too.
    expect(await fs.readFile(join(oldDir, `${THEIRS}.jsonl`), "utf8")).toBe(theirsBefore);
    expect(await fs.readFile(join(oldDir, THEIRS, "subagents", "agent-b.jsonl"), "utf8")).toBe("{}\n");
    await expect(fs.access(join(newDir, `${THEIRS}.jsonl`))).rejects.toThrow();

    // Ours (including the one adopted via an earlier relocated stamp) moved + stamped.
    for (const id of [MINE, ADOPTED]) {
      await expect(fs.access(join(oldDir, `${id}.jsonl`))).rejects.toThrow();
      const lines = (await fs.readFile(join(newDir, `${id}.jsonl`), "utf8")).trimEnd().split("\n");
      expect(JSON.parse(lines[lines.length - 1])).toEqual({
        type: "relocated",
        sessionId: id,
        relocatedCwd: newRoot,
      });
    }
    expect(await fs.readFile(join(newDir, MINE, "subagents", "agent-a.jsonl"), "utf8")).toBe("{}\n");

    // Assets are copied, not moved — the sibling may still reference them.
    expect(await fs.readFile(join(newDir, "assets", "ab", "mine.png"), "utf8")).toBe("png-mine");
    expect(await fs.readFile(join(oldDir, "assets", "ab", "theirs.png"), "utf8")).toBe("png-theirs");

    expect((await listWorkspaceSessionIds(myUnderscoreApp)).sort()).toEqual([THEIRS, THEIRS_DB_ONLY].sort());
    expect(await listWorkspaceSessionIds(myApp)).toEqual([]);
  });

  test("the shared DB survives with the sibling's rows; only my-app's rows move", async () => {
    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result.dataError).toBeUndefined();

    await fs.access(join(projectDir(myApp), ".claudius.db"));
    closeAll();

    const src = await openDb(myUnderscoreApp);
    expect(src.prepare("SELECT id, cwd, title FROM sessions ORDER BY id").all()).toEqual([
      { id: THEIRS, cwd: myUnderscoreApp, title: "Their title" },
      { id: THEIRS_DB_ONLY, cwd: myUnderscoreApp, title: "Their DB-only" },
    ]);
    expect(src.prepare("SELECT session_id, text FROM prompt_drafts").all()).toEqual([
      { session_id: THEIRS, text: "their draft" },
    ]);
    expect(src.prepare("SELECT cwd, message FROM commit_drafts").all()).toEqual([
      { cwd: myUnderscoreApp, message: "their commit" },
    ]);
    expect(src.prepare("SELECT asset_hash FROM asset_uses").all()).toEqual([{ asset_hash: "theirs-hash" }]);
    expect(src.prepare("SELECT hash FROM assets WHERE hash = 'theirs-hash'").get()).toEqual({
      hash: "theirs-hash",
    });
    expect(src.prepare("SELECT session_id FROM loop_ticks").all()).toEqual([{ session_id: THEIRS }]);
    expect(src.prepare("SELECT value FROM ui_state WHERE key = 'open_tabs'").get()).toEqual({
      value: JSON.stringify([THEIRS]),
    });

    const dst = await openDb(newRoot);
    expect(dst.prepare("SELECT id, cwd, title FROM sessions ORDER BY id").all()).toEqual([
      { id: MINE, cwd: newRoot, title: "My title" },
      { id: MINE_DB_ONLY, cwd: newRoot, title: "My DB-only" },
    ]);
    expect(dst.prepare("SELECT session_id, text FROM prompt_drafts").all()).toEqual([
      { session_id: MINE, text: "my draft" },
    ]);
    expect(dst.prepare("SELECT cwd, message FROM commit_drafts").all()).toEqual([
      { cwd: newRoot, message: "my commit" },
    ]);
    expect(dst.prepare("SELECT asset_hash, session_id FROM asset_uses").all()).toEqual([
      { asset_hash: "mine-hash", session_id: MINE },
    ]);
    expect(dst.prepare("SELECT hash FROM assets").all()).toEqual([{ hash: "mine-hash" }]);
    expect(dst.prepare("SELECT COUNT(*) AS n FROM loop_ticks").get()).toEqual({ n: 0 });
    // Workspace-wide state is copied to the moved workspace and kept for the sibling.
    for (const db of [src, dst]) {
      expect(db.prepare("SELECT value FROM ui_state WHERE key = 'open_tabs'").get()).toEqual({
        value: JSON.stringify([THEIRS]),
      });
      expect(db.prepare("SELECT name FROM db_agents").all()).toEqual([{ name: "reviewer" }]);
      expect(db.prepare("SELECT server_name FROM mcp_needs_auth_notified").all()).toEqual([
        { server_name: "linear" },
      ]);
      expect(db.prepare("SELECT id FROM notifications").all()).toEqual([{ id: "n-global" }]);
    }
  });

  test("a sibling with only DB state (no transcripts) keeps it", async () => {
    // Drop the sibling's transcript so only its DB rows remain.
    await fs.rm(join(projectDir(myApp), `${THEIRS}.jsonl`));
    await fs.rm(join(projectDir(myApp), THEIRS), { recursive: true });

    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result.dataError).toBeUndefined();
    await fs.access(join(projectDir(myApp), ".claudius.db"));
    closeAll();

    const src = await openDb(myUnderscoreApp);
    expect(src.prepare("SELECT id FROM sessions ORDER BY id").all()).toEqual([
      { id: THEIRS },
      { id: THEIRS_DB_ONLY },
    ]);
    expect(src.prepare("SELECT cwd, message FROM commit_drafts").all()).toEqual([
      { cwd: myUnderscoreApp, message: "their commit" },
    ]);
    const dst = await openDb(newRoot);
    expect(dst.prepare("SELECT id FROM sessions ORDER BY id").all()).toEqual([
      { id: MINE },
      { id: MINE_DB_ONLY },
    ]);
  });

  test("relocating the sibling instead leaves my-app's sessions alone", async () => {
    const result = await relocateWorkspaceSessions(myUnderscoreApp, newRoot);
    expect(result).toEqual({ moved: 1, skipped: 2, failed: [] });
    expect((await listWorkspaceSessionIds(myApp)).sort()).toEqual([MINE, ADOPTED, MINE_DB_ONLY].sort());
    expect((await listWorkspaceSessionIds(newRoot)).sort()).toEqual([THEIRS, THEIRS_DB_ONLY].sort());
  });

  test("a transcript that fails to move keeps its DB rows in the source", async () => {
    // Force "already exists in the new folder" for MINE.
    mkdirSync(projectDir(newRoot), { recursive: true });
    await fs.writeFile(join(projectDir(newRoot), `${MINE}.jsonl`), transcript(MINE, newRoot, "clash"));

    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result.moved).toBe(1);
    expect(result.skipped).toBe(1);
    expect(result.failed.map((f) => f.sessionId)).toEqual([MINE]);
    expect(result.dataError).toBeUndefined();
    await fs.access(join(projectDir(myApp), `${MINE}.jsonl`));
    closeAll();

    const src = await openDb(myApp);
    expect(src.prepare("SELECT id, cwd FROM sessions WHERE id = ?").get(MINE)).toEqual({ id: MINE, cwd: myApp });
    expect(src.prepare("SELECT text FROM prompt_drafts WHERE session_id = ?").get(MINE)).toEqual({
      text: "my draft",
    });
    expect(src.prepare("SELECT asset_hash FROM asset_uses WHERE session_id = ?").get(MINE)).toEqual({
      asset_hash: "mine-hash",
    });
    const dst = await openDb(newRoot);
    expect(dst.prepare("SELECT id FROM sessions WHERE id = ?").get(MINE)).toBeUndefined();
    expect(dst.prepare("SELECT 1 FROM prompt_drafts WHERE session_id = ?").get(MINE)).toBeUndefined();
    expect(dst.prepare("SELECT 1 FROM asset_uses WHERE session_id = ?").get(MINE)).toBeUndefined();
    // The DB-only session still moves.
    expect(dst.prepare("SELECT cwd FROM sessions WHERE id = ?").get(MINE_DB_ONLY)).toEqual({ cwd: newRoot });
  });

  test("large transcripts: cwd after a huge head line, stamp beyond the first 64KB", async () => {
    const dir = projectDir(myApp);
    const huge = JSON.stringify({ type: "file-history-snapshot", messageId: "big", blob: "x".repeat(200_000) });
    // Sibling's cwd only appears after a 200KB line.
    await fs.writeFile(join(dir, `${THEIRS}.jsonl`), huge + "\n" + transcript(THEIRS, myUnderscoreApp, "theirs"));
    // Adopted: original cwd elsewhere, >64KB of history, then the stamp.
    await fs.writeFile(
      join(dir, `${ADOPTED}.jsonl`),
      transcript(ADOPTED, "/somewhere/else", "adopted") +
        huge +
        "\n" +
        JSON.stringify({ type: "relocated", sessionId: ADOPTED, relocatedCwd: myApp }) +
        "\n",
    );
    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result).toEqual({ moved: 2, skipped: 1, failed: [] });
    await fs.access(join(dir, `${THEIRS}.jsonl`));
    await fs.access(join(projectDir(newRoot), `${ADOPTED}.jsonl`));
  });

  test("a transcript with no recorded cwd falls back to its sessions.cwd row", async () => {
    const dir = projectDir(myApp);
    const bare = JSON.stringify({ type: "file-history-snapshot", messageId: "m0", snapshot: {} }) + "\n";
    await fs.writeFile(join(dir, `${THEIRS}.jsonl`), bare);
    await fs.writeFile(join(dir, `${MINE}.jsonl`), bare);

    expect((await listWorkspaceSessionIds(myApp)).sort()).toEqual([MINE, ADOPTED, MINE_DB_ONLY].sort());
    const result = await relocateWorkspaceSessions(myApp, newRoot);
    expect(result).toEqual({ moved: 2, skipped: 1, failed: [] });
    await fs.access(join(dir, `${THEIRS}.jsonl`));
    await fs.access(join(projectDir(newRoot), `${MINE}.jsonl`));
  });
});

/**
 * Review fix — the workspace root is never canonicalized, so on a
 * case-insensitive volume a root typed `/x/code/myapp` shares its project dir
 * with transcripts recorded under `/x/Code/MyApp`. Those are the workspace's
 * own sessions, not a similar-path sibling's.
 */
describe("CC 2.1.352 parity: a case-only path difference is the same project", () => {
  const ID = "66666666-6666-4666-8666-666666666666";
  let lower: string;
  let upper: string;

  beforeEach(async () => {
    // Neither spelling exists on disk (the folder was moved away), so only
    // the platform's case rule can decide.
    lower = join(realpathSync(tmp.home), "gone", "code", "myapp");
    upper = join(realpathSync(tmp.home), "gone", "Code", "MyApp");
    const dir = projectDir(lower);
    mkdirSync(dir, { recursive: true });
    await fs.writeFile(join(dir, `${ID}.jsonl`), transcript(ID, upper, "case"));
  });

  test("macOS: the transcript is ours and moves", async () => {
    __setRelocatePlatformForTest("darwin");
    expect(await listWorkspaceSessionIds(lower)).toEqual([ID]);
    const result = await relocateWorkspaceSessions(lower, newRoot);
    expect(result).toEqual({ moved: 1, skipped: 0, failed: [] });
    await fs.access(join(projectDir(newRoot), `${ID}.jsonl`));
  });

  test("Windows: the transcript is ours and moves", async () => {
    __setRelocatePlatformForTest("win32");
    const result = await relocateWorkspaceSessions(lower, newRoot);
    expect(result).toEqual({ moved: 1, skipped: 0, failed: [] });
  });

  test("Linux (case-sensitive): a different-case path is a different project", async () => {
    __setRelocatePlatformForTest("linux");
    expect(await listWorkspaceSessionIds(lower)).toEqual([]);
    const result = await relocateWorkspaceSessions(lower, newRoot);
    expect(result).toEqual({ moved: 0, skipped: 1, failed: [] });
    await fs.access(join(projectDir(lower), `${ID}.jsonl`));
  });
});
