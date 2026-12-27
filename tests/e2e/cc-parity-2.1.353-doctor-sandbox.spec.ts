/**
 * CC 2.1.353 parity — "Added `claude doctor` warnings on macOS and Linux for
 * Windows-style sandbox paths in your own settings, and for a managed
 * `sandbox.enabled: false` that turns off your own sandbox setting".
 *
 * `GET /api/doctor` gains two rows, `sandbox-windows-paths` and
 * `sandbox-managed-off` (see lib/server/doctor-sandbox.ts; detection is
 * covered by tests/unit/cc-parity-2.1.353-doctor-sandbox.test.ts). The route
 * is mocked with rows built by the real helpers so the shot is deterministic
 * and needs no managed-settings file on the machine.
 *
 * Screenshot target: docs/cc-parity/2.1.353/doctor-sandbox.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { managedSandboxOffCheck, windowsSandboxPathsCheck } from "@/lib/server/doctor-sandbox";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.353");
mkdirSync(SHOTS_DIR, { recursive: true });

const USER_SETTINGS = "/Users/me/.claude/settings.json";
const OWN_FILES = [
  {
    file: USER_SETTINGS,
    settings: { sandbox: { enabled: true, filesystem: { allowWrite: ["C:\\Users\\me\\work"] } } },
  },
];
const WINDOWS_ROW = windowsSandboxPathsCheck(OWN_FILES)!;
const MANAGED_ROW = managedSandboxOffCheck(false, OWN_FILES)!;

const REPORT = {
  runtime: { node: "22.12.0", platform: "darwin", arch: "arm64" },
  sdk: { version: "0.3.353" },
  checks: [
    { id: "node", label: "Node.js", status: "ok", detail: "v22.12.0" },
    {
      id: "agent-sdk",
      label: "@anthropic-ai/claude-agent-sdk",
      status: "ok",
      detail: "0.3.353 (Claude Code 2.1.353)",
    },
    { id: "auth", label: "Auth", status: "ok", detail: "OAuth credentials file present" },
    { id: "claude-dir", label: "~/.claude", status: "ok", detail: "/Users/me/.claude", fixable: false },
    { id: "projects-dir", label: "~/.claude/projects", status: "ok", detail: "writable", fixable: false },
    { id: "git", label: "git", status: "ok", detail: "git version 2.47.1" },
    WINDOWS_ROW,
    MANAGED_ROW,
  ],
};

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await page.route("**/api/doctor", (route: Route) => route.fulfill({ json: REPORT }));
  await page.route("**/api/doctor/connectivity", (route: Route) =>
    route.fulfill({
      json: {
        tested: true,
        passed: true,
        lines: ["API (api.anthropic.com): answered HTTP 200 in 84 ms"],
      },
    }),
  );
});

test("/doctor warns on Windows sandbox paths and a managed sandbox off", async ({ page }) => {
  await page.goto("/doctor");

  const windows = page.getByTestId("doctor-check-sandbox-windows-paths");
  await expect(windows).toBeVisible({ timeout: 15_000 });
  await expect(windows).toHaveAttribute("data-status", "warn");
  await expect(windows).toContainText("Sandbox paths");
  await expect(windows).toContainText("Sandbox paths written for Windows name no folder on this computer");
  await expect(windows).toContainText("C:\\Users\\me\\work");

  const managed = page.getByTestId("doctor-check-sandbox-managed-off");
  await expect(managed).toHaveAttribute("data-status", "warn");
  await expect(managed).toContainText(`Managed settings turn the sandbox off, so sandbox.enabled: true in ${USER_SETTINGS}`);
  await expect(managed).toContainText("Removing sandbox.enabled from your own settings stops this warning.");

  await expect(page.getByTestId("doctor-check-git")).toHaveAttribute("data-status", "ok");
  await expect(page.getByTestId("doctor-api-connectivity-section")).toHaveAttribute("data-state", "ok", {
    timeout: 15_000,
  });

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "doctor-sandbox.png"), fullPage: true });
});
