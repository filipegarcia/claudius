/**
 * I46: a streamed chunk replaces one message, and only its turn may re-render.
 * `memo()` can skip the others only while they are the same objects, so these
 * pin the identities the transcript hands to its rows.
 */
import { expect, test } from "vitest";

import { createStableMap, createTurnGrouper, groupTurns } from "@/lib/client/transcript-turns";
import type { DisplayMessage } from "@/lib/client/types";
import { filterMessagesByVerbose } from "@/lib/shared/verbose";

const user = (uuid: string): DisplayMessage =>
  ({ uuid, role: "user", blocks: [{ kind: "text", text: uuid }] }) as DisplayMessage;
const assistant = (uuid: string, text = uuid): DisplayMessage =>
  ({
    uuid,
    role: "assistant",
    blocks: [
      { kind: "thinking", text: "hm" },
      { kind: "text", text },
    ],
  }) as DisplayMessage;

test("only the turn whose message was replaced is a new object", () => {
  const group = createTurnGrouper();
  const messages = [user("u1"), assistant("a1"), user("u2"), assistant("a2")];
  const first = group(messages);
  expect(first).toEqual(groupTurns(messages));

  const streamed = [...messages.slice(0, 3), assistant("a2", "a2 and more")];
  const second = group(streamed);
  expect(second[0]).toBe(first[0]);
  expect(second[1]).not.toBe(first[1]);
  expect(second[1]!.items[1]).toBe(streamed[3]);

  const older = group([user("u0"), ...streamed]);
  expect(older.slice(1)).toEqual(second);
  expect(older[1]).toBe(second[0]);
  expect(older[2]).toBe(second[1]);
});

test("a message filtered by verbosity is the same object every time", () => {
  const messages = [user("u1"), assistant("a1")];
  const normal = filterMessagesByVerbose(messages, "normal");
  expect(normal[1]!.blocks).toHaveLength(1);
  expect(filterMessagesByVerbose([...messages], "normal")[1]).toBe(normal[1]);
  expect(filterMessagesByVerbose(messages, "compact")[1]).not.toBe(normal[1]);
  expect(filterMessagesByVerbose([user("u1"), assistant("a1")], "normal")[1]).not.toBe(normal[1]);
});

test("createStableMap keeps the old map until an entry changes", () => {
  const stable = createStableMap<string, string | null>();
  const a = stable(new Map([["x", null]]));
  expect(stable(new Map([["x", null]]))).toBe(a);
  const b = stable(new Map([["x", "/tmp"]]));
  expect(b).not.toBe(a);
  expect(stable(new Map([["y", "/tmp"]]))).not.toBe(b);
});
