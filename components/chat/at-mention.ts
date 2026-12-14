/**
 * Pure (React-free) logic behind the `@`-mention picker. Kept in a plain `.ts`
 * so the node-only vitest suite can import the real symbols without dragging in
 * React / lucide-react. The `.tsx` shell owns fetching + rendering; the
 * token/parse/filter contracts that the SDK `@agent-name` syntax depends on
 * live here and are unit-tested.
 */

/** SDK-loaded agent, as returned by `/api/sessions/[id]/agents` (`d.agents`). */
export type Agent = { name: string; description?: string; model?: string };

/**
 * Unified picker row. Files keep their relative path; agents carry the bare
 * name (the `@agent-` prefix lives in the inserted token, not the model).
 */
export type PickerItem =
  | { kind: "file"; relPath: string; type: "file" | "dir" }
  | { kind: "agent"; name: string; description?: string; model?: string };

export const AGENT_PREFIX = "agent-";

/** Max rows the picker ever shows for either source. */
export const PICKER_LIMIT = 30;

/**
 * Split the active `@`-token (the `@` is already stripped upstream by
 * PromptInput's `refreshPickerState`) into a file-vs-agent decision plus the
 * substring filter. A bare `agent-` is still agent mode with an empty filter;
 * `agent` (no hyphen) and any other text stay in file mode.
 */
export function parseAtMentionQuery(query: string): { agentMode: boolean; filter: string } {
  const agentMode = query.startsWith(AGENT_PREFIX);
  return { agentMode, filter: agentMode ? query.slice(AGENT_PREFIX.length) : "" };
}

/**
 * CC 2.1.275/2.1.278 — normalise a file-mention query's leading `./` before it
 * reaches `/api/fs/list`. `@./src` carried the `./` into the query, and the fs
 * scorer ranks against relPaths with no leading `./` (so it substring-missed /
 * needed a `.`-before-`/` subsequence → near-empty results). Strip a single
 * leading `./`; a bare `@.` (no slash) is left alone.
 */
export function normalizeFileMentionQuery(query: string): string {
  // CC 2.1.346 — a picked name that needed quoting is inserted as
  // `@"café.md" `. If the user deletes the trailing space the menu reopens on
  // that token; drop the quotes so it still searches for the name.
  return query.replace(/^"/, "").replace(/"$/, "").replace(/^\.\//, "");
}

/** Paths that read back as one `@path` token as-is: plain ASCII path characters. */
const AT_MENTION_SAFE_RE = /^[A-Za-z0-9_./-]+$/;

/**
 * CC 2.1.346 — "Fixed the @ list attaching the wrong file, or none, for some
 * names with non-English letters, symbols or spaces". Picking `my file.ts`
 * inserted `@my file.ts`, which the engine reads as `@my`. The engine also
 * accepts `@"path"`, so any path outside a conservative ASCII set is quoted.
 *
 * A path containing `"` can't go inside the quotes (the engine reads
 * `@"([^"]+)"`), so it stays unquoted with its spaces backslash-escaped
 * (`@a\ "b".ts`), the other form the engine reads; literal backslashes are
 * doubled so they can't be mistaken for that escape.
 *
 * Returns the token body (no leading `@`); see {@link atMentionToken}.
 */
export function atMentionBody(path: string): string {
  if (AT_MENTION_SAFE_RE.test(path)) return path;
  if (path.includes('"')) return path.replace(/\\/g, "\\\\").replace(/ /g, "\\ ");
  return `"${path}"`;
}

/** CC 2.1.346 — the `@` mention for a file path, quoted when it needs to be. */
export function atMentionToken(path: string): string {
  return `@${atMentionBody(path)}`;
}

/**
 * The token body passed to `onSelect` (no leading `@`): files keep their
 * relative path, quoted when needed (CC 2.1.346, {@link atMentionBody});
 * agents become `agent-<name>` so the parent's `insertAtMention` wraps them to
 * `@agent-<name> ` unchanged — matching the SDK `@agent-name`
 * directed-delegation syntax (never quoted: a plugin agent's `:` would
 * otherwise turn it into a quoted file mention).
 */
export function itemToken(item: PickerItem): string {
  return item.kind === "agent" ? `${AGENT_PREFIX}${item.name}` : atMentionBody(item.relPath);
}

/**
 * Case-insensitive substring match over name OR description, sorted by name,
 * capped at {@link PICKER_LIMIT}. Client-side filtering (the agents list is
 * fetched once per session) so this runs per keystroke.
 */
export function filterAgents(agents: Agent[], filter: string): PickerItem[] {
  const needle = filter.toLowerCase();
  return agents
    .filter(
      (a) =>
        a.name.toLowerCase().includes(needle) ||
        (a.description?.toLowerCase().includes(needle) ?? false),
    )
    .sort((a, b) => a.name.localeCompare(b.name))
    .map<PickerItem>((a) => ({
      kind: "agent",
      name: a.name,
      description: a.description,
      model: a.model,
    }))
    .slice(0, PICKER_LIMIT);
}

/**
 * CC 2.1.331 parity — "[VSCode] Fixed the @ menu inserting the wrong file on a
 * quick Tab or Enter, and Enter not sending a prompt that ends in an @word
 * with no matching file".
 *
 * What Tab or Enter does while the @ menu is open:
 * - `"hold"`: the search for the token as typed now hasn't answered yet. The
 *   rows on screen belong to the previous query, so picking one inserted the
 *   wrong file. The key is swallowed.
 * - `"pass"`: there's nothing to pick. The key goes to the composer, where
 *   Enter sends (see {@link atTokenBlocksEnter}).
 * - `"pick"`: insert the highlighted row.
 */
export function atMenuKeyAction(state: { loading: boolean; rows: number }): "hold" | "pass" | "pick" {
  if (state.loading) return "hold";
  return state.rows === 0 ? "pass" : "pick";
}

/**
 * CC 2.1.331 — whether the `@token` before the caret stops Enter from sending.
 * It used to whenever a token was open, so `thanks @claude` or `@Override`
 * with no matching file turned Enter into a newline. Now only while the menu
 * for that token still has rows to pick, or is still searching.
 * `noRowsFor` is the token the menu last reported as empty (null: none).
 */
export function atTokenBlocksEnter(atQuery: string | null, noRowsFor: string | null): boolean {
  return atQuery != null && noRowsFor !== atQuery;
}

/**
 * CC 2.1.331 — what becomes of a plain Enter the @ menu held while the search
 * for its token was still running. Swallowing it outright lost the keypress: a
 * prompt ending in an `@word` that matched nothing didn't send until Enter was
 * pressed again.
 * - `"wait"`: that search hasn't answered yet.
 * - `"drop"`: the token changed (typed on, or the menu closed), or the search
 *   found files. The fresh rows show; nothing is inserted or sent.
 * - `"send"`: the search answered with nothing to pick. The Enter goes to the
 *   composer as if pressed now.
 */
export function heldEnterOutcome(state: {
  heldFor: string;
  query: string;
  loading: boolean;
  rows: number;
}): "wait" | "drop" | "send" {
  if (state.query !== state.heldFor) return "drop";
  if (state.loading) return "wait";
  return state.rows === 0 ? "send" : "drop";
}

/**
 * The `@` token ending at the caret: start-or-whitespace, `@`, then a body
 * that stops at whitespace or another `@`. The one definition the menu
 * (`refreshPickerState`), the caret-follow and the guarded splice all read,
 * so they can't drift apart (CC 2.1.347). No `g` flag, so sharing is safe.
 */
const AT_TOKEN_BEFORE_RE = /(^|\s)@([^\s@]*)$/;

/** The `@` token body right before the caret (no `@`), or null when there is none. */
export function atTokenBeforeCaret(before: string): string | null {
  const m = AT_TOKEN_BEFORE_RE.exec(before);
  return m ? m[2] : null;
}

/**
 * Token shapes for {@link spliceCaretToken}: `@` mentions stop at whitespace
 * or another `@` (as `refreshPickerState` reads them); `/` commands stop at
 * whitespace (as `slashTokenBeforeCaret` reads them).
 */
const TOKEN_SHAPES = {
  "@": { before: AT_TOKEN_BEFORE_RE, tail: /^[^\s@]*/ },
  "/": { before: /(^|\s)\/(\S*)$/, tail: /^\S*/ },
} as const;

/**
 * The `@` / `/` token ending at the caret: its body (no sigil) and the index
 * of its sigil in `value`. Null when the caret isn't at the end of (or inside)
 * such a token.
 */
export function caretToken(
  value: string,
  caret: number,
  sigil: "@" | "/",
): { query: string; start: number } | null {
  const m = TOKEN_SHAPES[sigil].before.exec(value.slice(0, caret));
  return m ? { query: m[2], start: m.index + m[1].length } : null;
}

/**
 * CC 2.1.347 — what an open @ or / menu does when the caret moves (click,
 * arrow keys). It follows the caret only within the token the user is still
 * typing, the one whose sigil sits at `openStart`, re-querying with the part
 * before the caret (`@foo|bar` → `foo`). Landing on any other token, such as
 * the end of a mention already completed earlier in the prompt, closes the
 * menu instead (null) rather than reopening it there, so a following Enter
 * can't swap that mention for the top row. Moving off every token closes it
 * too.
 */
export function followCaretToken(
  value: string,
  caret: number,
  sigil: "@" | "/",
  openStart: number | null,
): string | null {
  if (openStart == null) return null;
  const tok = caretToken(value, caret, sigil);
  return tok && tok.start === openStart ? tok.query : null;
}

/**
 * CC 2.1.347 parity — "Fixed path lists such as @./ … Enter or Tab could
 * overwrite another word or pick a file with a similar name".
 *
 * Accepting a menu row used to rewrite whatever `@token` sat before the caret,
 * whichever token that was. If the caret had moved onto another mention after
 * the menu opened (`see @a.ts and @sr`, caret back after `@a.ts`), the pick
 * for `sr` replaced `@a.ts`. It also kept the part of the token after the
 * caret, so a pick with the caret mid-token (`@foo|bar`) left `bar` behind as
 * a stray word.
 *
 * Now the token before the caret must still be the one the menu is showing
 * (`query`, the token body without its sigil). If it isn't, or there is no
 * token, this returns null and the caller closes the menu without editing.
 * Otherwise the whole token, including any part after the caret, becomes
 * `<sigil><insert> `. When the text after the token already starts with a
 * space, that space is reused rather than doubled. `caret` in the result sits
 * just after the inserted space.
 */
export function spliceCaretToken(
  value: string,
  caret: number,
  sigil: "@" | "/",
  query: string,
  insert: string,
): { next: string; caret: number } | null {
  const shape = TOKEN_SHAPES[sigil];
  const tok = caretToken(value, caret, sigil);
  if (!tok || tok.query !== query) return null;
  const { start } = tok;
  const after = value.slice(caret);
  const rest = after.slice((shape.tail.exec(after)?.[0] ?? "").length);
  const head = `${value.slice(0, start)}${sigil}${insert} `;
  return { next: head + rest.replace(/^ /, ""), caret: head.length };
}
