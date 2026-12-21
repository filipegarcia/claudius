#!/usr/bin/env node
// Golden fixture for the native composer's attachment rules (U07c):
// lib/shared/large-paste.ts (isLargePaste, diffEdit, applyEditToRanges,
// pastedSpans, inlinePastesInText), lib/shared/invisible-unicode.ts's
// rebaseRangesThroughStrip, lib/client/image-intake.ts's
// describeOversizedImages, lib/client/file-paths.ts's resolveDroppedPath, and
// the PromptInput.tsx pieces cut out of the component's source and run as
// written: `MAX_IMAGE_BYTES`, `stripImageToken`, the paste ranges' layout
// effect (`track`), submit()'s wire text and `inline_pastes` (`send`, with
// lib/shared/outgoing-prompt-text.ts), onPaste's text half (`pastePlan`),
// ingestFiles' `[Image #N] ` tokens (`imageTokens`) and its `@path` append
// (`pathMentions`, with components/chat/at-mention.ts's `atMentionToken`).
//
//   node rust/scripts/composer-intake-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir and a resolve hook for the `@/` and extensionless imports, twice; both
// recordings must agree byte for byte.
//
// Every case is `{ args, out }` under its section's name. `args` and `out`
// are JSON; `{"$repeat": [s, n]}` in `args` is `s.repeat(n)`; an `undefined`
// argument is `null`. The file is ASCII: every other character is a \u
// escape.
//
// Written to rust/app/crates/claudius-composer/tests/fixtures/composer_intake_golden.json
// and replayed by app/crates/claudius-composer/tests/composer_intake_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-composer/tests/fixtures/composer_intake_golden.json");

if (!process.env.COMPOSER_INTAKE_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "composer-intake-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", COMPOSER_INTAKE_GOLDEN_CHILD: root },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  const counts = Object.entries(fixture).map(([k, v]) => `${k} ${Array.isArray(v) ? v.length : Object.keys(v).length}`);
  console.log(`wrote ${out.slice(repo.length + 1)} (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.COMPOSER_INTAKE_GOLDEN_CHILD;

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
export async function resolve(spec, ctx, next) {
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  return next(s, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const lib = (p) => import(join(repo, p));
const lp = await lib("lib/shared/large-paste.ts");
const iu = await lib("lib/shared/invisible-unicode.ts");
const ii = await lib("lib/client/image-intake.ts");
const fp = await lib("lib/client/file-paths.ts");

// ------------------------------------------- PromptInput.tsx, as written

const ts = (await import(join(repo, "node_modules/typescript/lib/typescript.js"))).default;
const src = readFileSync(join(repo, "components/chat/PromptInput.tsx"), "utf8");

/** `src.slice(from, to)` where the start marker occurs exactly once. */
function between(startMarker, endMarker) {
  const at = src.indexOf(startMarker);
  if (at < 0 || src.indexOf(startMarker, at + 1) >= 0) {
    throw new Error(`PromptInput.tsx no longer has ${JSON.stringify(startMarker)} exactly once: update the recorder`);
  }
  const end = src.indexOf(endMarker, at + startMarker.length);
  if (end < 0) throw new Error(`no ${JSON.stringify(endMarker)} after ${JSON.stringify(startMarker)}`);
  return src.slice(at, end + endMarker.length);
}

/** The lines the cut pieces run with, which must still read as they did. */
function expectLine(line) {
  if (!src.includes(line)) {
    throw new Error(`PromptInput.tsx no longer has ${JSON.stringify(line)}: update the recorder`);
  }
}

// `MAX_IMAGE_BYTES` and `stripImageToken` (PromptInput.tsx:205, :217).
const maxImageBytes = between("\nconst MAX_IMAGE_BYTES = ", ";");
const stripImageToken = between("\nfunction stripImageToken(", "\n}\n");
// The paste ranges' layout effect body (PromptInput.tsx:401-417).
const effectBody = between("    const prev = prevValueRef.current;\n", "    pasteRangesRef.current = ranges;\n");
// submit()'s inline pastes (PromptInput.tsx:1433-1440), after the strip,
// the outgoing text (CC 2.1.347) and the bullet conversion it reads.
expectLine("    const { cleaned: strippedValue, removedCount, bidiCount } = stripInvisibleUnicode(current);\n");
expectLine("    const text = outgoingPromptText(strippedValue);\n");
expectLine('import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";\n');
expectLine("    const wire = bulletsToMarkdown(text);\n");
const sendBody = between("    const rawRanges = [...pasteRangesRef.current];\n", "      wire,\n    );\n");
// onPaste's large-paste record (PromptInput.tsx:1852-1863).
expectLine("      const { cleaned, removedCount } = stripInvisibleUnicode(pasted);\n");
const pasteBody = between("      if (isLargePaste(cleaned)) {\n", "\n      }\n");
// ingestFiles' tokens at the caret and its `@path` append
// (PromptInput.tsx:2117, :2138), the latter with at-mention.ts's token.
if (!/^import \{[^}]*\batMentionToken\b[^}]*\} from "\.\/at-mention";$/m.test(src)) {
  throw new Error('PromptInput.tsx no longer imports atMentionToken from "./at-mention": update the recorder');
}
const tokensLine = between("const tokens = created.map(", '.join("");');
const mentionsBody = between("    if (droppedPaths.length) {\n      setValue((prev) => {\n", "\n      });\n");

const moduleSrc = `
import { rebaseRangesThroughStrip, stripInvisibleUnicode } from "@/lib/shared/invisible-unicode";
import { bulletsToMarkdown } from "@/lib/shared/markdown-list";
import { applyEditToRanges, diffEdit, inlinePastesInText, isLargePaste, pastedSpans } from "@/lib/shared/large-paste";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";
import { atMentionToken } from "@/components/chat/at-mention";
${maxImageBytes}
${stripImageToken}
export { MAX_IMAGE_BYTES, stripImageToken };

export function track(prevValue: string, value: string, pending: any, caret: any, ranges: any[]) {
  const prevValueRef = { current: prevValue };
  const pendingPasteRef = { current: pending };
  const taRef = { current: { selectionStart: caret } };
  const pasteRangesRef = { current: ranges };
  (() => {
${effectBody}
  })();
  return pasteRangesRef.current;
}

export function send(ranges: any[], current: string) {
  const pasteRangesRef = { current: ranges };
  const { cleaned: strippedValue, removedCount } = stripInvisibleUnicode(current);
  const text = outgoingPromptText(strippedValue);
  const wire = bulletsToMarkdown(text);
${sendBody}
  return { wire, sentRanges, inlinePastes };
}

export function pastePlan(pasted: string) {
  const value = "";
  const e = { currentTarget: { selectionStart: 0, selectionEnd: 0 } };
  const pendingPasteRef: { current: any } = { current: null };
  const { cleaned, removedCount } = stripInvisibleUnicode(pasted);
${pasteBody}
  return { cleaned, removedCount, pending: pendingPasteRef.current ? pendingPasteRef.current.text : null };
}

export function imageTokens(ordinals: number[]) {
  const created = ordinals.map((ordinal) => ({ ordinal }));
  ${tokensLine}
  return tokens;
}

export function pathMentions(prevValue: string, droppedPaths: string[]) {
  let result: string | undefined;
  const setValue = (f: (prev: string) => string) => {
    result = f(prevValue);
  };
${mentionsBody}
  }
  return result;
}
`;
const js = ts.transpileModule(moduleSrc, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const modPath = join(ROOT_DIR, "intake.mjs");
writeFileSync(modPath, js);
const pi = await import(pathToFileURL(modPath).href);

// ------------------------------------------------------------ encoding

function enc(v) {
  if (v === undefined) return null;
  if (Array.isArray(v)) return v.map(enc);
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, enc(x)]));
  return v;
}
function dec(v) {
  if (Array.isArray(v)) return v.map(dec);
  if (v && typeof v === "object") {
    if (Array.isArray(v.$repeat) && Object.keys(v).length === 1) return v.$repeat[0].repeat(v.$repeat[1]);
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, dec(x)]));
  }
  return v;
}

const fixture = {};
function add(section, args, fn) {
  // The args go through JSON first, as the replay reads them.
  const a = dec(JSON.parse(JSON.stringify(enc(args))));
  (fixture[section] ??= []).push({ args: enc(args), out: enc(fn(...a)) });
}
// `s.repeat(n)`, kept short in the file.
const rep = (s, n) => ({ $repeat: [s, n] });
const R = (start, end) => ({ start, end });

// Strings, ASCII-escaped in this file.
const ZWSP = "\u200b";
const WJ = "\u2060";
const BOM = "\ufeff";
const RLO = "\u202e";
const LRI = "\u2066";
const PDI = "\u2069";
const TAG_BEGIN = "\udb40\udc01"; // U+E0001, two UTF-16 units
const TAG_A = "\udb40\udc41"; // U+E0041
const TAG_B = "\udb40\udc42"; // U+E0042
const SMILE = "\ud83d\ude00"; // U+1F600
const NBSP = "\u00a0";
const IDEO = "\u3000";
const LS = "\u2028";
const E_ACUTE = "\u00e9";
const BULLET = "\u2022";

fixture.constants = { MAX_IMAGE_BYTES: pi.MAX_IMAGE_BYTES, LARGE_PASTE_MIN_CHARS: lp.LARGE_PASTE_MIN_CHARS };

// --------------------------------------------------------- isLargePaste

for (const t of [
  "",
  "a",
  rep("a", 799),
  rep("a", 800),
  rep("a", 801),
  rep(SMILE, 400),
  rep(SMILE, 401),
  rep(E_ACUTE, 800),
  rep(E_ACUTE, 801),
  "a\nb\nc",
  "a\nb\nc\nd",
  "\n\n",
  "\n\n\n",
  "a\r\nb\r\nc\r\n",
  "a\r\nb\r\n",
  "\r\r\r\r",
  rep("ab\n", 3),
  rep("ab\n", 2),
  LS + LS + LS + LS,
  "x\n" + LS + "\n",
]) {
  add("isLargePaste", [t], (s) => lp.isLargePaste(s));
}
{
  // Built strings: 799 + CRLF is 801 units.
  const a = "x".repeat(799);
  add("isLargePaste", [a + "\r\n"], (s) => lp.isLargePaste(s));
  add("isLargePaste", [a + "\n"], (s) => lp.isLargePaste(s));
  add("isLargePaste", [a + SMILE], (s) => lp.isLargePaste(s));
}

// ------------------------------------------------------------- diffEdit

const diffPairs = [
  ["", ""],
  ["", "abc"],
  ["abc", ""],
  ["abc", "abc"],
  ["abc", "abXc"],
  ["abc", "ac"],
  ["abc", "aXYc"],
  ["aaa", "aaaa"],
  ["aaaa", "aaa"],
  ["abab", "ababab"],
  ["xaaay", "xaaaay"],
  ["hello world", "hello brave world"],
  [SMILE + SMILE, SMILE + SMILE + SMILE],
  ["a" + SMILE + "b", "ab"],
  [E_ACUTE + E_ACUTE, E_ACUTE],
  ["aXb", "aYb"],
  ["abcabc", "abc"],
  ["  ", "   "],
  ["a\n\nb", "a\n\n\nb"],
];
for (const [p, n] of diffPairs) {
  for (const caret of [undefined, 0, 1, 2, 3, n.length, 99]) {
    add("diffEdit", [p, n, caret], (a, b, c) => lp.diffEdit(a, b, c ?? undefined));
  }
}

// ---------------------------------------------------- applyEditToRanges

const rangeSets = [[], [R(2, 6)], [R(0, 3), R(5, 9)], [R(4, 4)], [R(0, 12)]];
for (const ranges of rangeSets) {
  for (const at of [0, 2, 3, 4, 5, 6, 9, 12]) {
    for (const removed of [0, 1, 3]) {
      for (const inserted of [0, 2]) {
        add("applyEditToRanges", [ranges, { at, removed, inserted }], (r, e) => lp.applyEditToRanges(r, e));
      }
    }
  }
}

// ---------------------------------------------------------- pastedSpans

const DIGITS = "0123456789";
for (const ranges of [
  [],
  [R(2, 5)],
  [R(5, 2)],
  [R(6, 8), R(1, 3)],
  [R(1, 4), R(3, 6)],
  [R(1, 4), R(4, 6)],
  [R(1, 4), R(5, 6)],
  [R(8, 20)],
  [R(20, 30)],
  [R(0, 10)],
  [R(2, 2)],
  [R(1, 3), R(1, 5), R(2, 4)],
  [R(3, 5), R(3, 4)],
  [R(0, 2), R(8, 10), R(4, 6)],
  [R(0, 5), R(1, 2), R(2, 9)],
]) {
  add("pastedSpans", [ranges, DIGITS], (r, t) => lp.pastedSpans(r, t));
}
add("pastedSpans", [[R(1, 3)], "a" + SMILE + "b"], (r, t) => lp.pastedSpans(r, t));
add("pastedSpans", [[R(0, 4)], "a" + SMILE + "b"], (r, t) => lp.pastedSpans(r, t));
add("pastedSpans", [[R(0, 3)], ""], (r, t) => lp.pastedSpans(r, t));
add("pastedSpans", [[R(1, 6)], "x" + E_ACUTE + "\n" + BULLET + " y\nz"], (r, t) => lp.pastedSpans(r, t));

// --------------------------------------------------- inlinePastesInText

for (const [segs, text] of [
  [[], "x"],
  [["abc"], "xxabcxx"],
  [["  abc \n"], "abc"],
  [["abc"], "ab"],
  [[""], "x"],
  [["   "], "x"],
  [["a", "b", "a"], "ab"],
  [[NBSP + "abc" + NBSP], "abc"],
  [[BOM + "abc"], "zabc"],
  [["abc\n"], "abc"],
  [["l1\nl2\nl3\n", "missing"], "see l1\nl2\nl3 ok"],
  [["X"], "x"],
  [[IDEO + "y" + IDEO], "y"],
  [[SMILE + "\n"], "a" + SMILE + "b"],
]) {
  add("inlinePastesInText", [segs, text], (s, t) => lp.inlinePastesInText(s, t));
}

// -------------------------------------------- rebaseRangesThroughStrip

const rebaseTexts = [
  "abcdef",
  "a" + ZWSP + "bcdef",
  ZWSP + ZWSP + "abcdef",
  "ab" + RLO + "c" + LRI + "def",
  "a" + TAG_BEGIN + "bcdef",
  "a" + TAG_A + TAG_B + "bcdef",
  "abcdef" + WJ + BOM,
  ZWSP + "a" + ZWSP + "b" + ZWSP + "c" + PDI,
];
const rebaseRanges = [
  [],
  [R(0, 1)],
  [R(0, 2)],
  [R(1, 2)],
  [R(1, 3)],
  [R(2, 3)],
  [R(2, 4)],
  [R(3, 5)],
  [R(0, 99)],
  [R(0, 3), R(4, 8)],
  [R(1, 1)],
];
for (const t of rebaseTexts) {
  for (const r of rebaseRanges) add("rebaseRangesThroughStrip", [r, t], (a, b) => iu.rebaseRangesThroughStrip(a, b));
}

// ------------------------------------------------ describeOversizedImages

const MB = 1024 * 1024;
for (const [names, limit] of [
  [[], 20 * MB],
  [["a.png"], 20 * MB],
  [["a.png", "b.jpg", "c c.gif"], 20 * MB],
  [["x"], 1.5 * MB],
  [["x"], 2.5 * MB],
  [["x", "y"], 5 * MB + 524287],
  [["x"], 0],
  [["x"], 1],
  [[E_ACUTE + "t" + E_ACUTE + ".png"], 20 * MB],
  [["", "b"], 3 * MB],
]) {
  add("describeOversizedImages", [names, limit], (n, l) => ii.describeOversizedImages(n, l));
}

// ---------------------------------------------------- resolveDroppedPath

for (const [abs, base, cwd] of [
  [null, "a.txt", "/w"],
  [null, "a.txt", null],
  ["", "a.txt", "/w"],
  ["/w/proj/a.txt", "a.txt", null],
  ["/w/proj/a.txt", "a.txt", ""],
  ["/w/proj/a.txt", "a.txt", "/w/proj"],
  ["/w/proj/a.txt", "a.txt", "/w/proj/"],
  ["/w/proj/a.txt", "a.txt", "/w/proj///"],
  ["/w/proj", "proj", "/w/proj"],
  ["/w/proj", "proj", "/w/proj/"],
  ["/w/proj/", "proj", "/w/proj"],
  ["/w/proj2/a.txt", "a.txt", "/w/proj"],
  ["/w/proj/sub/dir/b.ts", "b.ts", "/w/proj"],
  ["/other/a", "a", "/w/proj"],
  ["/a", "a", "/"],
  ["/a", "a", "///"],
  ["/w/pr oj/" + E_ACUTE + ".txt", E_ACUTE + ".txt", "/w/pr oj"],
]) {
  add("resolveDroppedPath", [abs, base, cwd], (a, b, c) => fp.resolveDroppedPath(a, b, c));
}

// ------------------------------------------------------ stripImageToken

for (const [text, ord] of [
  ["[Image #1] hi", 1],
  ["hi [Image #1]", 1],
  ["a [Image #1] b [Image #1] c", 1],
  ["[Image #1]\nnext", 1],
  ["[Image #1]\tx", 1],
  ["[Image #1]" + NBSP + "x", 1],
  ["[Image #1]" + IDEO + "x", 1],
  ["[Image #1]\r\nx", 1],
  ["[Image #1][Image #2] x", 1],
  ["[Image #1][Image #2] x", 2],
  ["[Image #10] [Image #1] ", 1],
  ["[Image #10] [Image #1] ", 10],
  ["no token", 1],
  ["", 1],
  ["[Image #1]  two spaces", 1],
  ["[image #1] lower", 1],
  ["[Image #2] x", 1],
  ["[Image #1 ] x", 1],
  ["x[Image #3]", 3],
  [SMILE + "[Image #1] " + SMILE, 1],
]) {
  add("stripImageToken", [text, ord], (t, o) => pi.stripImageToken(t, o));
}

// ---------------------------------------------------------------- track
// The layout effect, for a value that changed (it returns first when it
// didn't, so those cases aren't recorded). `pending` is `{ text, start,
// end }` or null; `caret` the textarea's `selectionStart` (null: none).

const P = "l1\nl2\nl3\nl4";
const Q = "q1\nq2\nq3\n";
const PS = SMILE + "\n" + SMILE + "\n" + SMILE + "\n";
const trackCases = [
  // A paste into the empty box.
  ["", P, { text: P, start: 0, end: 0 }, P.length, []],
  // Replacing a selection.
  ["abcXYZdef", "abc" + P + "def", { text: P, start: 3, end: 6 }, 3 + P.length, []],
  // Not exactly the paste, but it's there: found by indexOf.
  ["ab", "ab " + P, { text: P, start: 2, end: 2 }, 3 + P.length, []],
  ["ab", "ab " + P + " " + P, { text: P, start: 2, end: 2 }, 0, []],
  // Not found.
  ["ab", "abX", { text: P, start: 2, end: 2 }, 3, []],
  // Typing before, inside, after a recorded paste.
  ["ab" + P, "Zab" + P, null, 1, [R(2, 2 + P.length)]],
  ["ab" + P, "ab" + P.slice(0, 4) + "Z" + P.slice(4), null, 7, [R(2, 2 + P.length)]],
  ["ab" + P, "ab" + P + "Z", null, 3 + P.length, [R(2, 2 + P.length)]],
  // Deleting part of it.
  ["ab" + P, "ab" + P.slice(3), null, 2, [R(2, 2 + P.length)]],
  ["ab" + P + "cd", "a" + "cd", null, 1, [R(2, 2 + P.length)]],
  // A repeat settled by the caret.
  ["aaaa", "aaaaa", null, 1, [R(1, 3)]],
  ["aaaa", "aaaaa", null, 4, [R(1, 3)]],
  ["aaaa", "aaaaa", null, null, [R(1, 3)]],
  ["aaaa", "aaa", null, 0, [R(1, 3)]],
  ["aaaa", "aaa", null, 3, [R(1, 3)]],
  // A paste inside a paste splits it; one against it touches.
  ["ab" + P + "cd", "ab" + P.slice(0, 2) + Q + P.slice(2) + "cd", { text: Q, start: 4, end: 4 }, 4 + Q.length, [R(2, 2 + P.length)]],
  ["ab" + P + "cd", "ab" + Q + P + "cd", { text: Q, start: 2, end: 2 }, 2 + Q.length, [R(2, 2 + P.length)]],
  ["ab" + P + "cd", "ab" + P + Q + "cd", { text: Q, start: 2 + P.length, end: 2 + P.length }, 0, [R(2, 2 + P.length)]],
  // Astral characters count two units.
  ["x", "x" + PS, { text: PS, start: 1, end: 1 }, 1 + PS.length, []],
  ["x" + PS + "y", SMILE + "x" + PS + "y", null, 2, [R(1, 1 + PS.length)]],
  // A start past the end clamps.
  ["ab", "ab" + P, { text: P, start: 9, end: 9 }, 2 + P.length, []],
  // An end that doesn't match: not exact.
  ["abcd", "ab" + P + "d", { text: P, start: 2, end: 2 }, 2 + P.length, []],
  // Several ranges through one edit.
  ["0123456789", "01X3456789", null, 3, [R(0, 2), R(2, 4), R(5, 9)]],
  ["0123456789", "", null, 0, [R(0, 2), R(5, 9)]],
];
for (const c of trackCases) add("track", c, (p, v, pe, ca, r) => pi.track(p, v, pe, ca, r));

// ----------------------------------------------------------------- send

const BIG = "line one\nline two\nline three\nline four";
const sendCases = [
  [[], "plain text"],
  [[R(6, 6 + BIG.length)], "intro " + BIG + " outro"],
  [[R(5, 11)], "see:\na\nb\nc\n"],
  [[R(0, 9)], "a\nb\nc\nd\n\n"],
  [[R(0, 24)], BULLET + " one\n" + BULLET + " two\n" + BULLET + " three\n"],
  [[R(2, 18)], "x " + BULLET + " a\n" + BULLET + " b\n" + BULLET + " c"],
  [[R(5, 5 + BIG.length)], ZWSP + ZWSP + "hi " + BIG],
  [[R(3, 3 + BIG.length + 1)], "hi " + BIG.slice(0, 5) + ZWSP + BIG.slice(5)],
  [[R(0, 10), R(5, 20)], "0123456789abcdefghijKLMN"],
  [[R(0, 4), R(10, 14)], "abcd------efgh"],
  [[R(3, 99)], "abcdefgh"],
  [[R(1, 6)], "a" + RLO + "bcdef"],
  [[R(3, 9)], TAG_A + "x" + "\n1\n2\n3"],
  [[R(2, 6)], "ab\n\n\n\ncd"],
  [[R(0, 3)], "   "],
  [[R(1, 4)], BULLET + " ab"],
  [[R(0, 6)], "  " + BULLET + " ab  "],
  [[R(2, 4), R(0, 3)], "abcdef"],
  // CC 2.1.347: the first line keeps its indent; a command or `!` head is
  // trimmed. CC 2.1.348: no space after an image token before a line break.
  [[], "    const x = 1;\n    y()\n"],
  [[], "\n\n  \n  indented\n\n"],
  [[], "\t\ttabbed  "],
  [[], "  /compact now  "],
  [[], "  // a comment"],
  [[], "  /* a block */"],
  [[], "  / spaced"],
  [[], "  !ls -la  "],
  [[], "[Image #1] \nnext line"],
  [[], "[Image #12]\t \r\nnext"],
  [[], "[Image #1] [Image #2] \nx"],
  [[], "[Image #] \nx"],
  [[], "  " + BULLET + " a\n  " + BULLET + " b"],
  [[R(4, 4 + BIG.length)], "\n\n  " + BIG],
  [[R(2, 2 + BIG.length)], "  " + BIG + "  \n"],
  [[R(3, 3 + BIG.length)], ZWSP + "  " + BIG],
];
for (const c of sendCases) add("send", c, (r, v) => pi.send(r, v));

// ------------------------------------------------------------ pastePlan

for (const t of [
  "",
  "short",
  "a\nb\nc\nd",
  "a\r\nb\r\nc\r\nd",
  "a\rb\rc\rd",
  "a\r\n\r\nb\r\n",
  rep("x", 801),
  rep("x", 800),
  ZWSP + "a\nb\nc\nd",
  ZWSP + "a\r\nb\r\nc\r\n",
  RLO + "hello",
]) {
  add("pastePlan", [t], (s) => pi.pastePlan(s));
}
{
  // Built strings (a `$repeat` can't be concatenated).
  const a = "x".repeat(799);
  add("pastePlan", [a + "\r\n"], (s) => pi.pastePlan(s));
  add("pastePlan", [ZWSP + "x".repeat(800)], (s) => pi.pastePlan(s));
  add("pastePlan", [TAG_A + "y".repeat(800)], (s) => pi.pastePlan(s));
  add("pastePlan", [TAG_A + "y".repeat(801)], (s) => pi.pastePlan(s));
}

// --------------------------------------------------------- pathMentions

for (const [prev, paths] of [
  ["", ["a.txt"]],
  ["hi", ["a.txt"]],
  ["hi ", ["a.txt", "b/c.ts"]],
  ["hi\n", ["x"]],
  ["[Image #1] ", ["/abs/p q.txt"]],
  ["x", ["a", "b", "c"]],
  [E_ACUTE, [E_ACUTE + ".md"]],
  // CC 2.1.346: quoted outside the safe ASCII set; a `"` keeps it unquoted,
  // spaces escaped and backslashes doubled.
  ["", ["my file.ts"]],
  ["", ["src/a-b_c.d/e.ts", "a:b", "a+b", "a@b"]],
  ["", ['a "b".ts']],
  ["", ['C:\\x "y"\\z']],
  ["", ["C:\\x\\y z"]],
  ["", ["~/x"]],
  ["", [""]],
  ["", ["\u65e5\u672c.md", SMILE]],
  ["", ["a\tb", "a\nb"]],
]) {
  add("pathMentions", [prev, paths], (p, ps) => pi.pathMentions(p, ps));
}

// ---------------------------------------------------------- imageTokens

for (const ords of [[], [1], [1, 2, 3], [10], [4, 5]]) {
  add("imageTokens", [ords], (o) => pi.imageTokens(o));
}

const ascii = (s) => s.replace(/[^ -~\n]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
writeFileSync(join(ROOT_DIR, "out.json"), ascii(JSON.stringify(fixture, null, 1)) + "\n");
