import { describe, expect, test } from "vitest";
import { describeCron, nextFires } from "@/lib/shared/cron";

/**
 * CC 2.1.334 parity — "Fixed scheduled tasks with a cron step over 59 minutes
 * or 23 hours being listed with an interval they do not run at". cron-parser
 * clamps an over-range step to the field's start value, so the description
 * must follow what actually fires, not the step as written.
 */
describe("describeCron — over-range steps", () => {
  test("*/90 in the minute field reads as hourly, matching when it fires", () => {
    expect(describeCron("*/90 * * * *")).toBe("Every hour");
    const fires = nextFires("*/90 * * * *", 3, new Date(2026, 0, 1, 0, 30));
    expect(fires.map((d) => d.getMinutes())).toEqual([0, 0, 0]);
    expect(fires.map((d) => d.getHours())).toEqual([1, 2, 3]);
  });

  test("*/60 minutes and */24 hours are not described as written", () => {
    expect(describeCron("*/60 * * * *")).not.toMatch(/60 minutes/);
    expect(describeCron("0 */24 * * *")).not.toMatch(/24 hours/);
  });

  test("*/30 in the hour field reads as once a day at midnight", () => {
    expect(describeCron("0 */30 * * *")).toBe("At 12:00 AM");
  });

  test("an over-range step keeps the other fields", () => {
    expect(describeCron("*/90 9-17 * * *")).toBe("Every hour, between 09:00 AM and 05:00 PM");
  });

  test("in-range steps keep their usual wording", () => {
    expect(describeCron("*/15 * * * *")).toBe("Every 15 minutes");
    expect(describeCron("*/45 * * * *")).toBe("Every 45 minutes");
    expect(describeCron("0 */2 * * *")).toBe("On the hour, every 2 hours");
    expect(describeCron("0 9 * * 1-5")).toBe("At 09:00 AM, Monday through Friday");
  });

  test("invalid expressions are still reported as invalid", () => {
    expect(describeCron("*/90 nope * * *")).toBe("invalid expression");
  });
});
