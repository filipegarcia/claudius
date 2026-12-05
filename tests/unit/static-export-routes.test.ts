import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { createElement, Fragment, isValidElement, type ReactElement, type ReactNode } from "react";
import { usePathname } from "next/navigation";
import { defaultConfig } from "next/dist/server/config-shared";
import { afterEach, beforeAll, describe, expect, test, vi } from "vitest";
import { RemountOnSegment } from "@/components/nav/RemountOnSegment";
import { WorkspaceIdGuard } from "@/components/nav/WorkspaceRedirects";
import {
  checkExport,
  exportBuildEnv,
  exportPages,
  PLACEHOLDERS,
  retireNextDir,
} from "../../scripts/build-static-export.mjs";

/**
 * The static export's route files (rust/TODO.md N04), checked without a
 * build: which files each kind of build routes, the placeholder layouts of
 * the dynamic segments, and the page files the export should write against
 * N05's fixture (`claudius_server::static_ui`'s expectations).
 */

// next.config.ts runs two scripts when it loads; keep the test off them.
const execFileSync = vi.hoisted(() => vi.fn(() => Buffer.from("0\n")));
vi.mock("node:child_process", async (importOriginal) => ({
  ...(await importOriginal<typeof import("node:child_process")>()),
  execFileSync,
}));
vi.mock("next/navigation", async (importOriginal) => ({
  ...(await importOriginal<typeof import("next/navigation")>()),
  usePathname: vi.fn(),
}));

const ROOT = join(__dirname, "../..");
const APP = join(ROOT, "app");
const FIXTURE = join(ROOT, "rust/crates/claudius-server/tests/fixtures/static-export");

/** The export build's `pageExtensions`, from next.config.ts with the switch on. */
let exportExts: string[] = [];
beforeAll(async () => {
  // CLAUDIUS_PACKAGED leaks into shells inside the desktop app, and the
  // config refuses it next to the switch.
  const keys = ["CLAUDIUS_STATIC_EXPORT", "CLAUDIUS_PACKAGED"] as const;
  const saved = keys.map((k) => process.env[k]);
  delete process.env.CLAUDIUS_PACKAGED;
  process.env.CLAUDIUS_STATIC_EXPORT = "1";
  try {
    // The first load of the config in this file (no resetModules: the layouts
    // below must share the component modules imported above).
    exportExts = (await import("../../next.config")).default.pageExtensions ?? [];
  } finally {
    keys.forEach((k, i) => {
      if (saved[i] === undefined) delete process.env[k];
      else process.env[k] = saved[i];
    });
  }
});
const normalExts: readonly string[] = defaultConfig.pageExtensions;

/** The App Router's file conventions that make a route file. */
const SPECIAL = new Set([
  "page",
  "layout",
  "route",
  "template",
  "loading",
  "error",
  "global-error",
  "not-found",
  "default",
  "forbidden",
  "unauthorized",
]);
/** The project-root files Next finds through `pageExtensions`. */
const ROOT_SPECIAL = new Set(["proxy", "middleware", "instrumentation", "instrumentation-client"]);

/** A file name split the way Turbopack does it (at the first dot). */
function stemAndExt(name: string): [string, string] | null {
  const dot = name.indexOf(".");
  return dot < 0 ? null : [name.slice(0, dot), name.slice(dot + 1)];
}

/**
 * What a build with these `pageExtensions` routes: each convention slot
 * (`app/<dir>/<stem>`, or a root file's stem) and the files that claim it.
 */
function routed(exts: readonly string[]): Map<string, string[]> {
  const slots = new Map<string, string[]>();
  const claim = (slot: string, file: string) => slots.set(slot, [...(slots.get(slot) ?? []), file]);
  for (const e of readdirSync(ROOT, { withFileTypes: true })) {
    const split = e.isFile() ? stemAndExt(e.name) : null;
    if (split && ROOT_SPECIAL.has(split[0]) && exts.includes(split[1])) claim(split[0], e.name);
  }
  const walk = (dir: string) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, e.name);
      if (e.isDirectory()) {
        walk(path);
        continue;
      }
      const split = stemAndExt(e.name);
      if (!split || e.name.endsWith(".d.ts")) continue;
      const [stem, ext] = split;
      if (SPECIAL.has(stem) && exts.includes(ext)) {
        claim(relative(ROOT, join(dir, stem)), relative(ROOT, path));
      }
    }
  };
  walk(APP);
  return slots;
}

/** The dynamic segments, their placeholder and the URL segment their export layout keys on. */
const SEGMENTS: Record<string, { param: string; value: string | string[]; remountAt: number | null }> = {
  "[workspaceId]": { param: "workspaceId", value: "__ws__", remountAt: 0 },
  "[workspaceId]/sessions/[id]": { param: "id", value: "__sid__", remountAt: 2 },
  "customize/[id]": { param: "id", value: "__cust__", remountAt: 1 },
  "sessions/[[...rest]]": { param: "rest", value: [], remountAt: null },
  "dev/[[...rest]]": { param: "rest", value: [], remountAt: null },
};

/** Directories under `app/` (outside `api/`) whose name is a dynamic segment. */
function dynamicDirs(): string[] {
  const found: string[] = [];
  const walk = (parts: string[]) => {
    for (const e of readdirSync(join(APP, ...parts), { withFileTypes: true })) {
      if (!e.isDirectory() || (parts.length === 0 && e.name === "api")) continue;
      const next = [...parts, e.name];
      if (e.name.startsWith("[")) found.push(next.join("/"));
      walk(next);
    }
  };
  walk([]);
  return found.sort();
}

type LayoutModule = {
  default: (props: { children: ReactNode }) => ReactNode;
  generateStaticParams: () => unknown;
  dynamicParams: unknown;
};
const loadLayout = async (dir: string, file: string): Promise<LayoutModule> =>
  (await import(join(APP, dir, file))) as LayoutModule;

describe("which route files each build sees", () => {
  test("the switch picks the export extensions", () => {
    expect(exportExts).toEqual(["export.tsx", "tsx"]);
    expect(normalExts).toEqual(["tsx", "ts", "jsx", "js"]);
  });

  test("no convention slot has two files, in either build", () => {
    for (const exts of [normalExts, exportExts]) {
      const doubled = [...routed(exts)].filter(([, files]) => files.length > 1);
      expect(doubled).toEqual([]);
    }
  });

  test("a normal build never sees an .export.tsx file, and still has its handlers, proxy and instrumentation", () => {
    const normal = routed(normalExts);
    const files = [...normal.values()].flat();
    expect(files.filter((f) => f.endsWith(".export.tsx"))).toEqual([]);
    // (proxy.ts goes once Next no longer runs without Rust in front: T03.)
    for (const file of ["proxy.ts", "instrumentation.ts"]) {
      if (existsSync(join(ROOT, file))) expect(normal.get(file.replace(/\.ts$/, ""))).toEqual([file]);
    }
    expect(files.filter((f) => f.startsWith("app/api/") && f.endsWith("/route.ts")).length).toBeGreaterThan(100);
    expect(normal.get("app/[workspaceId]/layout")).toEqual(["app/[workspaceId]/layout.ts"]);
  });

  test("the export build drops every route handler, proxy.ts and instrumentation.ts", () => {
    const exp = routed(exportExts);
    const slots = [...exp.keys()];
    expect(slots.filter((s) => s.endsWith("/route"))).toEqual([]);
    expect(slots.filter((s) => ROOT_SPECIAL.has(s))).toEqual([]);
    expect(slots.filter((s) => s.startsWith("app/api/"))).toEqual([]);
  });

  test("the export build has every page the normal build has, from the same file", () => {
    const pages = (m: Map<string, string[]>) =>
      [...m].filter(([slot]) => slot.endsWith("/page")).sort(([a], [b]) => (a < b ? -1 : 1));
    const normalPages = pages(routed(normalExts));
    expect(normalPages.length).toBeGreaterThan(60);
    expect(pages(routed(exportExts))).toEqual(normalPages);
  });

  test("the export build's other files are the normal ones plus the placeholder layouts", () => {
    const normal = routed(normalExts);
    const exp = routed(exportExts);
    const layouts = Object.keys(SEGMENTS).map((dir) => `app/${dir}/layout`);
    for (const [slot, files] of exp) {
      if (layouts.includes(slot)) {
        expect(files).toEqual([`${slot}.export.tsx`]);
      } else {
        expect(normal.get(slot), slot).toEqual(files);
      }
    }
    for (const [slot, files] of normal) {
      if (slot.endsWith("/route") || ROOT_SPECIAL.has(slot)) continue;
      expect(exp.has(slot), `${slot} (${files.join(", ")})`).toBe(true);
    }
    // Only the [workspaceId] segment has a layout of its own in a normal build.
    expect(layouts.filter((l) => normal.has(l))).toEqual(["app/[workspaceId]/layout"]);
  });
});

describe("the dynamic segments' placeholder layouts", () => {
  test("every dynamic segment has one, and the build script, the layouts and static_ui.rs agree", () => {
    expect(dynamicDirs()).toEqual(Object.keys(SEGMENTS).sort());
    const expected = Object.fromEntries(
      Object.entries(SEGMENTS).map(([dir, s]) => [dir, Array.isArray(s.value) ? "" : s.value]),
    );
    expect({ ...PLACEHOLDERS }).toEqual(expected);
    // The Rust side's names for the same placeholders (claudius_server::static_ui).
    const rs = readFileSync(join(ROOT, "rust/crates/claudius-server/src/static_ui.rs"), "utf8");
    const rustConst = (name: string) => new RegExp(`^pub const ${name}: &str = "([^"]*)";$`, "m").exec(rs)?.[1];
    expect([rustConst("WS"), rustConst("SID"), rustConst("CUST")]).toEqual(["__ws__", "__sid__", "__cust__"]);
  });

  test.each(Object.entries(SEGMENTS))("%s: generateStaticParams gives the placeholder; dynamicParams = false", async (dir, s) => {
    const mod = await loadLayout(dir, "layout.export.tsx");
    expect(await mod.generateStaticParams()).toEqual([{ [s.param]: s.value }]);
    expect(mod.dynamicParams).toBe(false);
    // Next reads segment config from the source too: a literal, in a server file.
    const src = readFileSync(join(APP, dir, "layout.export.tsx"), "utf8");
    expect(src).toMatch(/^export const dynamicParams = false;$/m);
    expect(src).toMatch(/^export function generateStaticParams\(\) \{$/m);
    expect(src).not.toMatch(/^["']use client["']/m);
  });

  test.each(Object.entries(SEGMENTS))("%s: the export layout renders what the normal build does", async (dir, s) => {
    const mod = await loadLayout(dir, "layout.export.tsx");
    const child = createElement("main", { id: "child" });
    const out = mod.default({ children: child });
    if (s.remountAt === null) {
      expect(out).toBe(child);
      return;
    }
    expect(isValidElement(out)).toBe(true);
    const el = out as ReactElement<{ index: number; children: ReactNode }>;
    expect(el.type).toBe(RemountOnSegment);
    expect(el.props.index).toBe(s.remountAt);
    if (dir === "[workspaceId]") {
      // The same guard the normal build's layout.ts renders.
      const normal = (await loadLayout(dir, "layout.ts")).default({ children: child }) as ReactElement<{
        children: ReactNode;
      }>;
      expect(normal.type).toBe(WorkspaceIdGuard);
      expect(normal.props.children).toBe(child);
      const inner = el.props.children as ReactElement<{ children: ReactNode }>;
      expect(inner.type).toBe(WorkspaceIdGuard);
      expect(inner.props.children).toBe(child);
    } else {
      expect(el.props.children).toBe(child);
    }
  });
});

describe("RemountOnSegment", () => {
  const at = (pathname: string, index: number) => {
    vi.mocked(usePathname).mockReturnValue(pathname);
    const el = RemountOnSegment({ index, children: "x" }) as ReactElement<{ children: ReactNode }>;
    expect(el.type).toBe(Fragment);
    expect(el.props.children).toBe("x");
    return el.key;
  };

  test("keys the subtree by the URL's segment, as Next keys a dynamic segment by its value", () => {
    expect(at("/wks_0123456789ab/sessions/sess-a", 2)).toBe("sess-a");
    expect(at("/wks_0123456789ab/sessions/sess-b", 2)).toBe("sess-b");
    expect(at("/wks_0123456789ab/git", 0)).toBe("wks_0123456789ab");
    expect(at("/wks_0123456789ab/mcp", 0)).toBe("wks_0123456789ab");
    expect(at("/customize/cust_abc", 1)).toBe(at("/customize/cust_abc/chat", 1));
    expect(at("/customize/cust_abc", 1)).not.toBe(at("/customize/cust_def", 1));
    // The form useParams() reports (lib/shared/route-params.ts): two spellings
    // of one id are one key, as they are one param to Next.
    expect(at("/wks_0123456789ab/sessions/a%20b", 2)).toBe("a%20b");
    expect(at("/wks_0123456789ab/sessions/a%2fb", 2)).toBe(at("/wks_0123456789ab/sessions/a%2Fb", 2));
    expect(at("/wks_0123456789ab/sessions/a~b", 2)).toBe(at("/wks_0123456789ab/sessions/a%7Eb", 2));
    expect(at("/", 2)).toBe("");
  });
});

describe("the export's page files", () => {
  const html = (dir: string) => {
    const out: string[] = [];
    const walk = (d: string) => {
      for (const e of readdirSync(d, { withFileTypes: true })) {
        if (e.isDirectory()) walk(join(d, e.name));
        else if (e.name.endsWith(".html") || e.name.endsWith(".txt")) out.push(relative(dir, join(d, e.name)));
      }
    };
    walk(dir);
    return out;
  };

  test("app/ maps onto N05's placeholder names, with no problem", () => {
    const { pages, problems } = exportPages(APP);
    expect(problems).toEqual([]);
    const names = pages.map((p) => p.html);
    expect(names).toEqual(expect.arrayContaining([
      "index.html",
      "__ws__.html",
      "__ws__/git/file.html",
      "__ws__/sessions.html",
      "__ws__/sessions/__sid__.html",
      "customize/__cust__.html",
      "customize/__cust__/chat.html",
      "customize/settings.html",
      "sessions.html",
      "dev.html",
      "welcome.html",
    ]));
    expect(names.filter((n) => /[[\]]/.test(n))).toEqual([]);
    expect(pages.every((p) => p.txt === p.html.replace(/\.html$/, ".txt"))).toBe(true);
  });

  test("every page file in N05's fixture is one the export writes", () => {
    const { pages } = exportPages(APP);
    const expected = new Set(pages.flatMap((p) => [p.html, p.txt]));
    // Next's own not-found page, not one of app/'s pages.
    const nextOwn = new Set(["404.html", "_not-found.html", "_not-found.txt"]);
    const fixture = html(FIXTURE).filter((n) => !n.split("/").pop()!.startsWith("__next.") && !nextOwn.has(n));
    expect(fixture.length).toBeGreaterThan(30);
    expect(fixture.filter((n) => !expected.has(n))).toEqual([]);
  });

  test("a dynamic segment with no placeholder is a problem; private folders and route groups are not pages", () => {
    const app = mkdtempSync(join(tmpdir(), "n04-app-"));
    try {
      for (const d of ["foo/[bar]", "_private", "(group)/x", "api/y", "[workspaceId]/z"]) {
        mkdirSync(join(app, d), { recursive: true });
        writeFileSync(join(app, d, "page.tsx"), "");
      }
      writeFileSync(join(app, "(group)/x/page.ts"), "");
      const { pages, problems } = exportPages(app);
      expect(pages.map((p) => p.html)).toEqual(["__ws__/z.html", "x.html"]);
      expect(problems).toHaveLength(1);
      expect(problems[0]).toMatch(/^app\/foo\/\[bar\]: a dynamic segment with no placeholder/);
    } finally {
      rmSync(app, { recursive: true, force: true });
    }
  });
});

describe("checkExport (the build script's check of out/)", () => {
  let out = "";
  afterEach(() => {
    if (out) rmSync(out, { recursive: true, force: true });
    out = "";
  });
  const write = (name: string) => {
    mkdirSync(join(out, name, ".."), { recursive: true });
    writeFileSync(join(out, name), "x");
  };
  /** A complete export of app/, as the build would write it. */
  const fullExport = () => {
    out = mkdtempSync(join(tmpdir(), "n04-out-"));
    for (const p of exportPages(APP).pages) {
      write(p.html);
      write(p.txt);
    }
    write("404.html");
    write("_next/static/chunks/app/[workspaceId]/page-0123.js");
  };

  test("passes a complete export", () => {
    fullExport();
    expect(checkExport(out, APP)).toEqual([]);
  });

  test.each([
    ["a missing placeholder page", () => rmSync(join(out, "__ws__/sessions/__sid__.html")), /__sid__\.html is missing/],
    ["a missing payload", () => rmSync(join(out, "customize/__cust__/chat.txt")), /chat\.txt is missing/],
    ["no 404.html", () => rmSync(join(out, "404.html")), /404\.html is missing/],
    ["a route handler", () => write("api/health"), /api\/health: a route handler/],
    ["an unexpanded segment", () => write("[workspaceId].html"), /\[workspaceId\]\.html: an unexpanded/],
  ])("flags %s", (_what, spoil, problem) => {
    fullExport();
    spoil();
    const problems = checkExport(out, APP);
    expect(problems).toHaveLength(1);
    expect(problems[0]).toMatch(problem);
  });

  test("flags a missing folder", () => {
    expect(checkExport(join(tmpdir(), "n04-no-such-dir"), APP)).toEqual([
      `${join(tmpdir(), "n04-no-such-dir")}: no export folder`,
    ]);
  });
});

describe("the build script's environment and clean-up", () => {
  test("runs next build with the switch on, in production, with no NEXT_DIST_DIR", () => {
    const env: Record<string, string> = { PATH: "/bin", NEXT_DIST_DIR: ".next-e2e", NODE_ENV: "development" };
    expect(exportBuildEnv(env)).toEqual({ PATH: "/bin", CLAUDIUS_STATIC_EXPORT: "1", NODE_ENV: "production" });
    // The caller's object is left as it was.
    expect(env.NEXT_DIST_DIR).toBe(".next-e2e");
  });

  test("clears the export build out of .next/, keeping what Next's own clean keeps", () => {
    const next = mkdtempSync(join(tmpdir(), "n04-next-"));
    try {
      for (const d of ["cache/fetch", "dev/types", "server/app", "static/chunks", "types", "trace", "diagnostics"]) {
        mkdirSync(join(next, d), { recursive: true });
      }
      for (const f of ["BUILD_ID", "prerender-manifest.json", "lock", "cache/fetch/x", "dev/types/y"]) {
        writeFileSync(join(next, f), "x");
      }
      expect(retireNextDir(next)).toEqual(["BUILD_ID", "prerender-manifest.json", "server", "static", "types"]);
      expect(readdirSync(next).sort()).toEqual(["cache", "dev", "diagnostics", "lock", "trace"]);
      expect(readdirSync(join(next, "cache/fetch"))).toEqual(["x"]);
      expect(readdirSync(join(next, "dev/types"))).toEqual(["y"]);
      expect(retireNextDir(join(next, "no-such-dir"))).toEqual([]);
    } finally {
      rmSync(next, { recursive: true, force: true });
    }
  });
});
