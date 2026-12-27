/**
 * scripts/cc-parity/orchestrate.ts
 *
 * End-to-end Claude Code parity pipeline. Sibling to scripts/sdk-update/.
 * Where the SDK updater absorbs everything that flows through
 * @anthropic-ai/claude-agent-sdk, this pipeline takes the delta — the
 * features Claude Code ships directly that Claudius reimplements in the
 * browser (settings, slash commands, UI affordances, changed defaults).
 *
 * The pipeline is deliberately thinner than its SDK sibling because most
 * of the deterministic plumbing (preflight, runClaude, runGate,
 * pushBranch, openPr, watchCi, announceSafe) is reused via direct import
 * from ../sdk-update/orchestrate.ts. What lives here is the
 * cc-parity-specific orchestration:
 *   - branch + state under .claudius/cc-parity/
 *   - the A/B/C bucketing prompt template
 *   - the cc-parity-specific run-notes shape
 *   - the cc-parity-specific PR title / issue dedup title
 *   - a different emoji for the channel announce so operators can tell
 *     the two pipelines apart at a glance
 *
 * The Claudius `version` field is NOT cc-parity's to invent. It follows the
 * SDK this branch depends on (SDK 0.3.N ships with Claude Code 2.1.N), and
 * it's only ever raised to a real SDK version, never past one and never down.
 * Step 12 goes through the same `syncClaudiusVersionToSdk` as the SDK
 * pipeline, so on a branch stacked onto an SDK-update PR it's a no-op. This
 * step used to add one to the patch, minting 0.3.320 and 0.3.324, which no
 * Claude Code release has.
 */

import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  cleanRange,
  patchState,
  readState,
  repoRoot,
} from "./check";
import {
  readInstalledRange as readInstalledSdkRange,
  syncClaudiusVersionToSdk,
} from "../sdk-update/check";
import {
  addNeedsHumanLabel,
  ALL_GATE_STEPS,
  announceSafe,
  assertMainCarriesNoRuntimeState,
  autoMergeOrEscalate,
  baseBranchTemplateVars,
  branchContextNote,
  branchShipBlocker,
  buildGateFailureBanner,
  clampGitHubBody,
  collectChecks,
  collectReviews,
  fillTemplate,
  findOpenSdkUpdatePr,
  openPr,
  parseEffort,
  parseSkipGates,
  prBaseMismatchWarning,
  preflight,
  pushBranch,
  readPrMeta,
  rescueUncommittedWork,
  retirePoisonedBranch,
  returnToMainBestEffort,
  runClaude,
  runGate,
  runtimeStateOnBranch,
  sliceChangelog,
  snapshotDirtyTree,
  uncommittedWorkPaths,
  stripTemplateDocComment,
  summarizeSdkMessage,
  watchCi,
  type GateResult,
  type GateStep,
  type PrMeta,
} from "../sdk-update/orchestrate";
import { baseBranch, baseRef, pipelineBranchName } from "../lib/base-branch.mjs";

// ── Config ────────────────────────────────────────────────────────────

const ROOT = repoRoot();
const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));

const UPSTREAM_GH = "anthropics/claude-code";

// The parity half is judgment work — deciding which changelog entries touch a
// surface Claudius reimplements — so it runs on Opus at high effort, set
// explicitly because Opus 5.5 defaults to medium. Since the floating
// `sonnet` alias moved to Sonnet 5.5 at medium effort (CLI 2.1.285), parity
// runs finished in under a minute without reading Claudius's code.
const CC_MODEL = process.env.CC_PARITY_MODEL || "claude-opus-5-5";
const CC_EFFORT = parseEffort(process.env.CC_PARITY_EFFORT, "high");

process.env.GIT_TERMINAL_PROMPT = "0";

// Quiet the bundler/runtime — these helpers are imported for their
// side-effect role in the sdk-update pipeline (announce builders, etc.)
// and are deliberately re-used unchanged. We import for re-export
// availability under one identifier.
void summarizeSdkMessage;

// ── Logging ───────────────────────────────────────────────────────────

function log(line: string): void {
  console.log(`[cc-parity/orchestrate ${new Date().toISOString()}] ${line}`);
}

function fatal(line: string): never {
  console.error(`[cc-parity/orchestrate FATAL] ${line}`);
  process.exit(1);
}

// ── Regex / string helpers ────────────────────────────────────────────

/** See sdk-update orchestrate.ts — kept verbatim for the same reasons. */
function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function oneLine(s: string, n: number): string {
  const t = s.replace(/\s+/g, " ").trim();
  return t.length > n ? `${t.slice(0, n)}…` : t;
}

// ── Shell helpers ─────────────────────────────────────────────────────

import type { SpawnOptions } from "node:child_process";

function sh(cmd: string, args: string[], opts: SpawnOptions = {}): string {
  const result = spawnSync(cmd, args, {
    cwd: ROOT,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
    ...opts,
  });
  if (result.status !== 0) {
    throw new Error(
      `command failed (${result.status}): ${cmd} ${args.join(" ")}\n${result.stderr ?? ""}`,
    );
  }
  return (result.stdout ?? "").toString().trim();
}

function shStream(cmd: string, args: string[], opts: SpawnOptions = {}): number {
  const result = spawnSync(cmd, args, {
    cwd: ROOT,
    stdio: "inherit",
    ...opts,
  });
  return result.status ?? -1;
}

// ── Branch management ─────────────────────────────────────────────────

/** `cc-parity/<version>`; on a base other than main it gains `-on-<base>` (pipelineBranchName). */
function branchName(version: string): string {
  return pipelineBranchName(`cc-parity/${version}`);
}

/**
 * Mirrors `scripts/sdk-update/orchestrate.ts:checkoutFreshBranch`. See
 * the doc comment there for the three cases (no prior work / clean
 * resume / merge-conflict fall back to fresh start), all against the base
 * branch's origin ref (origin/main unless PIPELINE_BASE_BRANCH says
 * otherwise). Kept as a separate copy rather than imported to avoid a
 * circular import — the SDK orchestrator already dynamically imports from
 * this file. `opts.cwd` (default: the repo root) exists for tests.
 * Exported for tests.
 */
export function checkoutFreshBranch(
  version: string,
  opts: { branchOverride?: string; cwd?: string } = {},
): { branch: string; resumed: boolean } {
  // `branchOverride` is set when we're CONTINUING an already-open update PR
  // (see findOpenSdkUpdatePr, shared with the SDK pipeline): the working
  // branch is that PR's existing head — which may be another `cc-parity/<v>`
  // OR an `sdk-update/<v>` branch — rather than a fresh `cc-parity/<version>`.
  // Because that branch already exists on origin, the resume path below
  // (reset to origin/<branch> + merge main in) is what runs, stacking this
  // parity work on the prior work so it all lands in ONE rolling PR. The
  // working cc version comes from `version` (the check.ts newVersion arg),
  // never from the branch name, so adopting a foreign-prefix branch is safe.
  const branch = opts.branchOverride ?? branchName(version);
  const cwd = opts.cwd ?? ROOT;
  const git = (args: string[]): string => sh("git", args, { cwd });
  const base = baseBranch();
  const ref = baseRef();
  log(`syncing ${ref}`);
  git(["fetch", "origin", base, "--prune"]);

  let remoteExists = false;
  try {
    git(["fetch", "origin", branch]);
    const rb = git(["branch", "-r", "--list", `origin/${branch}`]).trim();
    remoteExists = rb !== "";
  } catch {
    remoteExists = false;
  }
  let localExists =
    git(["branch", "--list", branch]).trim() !== "";

  assertMainCarriesNoRuntimeState(cwd);

  git(["checkout", "--detach", ref]);

  // Never resume a branch that carries pipeline runtime state (issue #383);
  // see the sdk-update copy of this function.
  if (localExists || remoteExists) {
    const poisoned = runtimeStateOnBranch(remoteExists ? `origin/${branch}` : branch, ref, cwd);
    if (poisoned.length > 0) {
      retirePoisonedBranch(branch, poisoned, cwd);
      localExists = false;
      remoteExists = false;
    }
  }

  if (!localExists && !remoteExists) {
    log(`creating ${branch} off ${ref} (no prior work to resume)`);
    git(["checkout", "-b", branch, ref]);
    return { branch, resumed: false };
  }

  // Pin the resume point to a commit before deleting anything. When only
  // a local branch exists (no remote), `git branch -D` below removes the
  // very ref we'd branch from, so `git checkout -b <branch> <branch>`
  // fails with "not a commit". Resolving to the SHA up front keeps the
  // checkout start-point stable across the delete.
  const source = remoteExists
    ? `origin/${branch}`
    : git(["rev-parse", branch]).trim();
  log(
    `prior work found on ${branch} (local=${localExists}, remote=${remoteExists}); ` +
      `resuming from ${source} and merging ${ref} in`,
  );
  if (localExists) {
    git(["branch", "-D", branch]);
  }
  git(["checkout", "-b", branch, source]);

  const mergeRes = spawnSync(
    "git",
    ["merge", ref, "--no-edit", "--no-ff", "-m", `Merge ${ref} into ${branch} (resume)`],
    { cwd, encoding: "utf8" },
  );
  if (mergeRes.status === 0) {
    log(`resumed ${branch}: ${ref} merged in cleanly`);
    return { branch, resumed: true };
  }

  const stderr = (mergeRes.stderr ?? "").trim();
  log(
    `merge of ${ref} into ${branch} hit conflicts (status=${mergeRes.status}):\n${stderr || "(no stderr)"}\n` +
      `→ falling back to fresh-start behavior; abandoning prior work on ${branch}`,
  );
  try {
    git(["merge", "--abort"]);
  } catch {
    // best-effort
  }
  git(["checkout", "--detach", ref]);
  git(["branch", "-D", branch]);
  git(["checkout", "-b", branch, ref]);
  return { branch, resumed: false };
}

// ── Changelog extraction ──────────────────────────────────────────────

function ccCompareUrl(prevVersion: string, newVersion: string): string {
  return `https://github.com/${UPSTREAM_GH}/compare/v${prevVersion}...v${newVersion}`;
}

/**
 * Try, in order:
 *   1. Upstream CHANGELOG.md at v<newVersion> via `gh api`, sliced.
 *   2. Upstream CHANGELOG.md at `main` via raw.githubusercontent.com,
 *      sliced. (No tag dependency — useful if upstream pushes the
 *      changelog before tagging the release.)
 *   3. `gh api compare` commit list as a last resort.
 */
function extractChangelog(prevVersion: string, newVersion: string): string {
  const compareUrl = ccCompareUrl(prevVersion, newVersion);

  try {
    const raw = sh("gh", [
      "api",
      `repos/${UPSTREAM_GH}/contents/CHANGELOG.md?ref=v${newVersion}`,
      "-H",
      "Accept: application/vnd.github.raw",
    ]);
    if (raw.trim() !== "") {
      const sliced = sliceChangelog(raw, prevVersion, newVersion);
      if (sliced) {
        log(`changelog source: upstream CHANGELOG.md at v${newVersion}`);
        return sliced;
      }
      log(`changelog source: upstream CHANGELOG.md (slice missed — returning full file)`);
      return `_(could not slice upstream CHANGELOG.md between v${prevVersion} and v${newVersion} — returning full file. Section headers may have changed format; see ${compareUrl})_\n\n${raw}`;
    }
  } catch (err) {
    log(`upstream CHANGELOG.md fetch (tag, gh) failed: ${String(err)} — trying raw tag`);
  }

  // gh-independent tag-pinned fetch. `gh` can be missing or unauth on a
  // cron host; raw.githubusercontent.com serves the same tagged file
  // over plain `curl`, so the canonical tag-pinned content path no
  // longer hinges on `gh` being present.
  try {
    const url = `https://raw.githubusercontent.com/${UPSTREAM_GH}/v${newVersion}/CHANGELOG.md`;
    const raw = sh("curl", ["-fsSL", url]);
    if (raw.trim() !== "") {
      const sliced = sliceChangelog(raw, prevVersion, newVersion);
      if (sliced) {
        log(`changelog source: upstream CHANGELOG.md @ v${newVersion} (raw)`);
        return sliced;
      }
      log(`changelog source: upstream CHANGELOG.md @ v${newVersion} (raw; slice missed — returning full file)`);
      return `_(could not slice upstream CHANGELOG.md between v${prevVersion} and v${newVersion} — returning full file. Section headers may have changed format; see ${compareUrl})_\n\n${raw}`;
    }
  } catch (err) {
    log(`upstream CHANGELOG.md fetch (tag, raw) failed: ${String(err)} — trying main`);
  }

  // Fallback to main: claude-code sometimes lands the CHANGELOG before
  // tagging, so the tag-pinned fetch above misses.
  try {
    const url = `https://raw.githubusercontent.com/${UPSTREAM_GH}/main/CHANGELOG.md`;
    // Use a synchronous shell-out via `curl` to avoid pulling fetch into
    // sync code at the orchestrator's top level. `curl` is on every cron
    // host alongside `gh`.
    const raw = sh("curl", ["-fsSL", url]);
    if (raw.trim() !== "") {
      const sliced = sliceChangelog(raw, prevVersion, newVersion);
      if (sliced) {
        log(`changelog source: upstream CHANGELOG.md @ main`);
        return sliced;
      }
    }
  } catch (err) {
    log(`upstream CHANGELOG.md fetch (main) failed: ${String(err)} — falling back to compare`);
  }

  try {
    const compare = sh("gh", [
      "api",
      `repos/${UPSTREAM_GH}/compare/v${prevVersion}...v${newVersion}`,
      "--jq",
      ".commits[] | \"- \" + (.commit.message | split(\"\\n\")[0]) + \" (\" + .sha[0:7] + \")\"",
    ]);
    if (compare.trim() !== "") {
      log(`changelog source: compare commit list (low signal)`);
      return `_(commit list — could not fetch upstream CHANGELOG.md; this output is dominated by housekeeping commits and is low signal. Open ${compareUrl} for the real diff.)_\n\n${compare}`;
    }
  } catch (err) {
    log(`gh compare API fallback failed: ${String(err)}`);
  }

  return `_(automatic changelog extraction failed — see ${compareUrl})_`;
}

// ── Prompt rendering ──────────────────────────────────────────────────

/**
 * Build the cc-parity preamble that's substituted into `{{COMBINED_PREAMBLE}}`.
 *
 * - Standalone mode (`combinedWith` undefined): empty string. The
 *   placeholder collapses to nothing and the prompt reads as before.
 * - Combined mode: a paragraph telling Claude that the SDK migration
 *   has already landed on this branch and that bucket-A items handled
 *   there must NOT be re-implemented — they should be marked
 *   `[skip — already shipped via SDK migration on this branch]` in
 *   the classification section.
 *
 * Exported so the SDK orchestrator can compose the preamble itself
 * when it drives `runCcParityOnExistingBranch` in combined mode, and
 * so unit tests can pin its shape.
 */
export function buildCombinedPreamble(
  combinedWith?: { sdkPrev: string; sdkNew: string },
): string {
  if (!combinedWith) return "";
  return [
    "> **Combined-mode run.** The SDK migration from",
    `> \`${combinedWith.sdkPrev}\` to \`${combinedWith.sdkNew}\` has just been`,
    "> completed on this same branch. Read the SDK run-notes at",
    `> \`.claudius/sdk-updater/run-notes/${combinedWith.sdkNew}.md\` AND the recent`,
    `> commits on this branch (\`git log ${baseRef()}..HEAD\`) to see what the SDK pipeline`,
    "> already migrated. Bucket-A items in the CC changelog that were ALREADY",
    "> handled by the SDK migration must be marked",
    "> `[skip — already shipped via SDK migration on this branch]` in the",
    "> Changelog classification section. Do NOT re-implement them; doing so",
    "> would conflict with the SDK pipeline's work that just landed.",
  ].join("\n");
}

export function renderPrompt(
  prevVersion: string,
  newVersion: string,
  changelog: string,
  branch: string,
  combinedWith?: { sdkPrev: string; sdkNew: string },
): string {
  const tpl = readFileSync(resolve(SCRIPT_DIR, "prompt.md"), "utf8");
  return fillTemplate(tpl, {
    PREVIOUS_VERSION: prevVersion,
    NEW_VERSION: newVersion,
    CHANGELOG_BLOCK: changelog,
    COMBINED_PREAMBLE: buildCombinedPreamble(combinedWith),
    BRANCH: branch,
    BRANCH_NOTE: branchContextNote(branch, branchName(newVersion)),
    ...baseBranchTemplateVars(),
  });
}

// ── Run-notes & PR body ───────────────────────────────────────────────

function runNotesPath(version: string): string {
  return resolve(ROOT, ".claudius", "cc-parity", "run-notes", `${version}.md`);
}

function promptArchivePath(version: string): string {
  return resolve(ROOT, ".claudius", "cc-parity", "run-notes", `${version}.prompt.md`);
}

function transcriptPath(version: string): string {
  return resolve(
    ROOT,
    ".claudius",
    "cc-parity",
    "run-notes",
    `${version}.transcript.jsonl`,
  );
}

/**
 * Required sections in the cc-parity run-notes file. The orchestrator
 * parses each `## ` block into the PR body and rejects a run whose
 * sections are missing or still placeholder. Different shape from the
 * SDK pipeline (different deliverable: it's classify+ship, not migrate).
 *
 * NOTE: "Implemented (bucket B)" contains regex metacharacters. The
 * extractor and validator below escape the heading before interpolating
 * into a RegExp, which is what makes that heading work at all.
 */
export const REQUIRED_RUN_NOTE_SECTIONS = [
  "Summary",
  "Changelog classification",
  "Implemented (bucket B)",
  "New UI surfaces",
  "Tests",
  "Risks / follow-ups",
] as const;

function runNotesStub(prevVersion: string, newVersion: string): string {
  return [
    `# Claude Code parity ${prevVersion} → ${newVersion}`,
    ``,
    `<!--`,
    `  This file is the PRIMARY DELIVERABLE for the CC-parity bot.`,
    `  The orchestrator parses each \`## \` section into the PR body.`,
    `  Replace EVERY \`_(TODO …)_\` placeholder with real content before`,
    `  finalizing — the gate fails the run if any section is still empty`,
    `  or placeholder.`,
    `-->`,
    ``,
    `## Summary`,
    ``,
    `_(TODO: one paragraph — which Claude Code features this release adds,`,
    `which ones Claudius reimplements in bucket B, the headline risk to`,
    `flag for review.)_`,
    ``,
    `## Changelog classification`,
    ``,
    `_(TODO: every entry from the upstream changelog (bug fixes too), tagged`,
    `[A — via SDK updater], [B — reimplement in Claudius], or`,
    `[C — CLI/terminal only], each with a one-line justification.)_`,
    ``,
    `## Implemented (bucket B)`,
    ``,
    `_(TODO: one bullet per bucket-B item that was actually shipped. Tag`,
    `each with its delivery shape and the rejected alternative:`,
    `\`[extend: <screen>] <feature>\` (DEFAULT — added to an existing screen)`,
    `or \`[new screen: <route>] <feature>\` (only for a genuinely new domain),`,
    `with the files touched. If no bucket-B items applied this release, write`,
    `\`- No bucket-B items in this release. <reason>\` and expand briefly.)_`,
    ``,
    `## New UI surfaces`,
    ``,
    `_(TODO: one bullet per new/changed UI element with the screenshot`,
    `path under docs/cc-parity/${newVersion}/, the Playwright spec path,`,
    `and the context the shot was taken in. If none, write`,
    `\`- No new UI surfaces this release. <reason>\`.)_`,
    ``,
    `## Tests`,
    ``,
    `_(TODO: vitest count, playwright count, anything explicitly not`,
    `covered with reason.)_`,
    ``,
    `## Risks / follow-ups`,
    ``,
    `_(TODO: what the next human should look at — design alternatives`,
    `you considered and rejected, items whose intent was ambiguous,`,
    `bucket-B items deferred to a follow-up. \`- None identified.\` is`,
    `a valid answer if you're sure.)_`,
    ``,
  ].join("\n");
}

/**
 * cc-parity-specific section extractor. We can't reuse the SDK
 * pipeline's `extractSection` because it interpolates the heading into a
 * RegExp without escaping it — fine for the SDK pipeline's metachar-free
 * section names, but our "Implemented (bucket B)" contains parens which
 * are regex metacharacters and would silently fail to match the literal
 * heading. Use this helper instead.
 *
 * Exported for unit tests.
 */
export function extractCcSection(md: string, heading: string): string {
  const re = new RegExp(
    `(^|\\n)## +${escapeRegExp(heading)}[^\\n]*\\n([\\s\\S]*?)(?=\\n## |$)`,
  );
  const m = md.match(re);
  return m
    ? m[2]!.trim()
    : `_(run-notes did not include a "${heading}" section)_`;
}

/**
 * Pure content validator parameterized on the cc-parity section list.
 * Same trivial-content heuristics as the SDK pipeline's validator —
 * empty, under 20 chars, common placeholder tokens, or a single
 * italicised line all count as "still skeleton".
 *
 * Exported for unit tests.
 */
export function validateCcRunNotesContent(md: string): string | null {
  const missing: string[] = [];
  for (const section of REQUIRED_RUN_NOTE_SECTIONS) {
    const re = new RegExp(
      `(^|\\n)## +${escapeRegExp(section)}[^\\n]*\\n([\\s\\S]*?)(?=\\n## |$)`,
    );
    const m = md.match(re);
    if (!m) {
      missing.push(`"${section}" heading not found`);
      continue;
    }
    const body = m[2]!.trim();
    const placeholderRe =
      /^(_+\(?\s*)?(TODO|TBD|FIXME|\(none\)|N\/A|-\s*$)/i;
    const isItalicisedPlaceholderOnly = /^_+\([^)]*\)_+\s*$/.test(body);
    if (
      body.length < 20 ||
      placeholderRe.test(body) ||
      isItalicisedPlaceholderOnly
    ) {
      missing.push(`"${section}" section is empty or placeholder`);
    }
  }
  if (missing.length > 0) {
    return `run-notes file is incomplete: ${missing.join("; ")}`;
  }
  return null;
}

function validateRunNotes(version: string): string | null {
  const path = runNotesPath(version);
  if (!existsSync(path)) {
    return (
      `run-notes file is missing at ${relative(ROOT, path)} — ` +
      `Claude was told to write it as the primary deliverable, see prompt.md`
    );
  }
  return validateCcRunNotesContent(readFileSync(path, "utf8"));
}

/**
 * Anti-phantom-implementation gate.
 *
 * `validateCcRunNotesContent` only proves each section contains *prose* —
 * not that the prose is *true*. A run where Claude writes a fully-fluent
 * "Implemented (bucket B)" section but never commits the code passes every
 * existing gate: completeness sees prose; lint/unit/build/e2e see no
 * changed code so nothing breaks. cc-parity 2.1.248's `--restricted`
 * feature shipped exactly this way — documented as done, never written
 * (0 code refs, its named spec + screenshot absent, still missing many
 * releases later). These two functions cross-check the note's *claims*
 * against reality:
 *
 *   1. Every artifact path the note NAMES (an e2e/unit spec, a screenshot
 *      under docs/cc-parity/) must actually exist on disk. This is the
 *      load-bearing check and is diff-independent.
 *   2. If the note claims bucket-B work at all, the cc-parity diff must
 *      touch at least one file outside `.claudius/` and `docs/` (real
 *      product code), so a docs-only "phantom" run is rejected.
 *
 * `changedFiles` MUST be the cc-parity slice only — diffed from the
 * work-anchor sha, not from `main` — so a combined SDK+cc PR whose SDK
 * half legitimately changed code cannot mask an empty cc-parity half.
 *
 * Split into a pure parser + a dependency-injected validator so both
 * unit-test without a real working tree. Exported for tests.
 */
export function parseCcImplementationClaims(md: string): {
  hasBucketBWork: boolean;
  specPaths: string[];
  screenshotPaths: string[];
} {
  const bucketB = extractCcSection(md, "Implemented (bucket B)");
  // Explicit no-op: the section leads with "None" / "no bucket-B" /
  // "nothing to implement" / "N/A" (optionally behind a bullet marker).
  // Anything else is treated as a real implementation claim.
  const firstMeaningful = bucketB.replace(/^[\s\-*_`]+/, "").toLowerCase();
  const isNoOp = /^(none\b|no bucket.?b|nothing to implement|n\/a\b)/.test(
    firstMeaningful,
  );
  // Named artifacts, anchored to real repo-path prefixes so a conversational
  // mention can't trip the check. Scan the WHOLE note — the "New UI surfaces"
  // and "Tests" sections carry the spec/screenshot names, not just "Implemented".
  const specPaths = [
    ...new Set(
      Array.from(
        md.matchAll(/\b(tests\/[\w./-]+?\.(?:spec|test)\.tsx?)\b/g),
      ).map((m) => m[1]!),
    ),
  ];
  const screenshotPaths = [
    ...new Set(
      Array.from(
        md.matchAll(
          /\b(docs\/cc-parity\/[\w./-]+?\.(?:png|jpe?g|gif|webp))\b/gi,
        ),
      ).map((m) => m[1]!),
    ),
  ];
  return { hasBucketBWork: !isNoOp, specPaths, screenshotPaths };
}

export function validateCcImplementationClaims(
  md: string,
  changedFiles: readonly string[],
  fileExists: (relPath: string) => boolean = (p) =>
    existsSync(resolve(ROOT, p)),
): string | null {
  const { hasBucketBWork, specPaths, screenshotPaths } =
    parseCcImplementationClaims(md);
  if (!hasBucketBWork) return null; // genuine no-op release — nothing to verify

  const issues: string[] = [];

  // (1) Every named artifact must exist on disk.
  for (const p of [...specPaths, ...screenshotPaths]) {
    if (!fileExists(p)) {
      issues.push(`run-note names \`${p}\` but that file does not exist`);
    }
  }

  // (2) A bucket-B claim requires real product code in the cc-parity diff.
  const productChanges = changedFiles.filter(
    (f) => !f.startsWith(".claudius/") && !f.startsWith("docs/"),
  );
  if (productChanges.length === 0) {
    issues.push(
      "run-note claims bucket-B work but the cc-parity diff touches only " +
        "docs/run-notes — no product code was committed (phantom implementation)",
    );
  }

  return issues.length
    ? `run-note implementation claims are unverified: ${issues.join("; ")}`
    : null;
}

/**
 * IO wrapper for `validateCcImplementationClaims`, mirroring
 * `validateRunNotes`. Returns null when the note is missing (that case is
 * already reported by `validateRunNotes`, so we don't double-report it).
 */
function validateImplementationClaims(
  version: string,
  changedFiles: readonly string[],
): string | null {
  const path = runNotesPath(version);
  if (!existsSync(path)) return null;
  return validateCcImplementationClaims(readFileSync(path, "utf8"), changedFiles);
}

/**
 * All paths the cc-parity half COMMITTED since the work-anchor sha. Used by
 * the anti-phantom gate; scoped to the anchor (not main) so a combined run's
 * SDK changes are excluded. Committed only: counting dirty files let 2.1.293
 * pass with its only fix uncommitted (it then never reached the PR). Work
 * left uncommitted is caught and snapshotted by `rescueUncommittedWork`
 * before this runs.
 */
function ccChangedFilesSince(anchorSha: string): string[] {
  return sh("git", ["diff", "--name-only", anchorSha, "HEAD"])
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
}

function listScreenshots(version: string): string[] {
  const dir = resolve(ROOT, "docs", "cc-parity", version);
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((f) => /\.(png|jpg|jpeg|gif|webp)$/i.test(f))
    .sort();
}

function repoSlug(): string {
  const origin = sh("git", ["remote", "get-url", "origin"]);
  const m = origin.match(/github\.com[:/]+([^/]+)\/([^/]+?)(?:\.git)?$/);
  if (m) return `${m[1]}/${m[2]}`;
  return sh("gh", ["repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"]);
}

function buildScreenshotsBlock(branch: string, version: string): string {
  const files = listScreenshots(version);
  if (files.length === 0) {
    return "_(no screenshots captured — see run notes for why.)_";
  }
  const slug = repoSlug();
  const lines = files.map((f) => {
    const rel = `docs/cc-parity/${version}/${f}`;
    const alt = f.replace(/\.[^.]+$/, "").replace(/[-_]+/g, " ");
    return `![${alt}](https://raw.githubusercontent.com/${slug}/${branch}/${rel})`;
  });
  return lines.join("\n\n");
}

function renderPrBody(args: {
  branch: string;
  prevVersion: string;
  newVersion: string;
  changelog: string;
  budgetWarning: string;
}): string {
  const notesFile = runNotesPath(args.newVersion);
  const notes = existsSync(notesFile) ? readFileSync(notesFile, "utf8") : "";
  const tpl = stripTemplateDocComment(readFileSync(resolve(SCRIPT_DIR, "pr-template.md"), "utf8"));

  return fillTemplate(tpl, {
    NEW_VERSION: args.newVersion,
    PREVIOUS_VERSION: args.prevVersion,
    CHANGELOG_URL: ccCompareUrl(args.prevVersion, args.newVersion),
    CHANGELOG_BODY: args.changelog,
    NOTES_SUMMARY: extractCcSection(notes, "Summary"),
    NOTES_CLASSIFICATION: extractCcSection(notes, "Changelog classification"),
    NOTES_IMPLEMENTED: extractCcSection(notes, "Implemented (bucket B)"),
    NOTES_UI: extractCcSection(notes, "New UI surfaces"),
    NOTES_TESTS: extractCcSection(notes, "Tests"),
    NOTES_RISKS: extractCcSection(notes, "Risks / follow-ups"),
    SCREENSHOTS_BLOCK: buildScreenshotsBlock(args.branch, args.newVersion),
    BUDGET_STATUS: args.budgetWarning,
  });
}

// ── Announcement builders ─────────────────────────────────────────────

/** Upstream compare URL — exported for the unit test. */
export function ccCompareUrlExported(prev: string, next: string): string {
  return ccCompareUrl(prev, next);
}

/**
 * The five progress posts use a 🆔 emoji prefix (different from the SDK
 * pipeline's 🆕) so the channel can tell the two updaters apart at a
 * glance. Same room, same admin POST endpoint.
 */

export function buildCcStartAnnouncement(args: {
  prevVersion: string;
  newVersion: string;
  branch: string;
}): string {
  return [
    `🆔 **New claude-code release: ${args.prevVersion} → ${args.newVersion}.**`,
    "",
    `Starting parity review on branch \`${args.branch}\` — fetching changelog, then handing the triage to Claude.`,
    `Upstream compare: ${ccCompareUrl(args.prevVersion, args.newVersion)}`,
  ].join("\n");
}

export function buildCcChangelogAnnouncement(args: {
  prevVersion: string;
  newVersion: string;
  changelog: string;
}): string {
  const MAX_CHANGELOG = 1700;
  const trimmed = args.changelog.trim();
  const body =
    trimmed.length > MAX_CHANGELOG
      ? `${trimmed.slice(0, MAX_CHANGELOG)}\n\n_(changelog truncated — full text at the compare URL below)_`
      : trimmed;
  return [
    `📋 **Upstream claude-code changelog — ${args.prevVersion} → ${args.newVersion}:**`,
    "",
    body,
    "",
    `Compare: ${ccCompareUrl(args.prevVersion, args.newVersion)}`,
  ].join("\n");
}

export function buildCcImplementationAnnouncement(args: {
  prevVersion: string;
  newVersion: string;
  summary: string;
  budgetReason?: string | null;
}): string {
  const trimmed = args.summary.trim();
  const looksPlaceholder =
    !trimmed ||
    /^_+\(/.test(trimmed) ||
    /^TODO/i.test(trimmed) ||
    /^_\(run-notes did not include/.test(trimmed);
  const budgetLine = args.budgetReason
    ? `⚠️ Claude was stopped before completing: ${oneLine(args.budgetReason, 400)}`
    : null;
  if (looksPlaceholder) {
    const head = budgetLine
      ? `${budgetLine}\n\n🛠️ Parity review for **${args.prevVersion} → ${args.newVersion}** ended with no Summary section in run-notes.`
      : `🛠️ Claude finished its parity review for **${args.prevVersion} → ${args.newVersion}** — no Summary section in run-notes (gate may flag it).`;
    return `${head} Tests running next.`;
  }
  const MAX = 1500;
  const body = trimmed.length > MAX ? `${trimmed.slice(0, MAX)}…` : trimmed;
  const lines: string[] = [];
  if (budgetLine) lines.push(budgetLine, "");
  lines.push(
    `🛠️ **${budgetLine ? "Partial parity review" : "Claude finished its parity review"} — ${args.prevVersion} → ${args.newVersion}.**`,
    "",
    `Summary:`,
    body,
  );
  return lines.join("\n");
}

export function buildCcTestingAnnouncement(args: {
  prevVersion: string;
  newVersion: string;
}): string {
  return `🧪 Running local gates for cc-parity **${args.prevVersion} → ${args.newVersion}** (lint, unit, build, e2e, rust). Will open a PR once they pass.`;
}

export function buildCcGateResultAnnouncement(args: {
  prevVersion: string;
  newVersion: string;
  results: Array<{ step: string; ok: boolean; skipped?: boolean }>;
  runNotesIssue: string | null;
  budgetReason: string | null;
}): string {
  const failed = args.results.filter((r) => !r.ok && !r.skipped).map((r) => r.step);
  const passed = args.results.filter((r) => r.ok && !r.skipped).map((r) => r.step);
  const skipped = args.results.filter((r) => r.skipped === true).map((r) => r.step);
  const skipNote = skipped.length ? ` _(skipped: ${skipped.join(", ")})_` : "";

  if (failed.length === 0 && !args.runNotesIssue) {
    const passedList = passed.length ? passed.join(", ") : "(everything skipped)";
    return `✅ Local gates green for cc-parity **${args.prevVersion} → ${args.newVersion}** — ${passedList}${skipNote}. Opening draft PR and watching CI next.`;
  }

  const lines: string[] = [
    `❌ **Local gates failed for cc-parity ${args.prevVersion} → ${args.newVersion}.**`,
    "",
  ];
  if (failed.length) lines.push(`Failed: ${failed.join(", ")}`);
  if (passed.length) lines.push(`Passed: ${passed.join(", ")}`);
  if (skipped.length) lines.push(`Skipped: ${skipped.join(", ")}`);
  if (args.runNotesIssue) {
    lines.push("", `Run-notes problem: ${oneLine(args.runNotesIssue, 400)}`);
  }
  if (
    args.budgetReason &&
    !args.budgetReason.startsWith("Claude reported done but gate failed")
  ) {
    lines.push("", `Cause: ${oneLine(args.budgetReason, 400)}`);
  }
  lines.push("", "Not pushing the branch — a process issue will follow with the next steps.");
  return lines.join("\n");
}

export function buildCcOpenedAnnouncement(args: {
  prUrl: string;
  prevVersion: string;
  newVersion: string;
  created: boolean;
  draft: boolean;
  reason: string | null;
}): string {
  const verb = args.created ? "opened" : "updated";
  const head = args.draft
    ? `**claude-code parity ${args.prevVersion} → ${args.newVersion}** — draft PR ${verb}, needs a human.`
    : `**claude-code parity ${args.prevVersion} → ${args.newVersion}** — PR ${verb}, watching CI.`;
  const lines = [head, ""];
  if (args.draft && args.reason) {
    lines.push(`Reason: ${oneLine(args.reason, 600)}`, "");
  }
  lines.push(
    `PR: ${args.prUrl}`,
    `Upstream changelog: ${ccCompareUrl(args.prevVersion, args.newVersion)}`,
  );
  return lines.join("\n");
}

export function buildCcShippedAnnouncement(args: {
  prUrl: string;
  prevVersion: string;
  newVersion: string;
}): string {
  return [
    `**claude-code parity ${args.prevVersion} → ${args.newVersion}** has shipped to Claudius.`,
    "",
    `PR: ${args.prUrl}`,
    `Upstream changelog: ${ccCompareUrl(args.prevVersion, args.newVersion)}`,
  ].join("\n");
}

export function buildCcFixStartAnnouncement(args: {
  prNumber: string;
  title: string;
  url: string;
  instruction: string;
}): string {
  const lines = [`🔧 Working on CC-parity PR #${args.prNumber} — ${oneLine(args.title, 200)}.`, ""];
  if (args.instruction.trim()) {
    lines.push(`Instruction: ${oneLine(args.instruction, 400)}`, "");
  }
  lines.push(`PR: ${args.url}`);
  return lines.join("\n");
}

export function buildCcFixResultAnnouncement(args: {
  prNumber: string;
  title: string;
  url: string;
  allGreen: boolean;
  failedSteps: string[];
  markedReady: boolean;
}): string {
  const head = args.allGreen
    ? `✅ CC-parity PR #${args.prNumber} updated — all gates pass${args.markedReady ? " (marked ready for review)" : ""}.`
    : `⚠ CC-parity PR #${args.prNumber} updated but still red: ${args.failedSteps.join(", ")}. Needs another look.`;
  return [head, "", `PR: ${args.url}`].join("\n");
}

// ── Per-version run issue (cc-parity-specific dedup title) ────────────

/**
 * Builder for the per-version "CC parity X → Y error" issue — the same
 * dedup pattern as the SDK pipeline, but with a title prefix that
 * separates cc-parity tickets from sdk-update tickets in the issue list.
 * Exported for unit tests.
 */
export function buildCcRunIssue(args: {
  prevVersion: string;
  newVersion: string;
  kind: string;
  reason: string;
  branch: string | null;
  prUrl: string | null;
  extras?: string[];
}): { title: string; body: string; commentBody: string } {
  const title = `CC parity ${args.prevVersion} → ${args.newVersion} error`;
  const meta = [
    `**Branch:** \`${args.branch ?? "(none)"}\``,
    `**PR:** ${args.prUrl ?? "(none)"}`,
  ];
  const extras = args.extras && args.extras.length ? ["", ...args.extras] : [];
  const body = [
    `Automated cc-parity review for \`${args.prevVersion} → ${args.newVersion}\` hit a problem the orchestrator could not resolve on its own.`,
    "",
    `**Kind:** ${args.kind}`,
    `**What happened:** ${args.reason}`,
    "",
    ...meta,
    ...extras,
    "",
    "Filed automatically by `scripts/cc-parity/orchestrate.ts`. Subsequent failures on this same upgrade comment here rather than opening duplicates — see the comments below for the full failure history. The orchestrator run logs live in `.claudius/cc-parity/logs/` on the cron host.",
  ].join("\n");
  const commentBody = [
    `Another failure on this same cc-parity review.`,
    "",
    `**Kind:** ${args.kind}`,
    `**What happened:** ${args.reason}`,
    "",
    ...meta,
    ...extras,
    "",
    "Posted automatically by `scripts/cc-parity/orchestrate.ts` to avoid opening a duplicate issue.",
  ].join("\n");
  return { title, body, commentBody };
}

const inProcessIssueByTitle = new Map<string, string>();

function findOpenIssueByTitle(title: string): string | null {
  const cached = inProcessIssueByTitle.get(title);
  if (cached) return cached;
  try {
    const listed = spawnSync(
      "gh",
      ["issue", "list", "--state", "open", "--limit", "200", "--json", "url,title"],
      { cwd: ROOT, encoding: "utf8" },
    );
    if (listed.status !== 0) return null;
    const all = JSON.parse(listed.stdout || "[]") as Array<{ url: string; title: string }>;
    const hit = all.find((i) => i.title === title);
    if (hit) inProcessIssueByTitle.set(title, hit.url);
    return hit?.url ?? null;
  } catch {
    return null;
  }
}

function fileOrCommentRunIssueSafe(args: {
  prevVersion: string;
  newVersion: string;
  kind: string;
  reason: string;
  branch: string | null;
  prUrl: string | null;
  extras?: string[];
}): string | null {
  const { title, body: rawBody, commentBody: rawCommentBody } = buildCcRunIssue(args);
  // Issues / comments share the PR's 65536-char GraphQL cap (issue #90),
  // and the captured failure tail is what would blow it — keep the tail,
  // where the actionable error lives. The imported PR sinks already clamp;
  // these standalone cc-parity issue sinks are the last unprotected ones.
  const body = clampGitHubBody(rawBody, "tail");
  const commentBody = clampGitHubBody(rawCommentBody, "tail");
  try {
    const existing = findOpenIssueByTitle(title);
    if (existing) {
      const comment = spawnSync(
        "gh",
        ["issue", "comment", existing, "--body-file", "-"],
        { cwd: ROOT, input: commentBody, encoding: "utf8" },
      );
      if (comment.status !== 0) {
        throw new Error(`gh issue comment exited ${comment.status}: ${comment.stderr ?? ""}`);
      }
      log(`commented on existing run issue (kind=${args.kind}): ${existing}`);
      inProcessIssueByTitle.set(title, existing);
      return existing;
    }
    const url = sh("gh", ["issue", "create", "--title", title, "--body", body]).trim();
    inProcessIssueByTitle.set(title, url);
    log(`filed run issue (kind=${args.kind}): ${url}`);
    return url;
  } catch (err) {
    log(
      `WARN could not file/update GitHub issue (non-fatal): ${err instanceof Error ? err.message : String(err)}`,
    );
    return null;
  }
}

async function reportProcessIssueSafe(args: {
  kind: string;
  reason: string;
  prevVersion: string;
  newVersion: string;
  branch: string | null;
  prUrl: string | null;
}): Promise<void> {
  const issueUrl = fileOrCommentRunIssueSafe({
    prevVersion: args.prevVersion,
    newVersion: args.newVersion,
    kind: args.kind,
    reason: args.reason,
    branch: args.branch,
    prUrl: args.prUrl,
  });

  const channelMsg = [
    `🛠️ **CC parity ${args.prevVersion} → ${args.newVersion} hit a problem.**`,
    `Kind: ${args.kind}`,
    oneLine(args.reason, 400),
    issueUrl ? `Issue: ${issueUrl}` : "(issue could not be filed — check run logs)",
    args.prUrl ? `PR: ${args.prUrl}` : "",
  ]
    .filter(Boolean)
    .join("\n");
  await announceSafe(channelMsg, { pin: false });
}

/**
 * Crash recovery: when the orchestrator throws AFTER Claude has already
 * put work on the branch, push it and open a **draft** PR (needs-human)
 * so the work is surfaced for a reviewer instead of being stranded —
 * left uncommitted/local until the next firing's preflight silently
 * autostashes it into the pile and redoes it from scratch.
 *
 * Best-effort and defensive: any dirty tree is snapshotted into a WIP
 * commit first (so nothing is lost), then we draft only if the branch has
 * commits ahead of the base ref (origin/main by default). Never throws — a failure here just falls
 * back to the plain crash-issue path. Returns the draft PR url or null.
 */
async function draftStrandedWorkSafe(args: {
  branch: string;
  prevVersion: string;
  newVersion: string;
  /**
   * Why the work is being rescued. "crash" = the orchestrator threw;
   * "gate" = Claude finished but the LOCAL gate went red. Only the
   * wording of the banner/title differs — the rescue itself is identical,
   * and in both cases GitHub CI is the real arbiter of mergeability.
   */
  kind?: "crash" | "gate";
  /** Gate-failure detail (which steps, with tails) for the PR body. */
  gateBanner?: string;
}): Promise<string | null> {
  const kind = args.kind ?? "crash";
  const label = kind === "gate" ? "local-gate failure" : "crash recovery";
  try {
    // Snapshot any uncommitted work so it rides along in the draft rather
    // than being autostashed-and-forgotten next firing. Pipeline runtime
    // state under `.claudius/` (credentials, state, logs) is filtered out by
    // uncommittedWorkPaths even when an agent force-staged it, and the commit
    // names its paths so nothing else in the index rides along (issue #383).
    // Screenshot churn — PNGs e2e runs regenerate for OTHER versions, and the
    // marketing gallery — is left out: on 2.1.295 a blind `git add -A` here
    // swept 133 of them into the draft (reverted in 047b38b7).
    const paths = uncommittedWorkPaths(new Map(), snapshotDirtyTree(), `docs/cc-parity/${args.newVersion}/`);
    if (paths.length > 0) {
      sh("git", ["add", "-A", "--", ...paths]);
      // `--no-verify` is deliberate here (and ONLY here): this is a
      // best-effort snapshot of a half-finished, already-crashed run whose
      // whole point is to preserve work for a human on a DRAFT PR. A
      // pre-commit hook failing on incomplete code must not swallow the
      // rescue — the normal "never --no-verify" rule is about clean ships,
      // which this explicitly is not.
      sh("git", [
        "commit",
        "--no-verify",
        "-m",
        `wip(cc-parity): crash-recovery snapshot for ${args.newVersion}`,
        "--",
        ...paths,
      ]);
      log(`${label}: snapshotted ${paths.length} dirty file(s) into a WIP commit (screenshot churn left out)`);
    }
    const ref = baseRef();
    const ahead = sh("git", ["log", `${ref}..HEAD`, "--oneline"]).trim();
    if (!ahead) {
      log(`${label}: no commits ahead of ${ref} — nothing to draft`);
      return null;
    }
    log(
      `${label}: ${ahead.split("\n").length} un-PR'd commit(s) on ` +
        `${args.branch} — pushing + opening a draft so the work isn't stranded`,
    );
    pushBranch(args.branch);
    const body = clampGitHubBody(
      [
        kind === "gate"
          ? `> ⚠️ **Draft opened after a local-gate failure.** Claude finished the ` +
            `parity work for \`${args.prevVersion} → ${args.newVersion}\`, but the ` +
            `orchestrator's own gate went red on the cron host. That host has a ` +
            `documented habit of failing e2e for reasons unrelated to the diff ` +
            `(see \`.claudius/logs/e2e-webserver.log\` — a second \`next dev\` ` +
            `colliding on \`.next-e2e/dev/lock\` kills the suite's server mid-run). ` +
            `Rather than strand the work on a local branch, it is pushed here as a ` +
            `draft so **GitHub CI** — the actual mergeability bar — can rule on it.`
          : `> ⚠️ **Draft opened by crash recovery.** The cc-parity run for ` +
            `\`${args.prevVersion} → ${args.newVersion}\` threw before it could ` +
            `finish, but Claude had already committed work to this branch. The ` +
            `orchestrator pushed it and opened this draft so a human can take it ` +
            `the rest of the way instead of the work being stranded and redone.`,
        "",
        ...(args.gateBanner ? [args.gateBanner, ""] : []),
        "## Commits on this branch",
        "```",
        ahead,
        "```",
      ].join("\n"),
      "tail",
    );
    const pr = openPr({
      branch: args.branch,
      newVersion: args.newVersion,
      prevVersion: args.prevVersion,
      body,
      draft: true,
    });
    try {
      sh("gh", [
        "pr",
        "edit",
        pr.url,
        "--title",
        `feat(cc-parity): claude-code ${args.prevVersion} → ${args.newVersion} ` +
          `[${kind === "gate" ? "local-gate red" : "crash-recovery"} draft]`,
      ]);
    } catch {
      // title is cosmetic — leave openPr's default on failure
    }
    log(`${label}: draft PR ${pr.created ? "opened" : "updated"}: ${pr.url}`);
    return pr.url;
  } catch (err) {
    log(
      `${label}: could not draft stranded work (non-fatal): ` +
        `${err instanceof Error ? err.message : String(err)}`,
    );
    return null;
  }
}

// ── Fix an existing PR ─────────────────────────────────────────────────

function fixTranscriptPath(prNumber: string): string {
  return resolve(
    ROOT,
    ".claudius",
    "cc-parity",
    "run-notes",
    `fix-pr-${prNumber}.transcript.jsonl`,
  );
}

function fixPromptArchivePath(prNumber: string): string {
  return resolve(
    ROOT,
    ".claudius",
    "cc-parity",
    "run-notes",
    `fix-pr-${prNumber}.prompt.md`,
  );
}

export function renderFixPrompt(args: {
  prNumber: string;
  meta: PrMeta;
  instruction: string;
  checks: string;
  reviews: string;
}): string {
  const tpl = readFileSync(resolve(SCRIPT_DIR, "fix-prompt.md"), "utf8");
  const instructionBlock = args.instruction.trim()
    ? args.instruction.trim()
    : "_(No extra instruction supplied — infer the fix from the failing checks and review comments below.)_";
  return fillTemplate(tpl, {
    PR_NUMBER: args.prNumber,
    PR_TITLE: args.meta.title,
    PR_URL: args.meta.url,
    BRANCH: args.meta.headRefName,
    INSTRUCTION_BLOCK: instructionBlock,
    CI_CHECKS: args.checks,
    REVIEW_COMMENTS: args.reviews,
    ...baseBranchTemplateVars(),
  });
}

async function runFixPass(
  prNumber: string,
  meta: PrMeta,
  instruction: string,
  skipGates: Set<GateStep>,
): Promise<{ allGreen: boolean; failedSteps: GateStep[] }> {
  const checks = collectChecks(prNumber);
  const reviews = collectReviews(prNumber);

  const prompt = renderFixPrompt({ prNumber, meta, instruction, checks, reviews });
  const txPath = fixTranscriptPath(prNumber);
  mkdirSync(dirname(txPath), { recursive: true });
  writeFileSync(fixPromptArchivePath(prNumber), prompt, "utf8");
  log(`fix prompt archived (${prompt.length} bytes)`);

  const claudeResult = await runClaude(prompt, txPath, { model: CC_MODEL, effort: CC_EFFORT });
  log(
    `Claude (fix) exited: completed=${claudeResult.completed} turns=${claudeResult.turnCount}` +
      ` wall=${Math.round(claudeResult.wallMs / 1000)}s attempts=${claudeResult.attempts}`,
  );

  const gate = await runGate(skipGates);
  const allGreen = gate.every((g: GateResult) => g.ok);
  const failedSteps = gate.filter((g: GateResult) => !g.ok).map((g: GateResult) => g.step);
  log(
    `gate result: ${gate
      .map((g: GateResult) => `${g.step}=${g.skipped ? "skip" : g.ok ? "ok" : "FAIL"}`)
      .join(" ")}`,
  );
  return { allGreen, failedSteps };
}

async function fixPr(
  prRef: string,
  instruction: string,
  skipGates: Set<GateStep>,
): Promise<void> {
  preflight();

  const prNumber = prRef.replace(/^#/, "").trim();
  if (!/^\d+$/.test(prNumber)) {
    fatal(`--fix-pr expects a numeric PR id (got "${prRef}")`);
  }

  let meta: PrMeta;
  try {
    meta = readPrMeta(prNumber);
  } catch (err) {
    fatal(
      `could not read PR #${prNumber} via gh: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (meta.state !== "OPEN") {
    fatal(`PR #${prNumber} is ${meta.state}, not OPEN — refusing to touch a closed/merged PR.`);
  }
  const branch = meta.headRefName;
  log(`fix-pr #${prNumber} "${meta.title}" on branch ${branch} (draft=${meta.isDraft})`);
  const baseWarning = prBaseMismatchWarning(meta);
  if (baseWarning) log(baseWarning);

  await announceSafe(
    buildCcFixStartAnnouncement({
      prNumber,
      title: meta.title,
      url: meta.url,
      instruction,
    }),
    { pin: false },
  );

  sh("git", ["fetch", "origin", branch, "--prune"]);
  const coCode = shStream("gh", ["pr", "checkout", prNumber, "--force"]);
  if (coCode !== 0) {
    throw new Error(`gh pr checkout ${prNumber} failed (exit ${coCode})`);
  }

  const { allGreen, failedSteps } = await runFixPass(prNumber, meta, instruction, skipGates);

  pushBranch(branch);

  let markedReady = false;
  if (allGreen) {
    if (meta.isDraft) {
      try {
        sh("gh", ["pr", "ready", prNumber]);
        markedReady = true;
        log(`marked PR #${prNumber} ready for review`);
      } catch (err) {
        log(`WARN could not mark PR #${prNumber} ready: ${String(err)}`);
      }
    }
    try {
      sh("gh", ["pr", "edit", prNumber, "--remove-label", "needs-human"]);
    } catch {
      // Label may not be present — fine.
    }
  }

  await announceSafe(
    buildCcFixResultAnnouncement({
      prNumber,
      title: meta.title,
      url: meta.url,
      allGreen,
      failedSteps,
      markedReady,
    }),
    { pin: false },
  );

  log(`fix-pr #${prNumber} done: green=${allGreen}`);
}

// ── Public entry point: runCcParityOnExistingBranch ───────────────────

/**
 * Run the cc-parity work on an already-checked-out branch.
 *
 * Shared between the standalone cc-parity pipeline (via the simplified
 * `main()` below) and the SDK orchestrator's combined-mode path. The
 * caller is responsible for:
 *   - checking out the branch (and confirming the working tree is clean)
 *   - pushing the branch
 *   - opening / editing / labelling / announcing the PR
 *   - watching CI
 *   - updating state files
 *
 * What this function owns:
 *   - extracting the CC changelog slice between the version pair
 *   - pre-creating the run-notes stub and archiving the rendered prompt
 *   - running Claude under the standard budgets
 *   - running the local gate
 *   - validating the run-notes file
 *
 * In combined mode (`combinedWith` set), the rendered prompt carries a
 * preamble telling Claude to defer to the SDK migration that already
 * landed on this branch — see `buildCombinedPreamble`.
 *
 * Captures `shaBeforeCcWork` at entry so the caller can `git reset
 * --hard` back to that commit if the CC half fails after the SDK half
 * has already committed work on the same branch.
 */
export async function runCcParityOnExistingBranch(args: {
  prevCcVersion: string;
  newCcVersion: string;
  branch: string;
  dryRun: boolean;
  skipGates: Set<GateStep>;
  /** Optional context: the SDK migration that just completed on this branch. */
  combinedWith?: { sdkPrev: string; sdkNew: string };
  /**
   * Optional hook used in combined mode to announce CC-specific
   * progress (start / changelog / summary / testing / gate result).
   * The standalone caller wires `announceSafe` (gated by dryRun);
   * the combined caller wires whatever the SDK orchestrator wants
   * the channel to see for the CC half.
   *
   * Best-effort: throws are swallowed by the caller, never us.
   */
  announceProgress?: (body: string) => Promise<void>;
}): Promise<{
  ok: boolean;
  budgetReason: string | null;
  failedSteps: GateStep[];
  /**
   * Rendered markdown for the failed gate steps (collapsible <details>
   * with each step's output tail), or "" when nothing failed. Lets a
   * caller that drafts a PR on gate failure paste the actionable detail
   * straight into the body instead of sending a reviewer to the cron log.
   */
  gateBanner: string;
  runNotesIssue: string | null;
  shaBeforeCcWork: string;
  /** The CC changelog slice — re-usable by the caller for the PR body. */
  changelog: string;
  /** The rendered run-notes Summary section, for announcements. */
  summary: string;
  /**
   * The SDK session UUID of the CC run, so a detached/needs-human PR can
   * print a `claude --resume <id>` handle. `null` if the run produced no
   * messages carrying a session id.
   */
  sessionId: string | null;
}> {
  const { prevCcVersion, newCcVersion, branch, dryRun, skipGates, combinedWith } = args;

  // 1. Capture the anchor SHA so the caller can peel CC commits off
  //    later if the half fails. Captured BEFORE any CC work commits or
  //    file writes that might end up in a stash.
  const shaBeforeCcWork = sh("git", ["rev-parse", "HEAD"]);
  log(`cc-parity work anchor sha=${shaBeforeCcWork} branch=${branch}`);

  // 2. Fetch upstream CC changelog slice (network only).
  const changelog = extractChangelog(prevCcVersion, newCcVersion);
  log(`changelog: ${changelog.length} bytes`);

  if (args.announceProgress) {
    await args.announceProgress(
      buildCcChangelogAnnouncement({ prevVersion: prevCcVersion, newVersion: newCcVersion, changelog }),
    ).catch((err) => log(`WARN cc announce (changelog) failed: ${String(err)}`));
  }

  // 3. Pre-create the run-notes stub so Claude only has to edit it.
  mkdirSync(dirname(runNotesPath(newCcVersion)), { recursive: true });
  if (!existsSync(runNotesPath(newCcVersion))) {
    writeFileSync(
      runNotesPath(newCcVersion),
      runNotesStub(prevCcVersion, newCcVersion),
      "utf8",
    );
    log(`run-notes stub created at ${relative(ROOT, runNotesPath(newCcVersion))}`);
  }

  // 4. Render + archive the prompt.
  const prompt = renderPrompt(prevCcVersion, newCcVersion, changelog, branch, combinedWith);
  writeFileSync(promptArchivePath(newCcVersion), prompt, "utf8");
  log(
    `prompt archived to ${relative(ROOT, promptArchivePath(newCcVersion))} (${prompt.length} bytes)`,
  );

  // 5. Run Claude.
  const dirtyBefore = snapshotDirtyTree();
  const claudeResult = await runClaude(prompt, transcriptPath(newCcVersion), {
    model: CC_MODEL,
    effort: CC_EFFORT,
  });
  log(
    `Claude exited: completed=${claudeResult.completed} turns=${claudeResult.turnCount}` +
      ` wall=${Math.round(claudeResult.wallMs / 1000)}s attempts=${claudeResult.attempts}`,
  );
  let budgetReason: string | null = claudeResult.budgetReason;

  // 5b. Commit anything Claude left uncommitted — so it reaches the PR and
  //     survives both the next firing's autostash and combined mode's
  //     `reset --hard` peel — and fail the run if it did.
  const leftoverIssue = rescueUncommittedWork({
    before: dirtyBefore,
    ownDocsDir: `docs/cc-parity/${newCcVersion}/`,
    notesRel: relative(ROOT, runNotesPath(newCcVersion)),
    scope: "cc-parity",
    version: newCcVersion,
  });
  if (leftoverIssue) {
    log(`gate: uncommitted work FOUND — ${leftoverIssue}`);
    budgetReason = budgetReason ? `${budgetReason}; also: ${leftoverIssue}` : leftoverIssue;
  }

  // 6. Pull the Summary section for the announce.
  let summary = "";
  const notesFile = runNotesPath(newCcVersion);
  if (existsSync(notesFile)) {
    summary = extractCcSection(readFileSync(notesFile, "utf8"), "Summary");
  }
  if (args.announceProgress) {
    await args.announceProgress(
      buildCcImplementationAnnouncement({
        prevVersion: prevCcVersion,
        newVersion: newCcVersion,
        summary,
        budgetReason,
      }),
    ).catch((err) => log(`WARN cc announce (implementation) failed: ${String(err)}`));
    await args.announceProgress(
      buildCcTestingAnnouncement({ prevVersion: prevCcVersion, newVersion: newCcVersion }),
    ).catch((err) => log(`WARN cc announce (testing) failed: ${String(err)}`));
  }

  // 7. Gate.
  const gate = await runGate(skipGates);
  const allGreen = gate.every((g: GateResult) => g.ok);
  log(
    `gate result: ${gate
      .map((g: GateResult) => `${g.step}=${g.skipped ? "skip" : g.ok ? "ok" : "FAIL"}`)
      .join(" ")}`,
  );

  if (!allGreen && !budgetReason) {
    budgetReason = `Claude reported done but gate failed: ${gate
      .filter((g: GateResult) => !g.ok)
      .map((g: GateResult) => g.step)
      .join(", ")}`;
  }

  // 8. Run-notes validation is part of the gate.
  const runNotesIssue = validateRunNotes(newCcVersion);
  if (runNotesIssue && !budgetReason) {
    budgetReason = runNotesIssue;
    log(`gate: run-notes validation FAILED — ${runNotesIssue}`);
  } else if (runNotesIssue) {
    budgetReason = `${budgetReason}; also: ${runNotesIssue}`;
    log(`gate: run-notes validation FAILED — ${runNotesIssue}`);
  } else {
    log(`gate: run-notes validation ok`);
  }

  // 8b. Anti-phantom check: verify the run-note's implementation CLAIMS
  //     against the actual cc-parity diff. Only meaningful once the note
  //     itself is complete (otherwise there's nothing trustworthy to parse),
  //     so gate it behind a clean run-notes result.
  let claimsIssue: string | null = null;
  if (!runNotesIssue) {
    let ccChanged: string[] = [];
    try {
      ccChanged = ccChangedFilesSince(shaBeforeCcWork);
    } catch (err) {
      log(`WARN could not compute cc-parity diff for claims check: ${String(err)}`);
    }
    claimsIssue = validateImplementationClaims(newCcVersion, ccChanged);
    if (claimsIssue && !budgetReason) {
      budgetReason = claimsIssue;
      log(`gate: implementation-claims validation FAILED — ${claimsIssue}`);
    } else if (claimsIssue) {
      budgetReason = `${budgetReason}; also: ${claimsIssue}`;
      log(`gate: implementation-claims validation FAILED — ${claimsIssue}`);
    } else {
      log(`gate: implementation-claims validation ok`);
    }
  }

  if (args.announceProgress) {
    await args.announceProgress(
      buildCcGateResultAnnouncement({
        prevVersion: prevCcVersion,
        newVersion: newCcVersion,
        results: gate,
        runNotesIssue: runNotesIssue ?? claimsIssue,
        budgetReason,
      }),
    ).catch((err) => log(`WARN cc announce (gate result) failed: ${String(err)}`));
  }

  const failedSteps = gate.filter((g: GateResult) => !g.ok).map((g: GateResult) => g.step);
  const ok = allGreen && !runNotesIssue && !claimsIssue && !leftoverIssue;

  if (dryRun) {
    log("DRY RUN — runCcParityOnExistingBranch returning without push/PR/announce");
  }

  return {
    ok,
    budgetReason,
    failedSteps,
    gateBanner: buildGateFailureBanner(gate),
    runNotesIssue,
    shaBeforeCcWork,
    changelog,
    summary,
    sessionId: claudeResult.sessionId,
  };
}

// ── Main ──────────────────────────────────────────────────────────────

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  const newVersionArg = args.find((a) => a.startsWith("--version="))?.slice("--version=".length);
  const prevVersionArg = args
    .find((a) => a.startsWith("--previous="))
    ?.slice("--previous=".length);
  const dryRun = args.includes("--dry-run");
  const skipGatesArg = args
    .find((a) => a.startsWith("--skip-gates="))
    ?.slice("--skip-gates=".length);
  const skipGates = parseSkipGates(skipGatesArg);

  const fixPrArg = args.find((a) => a.startsWith("--fix-pr="))?.slice("--fix-pr=".length);
  if (fixPrArg) {
    const instruction =
      args.find((a) => a.startsWith("--instruction="))?.slice("--instruction=".length) ??
      process.env.CC_PARITY_FIX_INSTRUCTION ??
      "";
    await fixPr(fixPrArg, instruction, skipGates);
    return;
  }

  preflight();

  if (!newVersionArg) {
    fatal("orchestrate.ts requires --version=<x.y.z>");
  }
  const newVersion = newVersionArg!;
  const prevVersion =
    prevVersionArg ??
    cleanRange(readState(ROOT).lastCompletedVersion ?? readState(ROOT).lastSeenVersion ?? "");
  if (!prevVersion) {
    fatal("no previous version recorded in state — pass --previous=<x.y.z> explicitly");
  }

  // Continuation: if any update PR (this pipeline's OR the SDK updater's) is
  // still open, stack this parity work onto that PR's existing branch
  // instead of forking a fresh `cc-parity/<newVersion>` off main. This is
  // the cc-parity half of the shared "one rolling PR" behavior — before it,
  // cc-parity only ever resumed a branch of its OWN same version, so each
  // new claude-code release opened a brand-new PR off main (the multi-open-PR
  // pile this fixes). Skipped in dry-run, which iterates on the prompt
  // against a throwaway branch and must not touch real PRs.
  const continuation = dryRun ? null : findOpenSdkUpdatePr();
  const inFlightBranch = continuation?.branch ?? branchName(newVersion);
  if (continuation) {
    log(
      `open update PR #${continuation.number} found on ${continuation.branch} — ` +
        `stacking cc-parity ${prevVersion} → ${newVersion} onto it (no new PR will be opened)`,
    );
  }

  log(`starting cc-parity review ${prevVersion} → ${newVersion}`);
  void readState(ROOT);
  patchState(
    {
      inFlight: {
        version: newVersion,
        branch: inFlightBranch,
        startedAt: Date.now(),
      },
    },
    ROOT,
  );

  // Signal-safe inFlight release. The `finally` below clears inFlight on
  // every catchable exit, but a SIGTERM (launchd tearing us down, an
  // operator ^C, a host shutdown mid-run) bypasses it and would leave a
  // dangling inFlight marker — exactly what stranded 2.1.197. Clear it
  // synchronously on the way out. Kept minimal (a single sync writeState,
  // no git/gh) per the rule that shutdown handlers must not do async work;
  // the next firing's lock-held reclaim + reaper own the rest.
  let signalHandled = false;
  const onFatalSignal = (sig: NodeJS.Signals): void => {
    if (signalHandled) return;
    signalHandled = true;
    try {
      patchState({ inFlight: null }, ROOT);
      log(`received ${sig} — cleared inFlight marker and exiting`);
    } catch {
      // best-effort; a dangling marker still self-heals next firing.
    }
    process.exit(130);
  };
  process.once("SIGTERM", () => onFatalSignal("SIGTERM"));
  process.once("SIGINT", () => onFatalSignal("SIGINT"));

  let prUrl: string | null = null;
  let shipped = false;
  let budgetReason: string | null = null;
  // Mirror of the in-try branch name so the catch/finalize path can push
  // and draft any committed-but-un-PR'd work instead of stranding it.
  let branchForCatch: string | null = null;
  // Set true only when the run reaches its normal end (or the
  // already-shipped skip) without throwing. Gates the "switch the working
  // tree back to the base branch" step in `finally` so it fires on a successful
  // finish but NOT on a crash, a local-gate failure, or a dry-run (which
  // all leave HEAD on the branch for inspection).
  let completedOk = false;

  const announceProgress = async (
    body: string,
    opts: { pin?: boolean } = {},
  ): Promise<void> => {
    if (dryRun) return;
    await announceSafe(body, opts);
  };

  try {
    const { branch, resumed } = checkoutFreshBranch(newVersion, {
      branchOverride: continuation?.branch,
    });
    branchForCatch = branch;
    if (resumed) {
      log(
        `RESUMING prior work on ${branch}` +
          (continuation
            ? ` (continuation of open PR #${continuation.number})`
            : "") +
          `; run-notes / changelog steps will pick up where they left off`,
      );
    }

    await announceProgress(
      buildCcStartAnnouncement({ prevVersion, newVersion, branch }),
    );

    // Note: cc-parity does NOT bump any package.json dependency.
    // Claudius doesn't depend on @anthropic-ai/claude-code. The
    // upstream changelog is sourced over the network for analysis.

    // Delegate the bulk of the work — changelog fetch, run-notes stub,
    // prompt render, Claude run, gate + run-notes validation — to the
    // shared core, which is the same function the SDK orchestrator
    // calls in combined mode. Standalone mode passes its own
    // `announceProgress` so the channel sees the same progress posts
    // as before the refactor.
    const ccCore = await runCcParityOnExistingBranch({
      prevCcVersion: prevVersion,
      newCcVersion: newVersion,
      branch,
      dryRun,
      skipGates,
      announceProgress,
    });
    budgetReason = ccCore.budgetReason;
    const changelog = ccCore.changelog;

    if (dryRun) {
      log("──────────────────────────────────────────────────────────");
      log(`DRY RUN — stopping before push/PR/CI/announce`);
      log(`Branch ${branch} is checked out locally with all of Claude's commits.`);
      const notesPath = runNotesPath(newVersion);
      const archived = promptArchivePath(newVersion);
      const tx = transcriptPath(newVersion);
      log(`Per-version artifacts:`);
      if (existsSync(notesPath)) {
        log(`  run-notes:  ${relative(ROOT, notesPath)} (${readFileSync(notesPath, "utf8").length} bytes)`);
      }
      if (existsSync(archived)) {
        log(`  prompt:     ${relative(ROOT, archived)} (${readFileSync(archived, "utf8").length} bytes)`);
      }
      if (existsSync(tx)) {
        log(`  transcript: ${relative(ROOT, tx)} (${readFileSync(tx, "utf8").length} bytes, JSONL)`);
      }
      log(`Clean up:         git checkout ${baseBranch()} && git branch -D ${branch}`);
      log("──────────────────────────────────────────────────────────");
      return;
    }

    if (!ccCore.ok) {
      const reason = budgetReason ?? "local gate not green";
      // Push a DRAFT rather than returning empty-handed.
      //
      // This used to `return` outright, which meant a red local gate
      // destroyed the run's entire output: the branch stayed on local
      // disk, nothing reached the remote, and the operator got a bare
      // issue with no code attached. Combined with check.ts advancing the
      // baseline on every probe, the changelog range was then dropped and
      // never re-derived — that pairing is what silently lost
      // 2.1.223 → 2.1.234.
      //
      // It also made the cron host the final authority on mergeability,
      // which it is demonstrably not: every firing from 2026-08-07 to
      // 2026-08-20 reported `e2e=FAIL` locally while the same suite was
      // green on GitHub Actions. Pushing a draft hands the verdict to CI
      // and keeps a flaky host from blocking parity indefinitely. The
      // draft + needs-human label means nothing merges unattended.
      log(`local gate NOT green (${reason}) — pushing as a draft so CI can arbitrate`);
      prUrl = await draftStrandedWorkSafe({
        branch,
        prevVersion,
        newVersion,
        kind: "gate",
        gateBanner: ccCore.gateBanner,
      });
      if (prUrl) {
        const prNumber = prUrl.split("/").pop() ?? "";
        if (prNumber) addNeedsHumanLabel(prNumber);
      } else {
        log(`could not open a draft — the work remains only on local branch ${branch}`);
      }
      await reportProcessIssueSafe({
        kind: "local gates failed",
        reason,
        prevVersion,
        newVersion,
        branch,
        prUrl,
      });
      return;
    }

    // Preflight (added after PRs #101/#103): before bumping the version
    // and opening a PR, confirm there is actually something to ship. When
    // this CC version's work already merged (e.g. carried in via the
    // combined SDK PR) the branch has no real delta vs main, so bumping
    // the version and opening a PR would only produce a redundant
    // version-bump-only PR under a full feature body — exactly #103.
    // Check BEFORE the bump so the version-only commit is never even made.
    const shipBlocker = branchShipBlocker(branch);
    if (shipBlocker) {
      log(
        `cc-parity ${newVersion}: ${shipBlocker} — not bumping version or opening a PR`,
      );
      // Record the version as completed so the cron advances past it.
      // Both blocker reasons (already-merged PR / no real delta vs main)
      // mean this CC version is already handled on main; without this the
      // scheduler would re-select it and burn a full Claude run every tick
      // before hitting this same guard. patchState merges, so the finally's
      // later `inFlight: null` patch preserves this. (This is why the guard
      // runs in the standalone caller, which owns lastCompletedVersion.)
      patchState({ lastCompletedVersion: newVersion }, ROOT);
      await announceSafe(
        `⏭️ cc-parity ${prevVersion} → ${newVersion}: ${shipBlocker}. No PR opened.`,
        { pin: false },
      );
      // Already-shipped is a successful finish → let `finally` return to the base branch.
      completedOk = true;
      return;
    }

    // Local-green: line Claudius's version up with the SDK this branch
    // depends on. It's raised only to a real SDK version, never past it and
    // never down (see syncClaudiusVersionToSdk). A cc-parity release doesn't
    // need a version change of its own: auto-tag cuts `v<version>.<N>` for
    // every push to main. Stacked onto an SDK-update PR, the SDK pipeline has
    // already synced it, so this is a no-op and no commit is made. Here it
    // used to add one to the patch (0.3.323 → 0.3.324), a version Claude Code
    // never had.
    //
    // Lives in the standalone caller, NOT in
    // `runCcParityOnExistingBranch`, because combined mode leaves the
    // version to the SDK pipeline on the same branch.
    const sdkRange = readInstalledSdkRange(ROOT); // this branch's tree
    const versionSync = syncClaudiusVersionToSdk(sdkRange, ROOT);
    if (versionSync.changed) {
      log(`claudius version ${versionSync.from} → ${versionSync.to} (matches SDK ${sdkRange})`);
      sh("git", ["add", "package.json"]);
      sh("git", [
        "commit",
        "-m",
        `chore(release): claudius version → ${versionSync.to} for cc-parity ${newVersion}`,
      ]);
    } else {
      log(
        `claudius version stays ${versionSync.from} (SDK ${sdkRange}) — ` +
          `cc-parity never moves it past the SDK`,
      );
    }

    pushBranch(branch);

    const body = renderPrBody({
      branch,
      prevVersion,
      newVersion,
      changelog,
      budgetWarning: "",
    });
    // openPr takes prevVersion/newVersion to build the SDK-pipeline
    // title; we'd rather have a cc-parity-specific title, so call gh
    // directly through openPr's underlying mechanism. The simplest fix
    // is to pre-edit the title via a separate gh call right after open.
    const pr = openPr({ branch, newVersion, prevVersion, body, draft: true });
    prUrl = pr.url;
    const prNumber = prUrl.split("/").pop() ?? prUrl;
    log(`draft PR ${pr.created ? "opened" : "updated"}: ${prUrl} (watching CI before marking ready)`);

    // Rewrite the title — openPr uses the SDK-pipeline wording. We want
    // "feat(cc-parity): claude-code <prev> → <new>" so reviewers can tell
    // the two pipelines apart in the PR list.
    try {
      sh("gh", [
        "pr",
        "edit",
        prUrl,
        "--title",
        `feat(cc-parity): claude-code ${prevVersion} → ${newVersion}`,
      ]);
    } catch (err) {
      log(`WARN could not retitle PR (continuing): ${String(err)}`);
    }

    await announceSafe(
      buildCcOpenedAnnouncement({
        prUrl,
        prevVersion,
        newVersion,
        created: pr.created,
        draft: true,
        reason: "watching CI before marking ready for review",
      }),
      { pin: false },
    );

    const ciPassed = watchCi(prUrl).passed;

    if (ciPassed) {
      try {
        sh("gh", ["pr", "ready", prNumber]);
        log(`CI green — marked PR #${prNumber} ready for review`);
      } catch (err) {
        log(`WARN could not mark PR ready: ${String(err)}`);
      }
      try {
        sh("gh", ["pr", "edit", prNumber, "--remove-label", "needs-human"]);
      } catch {
        // Label may not be present — fine.
      }
      shipped = true;
      await announceSafe(
        buildCcShippedAnnouncement({ prUrl, newVersion, prevVersion }),
        { pin: true },
      );
      // Merge when it's safe to, otherwise put the decision at the top of
      // the PR (scripts/sdk-update/merge-gate.ts).
      await autoMergeOrEscalate(prNumber);
    } else {
      const reason = `CI red on ${prUrl} — leaving draft + needs-human for a reviewer`;
      log(reason);
      addNeedsHumanLabel(prNumber);
      await reportProcessIssueSafe({
        kind: "CI red on opened PR",
        reason,
        prevVersion,
        newVersion,
        branch,
        prUrl,
      });
    }

    // Reached the normal end of the run without throwing (PR opened,
    // whether CI went green or was left as a draft for a reviewer) — mark
    // success so `finally` returns the working tree to the base branch. A dry-run or
    // local-gate failure returns earlier; a crash jumps to catch.
    completedOk = true;
  } catch (err) {
    log(`orchestrator threw: ${err instanceof Error ? err.stack : String(err)}`);
    // Before filing the crash issue, try to rescue any work Claude already
    // committed into a draft PR so it isn't stranded on a local branch.
    if (!prUrl && branchForCatch && !dryRun) {
      prUrl = await draftStrandedWorkSafe({
        branch: branchForCatch,
        prevVersion,
        newVersion,
      });
    }
    await reportProcessIssueSafe({
      kind: "crashed",
      reason: err instanceof Error ? err.message : String(err),
      prevVersion,
      newVersion,
      branch: branchForCatch,
      prUrl,
    }).catch(() => {});
    throw err;
  } finally {
    patchState(
      {
        inFlight: null,
        ...(shipped ? { lastCompletedVersion: newVersion } : {}),
      },
      ROOT,
    );
    if (prUrl) {
      log(`final state: shipped=${shipped} pr=${prUrl}`);
    }
    // On a successful finish, return the working tree (and any running dev
    // server) to the base branch. Skipped on crash / gate-fail / dry-run so those
    // stay on the branch for debugging.
    if (completedOk) {
      returnToMainBestEffort();
    }
  }
}

// Marker so other modules (eg unit tests) can import helpers above without
// running main().
const invokedAsScript =
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  (import.meta as any).main === true ||
  (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1]));

if (invokedAsScript) {
  main().catch(() => {
    process.exit(1);
  });
}

// Suppress "unused but kept for parity with sdk-update orchestrator"
// — these are re-exported via the index for downstream callers but
// otherwise not referenced in main().
void ALL_GATE_STEPS;
