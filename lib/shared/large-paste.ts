/**
 * CC 2.1.280 [VSCode] — "Paste >800 chars or >2 line breaks marked so Claude
 * can tell it from typed text." A large paste is recorded and passed to the
 * SDK as `SDKUserMessage.inline_pastes` (the paste text stays inline in the
 * prompt where the user put it); the CLI wraps each entry in `<pasted_content>`
 * tags, and the system prompt treats that span as not user-authored — a
 * prompt-injection provenance signal. Pure threshold so it's unit-testable.
 */
export const LARGE_PASTE_MIN_CHARS = 800;

/**
 * The recorded large-paste segments that are still present in the outgoing
 * text, as `inline_pastes` entries. The composer trims the text before send
 * (and converts bullets), so a paste that ended in a trailing newline would
 * fail a raw `text.includes(segment)` check — match the trimmed segment and
 * emit the trimmed form, which is what actually remains in `text`.
 */
export function inlinePastesInText(segments: string[], text: string): string[] {
  const out: string[] = [];
  for (const seg of segments) {
    const trimmed = seg.trim();
    if (trimmed && text.includes(trimmed)) out.push(trimmed);
  }
  return out;
}

/**
 * CC 2.1.334 parity — "[VSCode] Fixed raw <pasted_content> tags showing in
 * prompts after forking or rewinding a session." The CLI stores each marked
 * paste in the JSONL wrapped as
 *
 *   <pasted_content id="1a2b">\n…paste…\n</pasted_content id="1a2b">
 *
 * (a 4-char lowercase-hex id that the closing tag repeats, plus up to two
 * newlines either side). The live echo is clean, but every path that reads
 * the record back from disk (resume, fork, rewind, the history transcript)
 * got the wrapped text. The CLI only unwrapped blocks carrying the current
 * session's id, so a forked/rewound session (new id) showed them raw; Claudius
 * doesn't know the id at all, so every well-formed block is unwrapped.
 *
 * Both halves are ports of the CLI's own code: `parsePastedContent` is its
 * block scanner (indexOf only), `stripPastedContentTags` its user-message
 * display join.
 */
const PASTE_OPEN_PREFIX = '<pasted_content id="';

type PasteSegment =
  | { kind: "text"; text: string }
  | { kind: "block"; body: string; raw: string };

function isPasteId(id: string): boolean {
  if (id.length !== 4) return false;
  for (let i = 0; i < id.length; i++) {
    const c = id.charCodeAt(i);
    if (!((c >= 48 && c <= 57) || (c >= 97 && c <= 102))) return false;
  }
  return true;
}

/**
 * Split `text` into typed text and well-formed paste blocks. A block takes up
 * to two newlines on each side with it (never eating into the text kept
 * before it). A malformed open tag is skipped; an open tag with no matching
 * close stops the scan and the rest stays text.
 */
function parsePastedContent(text: string): PasteSegment[] {
  const out: PasteSegment[] = [];
  let kept = 0; // end of the text already emitted (or consumed by a block)
  let from = 0; // where the next open-tag search starts
  for (;;) {
    const open = text.indexOf(PASTE_OPEN_PREFIX, from);
    if (open === -1) break;
    const idStart = open + PASTE_OPEN_PREFIX.length;
    const id = text.slice(idStart, idStart + 4);
    if (!isPasteId(id) || !text.startsWith('">\n', idStart + 4)) {
      from = idStart;
      continue;
    }
    const bodyStart = idStart + 4 + 3;
    const close = `</pasted_content id="${id}">`;
    // Search from the open tag's own newline so an empty body still matches.
    const closeAt = text.indexOf(`\n${close}`, bodyStart - 1) + 1;
    if (closeAt === 0) break;
    let before = open;
    for (let n = 0; n < 2 && before > kept && text[before - 1] === "\n"; n++) before--;
    if (before > kept) out.push({ kind: "text", text: text.slice(kept, before) });
    kept = closeAt + close.length;
    for (let n = 0; n < 2 && text[kept] === "\n"; n++) kept++;
    out.push({ kind: "block", body: text.slice(bodyStart, closeAt - 1), raw: text.slice(before, kept) });
    from = kept;
  }
  if (kept < text.length) out.push({ kind: "text", text: text.slice(kept) });
  return out;
}

const OPENING_PUNCT = /[([{"'`]/;
const CLOSING_PUNCT = /[)\]}"'`.,;:!?]/;

/** Does `s` start at a word boundary — whitespace, the end, or closing punctuation then one of those? */
function startsAtBoundary(s: string): boolean {
  let i = 0;
  while (i < s.length && CLOSING_PUNCT.test(s[i])) i++;
  return i >= s.length || /\s/.test(s[i]);
}

/**
 * `text` with every well-formed `<pasted_content>` block replaced by its body,
 * joined back the way the CLI shows a user message: a multi-line paste (or one
 * glued to a word) goes on its own line, a short paste mid-sentence stays
 * inline. Text with no well-formed block comes back unchanged.
 */
export function stripPastedContentTags(text: string): string {
  const segs = parsePastedContent(text);
  if (!segs.some((s) => s.kind === "block")) return text;
  let out = "";
  let breakBefore = false; // the next text starts on a new line
  for (let i = 0; i < segs.length; i++) {
    const seg = segs[i];
    const next = segs[i + 1];
    const nextIsBlock = next?.kind === "block";
    if (seg.kind === "text") {
      let t = seg.text;
      if (breakBefore) t = t.trimStart();
      if (nextIsBlock && next.body.includes("\n")) t = t.trimEnd();
      // An all-whitespace gap keeps `breakBefore` for whatever follows.
      if (t === "") continue;
      if (breakBefore && out !== "") out += "\n";
      out += t;
      breakBefore = false;
      continue;
    }
    const multiline = seg.body.includes("\n");
    let d = out.length;
    while (d > 0 && OPENING_PUNCT.test(out[d - 1])) d--;
    const afterSpace = d === 0 || /\s/.test(out[d - 1]);
    if ((multiline || breakBefore || !afterSpace) && out !== "") out += "\n";
    out += seg.body;
    const following = next === undefined ? "" : next.kind === "text" ? next.text : next.raw;
    breakBefore = multiline || nextIsBlock || /^\s\s/.test(following) || !startsAtBoundary(following);
  }
  return out;
}

/** ">2 line breaks" — i.e. 3 or more newline characters. */
export function isLargePaste(text: string): boolean {
  if (text.length > LARGE_PASTE_MIN_CHARS) return true;
  let newlines = 0;
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 10 /* \n */) {
      newlines += 1;
      if (newlines > 2) return true;
    }
  }
  return false;
}

/**
 * CC 2.1.292 — "Fixed some pasted text reaching Claude as typed text when
 * several pastes overlapped in one prompt". Matching each recorded paste as
 * a contiguous string fails as soon as a second paste lands inside the first
 * (`A1 + B + A2`): A is no longer a substring, so A1 and A2 went out as
 * typed text. Instead the composer tracks where each paste sits and keeps
 * the ranges current through every edit.
 */
export type PasteRange = { start: number; end: number };

/** One edit: `removed` chars at `at` replaced by `inserted` chars. */
export type TextEdit = { at: number; removed: number; inserted: number };

/**
 * The single edit that turns `prev` into `next` (common prefix/suffix).
 * A pure insert or delete inside a run of repeated text is ambiguous —
 * prefix-first matching puts it at the run's end — so `caret` (the caret
 * after the change) slides it to where it actually happened.
 */
export function diffEdit(prev: string, next: string, caret?: number): TextEdit {
  const max = Math.min(prev.length, next.length);
  let at = 0;
  while (at < max && prev.charCodeAt(at) === next.charCodeAt(at)) at++;
  let tail = 0;
  while (
    tail < max - at &&
    prev.charCodeAt(prev.length - 1 - tail) === next.charCodeAt(next.length - 1 - tail)
  ) {
    tail++;
  }
  const edit = { at, removed: prev.length - at - tail, inserted: next.length - at - tail };
  if (caret != null && (edit.removed === 0 || edit.inserted === 0)) {
    let suffix = tail;
    while (
      suffix < max &&
      prev.charCodeAt(prev.length - 1 - suffix) === next.charCodeAt(next.length - 1 - suffix)
    ) {
      suffix++;
    }
    // Any start in [lo, at] yields the same strings: the prefix before it
    // and the suffix after it are shared.
    const lo = Math.max(0, prev.length - edit.removed - suffix);
    const want = caret - edit.inserted;
    if (want >= lo && want < edit.at) edit.at = want;
  }
  return edit;
}

/**
 * Carry paste ranges across one edit. A range before or after the edit
 * shifts; text an edit inserts inside a paste is not part of that paste (a
 * nested paste records its own range), so an overlapped range keeps only its
 * surviving pieces on either side.
 */
export function applyEditToRanges(ranges: PasteRange[], edit: TextEdit): PasteRange[] {
  const { at, removed, inserted } = edit;
  const editEnd = at + removed;
  const delta = inserted - removed;
  const out: PasteRange[] = [];
  for (const r of ranges) {
    if (editEnd <= r.start) {
      // Entirely before (an insertion right at the start lands before it).
      out.push({ start: r.start + delta, end: r.end + delta });
    } else if (at >= r.end) {
      // Entirely after (an insertion right at the end lands after it).
      out.push(r);
    } else {
      if (r.start < at) out.push({ start: r.start, end: at });
      if (r.end > editEnd) out.push({ start: at + inserted, end: r.end + delta });
    }
  }
  return out;
}

/**
 * The pasted spans of `text`: ranges merged where they overlap or touch, so
 * a paste dropped inside another (or right against it) reads as one block.
 */
export function pastedSpans(ranges: PasteRange[], text: string): string[] {
  const sorted = ranges
    .map((r) => ({ start: Math.max(0, r.start), end: Math.min(text.length, r.end) }))
    .filter((r) => r.end > r.start)
    .sort((a, b) => a.start - b.start);
  const merged: PasteRange[] = [];
  for (const r of sorted) {
    const last = merged[merged.length - 1];
    if (last && r.start <= last.end) last.end = Math.max(last.end, r.end);
    else merged.push({ ...r });
  }
  return merged.map((r) => text.slice(r.start, r.end));
}
