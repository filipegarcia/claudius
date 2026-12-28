import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, promises as fs } from "node:fs";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";

import { customizationsRoot } from "./customizations-store";
import pins from "./preview-runtime.json";

const execFileP = promisify(execFile);

/**
 * The `node` and `bun` a packaged app runs Customize previews with.
 *
 * Tailwind's native module crashes under Electron-as-node and most Macs have
 * no Node, so previews need a real one, plus Bun to complete the mirror's dev
 * dependencies. The app used to ship both (252 MB); it now downloads them
 * (74 MB) the first time a preview starts, into
 * `<state dir>/preview-runtime/<tool>-<version>/<tool>`.
 *
 * `preview-runtime.json` pins each archive's version, URL and SHA-256, and
 * nothing is unpacked before its hash matches. The Rust backend reads the same
 * file (rust/crates/claudius-core/src/preview_runtime.rs). To bump one, change
 * its version, URL and hash there (nodejs.org's SHASUMS256.txt; for Bun, hash
 * the npm tarball after checking the registry's `dist.integrity`).
 *
 * Only on when electron/main.ts sets `CLAUDIUS_PREVIEW_RUNTIME=download`
 * (packaged macOS builds). Anywhere else previews use the system's runtimes.
 */
export type RuntimeTool = "node" | "bun";
export type RuntimePin = { version: string; url: string; sha256: string; member: string };

/** A slow line gets ten minutes per archive. */
const DOWNLOAD_TIMEOUT_MS = 10 * 60_000;

export function previewRuntimePin(tool: RuntimeTool): RuntimePin | null {
  if (process.env.CLAUDIUS_PREVIEW_RUNTIME !== "download") return null;
  const all = pins as Record<string, Record<RuntimeTool, RuntimePin> | undefined>;
  return all[`${process.platform}-${process.arch}`]?.[tool] ?? null;
}

export function previewRuntimeRoot(): string {
  return join(dirname(customizationsRoot()), "preview-runtime");
}

function binaryPath(root: string, tool: RuntimeTool, pin: RuntimePin): string {
  return join(root, `${tool}-${pin.version}`, tool);
}

/** The downloaded binary, or null when it's off or not there yet. */
export function downloadedRuntime(tool: RuntimeTool): string | null {
  const pin = previewRuntimePin(tool);
  if (!pin) return null;
  const bin = binaryPath(previewRuntimeRoot(), tool, pin);
  return existsSync(bin) ? bin : null;
}

const inFlight = new Map<string, Promise<string>>();

/**
 * Download `tool` unless it's already there; resolves with a line for the
 * preview's log, or null when nothing ran.
 */
export async function ensurePreviewRuntime(tool: RuntimeTool): Promise<string | null> {
  const pin = previewRuntimePin(tool);
  if (!pin || downloadedRuntime(tool)) return null;
  await installRuntime(previewRuntimeRoot(), tool, pin);
  return `downloaded ${tool} ${pin.version}`;
}

/** Exported for tests. Two callers at once share one download. */
export function installRuntime(root: string, tool: RuntimeTool, pin: RuntimePin): Promise<string> {
  const bin = binaryPath(root, tool, pin);
  let run = inFlight.get(bin);
  if (!run) {
    run = download(root, tool, pin, bin).finally(() => inFlight.delete(bin));
    inFlight.set(bin, run);
  }
  return run;
}

async function download(
  root: string,
  tool: RuntimeTool,
  pin: RuntimePin,
  bin: string,
): Promise<string> {
  await fs.mkdir(root, { recursive: true });
  const tmp = await fs.mkdtemp(join(root, ".download-"));
  try {
    const archive = join(tmp, "archive.tgz");
    try {
      await execFileP("/usr/bin/curl", ["-fsSL", "--retry", "2", "-o", archive, pin.url], {
        timeout: DOWNLOAD_TIMEOUT_MS,
      });
    } catch (e) {
      const why = ((e as { stderr?: string }).stderr ?? "").trim() || "curl failed";
      throw new Error(
        `could not download ${tool} ${pin.version}, which the first preview needs (${why}). Check your connection and try again.`,
      );
    }
    const sha256 = createHash("sha256").update(await fs.readFile(archive)).digest("hex");
    if (sha256 !== pin.sha256) {
      throw new Error(
        `the ${tool} ${pin.version} download is not the expected file (sha256 ${sha256}); not using it`,
      );
    }
    const out = join(tmp, "out");
    await fs.mkdir(out);
    await execFileP("/usr/bin/tar", ["-xzf", archive, "-C", out, pin.member]);
    const staged = join(tmp, basename(dirname(bin)));
    await fs.mkdir(staged);
    await fs.rename(join(out, pin.member), join(staged, tool));
    await fs.chmod(join(staged, tool), 0o755);
    try {
      await fs.rename(staged, dirname(bin));
    } catch (e) {
      // Another Claudius finished the same download first.
      if (!existsSync(bin)) throw e;
    }
    return bin;
  } finally {
    await fs.rm(tmp, { recursive: true, force: true });
  }
}
