// electron-builder afterPack hook — adhoc-sign the macOS app for certless
// (local / CI-without-Apple-credentials) builds.
//
// Why this exists:
//   macOS gates Notification Center delivery on the app's *code-signing
//   identity*. An unsigned `--dir` build (`bun run electron:app`, which sets
//   CSC_IDENTITY_AUTO_DISCOVERY=false) leaves the raw Electron binary whose
//   signing identifier is the generic "Electron" with the Info.plist NOT
//   bound into the signature. macOS then attributes any `new Notification()`
//   to "Electron", which defaults to not-allowed, and silently drops the
//   toast — the notification fires in JS but never reaches Notification
//   Center. (See memory: project_electron_dev_notifications_blocked.)
//
//   Adhoc deep-signing the bundle (`codesign --sign -`) binds the Info.plist
//   and makes the signing identifier the real bundle id
//   (network.claudius.desktop). Verified empirically: with that identity the
//   notification's `show` event fires and the toast lands in Notification
//   Center — no Apple Developer certificate required.
//
// When this runs:
//   afterPack fires before electron-builder's own signing step. We only
//   adhoc-sign when real Developer ID signing is disabled
//   (CSC_IDENTITY_AUTO_DISCOVERY === "false", set by `electron:app`). For a
//   genuinely signed + notarized build (`electron:dist:mac` with CSC_*/APPLE_*
//   credentials) we do nothing here and let electron-builder apply the real
//   Developer ID signature — re-signing adhoc would clobber it.

const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

/** @param {import("electron-builder").AfterPackContext} context */
exports.default = async function afterPack(context) {
  const { electronPlatformName, appOutDir, packager } = context;

  // ── The HTTP/2 proxy's loopback cert must be in the bundle ───────────
  //
  // electron-builder.yml copies build/cert to Resources/cert and skips it
  // without a word when the folder is missing. electron/main.ts then has no
  // cert, runs no proxy and serves plain http on a random port: a new origin
  // every launch, so every localStorage preference (tab placement, focus
  // mode, theme…) reset on each restart. The macOS release jobs shipped like
  // that because they never ran scripts/electron-gen-cert.mjs. Fail the
  // build instead.
  {
    const resourcesDir =
      electronPlatformName === "darwin"
        ? path.join(appOutDir, `${packager.appInfo.productFilename}.app`, "Contents", "Resources")
        : path.join(appOutDir, "resources");
    const missing = ["cert.pem", "key.pem"].filter(
      (f) => !fs.existsSync(path.join(resourcesDir, "cert", f)),
    );
    if (missing.length > 0) {
      throw new Error(
        `[after-pack] ${path.join(resourcesDir, "cert")} lacks ${missing.join(", ")}. ` +
          "Run `node scripts/electron-gen-cert.mjs` before electron-builder (`bun run electron:build` does).",
      );
    }
  }

  // ── Linux: AppImage --no-sandbox launch wrapper ──────────────────────
  //
  // A double-clicked / directly-run AppImage executes its internal AppRun
  // with NO args, so electron-builder's `AppRun --no-sandbox %U` desktop-Exec
  // line (integrated-launcher only) never applies. On hosts without working
  // unprivileged user namespaces (Ubuntu 23.10+ AppArmor restriction —
  // DEFAULT on 24.04 — hardened kernels, running as root) Chromium then aborts
  // at the setuid-sandbox check BEFORE any of our JS runs, so no in-app fix
  // (app.commandLine.appendSwitch / relaunch) can prevent it — verified via
  // the linux-smoke boot marker. The only lever is `--no-sandbox` on the real
  // argv, so replace the executable with a tiny shim that re-execs the real
  // binary with it.
  //
  // Conditioned on $APPIMAGE (exported by the AppImage runtime) so deb/rpm —
  // which install a properly-SUID chrome-sandbox via their postinst and never
  // set $APPIMAGE — keep their full sandbox. afterPack is shared across all
  // Linux targets, hence the runtime guard rather than a target check.
  if (electronPlatformName === "linux") {
    const exe = packager.executableName; // e.g. "claudius"
    const real = path.join(appOutDir, exe);
    const renamed = path.join(appOutDir, `${exe}.bin`);
    if (!exe || !fs.existsSync(real)) {
      // Don't hard-fail the build on an unexpected layout — the linux-smoke
      // job will catch a still-broken AppImage. Just log loudly.
      // eslint-disable-next-line no-console
      console.warn(
        `[after-pack] linux: executable ${real} not found (executableName=${exe}); skipping --no-sandbox wrapper`,
      );
      return;
    }
    if (fs.existsSync(renamed)) return; // already wrapped (idempotent)
    fs.renameSync(real, renamed); // rename preserves the +x bit
    // POSIX sh, not bash — the AppImage doesn't bundle a shell and relies on
    // the host's; /bin/sh is the portable floor and `[ -n ]` is POSIX.
    const wrapper = `#!/bin/sh
# Auto-generated by build/after-pack.js — see that file for the full rationale.
# Add --no-sandbox only for AppImage launches; deb/rpm keep their SUID sandbox.
HERE=$(dirname "$(readlink -f "$0")")
if [ -n "$APPIMAGE" ]; then
  exec "$HERE/${exe}.bin" --no-sandbox "$@"
fi
exec "$HERE/${exe}.bin" "$@"
`;
    fs.writeFileSync(real, wrapper, { mode: 0o755 });
    // eslint-disable-next-line no-console
    console.log(
      `[after-pack] linux: wrapped ${exe} → ${exe}.bin with an AppImage --no-sandbox shim`,
    );
    return;
  }

  // macOS only — Windows/Linux notification identity isn't gated this way.
  if (electronPlatformName !== "darwin") return;

  // Skip when a real signing identity will be applied by electron-builder.
  // `electron:app` sets CSC_IDENTITY_AUTO_DISCOVERY=false; signed/notarized
  // release builds (`electron:dist:mac`) leave it unset and provide CSC_*.
  const autoDiscoveryDisabled =
    process.env.CSC_IDENTITY_AUTO_DISCOVERY === "false";
  const hasSigningCreds = Boolean(
    process.env.CSC_LINK ||
      process.env.CSC_NAME ||
      process.env.CSC_KEY_PASSWORD ||
      process.env.APPLE_ID,
  );
  if (!autoDiscoveryDisabled && hasSigningCreds) return;

  const appName = packager.appInfo.productFilename; // "Claudius"
  const appPath = path.join(appOutDir, `${appName}.app`);
  const entitlements = path.join(__dirname, "entitlements.mac.plist");

  // eslint-disable-next-line no-console
  console.log(`[after-pack] adhoc deep-signing ${appPath} for notifications`);
  execFileSync(
    "codesign",
    [
      "--force",
      "--deep",
      "--sign",
      "-",
      "--entitlements",
      entitlements,
      appPath,
    ],
    { stdio: "inherit" },
  );
};
