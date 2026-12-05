import { constants as fsc, promises as fs } from "node:fs";
import { isAbsolute, normalize, relative, resolve, sep } from "node:path";
import { resolveWorkspaceRoot } from "@/lib/server/workspace-roots";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

/**
 * Path-based file server for the HTML preview iframes.
 *
 * GET /api/workspaces/:id/files/preview/site/index.html
 *   → serves site/index.html from the workspace root
 *
 * GET /api/workspaces/:id/files/preview/site/style.css
 *   → serves site/style.css
 *
 * Using a real URL path (rather than `?path=` query + srcdoc) means the
 * browser resolves relative URLs naturally: a CSS `href="style.css"` inside
 * index.html resolves to `.../preview/site/style.css` without any rewriting.
 *
 * Path safety: same resolve()+startsWith() pattern as the sibling route.ts,
 * per CLAUDE.md js/path-injection rules — inline check, no helpers.
 */

const MIME: Record<string, string> = {
  html: "text/html; charset=utf-8",
  htm: "text/html; charset=utf-8",
  css: "text/css; charset=utf-8",
  js: "text/javascript; charset=utf-8",
  mjs: "text/javascript; charset=utf-8",
  cjs: "text/javascript; charset=utf-8",
  json: "application/json; charset=utf-8",
  jsonc: "application/json; charset=utf-8",
  svg: "image/svg+xml",
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  avif: "image/avif",
  ico: "image/x-icon",
  bmp: "image/bmp",
  woff: "font/woff",
  woff2: "font/woff2",
  ttf: "font/ttf",
  otf: "font/otf",
  txt: "text/plain; charset=utf-8",
  xml: "application/xml; charset=utf-8",
};

/** Same cap as the CLI's Read tool for image sources (CC 2.1.302). */
const MAX_PREVIEW_BYTES = 128 * 1024 * 1024;

function inside(root: string, target: string): boolean {
  const r = relative(root, target);
  if (r === "") return true;
  return !r.startsWith("..") && !isAbsolute(r);
}

export async function GET(
  _req: Request,
  ctx: { params: Promise<{ id: string; path: string[] }> },
) {
  const { id, path: segments } = await ctx.params;

  const resolved = await resolveWorkspaceRoot(id, null);
  if (!resolved) {
    return new Response("workspace not found", { status: 404 });
  }

  // segments is the [...path] catch-all — join to a relative path string
  const relPath = segments.join("/");
  const root = resolved.root.absPath;

  // Resolve strictly inside workspace root (CLAUDE.md path-injection rule).
  const rel = normalize(relPath).replace(/^\/+/, "");
  const target = resolve(root, rel);
  if (!target.startsWith(root + sep)) {
    return new Response("path escapes workspace root", { status: 403 });
  }
  if (!inside(root, target)) {
    return new Response("path escapes workspace root", { status: 403 });
  }

  // CC 2.1.302 parity — "Fixed the Read tool loading an image file of any
  // size, or a pipe or device named like an image, entirely into memory;
  // image sources over 128 MB are now refused". This route had the same
  // shape: `readFile` on whatever the path named, so a FIFO called `x.png`
  // hung the request and a huge asset was buffered whole. Stat first; only
  // regular files, and nothing over the same 128 MB cap. Check and read
  // through ONE handle so the file can't be swapped for a pipe (or grow)
  // between the check and the read; O_NONBLOCK keeps opening a FIFO from
  // blocking until a writer appears.
  let fh: import("node:fs/promises").FileHandle;
  try {
    fh = await fs.open(target, fsc.O_RDONLY | fsc.O_NONBLOCK);
  } catch {
    return new Response("not found", { status: 404 });
  }
  let content: Buffer;
  try {
    const stat = await fh.stat();
    if (!stat.isFile()) {
      return new Response("not a file", { status: 404 });
    }
    if (stat.size > MAX_PREVIEW_BYTES) {
      return new Response("file too large to preview (>128 MB)", { status: 413 });
    }
    content = await fh.readFile();
  } catch {
    return new Response("not found", { status: 404 });
  } finally {
    await fh.close().catch(() => {});
  }

  const ext = relPath.split(".").pop()?.toLowerCase() ?? "";
  const contentType = MIME[ext] ?? "application/octet-stream";

  // A view over exactly the file's bytes. `content.buffer` alone is the whole
  // ArrayBuffer behind the Buffer: for an empty file, Node's 64 KiB scratch
  // chunk, so the body was uninitialized process memory (T08b).
  const body = new Uint8Array(content.buffer as ArrayBuffer, content.byteOffset, content.byteLength);
  return new Response(new Blob([body], { type: contentType }), {
    headers: {
      // Content-Type is set via Blob; repeat here so it's explicit in headers.
      "Content-Type": contentType,
      // No caching — preview files change as the user edits
      "Cache-Control": "private, no-store",
    },
  });
}
