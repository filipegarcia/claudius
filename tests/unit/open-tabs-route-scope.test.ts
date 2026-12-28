import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { openDb } from "@/lib/server/db";
import {
  getActiveTab,
  getOpenTabs,
  setActiveTab,
  setOpenTabs,
  setPinnedTabs,
} from "@/lib/server/open-tabs-db";
import { setSessionTitle } from "@/lib/server/sessions-db";
import { createWorkspace, type Workspace } from "@/lib/server/workspaces-store";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * The saved tab strip has to belong to the workspace the chat is showing, not
 * to wherever the shared active-workspace cookie points.
 *
 * The bug: the open-tabs route picked its per-project DB from the cookie,
 * which every window of the browser / Electron session shares and which a
 * workspace switch, another window or a prefetched `<Link>` into another
 * workspace (the proxy syncs the cookie on prefetches) can move. A chat on
 * workspace A then loaded B's strip (B's sessions in A's tab bar; B's
 * last-active tab resumed in A) and saved A's strip over B's (B's tabs gone).
 * The chat now names its context in the query string.
 */

// The cookie the route would fall back to. Real `cookies()` only works inside
// a request scope.
const cookieJar = new Map<string, string>();
vi.mock("next/headers", () => ({
  cookies: async () => ({
    get: (name: string) => (cookieJar.has(name) ? { name, value: cookieJar.get(name)! } : undefined),
    set: () => {},
    delete: () => {},
  }),
}));

// customizations-store resolves its root from homedir() at import time, which
// runs before the per-test temp HOME exists. Stub it so nothing here can touch
// the real ~/.claude.
const CUST_ID = "cust_aaaaaaaaaaaa";
const CUST_SRC = "/tmp/fake-claudius-open-tabs-cust/src";
vi.mock("@/lib/server/customizations-store", () => ({
  getCustomization: async (id: string) =>
    id === CUST_ID ? { id, name: "Cust", createdAt: 0, updatedAt: 0 } : null,
  customizationSrcDir: (id: string) =>
    id === CUST_ID ? CUST_SRC : `/tmp/fake-claudius-open-tabs-cust-${id}/src`,
}));

const { GET, PUT } = await import("@/app/api/sessions/open-tabs/route");

const CWD_A = "/tmp/fake-claudius-open-tabs-A";
const CWD_B = "/tmp/fake-claudius-open-tabs-B";

let tmp: TmpHome;
let wsA: Workspace;
let wsB: Workspace;

function get(query: string): Promise<Response> {
  return GET(new Request(`http://localhost/api/sessions/open-tabs${query}`));
}

function put(query: string, body: unknown): Promise<Response> {
  return PUT(
    new Request(`http://localhost/api/sessions/open-tabs${query}`, {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    }),
  );
}

beforeEach(async () => {
  tmp = makeTempHome();
  cookieJar.clear();
  wsA = await createWorkspace({ name: "tabs-a", rootPath: CWD_A });
  wsB = await createWorkspace({ name: "tabs-b", rootPath: CWD_B });
  await openDb(CWD_A);
  await openDb(CWD_B);
  await setOpenTabs(CWD_A, ["a-1", "a-2"]);
  await setActiveTab(CWD_A, "a-2");
  await setOpenTabs(CWD_B, ["b-1", "b-2", "b-3"]);
  await setActiveTab(CWD_B, "b-3");
  // The drift: this chat is on A, but the shared cookie says B.
  cookieJar.set("claudius.workspace", wsB.id);
});

afterEach(() => {
  tmp.restore();
});

describe("open-tabs route scoped to the chat's own workspace", () => {
  test("GET ?workspaceId=A reads A's strip even when the cookie points at B", async () => {
    const res = await get(`?workspaceId=${wsA.id}`);
    expect(res.status).toBe(200);
    const data = (await res.json()) as { tabs: string[]; activeId: string | null };
    expect(data.tabs).toEqual(["a-1", "a-2"]);
    // The boot resumes this id. It must be A's, not B's last-active session.
    expect(data.activeId).toBe("a-2");
  });

  test("PUT ?workspaceId=A saves into A and leaves B's saved tabs alone", async () => {
    const res = await put(`?workspaceId=${wsA.id}`, {
      tabs: ["a-1", "a-2", "a-3"],
      activeId: "a-3",
      pinned: [],
    });
    expect(res.status).toBe(200);
    expect(await getOpenTabs(CWD_A)).toEqual(["a-1", "a-2", "a-3"]);
    expect(await getActiveTab(CWD_A)).toBe("a-3");
    expect(await getOpenTabs(CWD_B)).toEqual(["b-1", "b-2", "b-3"]);
    expect(await getActiveTab(CWD_B)).toBe("b-3");
  });

  test("label width saves are scoped too", async () => {
    await put(`?workspaceId=${wsA.id}`, { labelMaxWidth: 240 });
    const a = (await (await get(`?workspaceId=${wsA.id}`)).json()) as { labelMaxWidth: number };
    const b = (await (await get(`?workspaceId=${wsB.id}`)).json()) as { labelMaxWidth: number };
    expect(a.labelMaxWidth).toBe(240);
    expect(b.labelMaxWidth).not.toBe(240);
  });

  test("an unknown workspace id is a 404 and writes nothing", async () => {
    const missing = "wks_000000000000";
    expect((await get(`?workspaceId=${missing}`)).status).toBe(404);
    const res = await put(`?workspaceId=${missing}`, { tabs: ["x"], activeId: "x" });
    expect(res.status).toBe(404);
    expect(await getOpenTabs(CWD_A)).toEqual(["a-1", "a-2"]);
    expect(await getOpenTabs(CWD_B)).toEqual(["b-1", "b-2", "b-3"]);
  });

  test("without a scope the route still follows the cookie (older callers)", async () => {
    const data = (await (await get("")).json()) as { tabs: string[] };
    expect(data.tabs).toEqual(["b-1", "b-2", "b-3"]);
  });

  test("?customizationId= scopes to the customization's mirror, not the workspace cookie", async () => {
    const res = await put(`?customizationId=${CUST_ID}`, { tabs: ["c-1"], activeId: "c-1" });
    expect(res.status).toBe(200);
    expect(await getOpenTabs(CUST_SRC)).toEqual(["c-1"]);
    expect(await getOpenTabs(CWD_B)).toEqual(["b-1", "b-2", "b-3"]);
    const data = (await (await get(`?customizationId=${CUST_ID}`)).json()) as { tabs: string[] };
    expect(data.tabs).toEqual(["c-1"]);
    expect((await get("?customizationId=cust_bbbbbbbbbbbb")).status).toBe(404);
  });

  test("GET heals a strip that holds another workspace's sessions, keeping unknown ids", async () => {
    // What an older build left behind: B's sessions saved into A's strip, B's
    // session as A's last-active tab and pinned. "a-new" has no index row yet
    // (a brand-new session) and must survive.
    await setSessionTitle(CWD_A, "a-1", "Mine");
    await setSessionTitle(CWD_B, "b-1", "Theirs");
    await setSessionTitle(CWD_B, "b-2", "Theirs too");
    await setOpenTabs(CWD_A, ["a-1", "b-1", "a-new", "b-2"]);
    await setActiveTab(CWD_A, "b-1");
    await setPinnedTabs(CWD_A, ["b-1", "a-1"]);

    const data = (await (await get(`?workspaceId=${wsA.id}`)).json()) as {
      tabs: string[];
      activeId: string | null;
      pinned: string[];
    };
    expect(data.tabs).toEqual(["a-1", "a-new"]);
    // The boot must not resume B's session in A's chat.
    expect(data.activeId).toBeNull();
    expect(data.pinned).toEqual(["a-1"]);
    // B's own strip still lists its sessions.
    const b = (await (await get(`?workspaceId=${wsB.id}`)).json()) as { tabs: string[] };
    expect(b.tabs).toEqual(["b-1", "b-2", "b-3"]);
  });

  test("a tab with no stored title takes its transcript's AI title or rename, never prompt text", async () => {
    const id = (n: number) => `${String(n).repeat(8)}-0000-4000-8000-000000000000`;
    const dir = join(process.env.HOME!, ".claude", "projects", CWD_A.replace(/[^a-zA-Z0-9]/g, "-"));
    mkdirSync(dir, { recursive: true });
    const write = (sessionId: string, ...titles: object[]) =>
      writeFileSync(
        join(dir, `${sessionId}.jsonl`),
        [
          {
            type: "user",
            sessionId,
            cwd: CWD_A,
            timestamp: "2026-12-11T21:25:47.281Z",
            message: { role: "user", content: "the prompt" },
          },
          ...titles.map((t) => ({ ...t, sessionId })),
        ]
          .map((l) => JSON.stringify(l) + "\n")
          .join(""),
      );
    const ai = { type: "ai-title", aiTitle: "From the AI" };
    write(id(1), ai);
    write(id(2), ai, { type: "custom-title", customTitle: " Renamed " });
    write(id(3));
    write(id(4), ai);
    await setSessionTitle(CWD_A, id(4), "Stored");
    // id(5) has no transcript.
    await setOpenTabs(CWD_A, [id(1), id(2), id(3), id(4), id(5)]);

    const data = (await (await get(`?workspaceId=${wsA.id}`)).json()) as {
      titles: Record<string, string>;
    };
    expect(data.titles).toEqual({ [id(1)]: "From the AI", [id(2)]: "Renamed", [id(4)]: "Stored" });
  });
});
