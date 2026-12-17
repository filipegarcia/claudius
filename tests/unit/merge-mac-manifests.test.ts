import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import yaml from "yaml";
import {
  mergeMacManifests,
  parseMergeManifestArgs,
  verifyMacManifest,
} from "../../scripts/merge-mac-manifests.mjs";

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "merge-mac-manifests-test-"));
  tempDirs.push(dir);
  return dir;
}

function writeArtifact(dir: string, filename: string, content: string) {
  fs.mkdirSync(dir, { recursive: true });
  const buf = Buffer.from(content, "utf8");
  fs.writeFileSync(path.join(dir, filename), buf);
  const sha512 = crypto.createHash("sha512").update(buf).digest("base64");
  return { url: filename, sha512, size: buf.length };
}

function writeManifest(
  dir: string,
  manifestName: string,
  version: string,
  entry: { url: string; sha512: string; size: number },
  releaseDate = "2026-12-17T00:00:00.000Z",
) {
  const doc = {
    version,
    files: [entry],
    path: entry.url,
    sha512: entry.sha512,
    releaseDate,
  };
  fs.writeFileSync(path.join(dir, manifestName), yaml.stringify(doc));
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("scripts/merge-mac-manifests.mjs", () => {
  it("parses default Electron and custom native CLI flags", () => {
    const cwd = "/repo/claudius";
    expect(parseMergeManifestArgs([], { cwd })).toEqual({
      manifestName: "latest-mac.yml",
      arm64Dir: path.join(cwd, "dist-mac-arm64"),
      x64Dir: path.join(cwd, "dist-mac-x64"),
      outPath: path.join(cwd, "latest-mac.yml"),
    });

    expect(
      parseMergeManifestArgs(
        [
          "--manifest",
          "latest-native-mac.yml",
          "--arm64-dir=dist-mac-native-arm64",
          "--x64-dir",
          "dist-mac-native-x64",
          "--out=latest-native-mac.yml",
        ],
        { cwd },
      ),
    ).toEqual({
      manifestName: "latest-native-mac.yml",
      arm64Dir: path.join(cwd, "dist-mac-native-arm64"),
      x64Dir: path.join(cwd, "dist-mac-native-x64"),
      outPath: path.join(cwd, "latest-native-mac.yml"),
    });
  });

  it("rejects invalid CLI flags and path separators in --manifest", () => {
    expect(() => parseMergeManifestArgs(["--unknown=1"])).toThrow(/unknown option/);
    expect(() => parseMergeManifestArgs(["--manifest", "sub/latest-mac.yml"])).toThrow(
      /plain filename/,
    );
    expect(() => parseMergeManifestArgs(["positional"])).toThrow(/unexpected positional/);
  });

  it("merges and verifies both arm64 and x64 native manifests", () => {
    const root = makeTempDir();
    const arm64Dir = path.join(root, "arm64");
    const x64Dir = path.join(root, "x64");
    const arm64Entry = writeArtifact(arm64Dir, "Claudius-Native-0.3.330-mac-arm64.zip", "arm64-zip");
    const x64Entry = writeArtifact(x64Dir, "Claudius-Native-0.3.330-mac-x64.zip", "x64-zip");
    writeManifest(arm64Dir, "latest-native-mac.yml", "0.3.330", arm64Entry, "2026-12-17T01:00:00.000Z");
    writeManifest(x64Dir, "latest-native-mac.yml", "0.3.330", x64Entry, "2026-12-17T02:00:00.000Z");

    const { merged, warnings } = mergeMacManifests({
      manifestName: "latest-native-mac.yml",
      arm64Dir,
      x64Dir,
      yaml,
    });

    expect(warnings).toEqual([]);
    expect(merged.version).toBe("0.3.330");
    expect(merged.path).toBe(arm64Entry.url);
    expect(merged.sha512).toBe(arm64Entry.sha512);
    expect(merged.releaseDate).toBe("2026-12-17T01:00:00.000Z");
    expect(merged.files).toEqual([arm64Entry, x64Entry]);

    const check = verifyMacManifest({ merged, dirs: [arm64Dir, x64Dir] });
    expect(check.ok).toBe(true);
    expect(check.errors).toEqual([]);
    expect(check.checked).toEqual([
      { url: arm64Entry.url, size: arm64Entry.size },
      { url: x64Entry.url, size: x64Entry.size },
    ]);
  });

  it("survives when only one arch manifest exists and emits a warning", () => {
    const root = makeTempDir();
    const arm64Dir = path.join(root, "arm64");
    const x64Dir = path.join(root, "x64");
    const x64Entry = writeArtifact(x64Dir, "Claudius-0.3.330-mac-x64.zip", "only-x64");
    writeManifest(x64Dir, "latest-mac.yml", "0.3.330", x64Entry);

    const { merged, warnings } = mergeMacManifests({
      manifestName: "latest-mac.yml",
      arm64Dir,
      x64Dir,
      yaml,
    });

    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toMatch(/arm64 arch will not appear/);
    expect(merged.path).toBe(x64Entry.url);
    expect(merged.files).toEqual([x64Entry]);

    const check = verifyMacManifest({ merged, dirs: [arm64Dir, x64Dir] });
    expect(check.ok).toBe(true);
  });

  it("refuses to merge manifests with mismatched versions", () => {
    const root = makeTempDir();
    const arm64Dir = path.join(root, "arm64");
    const x64Dir = path.join(root, "x64");
    const arm64Entry = writeArtifact(arm64Dir, "Claudius-Native-0.3.330-mac-arm64.zip", "a");
    const x64Entry = writeArtifact(x64Dir, "Claudius-Native-0.3.331-mac-x64.zip", "b");
    writeManifest(arm64Dir, "latest-native-mac.yml", "0.3.330", arm64Entry);
    writeManifest(x64Dir, "latest-native-mac.yml", "0.3.331", x64Entry);

    expect(() =>
      mergeMacManifests({
        manifestName: "latest-native-mac.yml",
        arm64Dir,
        x64Dir,
        yaml,
      }),
    ).toThrow(/Version mismatch/);
  });

  it("fails verification when a shipped file is tampered or missing", () => {
    const root = makeTempDir();
    const arm64Dir = path.join(root, "arm64");
    const x64Dir = path.join(root, "x64");
    const arm64Entry = writeArtifact(arm64Dir, "Claudius-Native-0.3.330-mac-arm64.zip", "original");
    const x64Entry = writeArtifact(x64Dir, "Claudius-Native-0.3.330-mac-x64.zip", "x64-orig");
    writeManifest(arm64Dir, "latest-native-mac.yml", "0.3.330", arm64Entry);
    writeManifest(x64Dir, "latest-native-mac.yml", "0.3.330", x64Entry);

    const { merged } = mergeMacManifests({
      manifestName: "latest-native-mac.yml",
      arm64Dir,
      x64Dir,
      yaml,
    });

    // Tamper arm64 zip and delete x64 zip
    fs.writeFileSync(path.join(arm64Dir, arm64Entry.url), "tampered!");
    fs.rmSync(path.join(x64Dir, x64Entry.url));

    const check = verifyMacManifest({ merged, dirs: [arm64Dir, x64Dir] });
    expect(check.ok).toBe(false);
    expect(check.errors).toHaveLength(2);
    expect(check.errors[0]).toMatch(/sha512\/size mismatch/);
    expect(check.errors[1]).toMatch(/no shipped file matches/);
  });
});
