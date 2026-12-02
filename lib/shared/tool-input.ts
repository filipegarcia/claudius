/**
 * CC 2.1.334 parity — "Fixed a session failing on every request after Claude
 * called a tool with an input that is not an object".
 *
 * The engine half (replaying such a call to the API) is the SDK's. Claudius's
 * half is the render model: a `tool_use` whose `input` is a string, number,
 * array or `null` reached `ToolCall` / `TaskBlock` / `WorkflowBlock` typed as
 * `Record<string, unknown>`, and the row renderers index into it. Coerce it
 * for display only — the value is kept (under `input`) so the raw JSON view
 * still shows what Claude sent. Never post the coerced shape back to the
 * engine; nothing in the client does.
 */
export function coerceToolInput(v: unknown): Record<string, unknown> {
  if (v === null || v === undefined) return {};
  if (typeof v === "object" && !Array.isArray(v)) return v as Record<string, unknown>;
  return { input: v };
}
