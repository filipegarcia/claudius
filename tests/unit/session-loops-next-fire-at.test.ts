import { describe, expect, test } from "vitest";
import {
  applyCronListNextFireAt,
  cronNextFireInSec,
  readCronCreateNextFireAt,
  readCronListNextFireAt,
} from "@/lib/shared/session-loops";

/** SDK 0.3.299 — optional `nextFireAt` (epoch ms) on CronCreate / CronList output. */
describe("readCronCreateNextFireAt", () => {
  test("reads a positive finite number", () => {
    expect(readCronCreateNextFireAt({ id: "a", nextFireAt: 1_700_000_000_000 })).toBe(1_700_000_000_000);
  });
  test("ignores absent, non-numeric, non-finite and non-positive values", () => {
    for (const v of [undefined, null, "x", NaN, Infinity, 0, -5]) {
      expect(readCronCreateNextFireAt({ nextFireAt: v })).toBeUndefined();
    }
    expect(readCronCreateNextFireAt(undefined)).toBeUndefined();
    expect(readCronCreateNextFireAt("nope")).toBeUndefined();
  });
});

describe("readCronListNextFireAt", () => {
  test("maps job ids to nextFireAt, skipping unusable entries", () => {
    const m = readCronListNextFireAt({
      jobs: [
        { id: "a", nextFireAt: 100 },
        { id: "b" },
        { id: "", nextFireAt: 5 },
        { nextFireAt: 7 },
        null,
        { id: "c", nextFireAt: "9" },
      ],
    });
    expect([...m.entries()]).toEqual([["a", 100]]);
  });
  test("tolerates a missing / malformed jobs array", () => {
    expect(readCronListNextFireAt(undefined).size).toBe(0);
    expect(readCronListNextFireAt({ jobs: "x" }).size).toBe(0);
  });
});

describe("applyCronListNextFireAt", () => {
  test("updates known loops only and returns the same object when nothing changes", () => {
    const loops = { a: { nextFireAt: 1 }, b: {} };
    const next = applyCronListNextFireAt(loops, new Map([["a", 2], ["zzz", 3]]));
    expect(next).toEqual({ a: { nextFireAt: 2 }, b: {} });
    expect(next).not.toBe(loops);
    expect(applyCronListNextFireAt(loops, new Map([["a", 1]]))).toBe(loops);
  });
});

describe("cronNextFireInSec", () => {
  const base = { kind: "cron" as const, cancelled: false };
  test("seconds until a future nextFireAt", () => {
    expect(cronNextFireInSec({ ...base, nextFireAt: 61_000 }, 1_000)).toBe(60);
  });
  test("null when stale, cancelled, absent or a wake-up", () => {
    expect(cronNextFireInSec({ ...base, nextFireAt: 500 }, 1_000)).toBeNull();
    expect(cronNextFireInSec({ ...base, cancelled: true, nextFireAt: 99_000 }, 1_000)).toBeNull();
    expect(cronNextFireInSec({ ...base }, 1_000)).toBeNull();
    expect(cronNextFireInSec({ kind: "wakeup", cancelled: false, nextFireAt: 99_000 }, 1_000)).toBeNull();
  });
});
