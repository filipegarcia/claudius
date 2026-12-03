/**
 * CC 2.1.336 — "[VSCode] Fixed the panel crashing when reopening a session
 * that … Claude sends a malformed to-do list".
 *
 * The engine writes a TodoWrite tool_use to the transcript even when its
 * schema rejects the input, so a resumed session can replay `todos: [null, …]`
 * or a list of strings. The server's todo snapshot is read by predicates such
 * as `.every((t) => t.status === "completed")` and by the manual-override
 * code that reads `.id` on every item. One `null` there made `Session.start()`
 * throw, and the session could not be reopened.
 *
 * Only plain-object items are kept, which is also what the client's
 * `coerceTodos` can render as a to-do row.
 */
export function objectTodoItems(raw: readonly unknown[]): Record<string, unknown>[] {
  return raw.filter(
    (t): t is Record<string, unknown> => t !== null && typeof t === "object" && !Array.isArray(t),
  );
}
