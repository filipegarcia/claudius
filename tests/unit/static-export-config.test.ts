import type { NextConfig } from "next";
import { afterEach, describe, expect, test, vi } from "vitest";

/**
 * next.config.ts with and without the static-export switch (rust/TODO.md
 * N04). Without CLAUDIUS_STATIC_EXPORT=1 the config must be what it always
 * was (`bun run build` / `dev`, the packaged standalone build, the e2e
 * servers); with it, an `output: "export"` build into `out/` that sees only
 * the `.tsx` / `.export.tsx` route files.
 */

// Loading the config runs two scripts (the release counter, the release
// notes); keep the test off them and off the repo's `public/`.
const execFileSync = vi.hoisted(() => vi.fn(() => Buffer.from("7\n")));
vi.mock("node:child_process", () => ({ execFileSync }));

const ENV_KEYS = [
  "CLAUDIUS_STATIC_EXPORT",
  "CLAUDIUS_PACKAGED",
  "NEXT_DIST_DIR",
  "NEXT_PUBLIC_CLAUDIUS_RELEASE",
  "NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL",
] as const;
const saved: Record<string, string | undefined> = {};
for (const k of ENV_KEYS) saved[k] = process.env[k];

afterEach(() => {
  for (const k of ENV_KEYS) {
    if (saved[k] === undefined) delete process.env[k];
    else process.env[k] = saved[k];
  }
});

/** A fresh evaluation of next.config.ts under exactly `env` (for its keys). */
async function loadConfig(env: Record<string, string> = {}): Promise<NextConfig> {
  for (const k of ENV_KEYS) delete process.env[k];
  Object.assign(process.env, env);
  vi.resetModules();
  return (await import("../../next.config")).default;
}

/** The keys the config had before N04, in order. */
const NORMAL_KEYS = ["distDir", "allowedDevOrigins", "devIndicators", "outputFileTracingExcludes", "env"];

describe("next.config.ts without CLAUDIUS_STATIC_EXPORT", () => {
  test("is the normal build's config", async () => {
    const c = await loadConfig();
    expect(Object.keys(c)).toEqual(NORMAL_KEYS);
    expect(c.distDir).toBe(".next");
    expect(c.output).toBeUndefined();
    expect(c.pageExtensions).toBeUndefined();
    expect(c.devIndicators).toEqual({ position: "bottom-right" });
    expect(c.env).toEqual({
      NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL: "https://chat.claudius.network",
      NEXT_PUBLIC_CLAUDIUS_RELEASE: "7",
    });
    // The mock, not the real scripts, answered.
    expect(execFileSync).toHaveBeenCalled();
  });

  test("keeps NEXT_DIST_DIR (the e2e servers' .next-e2e)", async () => {
    const c = await loadConfig({ NEXT_DIST_DIR: ".next-e2e" });
    expect(c.distDir).toBe(".next-e2e");
    expect(c.devIndicators).toBe(false);
    expect(c.output).toBeUndefined();
  });

  test("keeps the packaged standalone build", async () => {
    const c = await loadConfig({ CLAUDIUS_PACKAGED: "1" });
    expect(Object.keys(c)).toEqual([...NORMAL_KEYS.slice(0, 3), "output", ...NORMAL_KEYS.slice(3)]);
    expect(c.output).toBe("standalone");
    expect(c.pageExtensions).toBeUndefined();
  });

  test.each(["", "0", "true", "yes", " 1", "1 "])("treats %j as off (only \"1\" turns it on)", async (v) => {
    const off = await loadConfig();
    const c = await loadConfig({ CLAUDIUS_STATIC_EXPORT: v });
    expect(c).toEqual(off);
    expect(Object.keys(c)).toEqual(NORMAL_KEYS);
  });
});

describe("next.config.ts with CLAUDIUS_STATIC_EXPORT=1", () => {
  test("exports to out/ and routes only .tsx / .export.tsx files", async () => {
    const c = await loadConfig({ CLAUDIUS_STATIC_EXPORT: "1" });
    expect(c.output).toBe("export");
    expect(c.pageExtensions).toEqual(["export.tsx", "tsx"]);
    // N05's assumptions: the default trailingSlash, no basePath / assetPrefix.
    expect(c.trailingSlash).toBeUndefined();
    expect(c.basePath).toBeUndefined();
    expect(c.assetPrefix).toBeUndefined();
    // `.next` is what makes Next 16 write the export to `out/`.
    expect(c.distDir).toBe(".next");
    expect(Object.keys(c)[0]).toBe("distDir");
  });

  test.each([".next-e2e", "dist", "out"])("ignores NEXT_DIST_DIR=%s (the export still lands in out/)", async (d) => {
    const c = await loadConfig({ CLAUDIUS_STATIC_EXPORT: "1", NEXT_DIST_DIR: d });
    expect(c.distDir).toBe(".next");
    expect(c.output).toBe("export");
  });

  test("changes nothing but output, distDir and pageExtensions", async () => {
    const off = await loadConfig();
    const on = await loadConfig({ CLAUDIUS_STATIC_EXPORT: "1" });
    const { output, distDir, pageExtensions, ...rest } = on;
    expect({ output, distDir, pageExtensions }).toEqual({
      output: "export",
      distDir: ".next",
      pageExtensions: ["export.tsx", "tsx"],
    });
    const { distDir: offDistDir, ...offRest } = off;
    expect(offDistDir).toBe(".next");
    expect(rest).toEqual(offRest);
  });

  test("refuses to combine with the packaged standalone build", async () => {
    await expect(loadConfig({ CLAUDIUS_STATIC_EXPORT: "1", CLAUDIUS_PACKAGED: "1" })).rejects.toThrow(
      /CLAUDIUS_STATIC_EXPORT=1 and CLAUDIUS_PACKAGED=1 can't be combined/,
    );
  });
});
