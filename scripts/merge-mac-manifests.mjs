#!/usr/bin/env node
/**
 * Merge single-arch macOS update manifests (`latest-mac.yml` or
 * `latest-native-mac.yml`) produced by the arm64 and x64 build jobs into a
 * single multi-arch manifest, then verify every entry's SHA-512 and byte size
 * against the shipped archive files on disk.
 *
 * Used by both `macos-manifest-merge` (Electron, `latest-mac.yml`) and
 * `macos-native-manifest-merge` (Native GPUI, `latest-native-mac.yml`) in
 * `.github/workflows/release.yml`.
 *
 * Usage:
 *   node scripts/merge-mac-manifests.mjs \
 *     --manifest latest-mac.yml \
 *     --arm64-dir dist-mac-arm64 \
 *     --x64-dir dist-mac-x64 \
 *     --out latest-mac.yml
 */

import crypto from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_PATH = fileURLToPath(import.meta.url);
const VALUE_FLAGS = new Set(["manifest", "arm64-dir", "x64-dir", "out"]);

/**
 * Load the `yaml` package via CommonJS `createRequire` so `NODE_PATH` (used in
 * CI's isolated `$RUNNER_TEMP/yaml-dep/node_modules` install) is honoured as
 * well as local `node_modules`.
 */
export function loadYaml() {
  const require = createRequire(import.meta.url);
  return require("yaml");
}

/**
 * Parse CLI flags for `merge-mac-manifests.mjs`. Pure / side-effect free.
 *
 * @param {string[]} argv
 * @param {{ cwd?: string }} [options]
 */
export function parseMergeManifestArgs(argv, options = {}) {
  const cwd = options.cwd ?? process.cwd();
  /** @type {Record<string, string | undefined>} */
  const parsed = {};

  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (!token.startsWith("--")) {
      throw new Error(`unexpected positional argument: ${token}`);
    }
    const eqIdx = token.indexOf("=");
    let name;
    let value;
    if (eqIdx !== -1) {
      name = token.slice(2, eqIdx);
      value = token.slice(eqIdx + 1);
    } else {
      name = token.slice(2);
      if (!VALUE_FLAGS.has(name)) {
        throw new Error(`unknown option: --${name}`);
      }
      if (i + 1 >= argv.length) {
        throw new Error(`missing value for --${name}`);
      }
      value = argv[i + 1];
      i += 1;
    }
    if (!VALUE_FLAGS.has(name)) {
      throw new Error(`unknown option: --${name}`);
    }
    if (!value || value.trim() === "") {
      throw new Error(`missing value for --${name}`);
    }
    parsed[name] = value;
  }

  const manifestName = parsed.manifest ?? "latest-mac.yml";
  if (manifestName !== path.basename(manifestName)) {
    throw new Error(`--manifest must be a plain filename, got: ${manifestName}`);
  }
  const arm64Dir = path.resolve(cwd, parsed["arm64-dir"] ?? "dist-mac-arm64");
  const x64Dir = path.resolve(cwd, parsed["x64-dir"] ?? "dist-mac-x64");
  const outPath = path.resolve(cwd, parsed.out ?? manifestName);

  return { manifestName, arm64Dir, x64Dir, outPath };
}

/**
 * Merge the per-arch manifests found under `arm64Dir` and `x64Dir`.
 *
 * @param {{ manifestName: string, arm64Dir: string, x64Dir: string, yaml?: { parse: (s: string) => any } }} opts
 */
export function mergeMacManifests({ manifestName, arm64Dir, x64Dir, yaml = loadYaml() }) {
  const warnings = [];
  const candidates = [
    { arch: "arm64", file: path.join(arm64Dir, manifestName) },
    { arch: "x64", file: path.join(x64Dir, manifestName) },
  ];

  const have = candidates.filter((m) => {
    const exists = fs.existsSync(m.file);
    if (!exists) {
      warnings.push(
        `${m.file} missing — ${m.arch} arch will not appear in the merged ${manifestName}`,
      );
    }
    return exists;
  });

  if (have.length === 0) {
    throw new Error(
      `No ${manifestName} found from either mac job — cannot ship an auto-update manifest`,
    );
  }

  const parsed = have.map((m) => ({
    ...m,
    yml: yaml.parse(fs.readFileSync(m.file, "utf8")),
  }));

  // Sanity: both manifests must agree on version.
  const versions = new Set(parsed.map((p) => p.yml.version));
  if (versions.size > 1) {
    throw new Error(
      `Version mismatch across ${manifestName} manifests: ${[...versions].join(", ")} — refusing to merge`,
    );
  }

  // Concatenate files arrays, de-dup by url so a re-run doesn't double-list.
  const seen = new Set();
  const files = [];
  for (const { yml } of parsed) {
    for (const f of yml.files ?? []) {
      if (seen.has(f.url)) continue;
      seen.add(f.url);
      files.push(f);
    }
  }

  // Prefer the arm64 zip as primary (`path`/`sha512`), fall back to x64, then first entry.
  const primaryUrl =
    files.find((f) => f.url.endsWith("mac-arm64.zip"))?.url ??
    files.find((f) => f.url.endsWith("mac-x64.zip"))?.url ??
    files[0]?.url;
  const primary = files.find((f) => f.url === primaryUrl);
  if (!primary) {
    throw new Error(
      `No primary zip entry found in merged ${manifestName} — updater requires one`,
    );
  }

  // Prefer arm64 as base for top-level keys (releaseDate, version).
  const base = parsed.find((p) => p.arch === "arm64")?.yml ?? parsed[0].yml;

  const merged = {
    version: base.version,
    files,
    path: primary.url,
    sha512: primary.sha512,
    releaseDate: base.releaseDate,
  };

  return { merged, warnings };
}

/**
 * Verify every entry in a merged manifest against the shipped archive files on
 * disk (SHA-512 base64 + exact byte length).
 *
 * @param {{ merged: { files?: Array<{ url: string, sha512: string, size: number }> }, dirs: string[] }} opts
 */
export function verifyMacManifest({ merged, dirs }) {
  const checked = [];
  const errors = [];

  for (const f of merged.files ?? []) {
    const dir = dirs.find((d) => fs.existsSync(path.join(d, f.url)));
    if (!dir) {
      errors.push(
        `manifest references ${f.url} but no shipped file matches — checked: ${dirs.join(", ")}`,
      );
      continue;
    }
    const buf = fs.readFileSync(path.join(dir, f.url));
    const sha = crypto.createHash("sha512").update(buf).digest("base64");
    if (sha !== f.sha512 || buf.length !== f.size) {
      errors.push(
        `sha512/size mismatch for ${f.url}: ` +
          `manifest sha=${String(f.sha512).slice(0, 16)}… size=${f.size}, ` +
          `actual sha=${sha.slice(0, 16)}… size=${buf.length}`,
      );
    } else {
      checked.push({ url: f.url, size: buf.length });
    }
  }

  return { ok: errors.length === 0, checked, errors };
}

function main() {
  let cfg;
  try {
    cfg = parseMergeManifestArgs(process.argv.slice(2));
  } catch (err) {
    console.error(`::error::${err instanceof Error ? err.message : String(err)}`);
    process.exit(2);
  }

  const yaml = loadYaml();
  let result;
  try {
    result = mergeMacManifests({
      manifestName: cfg.manifestName,
      arm64Dir: cfg.arm64Dir,
      x64Dir: cfg.x64Dir,
      yaml,
    });
  } catch (err) {
    console.error(`::error::${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }

  for (const w of result.warnings) {
    console.warn(`::warning::${w}`);
  }

  const verification = verifyMacManifest({
    merged: result.merged,
    dirs: [cfg.arm64Dir, cfg.x64Dir],
  });

  for (const c of verification.checked) {
    console.log(`OK ${c.url} (${c.size} bytes)`);
  }
  for (const e of verification.errors) {
    console.error(`::error::${e}`);
  }
  if (!verification.ok) {
    console.error(
      `::error::${verification.errors.length} manifest entry/entries don't match the shipped files — auto-update would reject the download as corrupt`,
    );
    process.exit(1);
  }

  const serialized = yaml.stringify(result.merged);
  fs.mkdirSync(path.dirname(cfg.outPath), { recursive: true });
  fs.writeFileSync(cfg.outPath, serialized);
  console.log(`Merged ${cfg.manifestName}:`);
  console.log(serialized);
}

const isMain =
  typeof process.argv[1] === "string" && path.resolve(process.argv[1]) === SCRIPT_PATH;
if (isMain) {
  main();
}
