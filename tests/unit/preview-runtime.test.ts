/**
 * The Node and Bun a packaged app downloads for its first Customize preview
 * (lib/server/preview-runtime.ts, N16): off unless the desktop app turns it
 * on, never unpacked before the pinned SHA-256 matches, no leftovers.
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import pins from "@/lib/server/preview-runtime.json";
import {
  downloadedRuntime,
  ensurePreviewRuntime,
  installRuntime,
  previewRuntimePin,
  type RuntimePin,
} from "@/lib/server/preview-runtime";

let dir: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "preview-runtime-"));
});
afterEach(() => {
  vi.unstubAllEnvs();
  rmSync(dir, { recursive: true, force: true });
});

test("off by default: nothing is looked up or downloaded", async () => {
  vi.stubEnv("CLAUDIUS_PREVIEW_RUNTIME", "");
  expect(previewRuntimePin("node")).toBeNull();
  expect(downloadedRuntime("bun")).toBeNull();
  expect(await ensurePreviewRuntime("node")).toBeNull();
});

test("both Mac architectures are pinned", () => {
  for (const arch of ["darwin-arm64", "darwin-x64"] as const) {
    for (const tool of ["node", "bun"] as const) {
      const p = pins[arch][tool];
      expect(p.url).toMatch(/^https:\/\//);
      expect(p.url).toContain(p.version);
      expect(p.sha256).toMatch(/^[0-9a-f]{64}$/);
    }
  }
});

describe.skipIf(process.platform !== "darwin")("installRuntime", () => {
  let root: string;
  let pin: RuntimePin;
  beforeEach(() => {
    mkdirSync(join(dir, "pkg/bin"), { recursive: true });
    writeFileSync(join(dir, "pkg/bin/tool"), "#!/bin/sh\necho hi\n");
    const tgz = join(dir, "a.tgz");
    execFileSync("/usr/bin/tar", ["-czf", tgz, "-C", dir, "pkg"]);
    root = join(dir, "rt");
    pin = {
      version: "1.2.3",
      url: `file://${tgz}`,
      sha256: createHash("sha256").update(readFileSync(tgz)).digest("hex"),
      member: "pkg/bin/tool",
    };
  });

  test("two callers share one download, and the binary runs", async () => {
    const [a, b] = await Promise.all([
      installRuntime(root, "node", pin),
      installRuntime(root, "node", pin),
    ]);
    expect(a).toBe(join(root, "node-1.2.3", "node"));
    expect(b).toBe(a);
    expect(execFileSync(a).toString()).toBe("hi\n");
    // A later install that loses the race keeps what's there.
    await installRuntime(root, "node", pin);
    expect(readdirSync(root)).toEqual(["node-1.2.3"]);
  });

  test("a different file is refused, a failed download explained", async () => {
    await expect(installRuntime(root, "node", { ...pin, sha256: "0".repeat(64) })).rejects.toThrow(
      "is not the expected file",
    );
    await expect(
      installRuntime(root, "bun", { ...pin, url: "file:///nope/x.tgz" }),
    ).rejects.toThrow(/^could not download bun 1\.2\.3/);
    expect(readdirSync(root)).toEqual([]);
  });
});
