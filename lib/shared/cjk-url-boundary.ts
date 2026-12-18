/**
 * CC 2.1.353 parity — "Fixed links such as `http://localhost:3000` breaking
 * when Chinese, Japanese or Korean text follows the port".
 *
 * CJK prose has no spaces between words, so a reply like
 * `サーバーは http://localhost:3000で動いています` leaves nothing for a
 * whitespace-terminated URL matcher to stop on. remark-gfm's autolink literal
 * (chat transcript, `components/chat/Markdown.tsx`) and `linkifyUrls`
 * (community messages, `lib/client/linkify-urls.ts`) both swallowed the rest
 * of the sentence into the href, so the link pointed at
 * `http://localhost:3000で動いています`.
 *
 * Scope matches the changelog: a port is digits only, so CJK text directly
 * after `host:port` can't be part of the URL — the link ends at the port.
 * CJK in a path (`https://example.com/页面`) is a legitimate URL and is left
 * alone.
 *
 * Pure (no DOM, no Node) so both render paths and the unit tests share it.
 */

/** Han, kana, Hangul, CJK punctuation (U+3000–303F) and full-width forms. */
const CJK_CHAR = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\u3000-\u303f\uff00-\uffef]/u;

/** `:` + port digits, then a CJK character (lookahead, not consumed). */
const PORT_THEN_CJK = new RegExp(`:\\d+(?=${CJK_CHAR.source})`, "u");

/**
 * Length of the real URL when `url` has CJK text glued to its port, else
 * `null`. Only the authority (between `://` and the first `/`, `?` or `#`)
 * is examined.
 */
export function urlEndBeforeCjkAfterPort(url: string): number | null {
  const scheme = url.indexOf("://");
  if (scheme < 0) return null;
  const authStart = scheme + 3;
  let authEnd = url.length;
  for (let i = authStart; i < url.length; i++) {
    const ch = url[i];
    if (ch === "/" || ch === "?" || ch === "#") {
      authEnd = i;
      break;
    }
  }
  const authority = url.slice(authStart, authEnd);
  const m = PORT_THEN_CJK.exec(authority);
  if (!m) return null;
  return authStart + m.index + m[0].length;
}

/** Minimal mdast shapes — just what the transformer touches. */
type MdNode = {
  type: string;
  url?: string;
  value?: string;
  children?: MdNode[];
};

/**
 * Split one autolink-literal `link` node (its only child is the text of the
 * URL itself) into the trimmed link plus a trailing text node. Returns the
 * replacement nodes, or null when the link doesn't need it. Links written as
 * `[label](url)` are never touched: their text isn't the URL.
 */
function splitAutolink(node: MdNode): MdNode[] | null {
  if (node.type !== "link" || typeof node.url !== "string") return null;
  const kids = node.children;
  if (!kids || kids.length !== 1 || kids[0].type !== "text") return null;
  const text = kids[0].value ?? "";
  if (text !== node.url) return null;
  const end = urlEndBeforeCjkAfterPort(text);
  if (end === null || end >= text.length) return null;
  const head = text.slice(0, end);
  const rest = text.slice(end);
  return [
    { ...node, url: head, children: [{ ...kids[0], value: head }] },
    { type: "text", value: rest },
  ];
}

function walk(node: MdNode): void {
  const kids = node.children;
  if (!kids) return;
  for (let i = 0; i < kids.length; i++) {
    const replacement = splitAutolink(kids[i]);
    if (replacement) {
      kids.splice(i, 1, ...replacement);
      i += replacement.length - 1;
      continue;
    }
    walk(kids[i]);
  }
}

/**
 * Remark plugin: run after `remark-gfm` so its autolink literals exist. Drops
 * the position info of the trailing text node (nothing downstream reads it).
 */
export function remarkCjkUrlBoundary() {
  return (tree: unknown) => {
    if (tree && typeof tree === "object") walk(tree as MdNode);
  };
}
