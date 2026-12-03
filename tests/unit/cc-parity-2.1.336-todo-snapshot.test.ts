import { describe, expect, test } from "vitest";
import { objectTodoItems } from "@/lib/shared/todo-snapshot";

/**
 * CC 2.1.336 — "[VSCode] Fixed the panel crashing when reopening a session
 * that … Claude sends a malformed to-do list". The server's todo snapshot is
 * read by `.every((t) => t.status …)` in `Session.start()`; one `null` item
 * made the resume throw.
 */
describe("objectTodoItems", () => {
  test("drops null, primitives and arrays, keeps objects in order", () => {
    const a = { content: "a", status: "pending" };
    const b = { content: "b", status: "completed", id: "2" };
    expect(objectTodoItems([null, a, "x", 3, [b], undefined, b])).toEqual([a, b]);
  });

  test("the predicate that crashed resume runs on the filtered list", () => {
    const raw: unknown[] = [null, { status: "completed" }];
    expect(() => raw.every((t) => (t as { status?: string }).status === "completed")).toThrow();
    const kept = objectTodoItems(raw);
    expect(kept.every((t) => t.status === "completed")).toBe(true);
  });

  test("an all-malformed list becomes empty", () => {
    expect(objectTodoItems([null, null])).toEqual([]);
  });
});
