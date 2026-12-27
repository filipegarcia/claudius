import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import {
  baseBranch,
  baseRef,
  DEFAULT_BASE_BRANCH,
  isValidBranchName,
  pipelineBranchName,
} from "../../scripts/lib/base-branch.mjs";
import { readMainInstalledRange } from "../../scripts/sdk-update/check";
import { pickCombinedPrCarryingCc } from "../../scripts/cc-parity/check";
import {
  checkoutFreshBranch as checkoutCcBranch,
  renderFixPrompt as renderCcFixPrompt,
  renderPrompt as renderCcPrompt,
} from "../../scripts/cc-parity/orchestrate";
import {
  assertMainCarriesNoRuntimeState,
  baseBranchTemplateVars,
  branchContextNote,
  checkoutFreshBranch,
  detachedCcBranchName,
  mergeConsequenceNote,
  openPrForBranchArgs,
  pickContinuationPr,
  prBaseMismatchWarning,
  prCreateArgs,
  renderFixPrompt,
  renderMergeReviewPrompt,
  renderPrompt,
  runGate,
  RUST_GATE_ARGS,
  RUST_GATE_SCRIPT,
  rustGateArgs,
  validateNoPhantomShipped,
} from "../../scripts/sdk-update/orchestrate";
import {
  buildAutoMergedAnnouncement,
  deterministicBlockers,
  packageJsonBlockers,
  type PrMergeFacts,
} from "../../scripts/sdk-update/merge-gate";

/**
 * PIPELINE_BASE_BRANCH lets both update pipelines run against a branch other
 * than main (the Rust port branch, before it merges). Unset, everything must
 * read exactly as before; set, every git/gh call, prompt and message that
 * meant "the repo's base branch" follows it.
 */

const PORT = "feat/rust-port-2026-11-16";

let savedBase: string | undefined;
beforeEach(() => {
  savedBase = process.env.PIPELINE_BASE_BRANCH;
  delete process.env.PIPELINE_BASE_BRANCH;
  vi.spyOn(console, "log").mockImplementation(() => {});
});
afterEach(() => {
  if (savedBase === undefined) delete process.env.PIPELINE_BASE_BRANCH;
  else process.env.PIPELINE_BASE_BRANCH = savedBase;
  vi.restoreAllMocks();
});

describe("base-branch helper", () => {
  test("defaults to main", () => {
    expect(DEFAULT_BASE_BRANCH).toBe("main");
    expect(baseBranch({})).toBe("main");
    expect(baseRef({})).toBe("origin/main");
    expect(baseBranch()).toBe("main");
  });

  test("PIPELINE_BASE_BRANCH overrides it, read at call time", () => {
    expect(baseBranch({ PIPELINE_BASE_BRANCH: PORT })).toBe(PORT);
    expect(baseRef({ PIPELINE_BASE_BRANCH: PORT })).toBe(`origin/${PORT}`);
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(baseBranch()).toBe(PORT);
    expect(baseRef()).toBe(`origin/${PORT}`);
    delete process.env.PIPELINE_BASE_BRANCH;
    expect(baseRef()).toBe("origin/main");
  });

  test.each([
    "",
    "-x",
    "--upload-pack=evil",
    "/x",
    "x/",
    "x.",
    "a..b",
    "a//b",
    ".hidden",
    "a/.b",
    "a.lock",
    "a.lock/b",
    "HEAD",
    "feat rust",
    " main",
    "main ",
    "a;b",
    "a$b",
    "a`b`",
    "a~1",
    "a^",
    "a:b",
    "a\\b",
    "é",
  ])("rejects %j", (name) => {
    expect(isValidBranchName(name)).toBe(false);
    expect(() => baseBranch({ PIPELINE_BASE_BRANCH: name })).toThrow(/PIPELINE_BASE_BRANCH=.* is not a branch name/);
  });

  test.each(["main", PORT, "release/1.2", "a.b_c-d", "x/y.locks", "HEADS"])("accepts %j", (name) => {
    expect(isValidBranchName(name)).toBe(true);
    expect(baseBranch({ PIPELINE_BASE_BRANCH: name })).toBe(name);
  });

  test("set but empty is an error, not a silent fallback to main", () => {
    expect(() => baseBranch({ PIPELINE_BASE_BRANCH: "" })).toThrow(/Unset it to use "main"/);
  });

  test("pipeline branch names are unchanged on main and namespaced on any other base", () => {
    expect(pipelineBranchName("sdk-update/0.3.360", {})).toBe("sdk-update/0.3.360");
    expect(pipelineBranchName("sdk-update/0.3.360", { PIPELINE_BASE_BRANCH: "main" })).toBe("sdk-update/0.3.360");
    expect(pipelineBranchName("sdk-update/0.3.360", { PIPELINE_BASE_BRANCH: PORT })).toBe(
      "sdk-update/0.3.360-on-feat-rust-port-2026-11-16",
    );
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(detachedCcBranchName({ newCcVersion: "2.1.360", newSdkVersion: "0.3.360" })).toBe(
      "cc-parity/2.1.360-detached-from-sdk-0.3.360-on-feat-rust-port-2026-11-16",
    );
  });
});

describe("the rust gate's --changed-since follows the base", () => {
  test("origin/main by default, origin/<base> when set", () => {
    expect(rustGateArgs()).toEqual(["--changed-since", "origin/main"]);
    expect(RUST_GATE_ARGS).toEqual(rustGateArgs());
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(rustGateArgs()).toEqual(["--changed-since", `origin/${PORT}`]);
  });

  test("runGate passes the base ref to the script", async () => {
    process.env.PIPELINE_BASE_BRANCH = PORT;
    // A `bash` stub first on PATH records what the step ran, so this never
    // starts the real gate.
    const dir = mkdtempSync(join(tmpdir(), "rust-gate-base-"));
    const argsFile = join(dir, "args");
    writeFileSync(join(dir, "bash"), `#!/bin/sh\nprintf '%s\\n' "$@" > '${argsFile}'\n`);
    chmodSync(join(dir, "bash"), 0o755);
    const path = process.env.PATH;
    process.env.PATH = dir;
    try {
      const out = await runGate(new Set(["lint", "unit", "build", "e2e"]), { rustPort: true });
      expect(out.find((g) => g.step === "rust")).toMatchObject({ step: "rust", ok: true });
      expect(readFileSync(argsFile, "utf8").split("\n").filter(Boolean)).toEqual([
        RUST_GATE_SCRIPT,
        "--changed-since",
        `origin/${PORT}`,
      ]);
    } finally {
      process.env.PATH = path;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("PRs open into the base branch", () => {
  test("gh pr create --base main by default", () => {
    expect(prCreateArgs({ branch: "sdk-update/0.3.360", title: "t", draft: true })).toEqual([
      "pr",
      "create",
      "--base",
      "main",
      "--head",
      "sdk-update/0.3.360",
      "--title",
      "t",
      "--body-file",
      "-",
      "--draft",
    ]);
    expect(prCreateArgs({ branch: "b", title: "t", draft: false })).not.toContain("--draft");
    expect(openPrForBranchArgs("b")).toEqual([
      "pr", "list", "--head", "b", "--base", "main", "--state", "open", "--json", "url,isDraft",
    ]);
  });

  test("--base <branch> when PIPELINE_BASE_BRANCH is set", () => {
    process.env.PIPELINE_BASE_BRANCH = PORT;
    const args = prCreateArgs({ branch: "sdk-update/0.3.360-on-feat-rust-port-2026-11-16", title: "t", draft: false });
    expect(args.slice(2, 4)).toEqual(["--base", PORT]);
    expect(openPrForBranchArgs("b").slice(4, 6)).toEqual(["--base", PORT]);
  });

  test("a run only continues an open update PR into its own base", () => {
    const prs = [
      { number: 50, headRefName: "sdk-update/0.3.359", baseRefName: "main", url: "u50", title: "main PR" },
      { number: 49, headRefName: "cc-parity/2.1.359-on-feat-rust-port-2026-11-16", baseRefName: PORT, url: "u49", title: "port PR" },
    ];
    expect(pickContinuationPr(prs)?.number).toBe(50);
    expect(pickContinuationPr(prs)?.duplicates).toEqual([]);
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(pickContinuationPr(prs)?.number).toBe(49);
    expect(pickContinuationPr([prs[0]!])).toBeNull();
  });

  test("cc-parity defers only to a combined PR into its own base", () => {
    const title = "chore(deps): bump claude-agent-sdk 0.3.359 → 0.3.360 + claude-code 2.1.359 → 2.1.360";
    const intoMain = { number: 7, headRefName: "sdk-update/0.3.360", baseRefName: "main", url: "u7", title };
    expect(pickCombinedPrCarryingCc([intoMain], "2.1.360")?.number).toBe(7);
    expect(pickCombinedPrCarryingCc([intoMain], "2.1.360", PORT)).toBeNull();
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(pickCombinedPrCarryingCc([intoMain], "2.1.360")).toBeNull();
  });

  test("fix-pr warns when the PR targets another base", () => {
    expect(prBaseMismatchWarning({ number: 5, baseRefName: "main" })).toBeNull();
    expect(prBaseMismatchWarning({ number: 5 })).toBeNull();
    expect(prBaseMismatchWarning({ number: 5, baseRefName: PORT })).toMatch(
      new RegExp(`targets ${PORT}, but the pipeline's base branch is main`),
    );
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(prBaseMismatchWarning({ number: 5, baseRefName: PORT })).toBeNull();
  });
});

describe("prompts and messages follow the base", () => {
  const CHANGELOG = "- something changed";

  test("on main they read as before", () => {
    expect(baseBranchTemplateVars()).toEqual({ BASE_BRANCH: "main", BASE_REF: "origin/main" });
    const prompt = renderPrompt("0.3.359", "0.3.360", CHANGELOG, "(none)", "sdk-update/0.3.360");
    expect(prompt).toContain("`rust/scripts/update-gate.sh --changed-since origin/main`");
    expect(prompt).toContain("`git diff main...HEAD`");
    expect(prompt).toContain("Checked out `sdk-update/0.3.360`, created from `origin/main`");
    expect(mergeConsequenceNote()).toMatch(/^\*\*Merging is a release\.\*\* Every push to `main`/);
    expect(validateNoPhantomShipped("- `fooBar` [shipped]", ["fooBar"], "+ other")).toContain(
      "`git diff origin/main...HEAD`",
    );
  });

  test("with a base set, every prompt names it and leaves no placeholder", () => {
    process.env.PIPELINE_BASE_BRANCH = PORT;
    const branch = pipelineBranchName("sdk-update/0.3.360");
    const sdk = renderPrompt("0.3.359", "0.3.360", CHANGELOG, "(none)", branch);
    const cc = renderCcPrompt("2.1.359", "2.1.360", CHANGELOG, pipelineBranchName("cc-parity/2.1.360"), {
      sdkPrev: "0.3.359",
      sdkNew: "0.3.360",
    });
    const meta = { number: 9, headRefName: branch, url: "u", title: "t", isDraft: false, state: "OPEN" };
    const fixArgs = { prNumber: "9", meta, instruction: "", checks: "ci table", reviews: "none" };
    for (const [name, prompt] of [
      ["sdk prompt", sdk],
      ["cc prompt", cc],
      ["sdk fix prompt", renderFixPrompt(fixArgs)],
      ["cc fix prompt", renderCcFixPrompt(fixArgs)],
    ] as const) {
      // (prompt.md names the PR template's `{{SCREENSHOTS_BLOCK}}` in prose, so
      // only the base placeholders are checked here.)
      expect(prompt, name).not.toMatch(/\{\{BASE_[A-Z_]+\}\}/);
      expect(prompt, name).toContain(`--changed-since origin/${PORT}`);
      expect(prompt, name).not.toContain("origin/main");
      expect(prompt, name).toContain(`rewrite history on \`${PORT}\``);
    }
    expect(sdk).toContain(`\`git diff ${PORT}...HEAD\``);
    expect(sdk).not.toContain("git diff main...HEAD");
    expect(sdk).toContain(`created from \`origin/${PORT}\``);
    expect(cc).toContain(`\`git log origin/${PORT}..HEAD\``);
    expect(branchContextNote(branch, branch)).toContain(`origin/${PORT}`);
  });

  test("the merge review says a merge lands on the branch, not a release", () => {
    process.env.PIPELINE_BASE_BRANCH = PORT;
    const prompt = renderMergeReviewPrompt({
      facts: facts({ baseRefName: PORT }),
      blockers: [],
      diffStat: " package.json | 2 +-",
      diff: "diff --git a/package.json b/package.json",
    });
    expect(prompt).not.toMatch(/\{\{[A-Z0-9_]+\}\}/);
    expect(prompt).not.toContain("Merging is a release");
    expect(prompt).toContain(`Merging lands on \`${PORT}\``);
    expect(prompt).toContain(`git diff --stat origin/${PORT}...HEAD`);
    expect(prompt).toContain(`against \`${PORT}\` is below`);
  });

  test("the merge gate wants the PR to target the base", () => {
    const clean = {
      headMatchesLocal: true,
      ciVerdict: "pass",
      bodyPlaceholders: [],
      files: ["package.json"],
      packageJson: [],
    };
    expect(deterministicBlockers({ ...clean, facts: facts() })).toEqual([]);
    expect(deterministicBlockers({ ...clean, facts: facts({ baseRefName: PORT }) })).toEqual([
      `The PR targets \`${PORT}\`, not \`main\`.`,
    ]);
    process.env.PIPELINE_BASE_BRANCH = PORT;
    expect(deterministicBlockers({ ...clean, facts: facts({ baseRefName: PORT }) })).toEqual([]);
    expect(deterministicBlockers({ ...clean, facts: facts() })).toEqual(["The PR targets `main`, not `" + PORT + "`."]);
    expect(
      deterministicBlockers({ ...clean, facts: facts({ baseRefName: PORT, mergeable: "CONFLICTING", mergeStateStatus: "DIRTY" }) }),
    ).toEqual([`The branch conflicts with \`${PORT}\`.`]);
    expect(packageJsonBlockers(null, "{}")[0]).toContain(`with ${PORT},`);
  });

  test("an auto-merge into another branch doesn't announce a release", () => {
    const args = { prUrl: "https://x/pull/1", title: "t", summary: "fine" };
    expect(buildAutoMergedAnnouncement(args)).toContain("Release build starting from main.");
    process.env.PIPELINE_BASE_BRANCH = PORT;
    const msg = buildAutoMergedAnnouncement(args);
    expect(msg).not.toContain("Release build");
    expect(msg).toContain(`Merged into \`${PORT}\`. No release`);
  });
});

function facts(over: Partial<PrMergeFacts> = {}): PrMergeFacts {
  return {
    number: 1,
    url: "https://x/pull/1",
    title: "chore(deps): bump claude-agent-sdk 0.3.359 → 0.3.360",
    state: "OPEN",
    isDraft: false,
    baseRefName: "main",
    headRefName: "sdk-update/0.3.360",
    headRefOid: "a".repeat(40),
    mergeable: "MERGEABLE",
    mergeStateStatus: "CLEAN",
    reviewDecision: "",
    labels: [],
    body: "notes",
    ...over,
  };
}

// ── Real git: branches are cut from, and resumed onto, origin/<base> ──

describe("checkoutFreshBranch against a non-main base", () => {
  let dir: string;
  let upstream: string;
  let clone: string;
  let savedEnv: NodeJS.ProcessEnv;
  const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
  const commit = (cwd: string, file: string, msg: string) => {
    writeFileSync(join(cwd, file), `${msg}\n`);
    git(cwd, "add", file);
    git(cwd, "commit", "-q", "-m", msg);
  };

  beforeEach(() => {
    // The functions spawn git themselves: strip GIT_* inherited from a hook
    // so they can't reach the outer repo, and pin an identity.
    savedEnv = { ...process.env };
    for (const k of Object.keys(process.env)) {
      if (k.startsWith("GIT_")) delete process.env[k];
    }
    Object.assign(process.env, {
      GIT_AUTHOR_NAME: "test",
      GIT_AUTHOR_EMAIL: "test@example.com",
      GIT_COMMITTER_NAME: "test",
      GIT_COMMITTER_EMAIL: "test@example.com",
      GIT_CONFIG_GLOBAL: "/dev/null",
      GIT_CONFIG_SYSTEM: "/dev/null",
      GIT_TERMINAL_PROMPT: "0",
    });
    dir = realpathSync(mkdtempSync(join(tmpdir(), "claudius-base-branch-")));
    upstream = join(dir, "upstream");
    clone = join(dir, "clone");
    execFileSync("git", ["init", "-q", "-b", "main", upstream]);
    commit(upstream, "a.txt", "root");
    git(upstream, "checkout", "-q", "-b", PORT);
    commit(upstream, "port.txt", "port work");
    git(upstream, "checkout", "-q", "main");
    // The main pipeline's own branch for the same version, as a main run
    // would have left it (open PR into main).
    git(upstream, "checkout", "-q", "-b", "sdk-update/0.3.999");
    commit(upstream, "main-pr.txt", "main pipeline work");
    git(upstream, "checkout", "-q", "main");
    commit(upstream, "main-only.txt", "main moved on");
    execFileSync("git", ["clone", "-q", upstream, clone]);
    process.env.PIPELINE_BASE_BRANCH = PORT;
  });
  afterEach(() => {
    rmSync(dir, { recursive: true, force: true });
    for (const k of Object.keys(process.env)) {
      if (!(k in savedEnv)) delete process.env[k];
    }
    Object.assign(process.env, savedEnv);
  });

  test("a fresh SDK branch is cut from origin/<base>, never touching main's branch of the same version", () => {
    const { branch, resumed } = checkoutFreshBranch("0.3.999", { cwd: clone });
    expect(branch).toBe("sdk-update/0.3.999-on-feat-rust-port-2026-11-16");
    expect(resumed).toBe(false);
    expect(git(clone, "rev-parse", "--abbrev-ref", "HEAD")).toBe(branch);
    expect(git(clone, "rev-parse", "HEAD")).toBe(git(clone, "rev-parse", `origin/${PORT}`));
    // main's version branch is neither resumed nor modified.
    expect(git(upstream, "log", "-1", "--format=%s", "sdk-update/0.3.999")).toBe("main pipeline work");
    expect(git(clone, "branch", "--list", "sdk-update/0.3.999")).toBe("");
  });

  test("prior work on the base's branch resumes with origin/<base> merged in, not origin/main", () => {
    const branch = "cc-parity/2.1.999-on-feat-rust-port-2026-11-16";
    git(upstream, "checkout", "-q", "-b", branch, PORT);
    commit(upstream, "cc.txt", "earlier parity work");
    git(upstream, "checkout", "-q", PORT);
    commit(upstream, "port2.txt", "port moved on");
    git(upstream, "checkout", "-q", "main");

    const out = checkoutCcBranch("2.1.999", { cwd: clone });
    expect(out).toEqual({ branch, resumed: true });
    expect(git(clone, "log", "-1", "--format=%s")).toBe(`Merge origin/${PORT} into ${branch} (resume)`);
    const isAncestor = (rev: string) =>
      spawnSync("git", ["merge-base", "--is-ancestor", rev, "HEAD"], { cwd: clone }).status === 0;
    expect(isAncestor(`origin/${PORT}`)).toBe(true);
    expect(isAncestor("origin/main")).toBe(false);
    expect(readFileSync(join(clone, "cc.txt"), "utf8")).toBe("earlier parity work\n");
  });

  test("the runtime-state guard checks origin/<base>, not origin/main", () => {
    git(upstream, "checkout", "-q", PORT);
    execFileSync("mkdir", ["-p", join(upstream, ".claudius", "sdk-updater")]);
    writeFileSync(join(upstream, ".claudius", "sdk-updater", "state.json"), "{}\n");
    git(upstream, "add", "-f", ".claudius/sdk-updater/state.json");
    git(upstream, "commit", "-q", "-m", "oops: runtime state");
    git(upstream, "checkout", "-q", "main");
    git(clone, "fetch", "-q", "origin");

    expect(() => assertMainCarriesNoRuntimeState(clone)).toThrow(
      new RegExp(`^origin/${PORT} tracks 1 pipeline runtime file.*Untrack them on ${PORT} first`),
    );
    expect(() => checkoutFreshBranch("0.3.999", { cwd: clone })).toThrow(/tracks 1 pipeline runtime file/);
    delete process.env.PIPELINE_BASE_BRANCH;
    expect(() => assertMainCarriesNoRuntimeState(clone)).not.toThrow();
  });

  test("the SDK range is read from origin/<base>", () => {
    const pkg = (sdk: string) =>
      JSON.stringify({ name: "claudius", dependencies: { "@anthropic-ai/claude-agent-sdk": sdk } }) + "\n";
    git(upstream, "checkout", "-q", PORT);
    writeFileSync(join(upstream, "package.json"), pkg("^0.3.361"));
    git(upstream, "add", "package.json");
    git(upstream, "commit", "-q", "-m", "port sdk");
    git(upstream, "checkout", "-q", "main");
    writeFileSync(join(upstream, "package.json"), pkg("^0.3.360"));
    git(upstream, "add", "package.json");
    git(upstream, "commit", "-q", "-m", "main sdk");

    const warnings: string[] = [];
    expect(readMainInstalledRange(clone, (m) => warnings.push(m))).toBe("^0.3.361");
    delete process.env.PIPELINE_BASE_BRANCH;
    expect(readMainInstalledRange(clone, (m) => warnings.push(m))).toBe("^0.3.360");
    expect(warnings).toEqual([]);
  });
});
