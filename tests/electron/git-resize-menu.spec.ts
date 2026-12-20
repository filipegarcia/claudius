import { expect, test } from "@playwright/test";
import { launchElectron, teardownElectron } from "./launch";

for (const release of ["right only", "left first", "right first"] as const) {
  const chord = release !== "right only";
  test(`Git seam after dismissing the Electron menu (${release})`, async ({ request, baseURL }) => {
    const { workspaces } = await (await request.get("/api/workspaces")).json();
    const url = new URL(`/${workspaces[0].id}/git`, baseURL);
    const launched = await launchElectron({ startUrl: url.origin });
    try {
      const { app } = launched;
      // The splash screen can be firstWindow().
      const renderer = () => app.windows().find(p => p.url().startsWith(url.origin + "/"));
      await expect.poll(() => !!renderer(), { timeout: 45000 }).toBe(true);
      const page = renderer()!;
      await page.route(`**/api/workspaces/${workspaces[0].id}/git/status`, route =>
        route.fulfill({ json: {
          isRepo: true, repoRoot: "/tmp/git-resize-menu", branch: "test",
          ahead: 0, behind: 0, files: [],
        } }),
      );
      await page.goto(url.href);
      const seam = page.getByTestId("git-panel-resizer");
      await expect(seam).toBeVisible({ timeout: 45000 });

      // Keep the production context-menu listener and native popup. Dismiss
      // without selecting a command, then resume input after the close event.
      const menu = await app.evaluateHandle(({ Menu }) => {
        const events: string[] = [];
        const popup = Menu.prototype.popup;
        Menu.prototype.popup = function (options) {
          this.once("menu-will-show", () => {
            events.push("show");
            setTimeout(() => this.closePopup(), 100);
          });
          this.once("menu-will-close", () => events.push("close"));
          popup.call(this, options);
        };
        return events;
      });

      const box = (await seam.boundingBox())!;
      const move = (offset: number) =>
        page.mouse.move(box.x + box.width / 2 + offset, box.y + box.height / 2);
      const delta = async () => Math.round((await seam.boundingBox())!.x - box.x);
      await seam.evaluate(el => {
        el.addEventListener("pointerup", () => el.setAttribute("data-ended", "yes"));
        el.addEventListener("pointermove", event => {
          el.setAttribute("data-buttons", String((event as PointerEvent).buttons));
        });
        el.addEventListener("lostpointercapture", event => {
          el.setAttribute("data-lost-buttons", String((event as PointerEvent).buttons));
        });
      });
      await move(0);
      if (chord) {
        await page.mouse.down();
        await move(10);
        await expect.poll(delta).toBe(10);
      }
      await page.mouse.down({ button: "right" });
      await expect.poll(() => menu.jsonValue()).toEqual(["show", "close"]);
      await move(30);
      await expect.poll(delta).toBe(30);
      const leftFirst = release === "left first";
      await page.mouse.up({ button: leftFirst ? "left" : "right" });
      // Electron 42 reports zero on lostpointercapture even during a chord.
      // The move delivered at the first release still carries the held button.
      await expect(seam).toHaveAttribute("data-lost-buttons", "0");
      if (chord) {
        await expect(seam).toHaveAttribute("data-buttons", leftFirst ? "2" : "1");
      }
      await move(60);
      if (chord) await page.mouse.up({ button: leftFirst ? "right" : "left" });
      expect(await seam.getAttribute("data-ended")).toBe(chord ? null : "yes");
      expect(await delta()).toBe(30);
    } finally {
      await teardownElectron(launched);
    }
  });
}
