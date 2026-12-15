/**
 * CC 2.1.347 parity — "[VSCode] Fixed code pasted at the start of a line
 * losing its first line's indentation when you send it".
 *
 * The composer used to send `text.trim()`, so `    const x = 1;\n    y()`
 * left as `const x = 1;\n    y()`: the first line lost its indent while the
 * rest kept theirs. Now only the blank lines before the first non-blank line
 * and the whitespace after the last one are dropped, so the first line keeps
 * its indentation.
 *
 * A prompt whose trimmed text starts with a command head (`/` followed by a
 * name character) or `!` is still fully trimmed: slash commands (`  /compact`)
 * are parsed from the start of the text, and a ` !ls` that didn't route to
 * bash mode goes out as it always did. Code that opens with a comment
 * (`  // note`, or a `/*` block comment) isn't a command, so it keeps its
 * indent too (CC 2.1.347).
 *
 * Idempotent, so the queue path (`enqueue`) can apply it again to text the
 * composer already shaped.
 */
const COMMAND_HEAD_RE = /^\/[^\s/*]/;

export function outgoingPromptText(text: string): string {
  const trimmed = text.trim();
  if (COMMAND_HEAD_RE.test(trimmed) || trimmed.startsWith("!")) return trimmed;
  return text.replace(/^(?:[ \t]*\r?\n)+/, "").trimEnd();
}
