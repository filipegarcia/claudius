/**
 * CC 2.1.352 parity — "Added warnings to /doctor and claude doctor when
 * macOS's file-watching service uses too much memory or your shell is slow to
 * start even without its startup files".
 *
 * `GET /api/doctor` gains two darwin-only rows, `fseventsd-memory` and
 * `shell-start` (see lib/server/doctor-macos.ts; parsing and thresholds are
 * covered by tests/unit/cc-parity-2.1.352-doctor-macos.test.ts). The route is
 * mocked here with both rows in `warn` so the shot is deterministic and runs on
 * Linux CI; `/api/doctor/connectivity` is mocked too so the full-page shot
 * doesn't catch the live probe mid-"Testing…".
 *
 * Screenshot target: docs/cc-parity/2.1.352/doctor-warnings.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { classifyFseventsd, classifyShellStart } from "@/lib/server/doctor-macos";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

// Built by the route's own helpers, so the fixture can't drift from them.
const FSEVENTSD_DETAIL = classifyFseventsd(3.2 * 1024 ** 3).detail;
const SHELL_DETAIL = classifyShellStart(612, "zsh -f -c exit").detail;

// Same shape `app/api/doctor/route.ts` returns: { runtime, sdk, checks[] }.
const REPORT = {
  runtime: { node: "22.12.0", platform: "darwin", arch: "arm64" },
  sdk: { version: "0.3.352" },
  checks: [
    { id: "node", label: "Node.js", status: "ok", detail: "v22.12.0" },
    {
      id: "agent-sdk",
      label: "@anthropic-ai/claude-agent-sdk",
      status: "ok",
      detail: "0.3.352 (Claude Code 2.1.352)",
    },
    { id: "auth", label: "Auth", status: "ok", detail: "OAuth credentials file present" },
    { id: "claude-dir", label: "~/.claude", status: "ok", detail: "/Users/me/.claude", fixable: false },
    { id: "projects-dir", label: "~/.claude/projects", status: "ok", detail: "writable", fixable: false },
    { id: "git", label: "git", status: "ok", detail: "git version 2.47.1" },
    {
      id: "config-dir-tilde",
      label: "CLAUDE_CONFIG_DIR",
      status: "warn",
      detail:
        "~/claude-work starts with ~, which isn't expanded, so each project gets its own config folder. " +
        "Set it to a full path (e.g. /Users/me/claude-work) and restart Claudius.",
    },
    { id: "fseventsd-memory", label: "macOS file watching (fseventsd)", status: "warn", detail: FSEVENTSD_DETAIL },
    { id: "shell-start", label: "Shell start", status: "warn", detail: SHELL_DETAIL },
    {
      id: "config-files:agents",
      label: "Agent files",
      status: "ok",
      detail: "No broken agent files.",
      category: "config-files",
    },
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
        lines: [
          "API (api.anthropic.com): answered HTTP 200 in 84 ms",
          "ANTHROPIC_BASE_URL: not set · NODE_EXTRA_CA_CERTS: not set · CLAUDE_CODE_CLIENT_CERT: not set",
        ],
      },
    }),
  );
});

test("/doctor warns on fseventsd memory and slow shell start", async ({ page }) => {
  await page.goto("/doctor");

  const fsevents = page.getByTestId("doctor-check-fseventsd-memory");
  await expect(fsevents).toBeVisible({ timeout: 15_000 });
  await expect(fsevents).toHaveAttribute("data-status", "warn");
  await expect(fsevents).toContainText("macOS file watching (fseventsd)");
  await expect(fsevents).toContainText("sudo killall fseventsd");

  // CC 2.1.352 — a CLAUDE_CONFIG_DIR starting with ~ gets its own row too.
  const tilde = page.getByTestId("doctor-check-config-dir-tilde");
  await expect(tilde).toHaveAttribute("data-status", "warn");
  await expect(tilde).toContainText("isn't expanded");

  const shell = page.getByTestId("doctor-check-shell-start");
  await expect(shell).toHaveAttribute("data-status", "warn");
  await expect(shell).toContainText("Shell start");
  await expect(shell).toContainText("612 ms (fastest of 3");
  await expect(shell).toContainText("security software that scans every new process");

  // Both land in the general "Checks" list, after the environment rows.
  await expect(page.getByTestId("doctor-check-git")).toHaveAttribute("data-status", "ok");
  await expect(page.getByTestId("doctor-api-connectivity-section")).toHaveAttribute("data-state", "ok", {
    timeout: 15_000,
  });

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "doctor-warnings.png"), fullPage: true });
});
