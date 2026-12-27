import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * The Git page's pop-out file window, `/<ws>/git/file?path=…&mode=…`
 * (`app/[workspaceId]/git/file/page.tsx`). A client page since N03a
 * (rust/parity/server-components.md § 3 row 5): the workspace id comes from
 * the pathname, `path` and `mode` from `useSearchParams()`.
 *
 * `git status` and the diff are stubbed so the window shows a fixed change
 * set, whatever the e2e workspace's real tree holds. The partially staged
 * file is `MD` (staged edit, deleted in the work tree): it gets the
 * staged/unstaged toggle, and nothing on disk for the editor to load.
 */

const STATUS = {
  isRepo: true,
  repoRoot: "/tmp/e2e-git-file-window",
  branch: "e2e-branch",
  ahead: 0,
  behind: 0,
  files: [
    { path: "src/partial.ts", index: "M", worktree: "D", untracked: false },
    { path: "src/new.ts", index: "?", worktree: "?", untracked: true },
  ],
};

async function claudiusWorkspaceId(page: Page): Promise<string> {
  await activateClaudiusWorkspace(page);
  const list = (await page.request.get("/api/workspaces").then((r) => r.json())) as {
    workspaces: Array<{ id: string; name: string; rootPath: string }>;
  };
  const ws =
    list.workspaces.find((w) => w.name === "claudius") ??
    list.workspaces.find((w) => w.rootPath === process.cwd());
  if (!ws) throw new Error("no claudius workspace");
  return ws.id;
}

/** Stub status + diff for `ws`; returns the diff requests' query params, in order. */
async function stubGit(page: Page, ws: string): Promise<URLSearchParams[]> {
  const diffs: URLSearchParams[] = [];
  await page.route(`**/api/workspaces/${ws}/git/status`, (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(STATUS) }),
  );
  await page.route(`**/api/workspaces/${ws}/git/diff*`, (route) => {
    diffs.push(new URL(route.request().url()).searchParams);
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ diff: "", binary: false }),
    });
  });
  return diffs;
}

test.describe("git file window", () => {
  test("opens the file and mode named in the query, for the workspace in the path", async ({ page }) => {
    const ws = await claudiusWorkspaceId(page);
    const diffs = await stubGit(page, ws);

    await page.goto(`/${ws}/git/file?path=${encodeURIComponent("src/partial.ts")}&mode=worktree`);
    await expect(page.getByText("e2e-branch", { exact: true })).toBeVisible();
    await expect(page.getByTitle("src/partial.ts", { exact: true })).toBeVisible();
    const toggle = page.getByTestId("diff-mode-toggle");
    await expect(toggle.getByRole("tab", { name: /Unstaged/ })).toHaveAttribute("aria-selected", "true");
    await expect(toggle.getByRole("tab", { name: /Staged · HEAD/ })).toHaveAttribute("aria-selected", "false");
    await expect.poll(() => diffs.at(-1)?.get("mode")).toBe("worktree");
    expect(diffs.at(-1)?.get("path")).toBe("src/partial.ts");

    // The other side of the partial stage.
    await page.goto(`/${ws}/git/file?path=${encodeURIComponent("src/partial.ts")}&mode=staged`);
    await expect(
      page.getByTestId("diff-mode-toggle").getByRole("tab", { name: /Staged · HEAD/ }),
    ).toHaveAttribute("aria-selected", "true");
    await expect.poll(() => diffs.at(-1)?.get("mode")).toBe("staged");
  });

  test("falls back to the file's natural group when the mode is missing or doesn't apply", async ({ page }) => {
    const ws = await claudiusWorkspaceId(page);
    const diffs = await stubGit(page, ws);

    // No mode: a staged edit opens staged.
    await page.goto(`/${ws}/git/file?path=${encodeURIComponent("src/partial.ts")}`);
    await expect(
      page.getByTestId("diff-mode-toggle").getByRole("tab", { name: /Staged · HEAD/ }),
    ).toHaveAttribute("aria-selected", "true");
    await expect.poll(() => diffs.at(-1)?.get("mode")).toBe("staged");

    // `staged` doesn't apply to an untracked file.
    await page.goto(`/${ws}/git/file?path=${encodeURIComponent("src/new.ts")}&mode=staged`);
    await expect(page.getByText("Untracked · /dev/null → working")).toBeVisible();
    await expect.poll(() => diffs.at(-1)?.get("mode")).toBe("untracked");
  });

  test("without a path it says so", async ({ page }) => {
    const ws = await claudiusWorkspaceId(page);
    await stubGit(page, ws);
    await page.goto(`/${ws}/git/file`);
    await expect(page.getByText("No file specified.")).toBeVisible();
  });
});

test.describe("Git resize handles", () => {
  test.beforeEach(async ({ page }) => {
    const ws = await claudiusWorkspaceId(page);
    await stubGit(page, ws);
    await page.goto(`/${ws}/git`);
    await expect(page.getByTestId("git-panel-resizer")).toBeVisible();
  });

  test("chorded drags lose capture on the first release in Chromium 147", async ({ page }) => {
    const mouse = page.mouse;
    // Keep Chromium's browser menu out of the gesture. Electron's native
    // context menu needs its own check (U12g3b).
    await page.evaluate(() => document.addEventListener("contextmenu", e => e.preventDefault()));
    for (const [label, first, second, release] of [
      ["Resize changes panel", "left", "right", "left"],
      ["Resize commit box", "left", "middle", "middle"],
      ["Resize console", "middle", "left", "left"],
    ] as const) {
      if (label === "Resize console") await page.getByTestId("git-console-toggle").click();
      const handle = page.getByRole("separator", { name: label });
      await expect(handle).toBeVisible();
      const box = (await handle.boundingBox())!;
      const x = box.x + box.width / 2;
      const y = box.y + box.height / 2;
      const panel = label === "Resize changes panel";
      const move = (d: number) => mouse.move(panel ? x + d : x, panel ? y : y - d);
      const delta = async () => {
        const now = (await handle.boundingBox())!;
        return Math.round(panel ? now.x - box.x : box.y - now.y);
      };
      await move(0);
      await mouse.down({ button: first });
      await move(12);
      await expect.poll(delta).toBe(12);
      await handle.evaluate(el => el.addEventListener("lostpointercapture", event => {
        el.setAttribute("data-lost-buttons", String((event as PointerEvent).buttons));
      }, { once: true }));
      await mouse.down({ button: second });
      await move(36);
      await expect.poll(delta).toBe(36);
      await mouse.up({ button: release });
      const remaining = release === first ? second : first;
      await move(60);
      await mouse.up({ button: remaining });
      await expect(handle).toHaveAttribute("data-lost-buttons", { left: "1", right: "2", middle: "4" }[remaining]);
      expect(await delta()).toBe(36);
    }
  });

  // U12g3c: when Chromium drops a handle's capture mid-drag (a chord's first
  // release, above), the drag ends there, as on a release: the size is
  // stored and later moves resize nothing. The loss is dispatched by hand
  // here, so the real capture is still held when it arrives; without the
  // `lostpointercapture` handler the next move would still resize.
  test("a lost capture ends the drag", async ({ page }) => {
    for (const label of ["Resize changes panel", "Resize commit box", "Resize console"] as const) {
      if (label === "Resize console") await page.getByTestId("git-console-toggle").click();
      const handle = page.getByRole("separator", { name: label });
      await expect(handle).toBeVisible();
      const box = (await handle.boundingBox())!;
      const x = box.x + box.width / 2;
      const y = box.y + box.height / 2;
      const panel = label === "Resize changes panel";
      const move = (d: number) => page.mouse.move(panel ? x + d : x, panel ? y : y - d);
      const delta = async () => {
        const now = (await handle.boundingBox())!;
        return Math.round(panel ? now.x - box.x : box.y - now.y);
      };
      // The pointer the drag captures, for the loss to name.
      await handle.evaluate((el) =>
        el.addEventListener(
          "pointerdown",
          (event) => el.setAttribute("data-pointer-id", String((event as PointerEvent).pointerId)),
          { once: true },
        ),
      );
      await move(0);
      await page.mouse.down();
      await move(12);
      await expect.poll(delta).toBe(12);
      await handle.evaluate((el) =>
        el.dispatchEvent(
          new PointerEvent("lostpointercapture", {
            bubbles: true,
            pointerId: Number(el.getAttribute("data-pointer-id")),
          }),
        ),
      );
      await move(36);
      await page.mouse.up();
      expect(await delta(), label).toBe(12);
      if (panel) {
        // Stored at the loss, as a release stores it: the changes panel
        // (the seam's left neighbour) as drawn.
        const width = await handle.evaluate((el) =>
          Math.round((el.previousElementSibling as HTMLElement).getBoundingClientRect().width),
        );
        expect(await page.evaluate(() => localStorage.getItem("claudius.git.changesPanelWidth"))).toBe(
          String(width),
        );
      }
    }
    expect(await page.evaluate(() => localStorage.getItem("claudius.git.commitBoxHeight"))).not.toBeNull();
  });

  test("a chord arriving from outside cannot start a resize", async ({ page }) => {
    const seam = page.getByTestId("git-panel-resizer");
    const box = (await seam.boundingBox())!;
    const y = box.y + 20;
    await page.mouse.move(box.x + 60, y);
    await page.mouse.down();
    await page.mouse.move(box.x + 2, y);
    await page.mouse.down({ button: "middle" });
    await page.mouse.move(box.x + 40, y);
    await page.mouse.up({ button: "middle" });
    await page.mouse.up();
    expect((await seam.boundingBox())!.x).toBe(box.x);
  });

  test("a captured second release outside the seam resets the panel", async ({ page }) => {
    const seam = page.getByTestId("git-panel-resizer");
    const box = (await seam.boundingBox())!;
    const x = box.x + 2;
    const y = box.y + 20;
    await page.mouse.click(x, y);
    await page.mouse.down({ clickCount: 2 });
    await page.mouse.move(x + 50, y);
    await expect.poll(async () => (await seam.boundingBox())!.x).toBe(box.x + 50);
    await page.mouse.move(x + 50, box.y - 10);
    await page.mouse.up({ clickCount: 2 });
    await expect.poll(async () => (await seam.boundingBox())!.x).toBe(box.x);
  });
});
