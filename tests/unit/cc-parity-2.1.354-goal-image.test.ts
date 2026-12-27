import { describe, expect, test } from "vitest";

import { goalCommandWithImages, goalTextOf, planGoalSubmit } from "@/lib/shared/goal-dispatch";

/**
 * CC 2.1.354 parity — "Fixed /goal not setting a goal, or losing the file,
 * when sent with a file attached".
 *
 * `goalCommandWithImages` decides whether a composer submit carrying images
 * is a native `/goal <objective>` (set the goal + send with the images) or
 * stays on the plain-send path; `planGoalSubmit` decides what the goal-banner
 * composer does, so an image-only submit no longer clears the goal.
 */

const nobodyOwns = () => false;

describe("goalCommandWithImages", () => {
  test("`/goal <text>` with an image → set the goal, send the text", () => {
    expect(goalCommandWithImages("/goal fix the layout [Image #1] ", 1, nobodyOwns)).toEqual({
      goalText: "fix the layout",
      sendText: "fix the layout [Image #1]",
    });
  });

  test("the `/objective` alias counts", () => {
    expect(goalCommandWithImages("/objective ship it", 1, nobodyOwns)).toEqual({
      goalText: "ship it",
      sendText: "ship it",
    });
  });

  test("an image pasted before `/goal` keeps its token in the sent text", () => {
    expect(goalCommandWithImages("[Image #1] /goal match this mock", 1, nobodyOwns)).toEqual({
      goalText: "match this mock",
      sendText: "[Image #1] match this mock",
    });
  });

  test("no images → null (the regular slash dispatch handles it)", () => {
    expect(goalCommandWithImages("/goal fix the layout", 0, nobodyOwns)).toBeNull();
  });

  test("other commands with images stay on the plain-send path", () => {
    expect(goalCommandWithImages("/clear [Image #1]", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/compact focus here", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("look at /goal in the docs", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/goals fix it", 1, nobodyOwns)).toBeNull();
  });

  test("a user's own /goal (or a command owning the alias) wins", () => {
    expect(goalCommandWithImages("/goal fix it", 1, (h) => h === "goal")).toBeNull();
    expect(goalCommandWithImages("/objective fix it", 1, (h) => h === "objective")).toBeNull();
  });

  test("clear, --help, and no objective leave the goal alone", () => {
    expect(goalCommandWithImages("/goal clear", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/goal clear [Image #1]", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/goal --help", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/goal", 1, nobodyOwns)).toBeNull();
    expect(goalCommandWithImages("/goal [Image #1]", 1, nobodyOwns)).toBeNull();
  });
});

describe("planGoalSubmit (goal-banner composer)", () => {
  test("text → set the goal (attachment tokens stripped from the goal)", () => {
    expect(planGoalSubmit("fix the header [Image #1]", 1)).toEqual({ kind: "set-goal", goalText: "fix the header" });
    expect(planGoalSubmit("  fix it  ", 0)).toEqual({ kind: "set-goal", goalText: "fix it" });
  });

  test("image-only submit sends the image and does NOT clear the goal", () => {
    expect(planGoalSubmit("", 1)).toEqual({ kind: "send-only" });
    expect(planGoalSubmit("[Image #1] ", 1)).toEqual({ kind: "send-only" });
  });

  test("empty submit does nothing", () => {
    expect(planGoalSubmit("   ", 0)).toEqual({ kind: "none" });
  });

  test("text-only goals are kept as typed (only trimmed)", () => {
    expect(planGoalSubmit("  step one\n    indented  detail  ", 0)).toEqual({
      kind: "set-goal",
      goalText: "step one\n    indented  detail",
    });
    expect(planGoalSubmit("literal [Image #1] text", 0)).toEqual({ kind: "set-goal", goalText: "literal [Image #1] text" });
  });

  test("goalTextOf drops each token with its leading space, keeping indentation", () => {
    expect(goalTextOf("make [Image #1] look like [Image #2] this")).toBe("make look like this");
    expect(goalTextOf("[Image #1] fix it\n    carefully")).toBe("fix it\n    carefully");
  });
});
