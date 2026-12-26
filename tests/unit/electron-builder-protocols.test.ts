/**
 * U18b2 — the packaged app declares the `claudius://` scheme.
 *
 * `electron/ipc/deep-links.ts` calls `app.setAsDefaultProtocolClient`, but on
 * macOS that only takes effect for a scheme the bundle's Info.plist declares
 * (`CFBundleURLTypes`), and electron-builder writes that from the top-level
 * `protocols` entry of `electron-builder.yml`. Without it the packaged app
 * never receives `claudius://` links. This pins the entry, and that it names
 * the scheme deep-links.ts registers. (Whether a packaged build then opens
 * `claudius://…` is checked on a release build, not here.)
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, test, vi } from "vitest";
import yaml from "yaml";

vi.mock("electron", () => ({ app: {}, BrowserWindow: class {} }));

import { PROTOCOL } from "@/electron/ipc/deep-links";

type Protocol = { name?: unknown; schemes?: unknown; role?: unknown };

function builderConfig(): { protocols?: unknown } {
  const file = resolve(__dirname, "../../electron-builder.yml");
  return yaml.parse(readFileSync(file, "utf8")) as { protocols?: unknown };
}

describe("electron-builder.yml protocols", () => {
  test("declares the claudius scheme at the top level", () => {
    const { protocols } = builderConfig();
    const list: Protocol[] = Array.isArray(protocols) ? protocols : protocols ? [protocols as Protocol] : [];
    const claudius = list.find(
      (p) => Array.isArray(p.schemes) && (p.schemes as unknown[]).includes("claudius"),
    );
    expect(claudius, "a protocols entry with schemes: [claudius]").toBeDefined();
    expect(claudius?.name).toBe("Claudius");
  });

  test("the declared scheme is the one deep-links.ts registers", () => {
    expect(PROTOCOL).toBe("claudius");
    const { protocols } = builderConfig();
    const schemes = (Array.isArray(protocols) ? protocols : []).flatMap((p: Protocol) =>
      Array.isArray(p.schemes) ? (p.schemes as unknown[]) : [],
    );
    expect(schemes).toContain(PROTOCOL);
  });
});
