import path from "node:path";
import { describe, expect, it } from "vitest";
import { buildCreateDmgArgs, parseMakeDmgArgs } from "../../scripts/make-dmg.mjs";

const ROOT = "/repo/claudius";
const CWD = "/repo/claudius";
const VERSION = "0.3.330";

describe("scripts/make-dmg.mjs argument parsing", () => {
  it("preserves Electron arm64 defaults when called with no flags", () => {
    const cfg = parseMakeDmgArgs([], {
      root: ROOT,
      cwd: CWD,
      version: VERSION,
      defaultArch: "arm64",
    });

    expect(cfg).toEqual({
      arch: "arm64",
      version: VERSION,
      appPath: path.join(ROOT, "release", "mac-arm64", "Claudius.app"),
      appName: "Claudius.app",
      srcDir: path.join(ROOT, "release", "mac-arm64"),
      background: path.join(ROOT, "build", "background.png"),
      outPath: path.join(ROOT, "release", `Claudius-${VERSION}-mac-arm64.dmg`),
      volName: `Claudius ${VERSION}`,
      isCustomApp: false,
    });

    expect(buildCreateDmgArgs(cfg)).toEqual([
      "--volname",
      `Claudius ${VERSION}`,
      "--filesystem",
      "APFS",
      "--background",
      path.join(ROOT, "build", "background.png"),
      "--window-pos",
      "200",
      "120",
      "--window-size",
      "540",
      "380",
      "--icon-size",
      "80",
      "--icon",
      "Claudius.app",
      "130",
      "200",
      "--hide-extension",
      "Claudius.app",
      "--app-drop-link",
      "410",
      "200",
      "--no-internet-enable",
      path.join(ROOT, "release", `Claudius-${VERSION}-mac-arm64.dmg`),
      path.join(ROOT, "release", "mac-arm64"),
    ]);
  });

  it("preserves Electron x64 defaults for both --arch=x64 and --arch x64", () => {
    for (const argv of [["--arch=x64"], ["--arch", "x64"]]) {
      const cfg = parseMakeDmgArgs(argv, {
        root: ROOT,
        cwd: CWD,
        version: VERSION,
        defaultArch: "arm64",
      });

      expect(cfg.arch).toBe("x64");
      expect(cfg.appPath).toBe(path.join(ROOT, "release", "mac", "Claudius.app"));
      expect(cfg.srcDir).toBe(path.join(ROOT, "release", "mac"));
      expect(cfg.outPath).toBe(
        path.join(ROOT, "release", `Claudius-${VERSION}-mac-x64.dmg`),
      );
      expect(cfg.volName).toBe(`Claudius ${VERSION}`);
      expect(cfg.isCustomApp).toBe(false);
    }
  });

  it("supports --app, --out, and --volname for the native DMG (space-separated)", () => {
    const cfg = parseMakeDmgArgs(
      [
        "--app",
        "release/native-arm64/Claudius Native.app",
        "--out",
        `release/Claudius-Native-${VERSION}-mac-arm64.dmg`,
        "--volname",
        `Claudius Native ${VERSION}`,
      ],
      {
        root: ROOT,
        cwd: CWD,
        version: VERSION,
        defaultArch: "arm64",
      },
    );

    expect(cfg).toEqual({
      arch: "arm64",
      version: VERSION,
      appPath: path.join(ROOT, "release", "native-arm64", "Claudius Native.app"),
      appName: "Claudius Native.app",
      srcDir: path.join(ROOT, "release", "native-arm64"),
      background: path.join(ROOT, "build", "background.png"),
      outPath: path.join(
        ROOT,
        "release",
        `Claudius-Native-${VERSION}-mac-arm64.dmg`,
      ),
      volName: `Claudius Native ${VERSION}`,
      isCustomApp: true,
    });

    const args = buildCreateDmgArgs(cfg);
    expect(args).toEqual([
      "--volname",
      `Claudius Native ${VERSION}`,
      "--filesystem",
      "APFS",
      "--background",
      path.join(ROOT, "build", "background.png"),
      "--window-pos",
      "200",
      "120",
      "--window-size",
      "540",
      "380",
      "--icon-size",
      "80",
      "--icon",
      "Claudius Native.app",
      "130",
      "200",
      "--hide-extension",
      "Claudius Native.app",
      "--app-drop-link",
      "410",
      "200",
      "--no-internet-enable",
      path.join(ROOT, "release", `Claudius-Native-${VERSION}-mac-arm64.dmg`),
      path.join(ROOT, "release", "native-arm64"),
    ]);
  });

  it("supports --app=, --out=, and --volname= with absolute paths and trailing slashes", () => {
    const cfg = parseMakeDmgArgs(
      [
        "--app=/tmp/stage/Claudius Native.app/",
        `--out=/tmp/dist/Claudius-Native-${VERSION}-mac-x64.dmg`,
        `--volname=Claudius Native ${VERSION}`,
      ],
      {
        root: ROOT,
        cwd: CWD,
        version: VERSION,
        defaultArch: "x64",
      },
    );

    expect(cfg.appPath).toBe("/tmp/stage/Claudius Native.app");
    expect(cfg.appName).toBe("Claudius Native.app");
    expect(cfg.srcDir).toBe("/tmp/stage");
    expect(cfg.outPath).toBe(`/tmp/dist/Claudius-Native-${VERSION}-mac-x64.dmg`);
    expect(cfg.volName).toBe(`Claudius Native ${VERSION}`);
    expect(cfg.isCustomApp).toBe(true);
  });

  it("rejects invalid arch, unknown flags, positional args, and missing values", () => {
    const opts = { root: ROOT, cwd: CWD, version: VERSION, defaultArch: "arm64" };

    expect(() => parseMakeDmgArgs(["--arch=ia32"], opts)).toThrow(/unsupported --arch=ia32/);
    expect(() => parseMakeDmgArgs(["--nope", "1"], opts)).toThrow(/unknown option: --nope/);
    expect(() => parseMakeDmgArgs(["--nope=1"], opts)).toThrow(/unknown option: --nope/);
    expect(() => parseMakeDmgArgs(["Claudius.app"], opts)).toThrow(/unexpected positional/);
    expect(() => parseMakeDmgArgs(["--app"], opts)).toThrow(/missing value for --app/);
    expect(() => parseMakeDmgArgs(["--out="], opts)).toThrow(/missing value for --out/);
    expect(() => parseMakeDmgArgs(["--volname", "   "], opts)).toThrow(/missing value for --volname/);
  });
});
