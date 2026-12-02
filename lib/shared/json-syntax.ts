/**
 * Minimal JSON syntax-highlighting tokenizer — CC 2.1.259/2.1.260 parity for
 * `/workflows`' "JSON outcomes are pretty-printed with syntax colors and
 * real line breaks." Claudius's `WorkflowBlock.tsx` already gets real line
 * breaks for free from `JSON.stringify(value, null, 2)`; this fills the
 * "syntax colors" gap.
 *
 * Deliberately hand-rolled rather than pulling in a dependency
 * (`react-json-view`, `shiki`, etc.) — see the rejected-alternative note in
 * `.claudius/cc-parity/run-notes/2.1.260.md`. The values passing through
 * here are small, already-parsed JSON blobs (tool args, a Workflow run's
 * result payload), not arbitrary source code that would need a real
 * grammar.
 */

export type JsonTokenType = "key" | "string" | "number" | "boolean" | "null" | "punct";

export type JsonToken = { text: string; type: JsonTokenType };

/**
 * Tokenizes a `JSON.stringify(value, null, 2)`-style pretty-printed string
 * into typed runs for syntax-highlighted rendering. Everything that isn't a
 * string/number/boolean/null literal (braces, brackets, commas, colons,
 * indentation, newlines) is grouped into `"punct"` runs and rendered
 * verbatim, so whitespace and line breaks are preserved exactly.
 *
 * The regex is a fixed literal (not built from external input — this isn't
 * a `js/regex-injection` sink) and matches the standard "JSON string /
 * number / literal" grammar; each alternative consumes at least one
 * character per step, so it stays linear-time even on adversarial input
 * (no nested quantifiers over the same class).
 */
const TOKEN_RE =
  /("(?:\\u[0-9a-fA-F]{4}|\\.|[^\\"])*"(\s*:)?)|\btrue\b|\bfalse\b|\bnull\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;

export function tokenizeJsonPretty(pretty: string): JsonToken[] {
  const tokens: JsonToken[] = [];
  let lastIndex = 0;
  let m: RegExpExecArray | null;
  TOKEN_RE.lastIndex = 0;
  while ((m = TOKEN_RE.exec(pretty)) !== null) {
    if (m.index > lastIndex) {
      tokens.push({ text: pretty.slice(lastIndex, m.index), type: "punct" });
    }
    const text = m[0];
    let type: JsonTokenType;
    if (text.startsWith('"')) {
      type = /:\s*$/.test(text) ? "key" : "string";
    } else if (text === "true" || text === "false") {
      type = "boolean";
    } else if (text === "null") {
      type = "null";
    } else {
      type = "number";
    }
    tokens.push({ text, type });
    lastIndex = TOKEN_RE.lastIndex;
  }
  if (lastIndex < pretty.length) {
    tokens.push({ text: pretty.slice(lastIndex), type: "punct" });
  }
  return tokens;
}

/**
 * Past this nesting depth or compact size, pretty-printing is skipped.
 *
 * CC 2.1.334 parity — "Fixed a freeze when opening the transcript after tool
 * output with very deeply nested JSON". `JSON.stringify(v, null, 2)` indents
 * every level, so output grows with depth²: 6 KB of `[[[…]]]` 3,000 deep
 * pretty-prints to megabytes, which the tokenizer and React then walk on the
 * main thread. Deep or huge values render compact (one line, still valid
 * JSON) instead.
 */
export const PRETTY_JSON_MAX_DEPTH = 64;
export const PRETTY_JSON_MAX_CHARS = 200_000;

/** Max `{`/`[` nesting of a compact JSON string, skipping string contents. Linear. */
function jsonDepth(compact: string): number {
  let depth = 0;
  let max = 0;
  let inString = false;
  for (let i = 0; i < compact.length; i++) {
    const c = compact.charCodeAt(i);
    if (inString) {
      if (c === 92 /* backslash */) i++;
      else if (c === 34 /* " */) inString = false;
    } else if (c === 34) inString = true;
    else if (c === 123 /* { */ || c === 91 /* [ */) {
      if (++depth > max) max = depth;
    } else if (c === 125 /* } */ || c === 93 /* ] */) depth--;
  }
  return max;
}

/**
 * `JSON.stringify(value, null, 2)`, except deep (> 64 levels) or huge values
 * come back compact. Falls back to `String(value)` if it isn't serializable
 * (including a nesting deep enough to overflow `JSON.stringify` itself).
 */
export function safePrettyJson(value: unknown): string {
  let compact: string | undefined;
  try {
    compact = JSON.stringify(value);
  } catch {
    return String(value);
  }
  if (compact === undefined) return String(value);
  if (compact.length > PRETTY_JSON_MAX_CHARS || jsonDepth(compact) > PRETTY_JSON_MAX_DEPTH) return compact;
  return JSON.stringify(value, null, 2);
}

/** Pretty-print + tokenize a value in one step (see `safePrettyJson`). */
export function tokenizeJsonValue(value: unknown): JsonToken[] {
  return tokenizeJsonPretty(safePrettyJson(value));
}
