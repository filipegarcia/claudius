import { afterEach, describe, expect, test, vi } from "vitest";

// PACKAGED_SLOWDOWN doubles the packaged-smoke time budgets only for the x64
// app on an Apple-silicon host (Rosetta), where a cold boot on a slow runner
// outran the native 150 s test budget (v0.3.337.2). It's evaluated at import,
// so each case stubs the host and re-imports the module.

const realPlatform = process.platform;
const realArch = process.arch;

function stubHost(platform: string, arch: string) {
  Object.defineProperty(process, "platform", { value: platform, configurable: true });
  Object.defineProperty(process, "arch", { value: arch, configurable: true });
}

async function slowdownFor(platform: string, arch: string, packagedArch: string | undefined) {
  stubHost(platform, arch);
  vi.stubEnv("CLAUDIUS_PACKAGED_ARCH", packagedArch);
  vi.resetModules();
  const mod = await import("../electron-packaged/launch");
  return mod.PACKAGED_SLOWDOWN;
}

describe("PACKAGED_SLOWDOWN", () => {
  afterEach(() => {
    stubHost(realPlatform, realArch);
    vi.unstubAllEnvs();
    vi.resetModules();
  });

  test("x64 app on an Apple-silicon Mac (Rosetta) gets double the budget", async () => {
    expect(await slowdownFor("darwin", "arm64", "x64")).toBe(2);
  });

  test("native arm64 app on Apple silicon keeps the normal budget", async () => {
    expect(await slowdownFor("darwin", "arm64", "arm64")).toBe(1);
  });

  test("x64 app on an Intel Mac (no Rosetta) keeps the normal budget", async () => {
    expect(await slowdownFor("darwin", "x64", "x64")).toBe(1);
  });

  test("Linux AppImage smoke keeps the normal budget", async () => {
    expect(await slowdownFor("linux", "x64", undefined)).toBe(1);
  });
});
