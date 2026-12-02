/**
 * Claude Code 2.1.334 parity — "Fixed saving a plugin's options turning an
 * untouched list option into one string".
 *
 * Claudius's plugin options form had no branch for `array` (list) options, so
 * they fell into the plain text input: a stored list rendered blank, a blur
 * without typing deleted it, and typing "a, b" saved the single string
 * "a, b". List options now render as a comma-separated field that shows the
 * stored list, skips the write when untouched, and saves a real string[].
 *
 * `/api/plugins` is mocked (GET payload + POST capture) — nothing is written
 * to disk. The installed plugin declares an array option `tags` (default
 * ["x"]) with a stored value ["a", "b"]; the spec asserts the stored list
 * wins and reads "a, b", that focus + blur sends no POST, and that editing to
 * "a, b, c" POSTs the JSON array ["a", "b", "c"].
 *
 * Screenshot target: docs/cc-parity/2.1.334/plugin-list-option.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const PLUGIN_ID = "listbot@test-mkt";

function emptyScope(scope: string, path: string) {
  return {
    scope,
    path,
    enabledPlugins: {},
    extraKnownMarketplaces: [],
    strictKnownMarketplaces: [],
    blockedMarketplaces: [],
    legacyExtra: false,
    pluginConfigs: {},
  };
}

async function mockPluginsBackend(page: Page, posts: Array<Record<string, unknown>>): Promise<void> {
  // Stored option values for the user scope — seeded with a list so the spec
  // exercises the "stored list renders blank and gets deleted" bug. The POST
  // handler updates it so the post-save refresh reads the edit back.
  let userOptions: Record<string, unknown> = { tags: ["a", "b"] };
  // A predicate (not `**/api/plugins?*`) so the query-less POST is caught too.
  await page.route(
    (url) => url.pathname === "/api/plugins",
    async (route: Route) => {
      const req = route.request();
      if (req.method() === "POST") {
        const body = req.postDataJSON() as Record<string, unknown>;
        posts.push(body);
        if (body.kind === "plugin-config" && typeof body.name === "string") {
          userOptions = { ...userOptions, [body.name]: body.value };
        }
        return route.fulfill({ status: 200, contentType: "application/json", body: "{}" });
      }
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd: process.cwd(),
          scopes: [
            {
              ...emptyScope("user", "/home/user/.claude/settings.json"),
              enabledPlugins: { [PLUGIN_ID]: true },
              pluginConfigs: { [PLUGIN_ID]: { options: userOptions } },
            },
            emptyScope("project", "/home/user/acme/.claude/settings.json"),
            emptyScope("local", "/home/user/acme/.claude/settings.local.json"),
          ],
          installed: [
            {
              name: "listbot",
              source: PLUGIN_ID,
              path: "/home/user/.claude/plugins/cache/test-mkt/listbot",
              version: "1.0.0",
              description: "Declares a list option edited as comma-separated text.",
              userConfig: [
                {
                  name: "tags",
                  type: "array",
                  title: "tags",
                  description: "Labels applied to every report.",
                  default: ["x"],
                },
                {
                  name: "channel",
                  type: "string",
                  title: "channel",
                  description: "Where reports are posted.",
                  default: "general",
                },
              ],
            },
          ],
          installedError: null,
          pluginErrors: [],
        }),
      });
    },
  );
  await page.route("**/api/plugins/available", async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ plugins: [] }) }),
  );
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify([]) });
  });
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a plugin list option shows its stored list, ignores an untouched blur, and saves a real array", async ({
  page,
}) => {
  const posts: Array<Record<string, unknown>> = [];
  await mockPluginsBackend(page, posts);
  await page.goto("/plugins");

  const rowButton = page.getByRole("button", { name: /listbot/ });
  await expect(rowButton).toBeVisible({ timeout: 15_000 });
  await rowButton.click();

  const tags = page.getByTestId("plugin-option-tags");
  const channel = page.getByTestId("plugin-option-channel");
  await expect(tags).toBeVisible();
  // The stored list (not blank, not the ["x"] default) as comma-separated text.
  await expect(tags).toHaveValue("a, b");
  await expect(page.getByTestId("plugin-option-tags-hint")).toHaveText("Comma-separated list");
  await expect(channel).toHaveValue("general");

  // Focus + blur without typing must not write (it used to delete the list).
  await tags.focus();
  await tags.blur();
  // Same for an untouched string option showing its default.
  await channel.focus();
  await channel.blur();
  await page.waitForTimeout(400);
  expect(posts).toHaveLength(0);

  // Editing saves a JSON array, not the single string "a, b, c".
  await tags.fill("a, b, c");
  await tags.blur();
  await expect.poll(() => posts.length).toBe(1);
  expect(posts[0]).toMatchObject({
    kind: "plugin-config",
    scope: "user",
    pluginId: PLUGIN_ID,
    name: "tags",
  });
  expect(posts[0].value).toEqual(["a", "b", "c"]);
  await expect(tags).toHaveValue("a, b, c");

  // A second untouched blur after the save compares against the refreshed
  // value — still no extra write.
  await tags.focus();
  await tags.blur();
  await page.waitForTimeout(400);
  expect(posts).toHaveLength(1);

  // Center the options form so the row header and both controls are in frame.
  await tags.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(300);
  await page.screenshot({
    path: resolve(SHOTS_DIR, "plugin-list-option.png"),
    fullPage: false,
  });
});
