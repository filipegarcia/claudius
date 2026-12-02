// Pin a DST-observing zone before any Date is constructed.
process.env.TZ = "America/New_York";

import { describe, expect, test } from "vitest";
import { localDayKey, trailingDays } from "@/lib/shared/trailing-days";

/**
 * CC 2.1.334 parity — "Fixed `/stats` leaving out today where daylight saving
 * time skips midnight". Claudius's Cost windows were `now - i * 24h`, which
 * skips a date after spring-forward and repeats one after fall-back.
 */
function consecutive(days: string[]): boolean {
  for (let i = 1; i < days.length; i++) {
    const [y, m, d] = days[i - 1].split("-").map(Number);
    const next = new Date(y, m - 1, d + 1, 12);
    if (localDayKey(next) !== days[i]) return false;
  }
  return true;
}

describe("trailingDays across DST", () => {
  test("just after spring-forward the 7-day window keeps yesterday", () => {
    const now = new Date(2026, 2, 9, 0, 30).getTime(); // Mar 9 00:30 EDT; Mar 8 was 23h
    const days = trailingDays(now, 7);
    expect(days).toHaveLength(7);
    expect(days.at(-1)).toBe("2026-03-09");
    expect(days).toContain("2026-03-08");
    expect(consecutive(days)).toBe(true);
    // The old arithmetic really did skip it:
    const old = Array.from({ length: 7 }, (_, i) => localDayKey(new Date(now - i * 86_400_000)));
    expect(old).not.toContain("2026-03-08");
  });

  test("just after fall-back the window lists each date once", () => {
    const now = new Date(2026, 10, 1, 23, 30).getTime(); // Nov 1 23:30 EST; Nov 1 was 25h
    const days = trailingDays(now, 30);
    expect(new Set(days).size).toBe(30);
    expect(days.at(-1)).toBe("2026-11-01");
    expect(consecutive(days)).toBe(true);
  });

  test("an ordinary day gives n consecutive dates ending today, oldest first", () => {
    const now = new Date(2026, 5, 15, 9).getTime();
    expect(trailingDays(now, 3)).toEqual(["2026-06-13", "2026-06-14", "2026-06-15"]);
  });
});
