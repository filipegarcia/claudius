import { test, expect, type Page } from "../helpers/test";

/**
 * Regression coverage for the "+" new-session button position.
 *
 * The button used to be pinned to the far-right end of the tab bar, with
 * a wide gap between the last tab and the button. The expected layout is
 * the opposite — the "+" sits flush against the right edge of the last
 * (visible) tab, and the empty space stretches between the "+" and the
 * trailing chevron / close-all controls.
 *
 *   [tab1][tab2][tab3][+]  ────empty──── [chevron?] [x]
 *
 * Two scenarios:
 *   1. No overflow (few tabs, wide viewport) — "+" hugs the last tab and
 *      sits well to the LEFT of the close-all "[x]" button.
 *   2. Overflow (many tabs, narrow viewport) — "+" hugs the last *visible*
 *      tab and still sits to the LEFT of the chevron + close-all controls,
 *      i.e. it remains INSIDE the tab strip, not pushed to the bar's end.
 */

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

async function waitForBoundSession(page: Page, opts: { not?: string } = {}): Promise<string> {
  await page.waitForURL(
    (url) => {
      const m = String(url).match(SESSION_RE);
      if (!m) return false;
      if (opts.not && m[1] === opts.not) return false;
      return true;
    },
    { timeout: 30_000 },
  );
  const id = page.url().match(SESSION_RE)?.[1];
  expect(id).toMatch(/^[0-9a-f-]{36}$/i);
  return id!;
}

type Edge = { left: number; right: number };

/**
 * Every rect these assertions compare, read in ONE synchronous DOM pass.
 *
 * Separate `boundingBox()` calls can straddle a re-layout. A tab's label keeps
 * resolving after it opens (id prefix "747e8ea9" → "Dec 11 at 8:27 PM", ~9
 * more mono chars ≈ 63px), and an unread badge can land on it. On CI the
 * "+" was read 63px right of a tab box read a moment earlier, even though
 * the "+" (the scroller's next sibling) is flush in every real frame.
 *
 * `lastVisibleTab` is the rightmost tab marked `data-tab-hidden="false"`
 * (tabs render in document order), or null while none is. Right after a tab
 * opens, the strip smooth-scrolls it into view and can briefly mark every
 * tab hidden.
 */
async function stripGeometry(page: Page) {
  return page.evaluate(() => {
    const edge = (el: Element | null | undefined) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { left: r.left, right: r.right };
    };
    const visible = document.querySelectorAll(
      '[data-testid="session-tab"][data-tab-hidden="false"]',
    );
    return {
      visibleCount: visible.length,
      lastVisibleTab: edge(visible[visible.length - 1]),
      plus: edge(document.querySelector('button[title="New session tab"]')),
      chevron: edge(document.querySelector('[data-testid="session-tabs-overflow"]')),
      closeAll: edge(document.querySelector('button[title="Close all tabs"]')),
    };
  });
}

/** px between the last visible tab's right edge and the "+" left edge. */
function plusGap(lastTab: Edge, plus: Edge): number {
  return plus.left - lastTab.right;
}

test.describe("Session tabs — '+' button sits flush to the right of the last tab", () => {
  test("no overflow: '+' hugs the last tab, NOT pinned to the bar's far right", async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(60_000);

    // Reset persisted tab strip so leftover tabs from prior runs don't
    // leak into the layout we're measuring.
    await page.request.put(`${baseURL}/api/sessions/open-tabs`, {
      data: { tabs: [], activeId: null },
    });

    // Wide viewport so the handful of tabs we open never overflow.
    await page.setViewportSize({ width: 1600, height: 800 });

    await page.goto("/");
    const idA = await waitForBoundSession(page);

    const newTabBtn = page.locator('button[title="New session tab"]');
    // Open two extra tabs so we have three total — comfortable for the
    // 1600px viewport, far from triggering overflow.
    let last = idA;
    for (let i = 0; i < 2; i++) {
      await newTabBtn.click();
      last = await waitForBoundSession(page, { not: last });
    }
    await expect(
      page.locator('[data-testid="session-tab"][data-tab-hidden="false"]'),
    ).toHaveCount(3);

    // No chevron expected at this viewport width.
    await expect(page.getByTestId("session-tabs-overflow")).toHaveCount(0);

    // Each sample is one atomic read (see stripGeometry); polling only rides
    // out the frames where labels / badges are still landing.
    // ── Assertion 1: "+" hugs the right edge of the last tab. The button is
    // the scroller's next sibling, so its left edge sits within a couple of
    // pixels of the last tab's right edge (gap-px adds 1px between siblings).
    // ── Assertion 2: "+" is NOT at the bar's far right: substantial empty
    // space between the "+" right edge and the close-all "[x]" left edge.
    await expect
      .poll(
        async () => {
          const g = await stripGeometry(page);
          if (!g.lastVisibleTab || !g.plus || !g.closeAll) return "strip not rendered";
          const gap = plusGap(g.lastVisibleTab, g.plus);
          if (gap >= 8) return `'+' not flush after the last tab — gap was ${gap}px`;
          if (gap < -1) return `'+' overlaps the last tab — gap was ${gap}px`;
          const trailing = g.closeAll.left - g.plus.right;
          if (trailing <= 200) return `'+' pinned toward the far right — only ${trailing}px before [x]`;
          return "ok";
        },
        { message: "'+' hugs the last tab, with empty space before [x]", timeout: 10_000 },
      )
      .toBe("ok");
  });

  test("overflow: '+' hugs the last VISIBLE tab and still sits inside the strip", async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(120_000);

    await page.request.put(`${baseURL}/api/sessions/open-tabs`, {
      data: { tabs: [], activeId: null },
    });

    // Narrow viewport mirrors the overflow spec so ~6 tabs are enough to
    // push some into the chevron menu. 800px (strip ~352px), not 700: at 700
    // the strip (~252px) barely holds one ~197px tab, and on CI an
    // unread-notification badge widens it past the strip, leaving no tab
    // fully visible for this assertion to anchor on.
    await page.setViewportSize({ width: 800, height: 800 });

    await page.goto("/");
    const idA = await waitForBoundSession(page);

    const newTabBtn = page.locator('button[title="New session tab"]');
    let last = idA;
    for (let i = 0; i < 6; i++) {
      await newTabBtn.click();
      last = await waitForBoundSession(page, { not: last });
    }

    // Wait for overflow to settle.
    const overflowBtn = page.getByTestId("session-tabs-overflow");
    await expect(overflowBtn).toBeVisible({ timeout: 5_000 });

    const hiddenCount = await page
      .locator('[data-testid="session-tab"][data-tab-hidden="true"]')
      .count();
    expect(hiddenCount, "test only makes sense when something overflowed").toBeGreaterThan(0);

    // The strip is still smooth-scrolling the newest tab into view, and while
    // it does it can mark every tab hidden. The old check ran a hard
    // expect(visible > 0) inside this poll, and the throw ended the poll on
    // its first sample (CI: failed 0.1s in, mid-scroll). Report "not yet"
    // instead and let the poll retry, sampling everything atomically.
    // ── "+" hugs the last VISIBLE tab and stays to the LEFT of the chevron
    // and the close-all button.
    await expect
      .poll(
        async () => {
          const g = await stripGeometry(page);
          if (!g.lastVisibleTab) return "no tab marked visible yet";
          if (!g.plus || !g.chevron || !g.closeAll) return "strip controls not rendered";
          const gap = plusGap(g.lastVisibleTab, g.plus);
          if (gap >= 8) return `'+' not flush after the last visible tab — gap was ${gap}px`;
          if (gap < -1) return `'+' overlaps the last visible tab — gap was ${gap}px`;
          if (g.plus.right > g.chevron.left + 1) return "'+' overlaps the chevron";
          if (g.plus.right >= g.closeAll.left) return "'+' overlaps close-all";
          return "ok";
        },
        { message: "'+' hugs the last visible tab, inside the strip", timeout: 10_000 },
      )
      .toBe("ok");
  });
});
