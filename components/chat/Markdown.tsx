"use client";

import { Component, createContext, memo, useContext, useMemo, useState, type ReactNode } from "react";
import Link from "next/link";
import ReactMarkdown, { defaultUrlTransform, type Components, type UrlTransform } from "react-markdown";
import rehypeKatex from "rehype-katex";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { ChevronDown, ChevronRight, ExternalLink, Globe, ImageIcon } from "lucide-react";
import { cn } from "@/lib/utils/cn";
import { useFileLink } from "@/lib/client/file-link-context";
import { filesHref, isLocalFileRef, linkHrefWorkspaceTarget, looksLikeFilePath, normalizeLocalPath, parseLineSuffix, stripLineSuffix, toWorkspaceRelative } from "@/lib/client/file-paths";
import { IMAGE_EXTS, HTML_EXTS } from "@/lib/shared/file-types";
import { isMarkdownTooCostly, isMarkdownTooDeep } from "@/lib/shared/markdown-nesting";
import { hasPathologicalDollarRuns, normalizeMathDelimiters } from "@/lib/shared/math-delimiters";
import { preserveLoneBackslashes } from "@/lib/shared/lone-backslash";
import { keepLiteralAsterisks } from "@/lib/shared/user-asterisks";
import { keepLiteralUnderscores } from "@/lib/shared/literal-underscores";
import { remarkCjkUrlBoundary } from "@/lib/shared/cjk-url-boundary";
import { CodeBlock } from "./CodeBlock";
import { ImageLightbox } from "./ImageLightbox";
import { LazyPreview } from "./LazyPreview";

const INLINE_CODE_CLASS = "rounded bg-[var(--panel-2)] px-1 py-0.5 font-mono text-[0.85em]";

/**
 * CC 2.1.282 (F3) — the prose-width cap. `--prose-max-width` is set on the
 * chat area from the `maxProseWidth` setting (see `useProseMaxWidth`); unset it
 * computes to `none`, so default rendering is unchanged. `me-auto` keeps a
 * capped block aligned to its own writing direction (RTL blocks sit on the
 * right). Applied to prose blocks only — tables and code keep full width.
 */
const PROSE_CAP = "max-w-[var(--prose-max-width)] me-auto";

/**
 * Inline single-backtick code. When the span looks like a project file path
 * and we have workspace context, render it as a link to the in-app Files
 * browser — displayed as the plain path, just clickable. Otherwise it's an
 * ordinary `<code>` chip (byte-identical to the previous behaviour).
 */
function InlineCode({ children, rest }: { children?: ReactNode; rest: Record<string, unknown> }) {
  const fileLink = useFileLink();
  const text = String(children ?? "");
  // CC 2.1.335 parity — keep the line a `src/a.ts:42` / `src/a.ts#L42` span
  // names, so the Files view opens scrolled to it with the line highlighted.
  const target = fileLink && looksLikeFilePath(text) ? parseLineSuffix(text) : null;
  const rel = target && fileLink ? toWorkspaceRelative(target.path, fileLink.cwd, fileLink.agentCwd) : null;
  if (rel && fileLink) {
    return (
      <Link
        href={filesHref(fileLink.workspaceId, rel, target?.line)}
        title={target?.line ? `Open in Files at line ${target.line}` : "Open in Files"}
        // CC 2.1.216 (F2) — inline code/paths are LTR; pin direction so a
        // code span inside an RTL (Arabic/Hebrew/Persian) sentence keeps its
        // punctuation order (the `dir` attribute also applies the UA's
        // `unicode-bidi: isolate`, which is what stops the reordering).
        dir="ltr"
        className={cn(INLINE_CODE_CLASS, "text-[var(--accent)] underline-offset-2 hover:underline")}
      >
        {children}
      </Link>
    );
  }
  return (
    <code dir="ltr" className={INLINE_CODE_CLASS} {...rest}>
      {children}
    </code>
  );
}

const LINK_CLASS = "text-[var(--accent)] underline-offset-2 hover:underline";

/**
 * Markdown anchor renderer. Two branches:
 *
 *  1. The href is a relative path (no scheme, query or fragment other than a
 *     `#L42` line anchor), or a local
 *     `file://` / `C:\…` ref, that resolves inside the active
 *     workspace → route through `/<workspaceId>/files?path=…`, same-tab, as a
 *     normal Next route. Critically, this catches `[…](site/og.png)` (and
 *     `[![](path)](path)` linked-image shapes) that would otherwise resolve
 *     RELATIVE to the current `/<workspaceId>/…` URL and, with `target="_blank"`,
 *     open in a fresh Claudius window where the path matches no route — the
 *     classic "I clicked the image and got a 404 inside a new Claudius window"
 *     bug, since Electron's window-open handler treats same-origin URLs as
 *     `internal-allow` and re-loads the whole app for them.
 *
 *  2. Anything else (real http(s) URLs, anchors, mailto:, paths outside the
 *     workspace, no workspace context) → external `<a target="_blank">`,
 *     matching the previous behaviour. Electron's link-target handler then
 *     decides external-browser vs. in-app viewer based on the user setting.
 */
function MarkdownLink({
  href,
  children,
}: {
  href: string | undefined;
  children?: ReactNode;
}) {
  const fileLink = useFileLink();
  const raw = typeof href === "string" ? href.trim() : "";
  // CC 2.1.332 — "[VSCode] Fixed most links to files without an extension,
  // to folders, and with a line and column doing nothing". Any relative href
  // (`Makefile`, `src/lib/`, `./LICENSE:3`) is a workspace path, not only one
  // with a known file extension; the Files view opens the file or reveals the
  // folder.
  // CC 2.1.335 parity — the line a `:42` / `#L42` suffix names rides along as
  // `&line=42`; `[x](src/a.ts#L42)` used to fall through to the external
  // `<a target="_blank">` branch below (a broken new window).
  const target = fileLink && raw ? linkHrefWorkspaceTarget(raw, fileLink.cwd, fileLink.agentCwd) : null;
  if (target && fileLink) {
    return (
      <Link href={filesHref(fileLink.workspaceId, target.path, target.line)} className={LINK_CLASS}>
        {children}
      </Link>
    );
  }
  // CC 2.1.296 — a `file://` / `C:\…` href that does NOT resolve inside the
  // workspace is never handed to the OS: Electron's window-open handler
  // would pass it to `shell.openExternal`, which launches the file. Render
  // the link text plainly instead (react-markdown used to strip these hrefs
  // to "" anyway — see `chatUrlTransform`).
  if (isLocalFileRef(raw)) {
    return (
      <span data-testid="markdown-local-link-outside" title={`${normalizeLocalPath(raw)} — outside this workspace, not linked`}>
        {children}
      </span>
    );
  }
  return (
    <a href={href} target="_blank" rel="noreferrer" className={LINK_CLASS}>
      {children}
    </a>
  );
}

/**
 * CC 2.1.296 ([VSCode] "chat links written as a full Windows path, such as
 * C:\repo\file.ts or file:///C:/repo/file.ts, not opening the file") —
 * react-markdown's default transform reads `C:` and `file:` as unsafe
 * protocols and empties the href, so `MarkdownLink` never saw the path.
 * Keep those two local-file forms on `<a href>` only — `MarkdownLink` then
 * routes in-workspace ones to the Files browser and renders the rest as plain
 * text. Every other URL (incl. `javascript:`) still goes through the default
 * sanitiser, and image `src`s are untouched.
 */
const chatUrlTransform: UrlTransform = (url, key, node) =>
  key === "href" && node.tagName === "a" && isLocalFileRef(url) ? url : defaultUrlTransform(url);

/**
 * Card-style file preview renderer for Markdown `![alt](src)` nodes.
 *
 * Handles two file kinds detected from the extension:
 *  - **Image** (png, svg, gif, webp, …): expanded by default, click-to-zoom lightbox.
 *  - **HTML** (html, htm): collapsed by default, lazy-fetched sandboxed iframe.
 *
 * Local workspace paths are rewritten to the files API (`?serve=1` for images,
 * plain text endpoint for HTML). External URLs render as-is with the same card.
 */
function MarkdownFilePreview({ src, alt }: { src?: string; alt?: string }) {
  const fileLink = useFileLink();
  const raw = typeof src === "string" ? src.trim() : "";
  const stripped = raw ? stripLineSuffix(raw) : "";
  const ext = stripped.split(".").pop()?.toLowerCase() ?? "";
  const isImage = IMAGE_EXTS.has(ext);
  const isHtml = HTML_EXTS.has(ext);

  // Images expand by default; HTML collapses (renders can be tall).
  const [open, setOpen] = useState(isImage);
  const [lightbox, setLightbox] = useState(false);

  // Resolve workspace-relative paths.
  const rel =
    fileLink && stripped && looksLikeFilePath(stripped)
      ? toWorkspaceRelative(stripped, fileLink.cwd, fileLink.agentCwd)
      : null;
  const isLocal = !!(rel && fileLink && (isImage || isHtml));

  // Absolute image path that is NOT under the workspace (typically a
  // screenshot the agent wrote to /tmp). The browser would otherwise request
  // `http://host/tmp/x.png` and 404; route it through the temp-dir image
  // endpoint instead, which decides server-side whether the location is
  // allowed.
  const isAbsOutsideImage =
    !rel && isImage && stripped.startsWith("/") && looksLikeFilePath(stripped);

  // Image: binary serve endpoint. HTML: path-based preview route so relative
  // assets (CSS, images) inside the file resolve correctly via browser URL logic.
  const imageSrc =
    isLocal && isImage
      ? `/api/workspaces/${fileLink!.workspaceId}/files?path=${encodeURIComponent(rel!)}&serve=1`
      : isAbsOutsideImage
        ? `/api/local-image?path=${encodeURIComponent(stripped)}`
        : raw;
  const htmlPreviewSrc =
    isLocal && isHtml
      ? `/api/workspaces/${fileLink!.workspaceId}/files/preview/${rel}`
      : null;

  if (!stripped) return null;

  const fileName = (rel || stripped).split("/").pop() || alt || stripped;
  const filesUrl = isLocal ? filesHref(fileLink!.workspaceId, rel!) : null;
  const FileIcon = isHtml ? Globe : ImageIcon;

  return (
    <span className="my-2 block overflow-hidden rounded-md border border-[var(--border)] bg-[var(--panel)]/60">
      {/* ── Header ─────────────────────────────────────────────────── */}
      {/* Preview chrome rides `--chat-text` at its original ratios (11/14,
          then 10/11 for the nested bits) so the box scales with the prose
          around it instead of shrinking into it. */}
      <span className="flex w-full items-center gap-2 px-2 py-1 text-[0.79em]">
        <button
          type="button"
          onClick={() => setOpen((o) => !o)}
          className="flex shrink-0 items-center text-[var(--muted)] hover:text-[var(--foreground)]"
          title={open ? "Collapse preview" : "Expand preview"}
        >
          {open ? <ChevronDown className="h-[1.1em] w-[1.1em]" /> : <ChevronRight className="h-[1.1em] w-[1.1em]" />}
        </button>
        <FileIcon className="h-[1.1em] w-[1.1em] shrink-0 text-[var(--accent)]" />
        <span className="min-w-0 flex-1 truncate font-mono text-[0.91em] text-[var(--muted)]">
          {fileName}
        </span>
        {filesUrl && (
          <Link
            href={filesUrl}
            onClick={(e) => e.stopPropagation()}
            className="ml-auto flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[0.91em] text-[var(--accent)] hover:bg-[var(--panel-2)] hover:underline"
          >
            <ExternalLink className="h-[1em] w-[1em]" />
            Open file
          </Link>
        )}
        <button
          type="button"
          onClick={() => setOpen((o) => !o)}
          className="shrink-0 rounded px-1.5 py-0.5 text-[0.91em] text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
        >
          {open ? "Collapse" : "Preview"}
        </button>
      </span>

      {/* ── Body ───────────────────────────────────────────────────── */}
      {open && (
        <LazyPreview as="span" className="block border-t border-[var(--border)] p-2">
          {isHtml ? (
            htmlPreviewSrc ? (
              <iframe
                src={htmlPreviewSrc}
                sandbox="allow-scripts allow-same-origin"
                title={`Preview of ${fileName}`}
                className="h-[300px] w-full rounded border border-[var(--border)] bg-white"
              />
            ) : (
              <span className="block px-1 py-1 text-[0.79em] text-[var(--muted)]">
                HTML preview only available for local workspace files.
              </span>
            )
          ) : (
            <button
              type="button"
              title="Click to zoom"
              onClick={() => setLightbox(true)}
              className="block focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
            >
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img
                src={imageSrc}
                alt={alt ?? fileName}
                className="max-h-[45vh] max-w-full cursor-zoom-in rounded object-contain transition hover:brightness-110"
              />
            </button>
          )}
        </LazyPreview>
      )}

      {lightbox && (
        <ImageLightbox src={imageSrc} label={alt || fileName} onClose={() => setLightbox(false)} />
      )}
    </span>
  );
}

/**
 * True inside a `<pre>` — i.e. the `code` element is a fenced/indented block,
 * not inline code. CC 2.1.302 ([VSCode] "Fixed text after an unclosed code
 * block … showing as plain text while a reply streams, then turning into
 * code"): block-vs-inline used to be guessed from whether the text contained a
 * newline, so a fence with no language and no body yet — the moment ```` ``` ````
 * has streamed in — rendered as an empty inline chip, flipped to a code block
 * once its first line arrived, and a finished empty fence stayed a chip.
 */
const InPreContext = createContext(false);

/**
 * The `code` renderer needs to know whether the surrounding `Markdown` call
 * allows the `!`-mode Execute button (see `CodeBlock`'s `allowExecute` doc
 * comment) — built per-render via `componentsFor` rather than as a single
 * module-level object, so each `<Markdown>` call site controls it.
 */
function makeCodeComponent(allowExecute: boolean): Components["code"] {
  return function CodeRenderer(props) {
    const { className, children, ...rest } = props;
    const match = /language-([\w+-]+)/.exec(className || "");
    const inPre = useContext(InPreContext);
    const inline = !inPre;
    if (!match && inline) {
      return <InlineCode rest={rest}>{children}</InlineCode>;
    }
    const code = String(children).replace(/\n$/, "");
    return <CodeBlock code={code} lang={match?.[1]} allowExecute={allowExecute} />;
  };
}

const baseComponents: Omit<Components, "code"> = {
  pre({ children }) {
    return <InPreContext.Provider value={true}>{children}</InPreContext.Provider>;
  },
  a({ href, children }) {
    return <MarkdownLink href={href}>{children}</MarkdownLink>;
  },
  img({ src, alt }) {
    return <MarkdownFilePreview src={typeof src === "string" ? src : undefined} alt={alt} />;
  },
  // CC 2.1.216 (F2) — `dir="auto"` lets each block pick its own direction from
  // its first strong character, and `ps-5`/`ps-…` (logical start-padding) keeps
  // the list marker padded on the correct side in RTL (plain `pl-5` would leave
  // an RTL marker flush against the unpadded right edge).
  // CC 2.1.282 (F3) — `PROSE_CAP` caps each prose block's width to the
  // `--prose-max-width` setting (unset → `none`, i.e. the full chat column).
  // `me-auto` (logical margin-inline-end) keeps a capped block aligned to its
  // own direction, so an RTL block (F2) sits on the right rather than being
  // left-placed by the LTR parent. Tables and code blocks deliberately skip
  // the cap and keep full width.
  p({ children }) {
    return (
      <p dir="auto" className={PROSE_CAP}>
        {children}
      </p>
    );
  },
  ul({ children }) {
    return (
      <ul dir="auto" className={cn("my-2 list-disc ps-5", PROSE_CAP)}>
        {children}
      </ul>
    );
  },
  ol({ children, start, type }) {
    // CC 2.1.274/2.1.281 — honor the list's `start` (and `type`) so a list that
    // begins at `3.` renders 3./4./5. (not renumbered to 1./2./3.), and a list
    // resuming after a code block keeps its number. Dropping `start` (the old
    // behavior) silently rewrote the user's own typed numbers.
    return (
      <ol dir="auto" start={start} type={type} className={cn("my-2 list-decimal ps-5", PROSE_CAP)}>
        {children}
      </ol>
    );
  },
  // Headings and the table use em-relative sizes (rather than Tailwind's
  // fixed text-xs/text-base/text-lg/text-xl) so they scale with the parent
  // `text-[length:var(--chat-text)]` on the chat surface — otherwise the
  // user's Settings → Chat size slider grows the body text but leaves these
  // children at a fixed pixel size, which reads as "boxes that didn't
  // update". The ratios preserve the original look at the default chat-text
  // (14px / text-sm): 12/14, 16/14, 18/14, 20/14.
  h1: ({ children }) => <h1 dir="auto" className={cn("my-3 text-[1.43em] font-semibold", PROSE_CAP)}>{children}</h1>,
  h2: ({ children }) => <h2 dir="auto" className={cn("my-3 text-[1.29em] font-semibold", PROSE_CAP)}>{children}</h2>,
  h3: ({ children }) => <h3 dir="auto" className={cn("my-2 text-[1.14em] font-semibold", PROSE_CAP)}>{children}</h3>,
  // CC 2.1.216 (F2) + 2.1.282 (F3) — h4–h6 had no renderer, so they missed
  // both dir="auto" and the prose cap; give them the same treatment (sized at
  // the body text, matching Markdown's default de-emphasis of deep headings).
  h4: ({ children }) => <h4 dir="auto" className={cn("my-2 font-semibold", PROSE_CAP)}>{children}</h4>,
  h5: ({ children }) => <h5 dir="auto" className={cn("my-2 font-semibold", PROSE_CAP)}>{children}</h5>,
  h6: ({ children }) => <h6 dir="auto" className={cn("my-2 font-semibold text-[var(--muted)]", PROSE_CAP)}>{children}</h6>,
  table: ({ children }) => (
    <div className="my-2 overflow-x-auto rounded border border-[var(--border)] scroll-thin">
      <table className="w-full border-collapse text-[0.86em]">{children}</table>
    </div>
  ),
  th: ({ children }) => <th dir="auto" className="border-b border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 text-start">{children}</th>,
  td: ({ children }) => <td dir="auto" className="border-b border-[var(--border)] px-2 py-1">{children}</td>,
  blockquote: ({ children }) => (
    <blockquote dir="auto" className={cn("my-2 border-s-2 border-[var(--accent)]/60 ps-3 text-[var(--muted)]", PROSE_CAP)}>
      {children}
    </blockquote>
  ),
};

/**
 * The text a bubble shows when it can't go through `react-markdown`: the raw
 * markdown, line breaks kept, plus a one-line note saying why it isn't
 * formatted. Nothing is dropped — only the formatting.
 */
function PlainMarkdownFallback({ text, note }: { text: string; note: string }) {
  return (
    <div data-testid="markdown-plain-fallback" className={PROSE_CAP}>
      <div dir="auto" className="whitespace-pre-wrap break-words">
        {text}
      </div>
      <div className="mt-1 text-[0.79em] italic text-[var(--muted)]">{note}</div>
    </div>
  );
}

type BoundaryProps = { text: string; children: ReactNode };
type BoundaryState = { failed: boolean; text: string };

/**
 * CC 2.1.290 parity — the depth pre-scan in `Markdown` catches the known
 * crash (deeply nested lists/quotes), and this boundary catches anything else
 * that throws inside `react-markdown`. Without it a single bad bubble
 * unmounts the whole chat up to `app/global-error.tsx`. It resets when the
 * text changes, so a streaming reply that briefly fails to parse formats
 * again on the next delta.
 */
class MarkdownErrorBoundary extends Component<BoundaryProps, BoundaryState> {
  state: BoundaryState = { failed: false, text: this.props.text };

  static getDerivedStateFromProps(props: BoundaryProps, state: BoundaryState): Partial<BoundaryState> | null {
    return props.text === state.text ? null : { failed: false, text: props.text };
  }

  static getDerivedStateFromError(): Partial<BoundaryState> {
    return { failed: true };
  }

  render() {
    if (this.state.failed) {
      return <PlainMarkdownFallback text={this.props.text} note="Shown as plain text: this message couldn't be formatted." />;
    }
    return this.props.children;
  }
}

/**
 * CC 2.1.301 — math plugins. `singleDollarTextMath: false` so a bare `$` is
 * never math (prices, shell variables); `normalizeMathDelimiters` promotes the
 * `$…$` / `\(…\)` / `\[…\]` forms Claude writes to `$$` first. KaTeX never
 * throws (a half-streamed or malformed formula shows as muted source), and
 * `trust` is pinned to `false` (its default), so `\href`/`\url`/`\includegraphics`
 * render as text rather than links. `maxSize` caps every user-specified size
 * (in ems), so `\rule{1em}{100000em}` can't paint a giant element over the
 * transcript.
 */
const REMARK_MATH: [typeof remarkMath, { singleDollarTextMath: boolean }] = [remarkMath, { singleDollarTextMath: false }];
const REHYPE_MATH = [
  [rehypeKatex, { throwOnError: false, strict: "ignore", errorColor: "var(--muted)", output: "htmlAndMathml", trust: false, maxSize: 20 }],
] as const;

/**
 * Wrapped in `memo` (CC 2.1.301 — "a long-running subagent's progress trail
 * now updates incrementally instead of being reprocessed in full on every
 * render"). Props are a string plus booleans, so the default shallow compare
 * holds: a streaming delta re-renders the whole message list, but every
 * `<Markdown>` whose text didn't change now skips the parse.
 */
export const Markdown = memo(function Markdown({
  children,
  breaks,
  allowExecute = true,
  math = false,
  literalAsterisks = false,
}: {
  children: string;
  /**
   * Whether a fenced `!`-mode shell block may render CodeBlock's Execute
   * button. Defaults to `true`, matching every pre-existing call site
   * (`AssistantMessage`, `ToolCall`, `TaskBlock`, `PlanOverlay`,
   * `TranscriptViewer`'s assistant branch) — the button was designed for
   * model-proposed commands. Pass `false` for text whose author isn't the
   * model: `UserMessage.tsx` (the local user's own prompt, or a peer
   * session's text delivered via `SendMessage`) and `TranscriptViewer.tsx`'s
   * historic user-turn view both do. See `CodeBlock`'s `allowExecute` doc
   * comment for the concrete failure scenario this closes.
   */
  allowExecute?: boolean;
  /**
   * Render single newlines as hard line breaks (via `remark-breaks`) instead
   * of the CommonMark default of collapsing them into a space within a
   * paragraph. Assistant replies are model-generated markdown that already
   * uses blank lines between paragraphs, so the default suits them. User
   * prompts (Claude Code 2.1.234 parity — `UserMessage.tsx`) are plain text
   * the user typed expecting every line break preserved, exactly like the
   * `whitespace-pre-wrap` rendering this replaced — set `breaks` there so a
   * multi-line prompt without blank lines doesn't get visually squashed into
   * one paragraph.
   */
  breaks?: boolean;
  /**
   * CC 2.1.301 — typeset LaTeX math (`$$…$$`, `\[…\]`, `$…$`, `\(…\)`) with
   * KaTeX. Off by default; on for Claude's own output (assistant text,
   * subagent output, plans, the transcript viewer's assistant rows). The
   * upstream entry scopes it to "Claude's responses", so a user's prompt
   * keeps its dollars as typed.
   */
  math?: boolean;
  /**
   * CC 2.1.326 — keep a `*` between two letters, digits, `/` or `.` as typed
   * (`2*3*4`, `src/**` + `/*.ts`) instead of reading it as emphasis. For the
   * user's own prompt (`UserMessage.tsx`, `TranscriptViewer.tsx`); see
   * `lib/shared/user-asterisks.ts`.
   */
  literalAsterisks?: boolean;
}) {
  // Memoized on `allowExecute` (not recreated every render) so ReactMarkdown
  // sees a stable `components.code` identity across re-renders with the same
  // flag — matches the pre-existing single-static-object behavior for every
  // caller that doesn't touch `allowExecute` at all (the default `true`
  // resolves to one memoized object per component instance, same as before).
  const componentsForRender = useMemo<Components>(
    () => ({ ...baseComponents, code: makeCodeComponent(allowExecute) }),
    [allowExecute],
  );
  // CC 2.1.290 — a linear pre-scan, memoized on the text because a streaming
  // bubble re-renders on every delta. Past the cap, the parser would overflow
  // the stack (quotes) or stall the tab (lists), so render plain text instead.
  const tooDeep = useMemo(() => isMarkdownTooDeep(children), [children]);
  // CC 2.1.328 — "Fixed markdown rendering freezing on some very long or
  // malformed input". A paragraph dense with `*`/`_`, a huge table delimiter
  // row or thousands of table cells make the parser super-linear too.
  const tooCostly = useMemo(() => !tooDeep && isMarkdownTooCostly(children), [children, tooDeep]);
  // CC 2.1.319 — many unclosed `$$$…` fences make the math parser
  // super-linear on every streaming delta; render that message without math.
  const dollarRunsOk = useMemo(() => !math || !hasPathologicalDollarRuns(children), [children, math]);
  const mathOn = math && dollarRunsOk;
  // CC 2.1.311 — keep a lone `\` in `"\"` / `(\)` / `[\]` visible (CommonMark
  // would read it as an escape). Runs before the math pass, which keeps the
  // doubled backslash as a pair.
  // CC 2.1.346 — keep the underscores of file names and paths (`__init__.py`,
  // `src/__tests__/a.ts`) instead of reading them as strong emphasis, for
  // every caller. Runs last: the backslashes it inserts are never seen (and
  // doubled) by the lone-backslash pass, and the math pass has already turned
  // every formula into a `$$…$$` span it skips.
  const source = useMemo(() => {
    const kept = preserveLoneBackslashes(literalAsterisks ? keepLiteralAsterisks(children) : children);
    return keepLiteralUnderscores(mathOn ? normalizeMathDelimiters(kept) : kept, { math: mathOn });
  }, [children, mathOn, literalAsterisks]);
  const remarkPlugins = useMemo(() => {
    // CC 2.1.329 — "Fixed a single tilde drawing strikethrough, e.g. in
    // '3~5 days … 7~10 days'". remark-gfm's default `singleTilde: true` struck
    // through everything between two lone tildes; `~~text~~` still works.
    const plugins: NonNullable<Parameters<typeof ReactMarkdown>[0]["remarkPlugins"]> = [
      [remarkGfm, { singleTilde: false }],
      // CC 2.1.353 — end an autolink at its port when CJK text follows it
      // (`http://localhost:3000で動いています`); must run after remark-gfm.
      remarkCjkUrlBoundary,
    ];
    if (breaks) plugins.push(remarkBreaks);
    if (mathOn) plugins.push(REMARK_MATH);
    return plugins;
  }, [breaks, mathOn]);
  if (tooDeep) {
    return (
      <PlainMarkdownFallback
        text={children}
        note="Shown as plain text: this message nests lists or quotes too deeply to format."
      />
    );
  }
  if (tooCostly) {
    return (
      <PlainMarkdownFallback
        text={children}
        note="Shown as plain text: this message is too long and irregular to format quickly."
      />
    );
  }
  return (
    <MarkdownErrorBoundary text={children}>
      <ReactMarkdown
        remarkPlugins={remarkPlugins}
        rehypePlugins={mathOn ? (REHYPE_MATH as unknown as NonNullable<Parameters<typeof ReactMarkdown>[0]["rehypePlugins"]>) : undefined}
        components={componentsForRender}
        urlTransform={chatUrlTransform}
      >
        {source}
      </ReactMarkdown>
    </MarkdownErrorBoundary>
  );
});
