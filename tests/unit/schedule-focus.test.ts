import { describe, expect, test } from "vitest";

import { applyScheduleFocus, readScheduleFocus } from "@/lib/shared/schedule-focus";

/**
 * The Schedule page's `?job=&run=` (rust/TODO.md U15a4), where a finished
 * run's notification lands: the first jobs reply selects that job and its
 * detail opens that run. An id the reply doesn't hold just shows the page.
 */

const params = (q: string) => new URLSearchParams(q);
const JOBS = [{ id: "job-a" }, { id: "job-b" }];

describe("readScheduleFocus", () => {
  test("job and run", () => {
    expect(readScheduleFocus(params("job=job-b&run=run-9"))).toEqual({ job: "job-b", run: "run-9" });
  });
  test("a job alone", () => {
    expect(readScheduleFocus(params("job=job-b"))).toEqual({ job: "job-b", run: null });
    expect(readScheduleFocus(params("job=job-b&run="))).toEqual({ job: "job-b", run: null });
  });
  test("no job: none (a run alone names nothing)", () => {
    expect(readScheduleFocus(params(""))).toBeNull();
    expect(readScheduleFocus(params("run=run-9"))).toBeNull();
    expect(readScheduleFocus(params("job=&run=run-9"))).toBeNull();
    expect(readScheduleFocus(null)).toBeNull();
  });
});

describe("applyScheduleFocus", () => {
  test("a job the reply holds: that job, and its run", () => {
    expect(applyScheduleFocus(JOBS, { job: "job-b", run: "run-9" })).toEqual({
      job: "job-b",
      run: "run-9",
    });
    expect(applyScheduleFocus(JOBS, { job: "job-b", run: null })).toEqual({ job: "job-b", run: null });
  });
  test("an unknown job, or none: the page's own pick", () => {
    expect(applyScheduleFocus(JOBS, { job: "job-zz", run: "run-9" })).toBeNull();
    expect(applyScheduleFocus([], { job: "job-b", run: "run-9" })).toBeNull();
    expect(applyScheduleFocus(JOBS, null)).toBeNull();
  });
});
