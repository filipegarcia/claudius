import { expect, test } from "../helpers/test";

test("New DM allows Tab and Shift+Tab out while keeping the draft open", async ({ page }) => {
  const server = process.env.NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL ?? "http://localhost:8787";
  await page.route(`${server}/**`, (route) => {
    if (route.request().resourceType() === "eventsource") {
      return route.fulfill({ status: 204 });
    }
    return route.fulfill({ json: { rooms: [], conversations: [] } });
  });
  await page.addInitScript(() => {
    localStorage.setItem("claudius.community.nick", "tester");
    localStorage.setItem("claudius.community.consent", "yes");
  });
  await page.goto("/community");
  await page.getByTestId("community-dm-new").click();
  const dialog = page.getByTestId("community-new-dm-modal");
  const peer = dialog.getByTestId("community-new-dm-peer");
  const body = dialog.getByTestId("community-new-dm-body");
  await expect(peer).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(dialog.getByTitle("Close")).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(dialog.locator(":focus")).toHaveCount(0);
  await expect(dialog).toBeVisible();

  await peer.fill("recipient");
  await page.keyboard.press("Tab");
  await expect(body).toBeFocused();
  const send = dialog.getByTestId("community-new-dm-send");
  const cancel = dialog.getByRole("button", { name: "Cancel" });
  await body.fill("   ");
  await expect(send).toBeDisabled();
  await page.keyboard.press("Tab");
  await expect(cancel).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.locator(":focus")).toHaveCount(0);
  await expect(dialog).toBeVisible();

  await body.fill("unsent draft");
  await expect(send).toBeEnabled();
  await page.keyboard.press("Tab");
  await expect(cancel).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(send).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.locator(":focus")).toHaveCount(0);
  await expect(dialog).toBeVisible();
  await expect(body).toHaveValue("unsent draft");
});
