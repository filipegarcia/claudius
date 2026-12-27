import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import {
  annotateAllowedCiFailures,
  ciAllowedFailures,
  ciVerdict,
  DEFAULT_CI_ALLOWED_FAILURES,
  failingAllowedChecks,
  watchCiWith,
  type CiWatchDeps,
} from "../../scripts/sdk-update/orchestrate";
import {
  autoMergeWith,
  deterministicBlockers,
  unstableOnlyFromAllowedFailures,
  type AutoMergeDeps,
  type PrMergeFacts,
} from "../../scripts/sdk-update/merge-gate";

/**
 * rust-app.yml runs its Linux and Windows jobs with `continue-on-error: true`
 * (the Windows one fails today). `gh pr checks` still reports them as
 * failed, so without an allowed-failure list every pipeline PR touching
 * rust/ was judged red: a fix session, a draft, a needs-human label.
 */

const WIN = "rust-app (windows-latest)";
const LINUX = "rust-app (ubuntu-latest)";

let saved: string | undefined;
beforeEach(() => {
  saved = process.env.PIPELINE_CI_ALLOWED_FAILURES;
  delete process.env.PIPELINE_CI_ALLOWED_FAILURES;
});
afterEach(() => {
  if (saved === undefined) delete process.env.PIPELINE_CI_ALLOWED_FAILURES;
  else process.env.PIPELINE_CI_ALLOWED_FAILURES = saved;
});

describe("ciAllowedFailures", () => {
  test("defaults to the two continue-on-error rust-app jobs", () => {
    expect(DEFAULT_CI_ALLOWED_FAILURES).toEqual([LINUX, WIN]);
    expect(ciAllowedFailures()).toEqual([LINUX, WIN]);
  });
  test("PIPELINE_CI_ALLOWED_FAILURES replaces it (comma-separated, trimmed)", () => {
    expect(ciAllowedFailures({ PIPELINE_CI_ALLOWED_FAILURES: " e2e (shard 1) ,codeql,," })).toEqual([
      "e2e (shard 1)",
      "codeql",
    ]);
    process.env.PIPELINE_CI_ALLOWED_FAILURES = WIN;
    expect(ciAllowedFailures()).toEqual([WIN]);
  });
  test("set but empty allows nothing", () => {
    expect(ciAllowedFailures({ PIPELINE_CI_ALLOWED_FAILURES: "" })).toEqual([]);
    process.env.PIPELINE_CI_ALLOWED_FAILURES = "";
    expect(ciVerdict([{ name: WIN, bucket: "fail" }, { name: "lint", bucket: "pass" }])).toBe("fail");
  });
});

describe("ciVerdict with allowed failures", () => {
  test("an allowed check failing doesn't make CI red", () => {
    expect(ciVerdict([{ name: "lint", bucket: "pass" }, { name: WIN, bucket: "fail" }])).toBe("pass");
    expect(ciVerdict([{ name: "lint", bucket: "pass" }, { name: LINUX, bucket: "cancel" }])).toBe("pass");
  });
  test("any other failure still does", () => {
    expect(
      ciVerdict([
        { name: WIN, bucket: "fail" },
        { name: "rust-app (macos-latest)", bucket: "fail" },
      ]),
    ).toBe("fail");
    expect(ciVerdict([{ name: "e2e", bucket: "fail" }])).toBe("fail");
    // A row without a name can't be on the list.
    expect(ciVerdict([{ bucket: "fail" }])).toBe("fail");
  });
  test("an allowed failure plus a pending check is pending", () => {
    expect(ciVerdict([{ name: WIN, bucket: "fail" }, { name: "e2e", bucket: "pending" }])).toBe("pending");
  });
  test("an allowed check that is still running is waited for like any other", () => {
    expect(ciVerdict([{ name: "lint", bucket: "pass" }, { name: WIN, bucket: "pending" }])).toBe("pending");
  });
  test("an explicit list overrides the env", () => {
    expect(ciVerdict([{ name: WIN, bucket: "fail" }], [])).toBe("fail");
    expect(ciVerdict([{ name: "e2e", bucket: "fail" }], ["e2e"])).toBe("pass");
  });
  test("failingAllowedChecks names them", () => {
    expect(
      failingAllowedChecks([
        { name: WIN, bucket: "fail" },
        { name: LINUX, bucket: "pass" },
        { name: "e2e", bucket: "fail" },
      ]),
    ).toEqual([WIN]);
  });
});

function fakeDeps(script: Array<ReturnType<CiWatchDeps["readChecks"]>>) {
  let clock = 0;
  let reads = 0;
  const watches: number[] = [];
  const sleeps: number[] = [];
  const logs: string[] = [];
  const deps: CiWatchDeps = {
    readChecks: () => script[Math.min(reads++, script.length - 1)],
    // gh's `--watch --fail-fast` returns at once when any check has failed.
    waitForChecks: () => {
      watches.push(clock);
    },
    sleep: (ms) => {
      sleeps.push(ms);
      clock += ms;
    },
    now: () => clock,
    log: (line) => logs.push(line),
  };
  return { deps, watches, sleeps, logs, reads: () => reads };
}

describe("watchCiWith with allowed failures", () => {
  const allowedFail = { name: WIN, bucket: "fail" };

  test("an allowed failure can't end the watch red", () => {
    const { deps, logs } = fakeDeps([{ rows: [{ name: "lint", bucket: "pass" }, allowedFail] }]);
    expect(watchCiWith(deps)).toEqual({ passed: true, verdict: "pass" });
    expect(logs).toEqual([
      `CI check "${WIN}" failed, but it is allowed to fail (PIPELINE_CI_ALLOWED_FAILURES) — not counting it`,
    ]);
  });

  test("while it is failing and others are pending, it polls instead of spinning on --fail-fast", () => {
    const pending = { rows: [allowedFail, { name: "e2e", bucket: "pending" }] };
    const { deps, watches, sleeps, logs } = fakeDeps([
      pending,
      pending,
      pending,
      { rows: [allowedFail, { name: "e2e", bucket: "pass" }] },
    ]);
    expect(watchCiWith(deps)).toEqual({ passed: true, verdict: "pass" });
    expect(watches).toEqual([]); // --fail-fast would return at once on the allowed failure
    expect(sleeps).toEqual([30_000, 30_000, 30_000]);
    expect(logs).toHaveLength(1); // logged once, not once per lap
  });

  test("a check stuck pending next to an allowed failure is bounded by the watch budget", () => {
    const { deps, watches, reads } = fakeDeps([{ rows: [allowedFail, { name: "e2e", bucket: "pending" }] }]);
    const result = watchCiWith(deps);
    expect(result).toEqual({ passed: false, verdict: "pending" });
    expect(watches).toEqual([]);
    // 120 min budget at 30 s per lap → about 240 reads, not thousands
    expect(reads()).toBeLessThanOrEqual(241);
  });

  test("a real failure next to an allowed one is still red", () => {
    const { deps } = fakeDeps([
      { rows: [allowedFail, { name: "e2e", bucket: "pending" }] },
      { rows: [allowedFail, { name: "e2e", bucket: "fail" }] },
    ]);
    expect(watchCiWith(deps)).toEqual({ passed: false, verdict: "fail" });
  });

  test("with no allowed failure yet, a pending PR still blocks on gh's watch", () => {
    const { deps, watches } = fakeDeps([
      { rows: [{ name: WIN, bucket: "pending" }] },
      { rows: [{ name: WIN, bucket: "pass" }] },
    ]);
    expect(watchCiWith(deps)).toEqual({ passed: true, verdict: "pass" });
    expect(watches).toHaveLength(1);
  });

  test("deps can carry their own list", () => {
    const { deps } = fakeDeps([{ rows: [allowedFail] }]);
    deps.allowedFailures = [];
    expect(watchCiWith(deps)).toEqual({ passed: false, verdict: "fail" });
  });
});

describe("the fix prompt's check table", () => {
  const table = [
    "lint\tpass\t1m\thttps://x/1",
    `${WIN}\tfail\t9m\thttps://x/2`,
    "e2e\tfail\t20m\thttps://x/3",
  ].join("\n");

  test("names the allowed checks present, under the unchanged table", () => {
    const out = annotateAllowedCiFailures(table);
    expect(out.startsWith(table)).toBe(true);
    expect(out).toContain(`Allowed to fail (PIPELINE_CI_ALLOWED_FAILURES): \`${WIN}\`.`);
    expect(out).not.toContain(LINUX);
  });
  test("adds nothing when none is present or the list is empty", () => {
    expect(annotateAllowedCiFailures("lint\tpass")).toBe("lint\tpass");
    expect(annotateAllowedCiFailures(table, [])).toBe(table);
  });
});

describe("the merge gate and GitHub's UNSTABLE state", () => {
  const facts = (over: Partial<PrMergeFacts> = {}): PrMergeFacts => ({
    number: 1,
    url: "https://x/pull/1",
    title: "t",
    state: "OPEN",
    isDraft: false,
    baseRefName: "main",
    headRefName: "sdk-update/0.3.360",
    headRefOid: "a".repeat(40),
    mergeable: "MERGEABLE",
    mergeStateStatus: "UNSTABLE",
    reviewDecision: "",
    labels: [],
    body: "notes",
    ...over,
  });
  const clean = { headMatchesLocal: true, ciVerdict: "pass", bodyPlaceholders: [], files: ["package.json"], packageJson: [] };

  test("UNSTABLE from an allowed failure alone is not a blocker", () => {
    expect(unstableOnlyFromAllowedFailures("UNSTABLE", "pass", [WIN])).toBe(true);
    expect(deterministicBlockers({ ...clean, facts: facts(), allowedCiFailures: [WIN] })).toEqual([]);
  });
  test("UNSTABLE still blocks without one, or when CI isn't green", () => {
    expect(deterministicBlockers({ ...clean, facts: facts() })).toEqual([
      "GitHub reports merge state `UNSTABLE`, not `CLEAN`.",
    ]);
    expect(unstableOnlyFromAllowedFailures("UNSTABLE", "pending", [WIN])).toBe(false);
    expect(unstableOnlyFromAllowedFailures("BLOCKED", "pass", [WIN])).toBe(false);
    expect(deterministicBlockers({ ...clean, ciVerdict: "fail", facts: facts(), allowedCiFailures: [WIN] })).toHaveLength(2);
  });

  test("autoMergeWith merges a PR whose only failing check is allowed", async () => {
    const merge = vi.fn(() => ({ ok: true as const }));
    const logs: string[] = [];
    const deps: AutoMergeDeps = {
      mode: "on",
      readFacts: () => facts(),
      headMatchesLocal: () => true,
      ciVerdict: () => "pass",
      allowedCiFailures: () => [WIN],
      changedFiles: () => ["package.json", "bun.lock"],
      packageJsonBlockers: () => [],
      bodyPlaceholders: () => [],
      review: async () => ({
        review: { verdict: "merge", summary: "ok", concerns: [], question: "", options: [], recommendation: "" },
      }),
      merge,
      writeBody: vi.fn(),
      markNeedsHuman: vi.fn(),
      log: (l) => logs.push(l),
    };
    expect((await autoMergeWith(deps)).kind).toBe("merged");
    expect(merge).toHaveBeenCalledTimes(1);
    expect(logs.some((l) => l.includes(`UNSTABLE accepted`) && l.includes(WIN))).toBe(true);

    const without = { ...deps, allowedCiFailures: undefined, merge: vi.fn(() => ({ ok: true as const })) };
    expect((await autoMergeWith(without)).kind).toBe("escalated");
    expect(without.merge).not.toHaveBeenCalled();
  });
});
