import { describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { PlanUsageCard } from "@/components/panels/widgets/PlanUsageCard";
import type { PlanRateLimits } from "@/lib/client/types";

/**
 * CC 2.1.335 — "Improved `/usage` for screen readers: each limit's percentage
 * is now read once, not twice". The usage card's bar was a `progressbar` with
 * `aria-valuenow` next to the visible "N% used" text, so a screen reader read
 * the percentage twice (and still read a number when the text said "limit
 * hit"). The bar is now decorative; the text is the one announcement.
 */

const FUTURE = new Date(Date.now() + 3 * 24 * 3600 * 1000).toISOString();

function plan(fiveHour: number, sevenDay: number): PlanRateLimits {
  return {
    subscriptionType: "max",
    rateLimitsAvailable: true,
    rateLimits: {
      fiveHour: { utilization: fiveHour, resetsAt: FUTURE },
      sevenDay: { utilization: sevenDay, resetsAt: FUTURE },
    },
  } as PlanRateLimits;
}

function render(props: Parameters<typeof PlanUsageCard>[0]): string {
  return renderToStaticMarkup(createElement(PlanUsageCard, props));
}

/** Text a screen reader reaches: markup minus aria-hidden subtrees, tags stripped. */
function accessibleText(html: string): string {
  // The decorative bar is a self-contained div pair; drop aria-hidden elements
  // (and their single nested child) before stripping tags.
  const withoutHidden = html.replace(/<div[^>]*aria-hidden="true"[^>]*>(?:<div[^>]*><\/div>)?<\/div>/g, "");
  return withoutHidden.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
}

function count(haystack: string, needle: string): number {
  return haystack.split(needle).length - 1;
}

describe("PlanUsageCard — one announcement per limit", () => {
  test("no progressbar role or aria-value* on the bars", () => {
    const html = render({ planUsage: plan(37, 64), model: null, effort: "medium" });
    expect(html).toContain('data-testid="plan-usage-card"');
    expect(html).not.toContain('role="progressbar"');
    expect(html).not.toMatch(/aria-value(now|min|max)/);
    expect(count(html, 'data-testid="plan-usage-bar"')).toBe(2);
    expect(count(html, 'aria-hidden="true"')).toBeGreaterThanOrEqual(2);
    expect(html).toMatch(/data-testid="plan-usage-bar"[^>]*aria-hidden="true"/);
  });

  test("each percentage appears once in accessible text, after its label", () => {
    const text = accessibleText(render({ planUsage: plan(37, 64), model: null, effort: "medium" }));
    expect(count(text, "37%")).toBe(1);
    expect(count(text, "64%")).toBe(1);
    expect(text).toMatch(/5-hour limit 37% used/);
    expect(text).toMatch(/Weekly limit 64% used/);
  });

  test("a hard stop says 'limit hit' and no percentage", () => {
    const html = render({
      planUsage: null,
      rateLimitEvents: [
        {
          status: "rejected",
          rateLimitType: "seven_day",
          utilization: 1,
          resetsAt: Math.floor(Date.now() / 1000) + 3600,
        },
      ],
      model: null,
      effort: "medium",
    });
    const text = accessibleText(html);
    expect(text).toMatch(/Weekly limit limit hit/);
    expect(text).not.toMatch(/\d+%/);
    expect(html).not.toContain("aria-valuenow");
  });
});
