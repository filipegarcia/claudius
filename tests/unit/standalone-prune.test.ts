import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { PRUNE_TOP_LEVEL, pruneOtherPlatforms, pruneStandalone } from "../../scripts/lib/standalone-prune.mjs";

// What `next build` leaves in `.next/standalone` when the tracer pulls in
// the whole project, reduced to one small file per entry.
const KEEP = [
  "server.js",
  "package.json",
  "next.config.ts",
  "tsconfig.json",
  "CLAUDE.md",
  "LICENSE",
  "bun.lock",
  "app/page.tsx",
  "lib/server/session.ts",
  "components/ui/button.tsx",
  "public/icon.svg",
  "scripts/claudius-release.mjs",
  "electron/main.ts",
  "node_modules/next/package.json",
  "node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64/claude",
  ".next/server/app/page.js",
  ".next/server/app/api/sessions/route.js",
  ".next/static/chunks/main.js",
  ".next/required-server-files.json",
];
const DROP = [
  ".git/objects/pack/pack-1.pack",
  ".git/HEAD",
  "rust/crates/claudius-core/src/lib.rs",
  "rust/crates/claudius-core/tests/fixtures/big.json",
  "docs/cc-parity/report.md",
  "tests/unit/a.test.ts",
  "site/screenshots/chat.png",
  "chat-server/index.ts",
  "test-results-e2e-full.log",
  "playwright.config.ts",
  "playwright.rust.config.ts",
  "vitest.config.ts",
];
const TRACES = [
  ".next/server/app/page.js.nft.json",
  ".next/server/app/api/sessions/route.js.nft.json",
  ".next/server/instrumentation.js.nft.json",
];

let dir: string;

function put(rel: string, body = "x") {
  const p = join(dir, rel);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, body);
}

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "standalone-prune-"));
  for (const rel of [...KEEP, ...DROP, ...TRACES]) put(rel);
});

afterEach(() => {
  rmSync(dir, { recursive: true, force: true });
});

describe("pruneStandalone", () => {
  test("drops repo files and trace lists, keeps the server and the source Customize copies", () => {
    put("rust/big.json", "y".repeat(1000));
    const lines: string[] = [];
    const out = pruneStandalone(dir, (l: string) => lines.push(l));

    for (const rel of KEEP) expect(existsSync(join(dir, rel)), rel).toBe(true);
    for (const rel of [...DROP, ...TRACES]) expect(existsSync(join(dir, rel)), rel).toBe(false);
    expect(out.removed).toEqual(
      expect.arrayContaining([".git", "rust", "docs", "tests", "site", "chat-server", "test-results-e2e-full.log"]),
    );
    expect(out.removed).not.toContain("app");
    expect(out.traceLists).toBe(3);
    // 1,000 bytes of rust/big.json plus one byte for every other dropped file.
    expect(out.bytes).toBe(1000 + DROP.length + TRACES.length);
    expect(lines.some((l) => l.startsWith("rust ("))).toBe(true);
    expect(lines.some((l) => l.startsWith("3 .nft.json trace lists"))).toBe(true);
  });

  test("is a no-op on an already pruned tree", () => {
    pruneStandalone(dir);
    const again = pruneStandalone(dir);
    expect(again).toEqual({ removed: [], traceLists: 0, bytes: 0 });
    for (const rel of KEEP) expect(existsSync(join(dir, rel)), rel).toBe(true);
  });

  test("removes a symlinked entry without touching its target", () => {
    rmSync(join(dir, "docs"), { recursive: true });
    const outside = mkdtempSync(join(tmpdir(), "standalone-prune-target-"));
    try {
      writeFileSync(join(outside, "keep.md"), "keep");
      symlinkSync(outside, join(dir, "docs"));
      pruneStandalone(dir);
      expect(existsSync(join(dir, "docs"))).toBe(false);
      expect(existsSync(join(outside, "keep.md"))).toBe(true);
    } finally {
      rmSync(outside, { recursive: true, force: true });
    }
  });

  test("only prunes top-level names, never a nested folder with the same name", () => {
    put("lib/server/rust/bridge.ts");
    put("app/docs/page.tsx");
    put("node_modules/some-pkg/tests/x.js");
    pruneStandalone(dir);
    expect(existsSync(join(dir, "lib/server/rust/bridge.ts"))).toBe(true);
    expect(existsSync(join(dir, "app/docs/page.tsx"))).toBe(true);
    expect(existsSync(join(dir, "node_modules/some-pkg/tests/x.js"))).toBe(true);
  });

  test("the list covers .git and rust/ as well as next.config.ts's excludes", () => {
    expect(PRUNE_TOP_LEVEL).toEqual(expect.arrayContaining([".git", "rust", "docs", "tests", "site"]));
  });
});

describe("pruneOtherPlatforms", () => {
  let dir: string;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "prune-platform-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  test("an Intel build made on Apple Silicon keeps only the Intel packages", () => {
    const keep = [
      "@anthropic-ai/claude-agent-sdk",
      "@anthropic-ai/claude-agent-sdk-darwin-x64",
      "@anthropic-ai/sdk",
      "@img/colour",
      "@img/sharp-darwin-x64",
    ];
    const drop = [
      "@anthropic-ai/claude-agent-sdk-darwin-arm64",
      "@anthropic-ai/claude-agent-sdk-linux-x64-musl",
      "@img/sharp-darwin-arm64",
      "@img/sharp-libvips-darwin-arm64",
      "@img/sharp-libvips-linuxmusl-x64",
    ];
    for (const name of [...keep, ...drop]) {
      mkdirSync(join(dir, "node_modules", name), { recursive: true });
      writeFileSync(join(dir, "node_modules", name, "file"), "1234");
    }
    const { removed, bytes } = pruneOtherPlatforms(dir, { os: "darwin", arch: "x64" });
    expect(removed).toEqual(drop);
    expect(bytes).toBe(4 * drop.length);
    for (const name of keep) expect(existsSync(join(dir, "node_modules", name))).toBe(true);
    for (const name of drop) expect(existsSync(join(dir, "node_modules", name))).toBe(false);
  });

  test("a tree without those packages is left alone", () => {
    expect(pruneOtherPlatforms(dir, { os: "darwin", arch: "x64" })).toEqual({ removed: [], bytes: 0 });
  });
});
