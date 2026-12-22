import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

import {
  clearSessionGoal,
  getSessionGoal,
  setGoalAchieved,
  setSessionGoal,
} from "@/lib/server/sessions-db";
import { openDb } from "@/lib/server/db";
import { GoalBanner } from "@/components/chat/GoalBanner";
import type { GoalState } from "@/lib/client/types";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.354 parity — "Improved /goal: … it says when only a limit such as
 * 'or stop after 20 turns' ended the goal".
 *
 * `report_goal_achieved` takes `outcome: "limit_reached"`; the end reason is
 * persisted (migration 027, `goal_ended_by`) as `endedBy: "limit"` and the
 * banner shows a neutral "limit reached" strip instead of celebrating.
 */

let tmp: TmpHome;
const CWD = "/tmp/fake-claudius-goal-limit-workspace";

beforeEach(async () => {
  tmp = makeTempHome();
  await openDb(CWD);
});

afterEach(() => {
  tmp.restore();
});

describe("goal endedBy persistence", () => {
  test("an active goal has no end reason", async () => {
    const set = await setSessionGoal(CWD, "s1", "Ship it or stop after 20 turns");
    expect(set.endedBy).toBeNull();
    expect((await getSessionGoal(CWD, "s1")).endedBy).toBeNull();
    expect((await getSessionGoal(CWD, "nope")).endedBy).toBeNull();
  });

  test("default end is achieved", async () => {
    await setSessionGoal(CWD, "s1", "Ship it");
    const done = await setGoalAchieved(CWD, "s1", "Shipped.");
    expect(done).toMatchObject({ achieved: true, endedBy: "achieved", summary: "Shipped." });
    expect((await getSessionGoal(CWD, "s1")).endedBy).toBe("achieved");
  });

  test("a limit end can later be upgraded to achieved (user said keep going)", async () => {
    await setSessionGoal(CWD, "s1", "Fix the flaky test or stop after 20 turns");
    await setGoalAchieved(CWD, "s1", "Stopped at 20 turns.", "limit");
    const done = await setGoalAchieved(CWD, "s1", "Fixed the retry path.", "achieved");
    expect(done).toMatchObject({ achieved: true, endedBy: "achieved", summary: "Fixed the retry path." });
    expect((await getSessionGoal(CWD, "s1")).endedBy).toBe("achieved");
  });

  test("a limit end round-trips with its summary", async () => {
    await setSessionGoal(CWD, "s1", "Fix the flaky test or stop after 20 turns");
    const ended = await setGoalAchieved(CWD, "s1", "Stopped at 20 turns; narrowed it to the retry path.", "limit");
    expect(ended).toMatchObject({
      achieved: true,
      endedBy: "limit",
      summary: "Stopped at 20 turns; narrowed it to the retry path.",
    });
    expect(typeof ended.achievedAt).toBe("number");
    const read = await getSessionGoal(CWD, "s1");
    expect(read.endedBy).toBe("limit");
    expect(read.goal).toBe("Fix the flaky test or stop after 20 turns");
  });

  test("replacing or clearing a goal resets the end reason", async () => {
    await setSessionGoal(CWD, "s1", "First");
    await setGoalAchieved(CWD, "s1", "Limit hit.", "limit");
    const replaced = await setSessionGoal(CWD, "s1", "Second");
    expect(replaced.endedBy).toBeNull();
    expect((await getSessionGoal(CWD, "s1")).endedBy).toBeNull();

    await setGoalAchieved(CWD, "s1", "Limit hit again.", "limit");
    expect((await clearSessionGoal(CWD, "s1")).endedBy).toBeNull();
    // A fresh goal on the same row isn't carrying the old reason.
    await setSessionGoal(CWD, "s1", "Third");
    await setGoalAchieved(CWD, "s1", "Done.");
    expect((await getSessionGoal(CWD, "s1")).endedBy).toBe("achieved");
  });

  test("a legacy ended row (pre-027, NULL column) reads as achieved", async () => {
    await setSessionGoal(CWD, "s1", "Legacy goal");
    const db = await openDb(CWD);
    db.prepare(
      "UPDATE sessions SET goal_achieved = 1, goal_summary = 'Old win.', goal_achieved_at = 1, goal_ended_by = NULL WHERE id = ?",
    ).run("s1");
    expect(await getSessionGoal(CWD, "s1")).toMatchObject({ achieved: true, endedBy: "achieved" });
  });
});

describe("GoalBanner limit-reached strip", () => {
  const base: GoalState = {
    text: "Fix the flaky test or stop after 20 turns",
    achieved: true,
    summary: "Stopped at 20 turns; narrowed it to the retry path.",
    setAt: 1,
    achievedAt: 2,
    endedBy: "limit",
  };
  const render = (goal: GoalState) =>
    renderToStaticMarkup(createElement(GoalBanner, { goal, onClear: async () => ({ ok: true as const }), onSubmitGoal: () => {} }));

  test("limit end → neutral label + summary, no celebration", () => {
    const html = render(base);
    expect(html).toContain('data-testid="goal-banner-limit"');
    expect(html).toContain("Goal ended — limit reached");
    expect(html).toContain("Stopped at 20 turns; narrowed it to the retry path.");
    expect(html).toContain('data-ended-by="limit"');
    expect(html).toContain('data-achieved="0"');
    expect(html).not.toContain("Goal achieved");
    expect(html).not.toContain("emerald");
  });

  test("achieved end still celebrates", () => {
    const html = render({ ...base, endedBy: "achieved" });
    expect(html).toContain("Goal achieved");
    expect(html).toContain('data-achieved="1"');
    expect(html).not.toContain("limit reached");
  });
});
