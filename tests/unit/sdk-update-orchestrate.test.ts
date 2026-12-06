import { describe, expect, test, vi, beforeEach, afterEach } from "vitest";
import {
  accessSync,
  chmodSync,
  constants as fsConstants,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import {
  ALL_GATE_STEPS,
  REQUIRED_RUN_NOTE_SECTIONS,
  RUST_GATE_ARGS,
  RUST_GATE_SCRIPT,
  clampGitHubBody,
  buildChangelogAnnouncement,
  buildFixResultAnnouncement,
  buildFixStartAnnouncement,
  buildGateFailureBanner,
  buildGateResultAnnouncement,
  buildImplementationAnnouncement,
  buildOpenedAnnouncement,
  buildRunIssue,
  buildShippedAnnouncement,
  buildStartAnnouncement,
  buildTestingAnnouncement,
  assistantText,
  classifyResultEnvelope,
  clipDiffLine,
  extractDeclarationChanges,
  renderTypeSurfaceBlock,
  validateTypeSurfaceCoverage,
  validateNoPhantomShipped,
  isClaimedShipped,
  identifierVariants,
  parseAddedProductLines,
  isClaimCarryingPath,
  classifyToolResults,
  looksLikeDeadWebServer,
  looksLikeDeferredFinish,
  compareUrl,
  extractSection,
  fillTemplate,
  findBodyPlaceholders,
  hasRustPort,
  parseSkipGates,
  pickContinuationPr,
  renderPrBody,
  runGate,
  shStreamCapture,
  type OpenPrSummary,
  sliceChangelog,
  sliceSingleSection,
  stripTemplateDocComment,
  summarizeSdkMessage,
  validateRunNotesContent,
} from "@/scripts/sdk-update/orchestrate";

/**
 * Unit coverage for the pure helpers in
 * `scripts/sdk-update/orchestrate.ts`.
 *
 * The orchestrator's *side-effectful* halves (git, gh, child-process,
 * the Agent SDK `query()` call) are intentionally not covered here —
 * stubbing them is more harness than the test is worth and the
 * production failure modes are exit codes, not return values.
 *
 * What we do pin down:
 *   - the changelog slicer (drives what Claude sees in its prompt)
 *   - the markdown section extractor (drives what reviewers see in
 *     the PR body)
 *   - the run-notes validator (the gate that catches the empty-PR
 *     failure mode)
 *   - the skip-gates parser (drives which gate steps actually run)
 *
 * All four are pure string-in, string-out (or string-in, Set-out),
 * easy to fixture in-line.
 */

// ── sliceChangelog ────────────────────────────────────────────────────

describe("sliceChangelog", () => {
  const sample = [
    "# Changelog",
    "",
    "## [0.3.142] - 2026-05-15",
    "- new permission mode 'auto'",
    "- deprecated `maxThinkingTokens`",
    "",
    "## [0.3.141] - 2026-05-10",
    "- fixed race in session resume",
    "",
    "## [0.3.140] - 2026-05-05",
    "- initial 0.3.x line",
    "",
  ].join("\n");

  test("returns the slice between newVersion and prevVersion", () => {
    const out = sliceChangelog(sample, "0.3.141", "0.3.142");
    expect(out).toContain("new permission mode 'auto'");
    expect(out).toContain("deprecated `maxThinkingTokens`");
    expect(out).not.toContain("fixed race in session resume");
  });

  test("returns null when the new version isn't found", () => {
    expect(sliceChangelog(sample, "0.3.141", "0.99.0")).toBeNull();
  });

  test("returns from newVersion to end-of-file when prev isn't found", () => {
    // If the changelog only goes back so far, we still return what
    // we can — better than nothing for the human reading the PR.
    const out = sliceChangelog(sample, "0.0.0", "0.3.142");
    expect(out).toContain("new permission mode");
    expect(out).toContain("fixed race");
    expect(out).toContain("initial 0.3.x line");
  });

  test("matches headings with or without brackets and v-prefix", () => {
    const bare = [
      "## 0.3.142",
      "- one",
      "",
      "## 0.3.141",
      "- two",
    ].join("\n");
    expect(sliceChangelog(bare, "0.3.141", "0.3.142")).toContain("- one");

    const vPrefixed = [
      "## v0.3.142",
      "- one",
      "",
      "## v0.3.141",
      "- two",
    ].join("\n");
    expect(sliceChangelog(vPrefixed, "0.3.141", "0.3.142")).toContain("- one");
  });

  test("escapes dots in the version number so they don't act as regex wildcards", () => {
    // If `.` weren't escaped, "0.3.142" would also match "0x3x142".
    // This is a cheap guard against a future refactor breaking it.
    const trick = [
      "## [0x3x142]",
      "- WRONG match",
      "",
      "## [0.3.142]",
      "- right match",
      "",
      "## [0.3.141]",
      "- old",
    ].join("\n");
    const out = sliceChangelog(trick, "0.3.141", "0.3.142");
    expect(out).toContain("right match");
    expect(out).not.toContain("WRONG match");
  });

  test("does not blow up on pathological version strings", () => {
    // CodeQL flagged the old ad-hoc `.replace(/\./g, "\\.")` as
    // incomplete sanitization: a `\` or other regex metachar in the
    // version string would either short-circuit the escape or build
    // an invalid pattern that throws at `new RegExp`. Versions
    // ultimately come from CLI args, so we harden the slicer instead
    // of trusting upstream.
    //
    // The expectation is "returns null cleanly" — we just need to
    // confirm no `SyntaxError` from a malformed regex.
    for (const bad of [
      "0.3.142\\",
      "0.3.142[",
      "(0.3.142)",
      ".*",
      "0|3|142",
    ]) {
      expect(() => sliceChangelog("## [0.3.142]\n- one", "0.3.141", bad)).not.toThrow();
    }
  });
});

describe("sliceSingleSection", () => {
  const sample = [
    "# Changelog",
    "",
    "## 2.1.186",
    "- Added `claude mcp login`",
    "- Fixed a streaming bug",
    "",
    "## 2.1.185",
    "- the stream-stall hint changed",
    "",
  ].join("\n");

  test("returns only the requested version's section", () => {
    const out = sliceSingleSection(sample, "2.1.186");
    expect(out).toContain("Added `claude mcp login`");
    expect(out).toContain("Fixed a streaming bug");
    // Crucially, it stops at the NEXT `## ` heading — unlike
    // sliceChangelog(prev===new), which would run to EOF.
    expect(out).not.toContain("stream-stall hint changed");
  });

  test("returns the last section through EOF when it's the newest", () => {
    const out = sliceSingleSection(sample, "2.1.185");
    expect(out).toContain("stream-stall hint changed");
    expect(out).not.toContain("claude mcp login");
  });

  test("returns null when the version heading is absent", () => {
    expect(sliceSingleSection(sample, "9.9.9")).toBeNull();
  });

  test("does not throw on pathological version strings", () => {
    for (const bad of ["2.1.186\\", "2.1.186[", "(2.1.186)", ".*"]) {
      expect(() => sliceSingleSection(sample, bad)).not.toThrow();
    }
  });
});

describe("renderPrBody — Claude Code changelog section", () => {
  const TEMPLATE = [
    "# bump {{PREVIOUS_VERSION}} -> {{NEW_VERSION}}",
    "{{BUDGET_STATUS}}",
    "{{NOTES_SUMMARY}}",
    "SDK URL: {{CHANGELOG_URL}}",
    "SDK_BODY: {{CHANGELOG_BODY}}",
    "CC URL: {{CC_CHANGELOG_URL}}",
    "CC_BODY: {{CC_CHANGELOG_BODY}}",
    "{{NOTES_SDK}}",
    "{{NOTES_CODE}}",
    "{{NOTES_UI}}",
    "{{NOTES_TESTS}}",
    "{{NOTES_RISKS}}",
    "SHOTS: {{SCREENSHOTS_BLOCK}}",
  ].join("\n");

  const base = {
    branch: "sdk-update/0.3.142",
    prevVersion: "0.3.141",
    newVersion: "0.3.142",
    changelog: "SDK changelog body",
    budgetWarning: "",
    template: TEMPLATE,
    screenshotsBlock: "NO_SHOTS",
  };

  test("substitutes the CC changelog body and URL", () => {
    const out = renderPrBody({
      ...base,
      ccChangelog: "## 2.1.186\n- Added `claude mcp login`",
      ccChangelogUrl: "https://github.com/anthropics/claude-code/releases/tag/v2.1.186",
    });
    expect(out).toContain("CC_BODY: ## 2.1.186");
    expect(out).toContain("Added `claude mcp login`");
    expect(out).toContain(
      "CC URL: https://github.com/anthropics/claude-code/releases/tag/v2.1.186",
    );
    // The SDK changelog still renders alongside it.
    expect(out).toContain("SDK_BODY: SDK changelog body");
  });

  test("clamps a huge changelog body so the PR body can't blow GitHub's cap", () => {
    // Regression for issue #90: extractChangelog() can dump an entire
    // CHANGELOG.md (the "returning full file" fallback). The renderer
    // must clamp it at the source so the rest of the template survives.
    const huge = "x".repeat(50_000);
    const out = renderPrBody({ ...base, changelog: huge });
    expect(out).toContain("changelog truncated — full text at the compare URL");
    // The clamped changelog is far shorter than the raw 50k input, and
    // the run-notes / screenshots sections still render after it.
    expect(out.length).toBeLessThan(30_000);
    expect(out).toContain("SHOTS: NO_SHOTS");
  });

  test("never leaves a literal CC placeholder when the caller omits it", () => {
    const out = renderPrBody(base);
    expect(out).not.toContain("{{CC_CHANGELOG_BODY}}");
    expect(out).not.toContain("{{CC_CHANGELOG_URL}}");
    // Falls back to a neutral note pointing at the releases page.
    expect(out).toContain("Claude Code changelog not resolved this run");
  });

  test("the REAL pr-template.md has no unsubstituted placeholders after render", () => {
    // Guards against the template file and the renderer drifting apart:
    // a placeholder added to pr-template.md with no matching `.replace()`
    // (or vice-versa) would ship a literal `{{...}}` in a real PR. We
    // render the on-disk template (no `template` override) and assert
    // nothing is left. screenshotsBlock is stubbed only to avoid a disk
    // walk — the template itself is the real one.
    const out = renderPrBody({
      branch: base.branch,
      prevVersion: base.prevVersion,
      newVersion: base.newVersion,
      changelog: "x",
      ccChangelog: "y",
      ccChangelogUrl: "z",
      budgetWarning: "",
      screenshotsBlock: "NO_SHOTS",
    });
    // Strip the template's HTML doc-comment first: it literally contains
    // `{{...}}` and `{{NEW_VERSION}}`-style examples that are
    // documentation, not rendered output, and would be false positives.
    // Loop until stable so a single pass can't leave a re-formed `<!--`
    // (CodeQL js/incomplete-multi-character-sanitization, alert #58).
    let rendered = out;
    let prev: string;
    do {
      prev = rendered;
      rendered = rendered.replace(/<!--[\s\S]*?-->/g, "");
    } while (rendered !== prev);
    const leftovers = rendered.match(/\{\{[^}]+\}\}/g);
    expect(leftovers).toBeNull();
  });
});

// ── fillTemplate / stripTemplateDocComment ───────────────────────────

describe("fillTemplate", () => {
  test("inserts values verbatim — `$` replacement patterns are not expanded", () => {
    // CC 2.1.292's changelog says "a plugin's served `$` method"; with a
    // string replacement, `` $` `` pasted the template prefix into the prompt.
    const value = "served `$` method, $' tail, $& match, $1 group, $$ dollars";
    const out = fillTemplate("HEAD\n{{CHANGELOG_BLOCK}}\nTAIL", { CHANGELOG_BLOCK: value });
    expect(out).toBe(`HEAD\n${value}\nTAIL`);
  });

  test("fills every occurrence and leaves unknown placeholders alone", () => {
    const out = fillTemplate("{{A}} {{A}} {{B}} {{...}}", { A: "x" });
    expect(out).toBe("x x {{B}} {{...}}");
  });

  test("single pass — a placeholder inside an inserted value is not re-filled", () => {
    const out = fillTemplate("{{NOTES}} / {{NEW_VERSION}}", {
      NOTES: "literal {{NEW_VERSION}}",
      NEW_VERSION: "1.2.3",
    });
    expect(out).toBe("literal {{NEW_VERSION}} / 1.2.3");
  });
});

describe("stripTemplateDocComment", () => {
  test("drops a leading maintainer comment", () => {
    expect(stripTemplateDocComment("<!--\n {{X}} docs\n-->\n\n# Body {{X}}")).toBe("# Body {{X}}");
  });

  test("leaves templates without a leading comment untouched", () => {
    const tpl = "# Body\n<!-- inline -->";
    expect(stripTemplateDocComment(tpl)).toBe(tpl);
  });
});

describe("renderPrBody — real template with `$` in the changelog", () => {
  test("the changelog lands once, verbatim, with no template text pasted in", () => {
    const cc = "## 2.1.292\n- Fixed a plugin's served `$` method restarting the hook origin";
    const out = renderPrBody({
      branch: "sdk-update/0.3.292",
      prevVersion: "0.3.289",
      newVersion: "0.3.292",
      changelog: "- sdk entry with $' and $&",
      ccChangelog: cc,
      ccChangelogUrl: "https://example.test/cc",
      budgetWarning: "",
      screenshotsBlock: "NO_SHOTS",
    });
    expect(out).toContain(cc);
    expect(out).toContain("- sdk entry with $' and $&");
    expect(out.split(cc).length - 1).toBe(1);
    expect(out).not.toContain("PR body template for");
  });
});

// ── clampGitHubBody ───────────────────────────────────────────────────

describe("clampGitHubBody", () => {
  const LIMIT = 65536;

  test("leaves an under-limit body untouched", () => {
    const body = "short body 🆕";
    expect(clampGitHubBody(body)).toBe(body);
    expect(clampGitHubBody(body, "tail")).toBe(body);
  });

  test("head-keep clamps an over-limit body under the GraphQL cap with a marker", () => {
    const out = clampGitHubBody("a".repeat(200_000));
    expect(out.length).toBeLessThanOrEqual(LIMIT);
    expect(out.startsWith("aaaa")).toBe(true);
    expect(out).toContain("truncated — exceeded GitHub's 65536-char body limit");
  });

  test("tail-keep drops the head and keeps the actionable end", () => {
    const out = clampGitHubBody("HEAD" + "a".repeat(200_000) + "ERROR_TAIL", "tail");
    expect(out.length).toBeLessThanOrEqual(LIMIT);
    expect(out.endsWith("ERROR_TAIL")).toBe(true);
    expect(out).toContain("earlier output truncated");
    expect(out.startsWith("HEAD")).toBe(false);
  });

  test("stays under the cap even when the body is all emoji (UTF-16 vs codepoints)", () => {
    // 🆕 is 2 UTF-16 code units / 1 codepoint. A `.length`-bounded clamp
    // must still leave GitHub's *character* count under the limit.
    const out = clampGitHubBody("🆕".repeat(80_000));
    expect(out.length).toBeLessThanOrEqual(LIMIT);
    expect([...out].length).toBeLessThanOrEqual(LIMIT);
  });
});

// ── extractSection ────────────────────────────────────────────────────

describe("extractSection", () => {
  const sample = [
    "## Summary",
    "Bumped the SDK.",
    "",
    "## Code changes",
    "- changed session.ts",
    "- bumped deps",
    "",
    "## Risks / follow-ups",
    "- none",
    "",
  ].join("\n");

  test("returns the body of a named section, trimmed", () => {
    expect(extractSection(sample, "Summary")).toBe("Bumped the SDK.");
  });

  test("returns the body of a multi-line section", () => {
    const out = extractSection(sample, "Code changes");
    expect(out).toContain("changed session.ts");
    expect(out).toContain("bumped deps");
  });

  test("handles section names containing slashes (e.g. 'Risks / follow-ups')", () => {
    // The regex was originally built without thinking about slashes
    // in section names; this test guards against a regression where
    // a future maintainer escapes the heading too aggressively.
    expect(extractSection(sample, "Risks / follow-ups")).toBe("- none");
  });

  test("returns a clearly-marked placeholder when the section is missing", () => {
    const out = extractSection(sample, "Tests");
    expect(out).toMatch(/^_\(run-notes did not include a "Tests" section\)_$/);
  });

  test("matches sections even when the heading line has trailing content", () => {
    const withTail = "## Summary - the one-liner version\nshort body\n";
    expect(extractSection(withTail, "Summary")).toBe("short body");
  });
});

// ── validateRunNotesContent ───────────────────────────────────────────

/** Compose a valid run-notes body for use as a "happy path" baseline. */
function fullRunNotes(): string {
  return REQUIRED_RUN_NOTE_SECTIONS.map(
    (heading) =>
      `## ${heading}\n\nLorem ipsum dolor sit amet, consectetur adipiscing elit.\n`,
  ).join("\n");
}

describe("validateRunNotesContent", () => {
  test("returns null when every required section has non-trivial content", () => {
    expect(validateRunNotesContent(fullRunNotes())).toBeNull();
  });

  test("flags a completely empty document", () => {
    const out = validateRunNotesContent("");
    expect(out).toMatch(/incomplete/);
    for (const section of REQUIRED_RUN_NOTE_SECTIONS) {
      expect(out).toContain(section);
    }
  });

  test("flags a document missing a single required section", () => {
    const md = REQUIRED_RUN_NOTE_SECTIONS.filter((h) => h !== "Tests")
      .map((heading) => `## ${heading}\n\n${"x".repeat(40)}\n`)
      .join("\n");
    const out = validateRunNotesContent(md);
    expect(out).toMatch(/"Tests" heading not found/);
    expect(out).not.toMatch(/"Summary" heading not found/);
  });

  test("flags sections that exist but are empty/skeletal", () => {
    // The empty-PR failure mode we're guarding against: Claude
    // writes the headings but doesn't fill them in. Length < 20 +
    // common placeholder tokens trip the check.
    const md = REQUIRED_RUN_NOTE_SECTIONS.map((heading) => `## ${heading}\n\n`).join("\n");
    const out = validateRunNotesContent(md);
    expect(out).toMatch(/incomplete/);
    // Every section should be flagged, since every body is empty.
    for (const section of REQUIRED_RUN_NOTE_SECTIONS) {
      expect(out).toContain(`"${section}" section is empty or placeholder`);
    }
  });

  test("flags common placeholder tokens (TODO/TBD/N/A/(none))", () => {
    for (const placeholder of ["TODO", "TBD", "(none)", "N/A", "- "]) {
      const md = REQUIRED_RUN_NOTE_SECTIONS.map(
        (heading, i) =>
          // Make exactly one section a placeholder, others full.
          i === 0
            ? `## ${heading}\n\n${placeholder}\n`
            : `## ${heading}\n\n${"x".repeat(40)}\n`,
      ).join("\n");
      const out = validateRunNotesContent(md);
      expect(out, `placeholder ${JSON.stringify(placeholder)} should be flagged`).toMatch(
        /empty or placeholder/,
      );
    }
  });

  test("flags the stub's `_(TODO …)_` italicised-placeholder format", () => {
    // Regression: an earlier version of the validator only matched
    // bodies starting with the literal word `TODO`. The stub the
    // orchestrator writes uses `_(TODO: long explanatory text)_`
    // which starts with `_(` and is over the 20-char threshold, so
    // it sailed through validation and produced a useless PR body.
    const stubBody = `_(TODO: one paragraph — what changed in the SDK, what we changed in Claudius.)_`;
    const md = REQUIRED_RUN_NOTE_SECTIONS.map(
      (heading) => `## ${heading}\n\n${stubBody}\n`,
    ).join("\n");
    const out = validateRunNotesContent(md);
    expect(out).toMatch(/incomplete/);
    for (const section of REQUIRED_RUN_NOTE_SECTIONS) {
      expect(out).toContain(`"${section}" section is empty or placeholder`);
    }
  });

  test("flags a single italicised line of any content as placeholder", () => {
    // `_(anything)_` on its own is a Markdown italics-only line and
    // never represents real prose. Belt-and-braces alongside the
    // `_(TODO …)_` check.
    const md = REQUIRED_RUN_NOTE_SECTIONS.map(
      (heading) => `## ${heading}\n\n_(see issue tracker)_\n`,
    ).join("\n");
    const out = validateRunNotesContent(md);
    expect(out).toMatch(/incomplete/);
  });

  test("accepts a section right at the 20-char minimum + 1", () => {
    // Boundary check — body length is the cheap signal; bumping the
    // threshold should be a conscious decision, so pin it.
    const justEnough = "x".repeat(21);
    const md = REQUIRED_RUN_NOTE_SECTIONS.map(
      (heading) => `## ${heading}\n\n${justEnough}\n`,
    ).join("\n");
    expect(validateRunNotesContent(md)).toBeNull();
  });
});

// ── findBodyPlaceholders ──────────────────────────────────────────────
// The drift-proof sink guard: given the exact bytes headed for
// `gh pr create`/`edit`, it must catch a body still carrying stub TODOs
// or `extractSection` missing-section fallbacks — the failure that
// shipped on the sdk-update/0.3.200 → 0.3.201 continuation (PR #109) —
// while leaving the template's legitimate italicised notes alone.
describe("findBodyPlaceholders", () => {
  test("flags a body built from an unfilled run-notes stub (the #109 leak)", () => {
    const body = [
      "# Bump claude-agent-sdk `0.3.199` → `0.3.201`",
      "",
      "_(TODO: one paragraph — what changed in the SDK, what we changed in",
      "Claudius, the headline risk to flag for review.)_",
      "",
      "## Tests",
      "",
      "_(TODO: vitest count, playwright count, anything explicitly not",
      "covered with reason.)_",
    ].join("\n");
    const hits = findBodyPlaceholders(body);
    expect(hits.length).toBeGreaterThan(0);
  });

  test("flags an extractSection missing-section fallback (empty run-notes file)", () => {
    const body = [
      "## SDK changelog (upstream)",
      "",
      `_(run-notes did not include a "Summary" section)_`,
    ].join("\n");
    expect(findBodyPlaceholders(body)).toHaveLength(1);
  });

  test("passes a complete body with the template's legitimate italicised notes", () => {
    // None of these are failures — a clean run ships them verbatim.
    const body = [
      "# Bump claude-agent-sdk `0.3.199` → `0.3.200`",
      "",
      "SDK 0.3.200 is a small, mostly-internal release. We reworded the",
      "`/model` toast so it no longer claims success before the SDK confirms.",
      "",
      "## New UI surfaces",
      "",
      "- No new UI surfaces this release.",
      "",
      "_(no screenshots captured — see run notes for why.)_",
      "",
      "## Claude Code changelog (upstream)",
      "",
      "_(Claude Code changelog not resolved this run — see https://github.com/anthropics/claude-code/releases)_",
      "",
      "_(changelog truncated — full text at the compare URL above)_",
      "",
      "## Risks / follow-ups",
      "",
      "- None identified.",
    ].join("\n");
    expect(findBodyPlaceholders(body)).toEqual([]);
  });
});

// ── parseSkipGates ────────────────────────────────────────────────────

describe("parseSkipGates", () => {
  let warnSpy: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    // parseSkipGates calls log() which writes to stdout. We silence
    // it so vitest's runner doesn't print warning lines for the
    // "unknown step" tests.
    warnSpy = vi.spyOn(console, "log").mockImplementation(() => {});
  });
  afterEach(() => {
    warnSpy.mockRestore();
  });

  test("returns an empty set for undefined / empty input", () => {
    expect(parseSkipGates(undefined).size).toBe(0);
    expect(parseSkipGates("").size).toBe(0);
    expect(parseSkipGates("   ").size).toBe(0);
  });

  test("accepts a single step name", () => {
    const out = parseSkipGates("e2e");
    expect(out.has("e2e")).toBe(true);
    expect(out.size).toBe(1);
  });

  test("accepts a comma-separated list and trims whitespace", () => {
    const out = parseSkipGates("lint, unit ,build,e2e");
    expect(out.size).toBe(4);
    for (const step of ["lint", "unit", "build", "e2e"] as const) {
      expect(out.has(step)).toBe(true);
    }
  });

  test("dedupes repeated entries", () => {
    const out = parseSkipGates("e2e,e2e,e2e");
    expect(out.size).toBe(1);
    expect(out.has("e2e")).toBe(true);
  });

  test("ignores unknown step names (does not throw)", () => {
    // Permissive on purpose — we'd rather evolve the gate without
    // breaking old env files.
    const out = parseSkipGates("e2e,bogus,lint");
    expect(out.size).toBe(2);
    expect(out.has("e2e")).toBe(true);
    expect(out.has("lint")).toBe(true);
  });

  test("SKIP=rust skips the Rust gate step", () => {
    // The `rust` step (golden re-records + cargo) is the other slow one;
    // a host without cargo / node 22 opts out with SKIP=rust.
    const out = parseSkipGates("e2e,rust");
    expect(out.size).toBe(2);
    expect(out.has("rust")).toBe(true);
    expect(parseSkipGates(ALL_GATE_STEPS.join(",")).size).toBe(ALL_GATE_STEPS.length);
  });
});

// ── the rust gate step ────────────────────────────────────────────────

describe("rust gate step", () => {
  let logSpy: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
  });
  afterEach(() => {
    logSpy.mockRestore();
  });

  test("runs last, after the TS gates", () => {
    expect(ALL_GATE_STEPS).toEqual(["lint", "unit", "build", "e2e", "rust"]);
  });

  test("applies only to a tree with the Rust port", () => {
    const root = mkdtempSync(join(tmpdir(), "rust-port-"));
    try {
      expect(hasRustPort(root)).toBe(false);
      // A bare rust/ dir isn't the port; its workspace manifest is.
      mkdirSync(join(root, "rust"));
      expect(hasRustPort(root)).toBe(false);
      writeFileSync(join(root, "rust/Cargo.toml"), "[workspace]\n");
      expect(hasRustPort(root)).toBe(true);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("the script it runs is in this tree and executable", () => {
    // Ties RUST_GATE_SCRIPT to the file, so a rename can't leave the step
    // pointing at nothing. Only meaningful where the port exists.
    if (!hasRustPort()) return;
    const root = resolve(__dirname, "../..");
    expect(() => accessSync(join(root, RUST_GATE_SCRIPT), fsConstants.X_OK)).not.toThrow();
  });

  test("a fully skipped gate spawns nothing and reports rust as skipped", async () => {
    const out = await runGate(new Set(ALL_GATE_STEPS));
    expect(out.map((g) => g.step)).toEqual([...ALL_GATE_STEPS]);
    expect(out.every((g) => g.ok && g.skipped)).toBe(true);
    expect(logSpy.mock.calls.flat().join("\n")).toContain("gate: rust SKIPPED (--skip-gates)");
  });

  test("is skipped, not failed, on a tree without the Rust port", async () => {
    // An empty PATH turns any accidental spawn into a fast ENOENT failure,
    // so a regression here can't start the real gate from a unit test.
    const path = process.env.PATH;
    process.env.PATH = "";
    try {
      const out = await runGate(new Set(["lint", "unit", "build", "e2e"]), { rustPort: false });
      expect(out.find((g) => g.step === "rust")).toEqual({ step: "rust", ok: true, skipped: true });
    } finally {
      process.env.PATH = path;
    }
    expect(logSpy.mock.calls.flat().join("\n")).toContain("gate: rust SKIPPED (no rust/Cargo.toml in this tree)");
  });

  test("re-records the recorders the branch's changes reach, against origin/main", () => {
    // T05c: rerecord-goldens.mjs adds the non-SDK recorders that read a file
    // changed since this ref's merge base. Every pipeline branch, and every
    // PR a fix-pr re-gates, is cut from origin/main.
    expect(RUST_GATE_ARGS).toEqual(["--changed-since", "origin/main"]);
  });

  test("runs the script with those flags", async () => {
    // A `bash` stub first on PATH records what the step ran, so this never
    // starts the real gate.
    const dir = mkdtempSync(join(tmpdir(), "rust-gate-"));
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
        "origin/main",
      ]);
    } finally {
      process.env.PATH = path;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

// ── summarizeSdkMessage ───────────────────────────────────────────────

describe("summarizeSdkMessage", () => {
  test("Read tool call surfaces the file path", () => {
    const msg = {
      type: "assistant",
      message: {
        content: [{ type: "tool_use", name: "Read", input: { file_path: "/x/y.ts" } }],
      },
    };
    expect(summarizeSdkMessage(msg)).toBe("type=assistant tool=Read path=/x/y.ts");
  });

  test("Edit and Write tool calls also surface the file path", () => {
    for (const name of ["Edit", "Write", "NotebookEdit"]) {
      const msg = {
        type: "assistant",
        message: {
          content: [{ type: "tool_use", name, input: { file_path: "/a.ts" } }],
        },
      };
      expect(summarizeSdkMessage(msg)).toBe(`type=assistant tool=${name} path=/a.ts`);
    }
  });

  test("Bash tool call shows the command (clipped)", () => {
    const msg = {
      type: "assistant",
      message: {
        content: [
          {
            type: "tool_use",
            name: "Bash",
            input: { command: "bun run lint && bun run test" },
          },
        ],
      },
    };
    const out = summarizeSdkMessage(msg);
    expect(out).toContain("tool=Bash");
    expect(out).toContain("cmd=");
    expect(out).toContain("bun run lint");
  });

  test("Grep/Glob tool calls surface the pattern", () => {
    for (const name of ["Grep", "Glob"]) {
      const msg = {
        type: "assistant",
        message: {
          content: [{ type: "tool_use", name, input: { pattern: "foo.*bar" } }],
        },
      };
      expect(summarizeSdkMessage(msg)).toContain(`tool=${name}`);
      expect(summarizeSdkMessage(msg)).toContain("pattern=");
    }
  });

  test("assistant text block shows a clipped text preview", () => {
    const msg = {
      type: "assistant",
      message: {
        content: [{ type: "text", text: "I'll start by reading the changelog." }],
      },
    };
    expect(summarizeSdkMessage(msg)).toMatch(/type=assistant text=/);
    expect(summarizeSdkMessage(msg)).toContain("I'll start by reading");
  });

  test("tool_use beats text when both blocks are present", () => {
    // Real SDK messages often pair a tool call with a one-liner of
    // surrounding text. The tool name is the more useful signal.
    const msg = {
      type: "assistant",
      message: {
        content: [
          { type: "text", text: "Reading the file now." },
          { type: "tool_use", name: "Read", input: { file_path: "/x.ts" } },
        ],
      },
    };
    expect(summarizeSdkMessage(msg)).toBe("type=assistant tool=Read path=/x.ts");
  });

  test("user tool_result shows size and error flag", () => {
    const ok = {
      type: "user",
      message: {
        content: [{ type: "tool_result", content: "hello", is_error: false }],
      },
    };
    expect(summarizeSdkMessage(ok)).toMatch(/tool_result 5B$/);

    const errored = {
      type: "user",
      message: {
        content: [{ type: "tool_result", content: "oops", is_error: true }],
      },
    };
    expect(summarizeSdkMessage(errored)).toContain("ERROR");
  });

  test("result envelope shows cost + duration + turns", () => {
    const msg = {
      type: "result",
      subtype: "success",
      total_cost_usd: 0.4234,
      duration_ms: 37_500,
      num_turns: 42,
    };
    const out = summarizeSdkMessage(msg);
    expect(out).toContain("subtype=success");
    expect(out).toContain("cost=$0.4234");
    expect(out).toContain("duration=38s");
    expect(out).toContain("turns=42");
  });

  test("falls back to type/subtype for unrecognized shapes", () => {
    expect(summarizeSdkMessage({ type: "system", subtype: "init" })).toContain(
      "type=system",
    );
    expect(summarizeSdkMessage({ type: "system", subtype: "init" })).toContain(
      "subtype=init",
    );
  });

  test("handles malformed messages without throwing", () => {
    expect(() => summarizeSdkMessage(null)).not.toThrow();
    expect(() => summarizeSdkMessage({})).not.toThrow();
    expect(() => summarizeSdkMessage({ type: "assistant", message: null })).not.toThrow();
  });
});

// ── Community-channel announcement builders ───────────────────────────

describe("compareUrl", () => {
  test("points at the upstream compare view between two tags", () => {
    expect(compareUrl("0.3.141", "0.3.142")).toBe(
      "https://github.com/anthropics/claude-agent-sdk-typescript/compare/v0.3.141...v0.3.142",
    );
  });
});

describe("buildOpenedAnnouncement", () => {
  const base = { prUrl: "https://github.com/o/r/pull/7", prevVersion: "0.3.141", newVersion: "0.3.142" };

  test("full PR (not draft) says 'opened, watching CI' and has no reason line", () => {
    const out = buildOpenedAnnouncement({ ...base, created: true, draft: false, reason: null });
    expect(out).toContain("PR opened, watching CI");
    expect(out).not.toMatch(/Reason:/);
    expect(out).toContain(base.prUrl);
    expect(out).toContain(compareUrl(base.prevVersion, base.newVersion));
  });

  test("re-run on an existing PR says 'updated' instead of 'opened'", () => {
    const out = buildOpenedAnnouncement({ ...base, created: false, draft: false, reason: null });
    expect(out).toContain("PR updated, watching CI");
    expect(out).not.toContain("PR opened");
  });

  test("draft PR flags 'needs a human' and includes the reason", () => {
    const out = buildOpenedAnnouncement({
      ...base,
      created: true,
      draft: true,
      reason: "gate failed: lint, e2e",
    });
    expect(out).toContain("draft PR opened, needs a human");
    expect(out).toContain("Reason: gate failed: lint, e2e");
  });

  test("clips an absurdly long draft reason to keep the body under the chat limit", () => {
    const out = buildOpenedAnnouncement({
      ...base,
      created: true,
      draft: true,
      reason: "x".repeat(5000),
    });
    expect(out.length).toBeLessThan(2000);
    expect(out).toContain("…");
  });
});

describe("buildShippedAnnouncement", () => {
  test("announces the ship with the PR + changelog links", () => {
    const out = buildShippedAnnouncement({
      prUrl: "https://github.com/o/r/pull/7",
      prevVersion: "0.3.141",
      newVersion: "0.3.142",
    });
    expect(out).toContain("has shipped to Claudius");
    expect(out).toContain("https://github.com/o/r/pull/7");
    expect(out).toContain(compareUrl("0.3.141", "0.3.142"));
  });
});

describe("buildFixStartAnnouncement", () => {
  const base = { prNumber: "42", title: "bump claude-agent-sdk", url: "https://github.com/o/r/pull/42" };

  test("names the PR number + title and the PR url", () => {
    const out = buildFixStartAnnouncement({ ...base, instruction: "" });
    expect(out).toContain("Working on PR #42");
    expect(out).toContain("bump claude-agent-sdk");
    expect(out).toContain(base.url);
    expect(out).not.toMatch(/Instruction:/);
  });

  test("includes the instruction when one was supplied", () => {
    const out = buildFixStartAnnouncement({ ...base, instruction: "fix the failing e2e" });
    expect(out).toContain("Instruction: fix the failing e2e");
  });
});

// ── Progress announcements (start / changelog / summary / testing) ───

describe("buildStartAnnouncement", () => {
  const base = { prevVersion: "0.3.141", newVersion: "0.3.142", branch: "sdk-update/0.3.142" };

  test("names both versions and the branch the upgrade runs on", () => {
    const out = buildStartAnnouncement(base);
    expect(out).toContain("0.3.141 → 0.3.142");
    expect(out).toContain("sdk-update/0.3.142");
  });

  test("links the upstream compare view so a reader can see the diff", () => {
    const out = buildStartAnnouncement(base);
    expect(out).toContain(compareUrl(base.prevVersion, base.newVersion));
  });

  test("does not embed the changelog body — that's a separate post", () => {
    // We deliberately split start vs. changelog into two messages so
    // the header line stays scannable. A future change that inlines
    // the body would defeat that and make the announce noisy.
    const out = buildStartAnnouncement(base);
    // Header is short — well under the chat-server's 2000-char limit.
    expect(out.length).toBeLessThan(500);
  });

  test("calls out the continuation PR when stacking onto an open one", () => {
    const out = buildStartAnnouncement({ ...base, continuationPrNumber: 48 });
    expect(out).toContain("#48");
    expect(out).toContain("Continuing");
    // Still names versions + branch so the post is self-contained.
    expect(out).toContain("0.3.141 → 0.3.142");
    expect(out).toContain("sdk-update/0.3.142");
  });

  test("omits the continuation wording on a fresh run", () => {
    const out = buildStartAnnouncement(base);
    expect(out).not.toContain("Continuing");
    expect(out).toContain("Starting upgrade");
  });
});

// ── pickContinuationPr — chooses which open PR to stack onto ──────────
describe("pickContinuationPr", () => {
  const pr = (
    number: number,
    headRefName: string,
  ): OpenPrSummary => ({ number, headRefName, url: `https://x/pull/${number}`, title: `pr ${number}` });

  test("returns null when there are no open PRs", () => {
    expect(pickContinuationPr([])).toBeNull();
  });

  test("ignores PRs whose branch is not an update-pipeline branch", () => {
    const out = pickContinuationPr([pr(10, "feat/cheatsheet"), pr(11, "fix/login")]);
    expect(out).toBeNull();
  });

  test("returns the single open update PR with no duplicates", () => {
    const out = pickContinuationPr([pr(48, "sdk-update/0.3.169"), pr(49, "site/flipbook")]);
    expect(out?.number).toBe(48);
    expect(out?.branch).toBe("sdk-update/0.3.169");
    expect(out?.duplicates).toEqual([]);
  });

  test("picks the HIGHEST-numbered sdk-update PR when several are open", () => {
    // The exact double-PR mess this feature exists to consolidate: 0.3.170
    // shipped, 0.3.171 then shipped before a merge. We continue on the
    // newest (highest PR number) and report the rest as duplicates to close.
    const out = pickContinuationPr([
      pr(48, "sdk-update/0.3.170"),
      pr(50, "sdk-update/0.3.171"),
      pr(46, "sdk-update/0.3.169"),
    ]);
    expect(out?.number).toBe(50);
    expect(out?.branch).toBe("sdk-update/0.3.171");
    expect(out?.duplicates.map((d) => d.number).sort()).toEqual([46, 48]);
  });

  test("continues cc-parity PRs too — either pipeline's branch is a candidate", () => {
    const out = pickContinuationPr([pr(224, "cc-parity/2.1.246"), pr(90, "feat/x")]);
    expect(out?.number).toBe(224);
    expect(out?.branch).toBe("cc-parity/2.1.246");
    expect(out?.duplicates).toEqual([]);
  });

  test("picks the newest across BOTH prefixes by PR number, not by version", () => {
    // The consolidation case from the field: an open cc-parity PR (#224) and
    // a newer combined sdk-update PR (#225). Versions 2.1.246 vs 0.3.247 are
    // not comparable, so ordering is by PR number: #225 wins, #224 is a dup.
    // (A version comparator would pick 2.1.246 as "newer" — the bug.)
    const out = pickContinuationPr([
      pr(224, "cc-parity/2.1.246"),
      pr(225, "sdk-update/0.3.247"),
      pr(223, "cc-parity/2.1.245"),
    ]);
    expect(out?.number).toBe(225);
    expect(out?.branch).toBe("sdk-update/0.3.247");
    expect(out?.duplicates.map((d) => d.number).sort()).toEqual([223, 224]);
  });
});

describe("buildChangelogAnnouncement", () => {
  const base = { prevVersion: "0.3.141", newVersion: "0.3.142" };

  test("includes a short changelog verbatim", () => {
    const out = buildChangelogAnnouncement({
      ...base,
      changelog: "- new permission mode 'auto'\n- deprecated maxThinkingTokens",
    });
    expect(out).toContain("new permission mode");
    expect(out).toContain("deprecated maxThinkingTokens");
    expect(out).not.toContain("truncated");
  });

  test("clips an oversized changelog with a 'truncated' marker", () => {
    // The chat-server caps each message at 2000 chars. We leave ~300
    // chars of headroom for the header + URL, so any post must end up
    // strictly under that limit even with a multi-kilobyte changelog.
    const huge = "x".repeat(10_000);
    const out = buildChangelogAnnouncement({ ...base, changelog: huge });
    expect(out.length).toBeLessThan(2000);
    expect(out).toContain("truncated");
    expect(out).toContain(compareUrl(base.prevVersion, base.newVersion));
  });

  test("passes through the extractChangelog failure placeholder", () => {
    // If extractChangelog fully fails it returns a parenthetical
    // explanation. The channel should still hear that we couldn't
    // fetch the changelog, not get a blank message body.
    const failure = "_(automatic changelog extraction failed — see compare URL)_";
    const out = buildChangelogAnnouncement({ ...base, changelog: failure });
    expect(out).toContain("automatic changelog extraction failed");
  });
});

describe("buildImplementationAnnouncement", () => {
  const base = { prevVersion: "0.3.141", newVersion: "0.3.142" };

  test("includes a real Summary verbatim", () => {
    const out = buildImplementationAnnouncement({
      ...base,
      summary: "Bumped SDK; absorbed the new permission mode in session.ts.",
    });
    expect(out).toContain("finished its migration pass");
    expect(out).toContain("Bumped SDK; absorbed the new permission mode");
  });

  test("falls back to a one-liner when the Summary is still the stub", () => {
    // The orchestrator pre-writes the run-notes file with
    // `_(TODO …)_` placeholders. If Claude died before filling them
    // in, extractSection returns the placeholder — which is the cue
    // for the builder to degrade rather than post a meaningless
    // "Summary: _(TODO: one paragraph …)_" line to the channel.
    const stub = "_(TODO: one paragraph — what changed in the SDK.)_";
    const out = buildImplementationAnnouncement({ ...base, summary: stub });
    expect(out).toContain("no Summary section in run-notes");
    expect(out).not.toContain("TODO");
    expect(out).not.toContain("Summary:");
  });

  test("falls back when the run-notes file was missing entirely", () => {
    // extractSection returns the "did not include a … section"
    // sentinel when the heading is missing. Same fallback applies.
    const missing = `_(run-notes did not include a "Summary" section)_`;
    const out = buildImplementationAnnouncement({ ...base, summary: missing });
    expect(out).toContain("no Summary section in run-notes");
  });

  test("falls back when the summary is empty whitespace", () => {
    const out = buildImplementationAnnouncement({ ...base, summary: "   \n  " });
    expect(out).toContain("no Summary section in run-notes");
  });

  test("clips a very long summary to keep the post under the chat limit", () => {
    const long = "real summary " + "y".repeat(5000);
    const out = buildImplementationAnnouncement({ ...base, summary: long });
    expect(out.length).toBeLessThan(2000);
    expect(out).toContain("…");
  });

  test("prefixes a budget-exhausted warning when Claude was stopped early", () => {
    // runClaude sets budgetReason whenever it had to interrupt the
    // iterator (wall-clock, idle, turn cap, or thrown error). The
    // implementation announce must surface this so the channel knows
    // the summary may reflect partial work — otherwise an operator
    // sees "Claude finished" and trusts a half-done migration.
    const out = buildImplementationAnnouncement({
      ...base,
      summary: "Migrated session.ts.",
      budgetReason: "wall-clock budget exhausted (360 min)",
    });
    expect(out).toContain("Claude was stopped before completing");
    expect(out).toContain("wall-clock budget exhausted");
    expect(out).toContain("Partial migration pass");
    expect(out).toContain("Migrated session.ts.");
    // The "finished its migration pass" wording is reserved for the
    // happy path — it'd misrepresent a budget-killed run.
    expect(out).not.toContain("finished its migration pass");
  });

  test("budget warning also fires when the Summary is still the stub", () => {
    // Common failure mode: idle watchdog trips before Claude got to
    // editing run-notes. We still want the channel to hear WHY the
    // pass ended, not just "no Summary section".
    const out = buildImplementationAnnouncement({
      ...base,
      summary: "_(TODO: one paragraph)_",
      budgetReason: "idle timeout (no SDK message in 15 min)",
    });
    expect(out).toContain("Claude was stopped before completing");
    expect(out).toContain("idle timeout");
    expect(out).toContain("no Summary section in run-notes");
  });

  test("clips an absurdly long budgetReason", () => {
    const out = buildImplementationAnnouncement({
      ...base,
      summary: "real summary",
      budgetReason: "x".repeat(5000),
    });
    expect(out.length).toBeLessThan(2000);
  });
});

describe("buildGateResultAnnouncement", () => {
  const base = { prevVersion: "0.3.141", newVersion: "0.3.142" };
  const greenResults = [
    { step: "lint", ok: true },
    { step: "unit", ok: true },
    { step: "build", ok: true },
    { step: "e2e", ok: true },
  ];

  test("green run reports success and names every gate step that ran", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: greenResults,
      runNotesIssue: null,
      budgetReason: null,
    });
    expect(out).toContain("Local gates green");
    expect(out).toContain("0.3.141 → 0.3.142");
    for (const step of ["lint", "unit", "build", "e2e"]) {
      expect(out).toContain(step);
    }
    expect(out).toContain("Opening draft PR");
  });

  test("green-with-skipped run notes the skipped steps separately", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: [
        { step: "lint", ok: true },
        { step: "unit", ok: true },
        { step: "build", ok: true },
        { step: "e2e", ok: true, skipped: true },
      ],
      runNotesIssue: null,
      budgetReason: null,
    });
    expect(out).toContain("Local gates green");
    expect(out).toContain("skipped: e2e");
  });

  test("failed gate names the failing steps so reviewers know what broke", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: [
        { step: "lint", ok: true },
        { step: "unit", ok: false },
        { step: "build", ok: true },
        { step: "e2e", ok: false },
      ],
      runNotesIssue: null,
      budgetReason: null,
    });
    expect(out).toContain("Local gates failed");
    expect(out).toContain("Failed: unit, e2e");
    expect(out).toContain("Passed: lint, build");
    expect(out).toContain("Not pushing");
  });

  test("failed gate includes the run-notes problem when present", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: [
        { step: "lint", ok: false },
        { step: "unit", ok: true },
        { step: "build", ok: true },
        { step: "e2e", ok: true },
      ],
      runNotesIssue: `run-notes file is incomplete: "Summary" section is empty or placeholder`,
      budgetReason: null,
    });
    expect(out).toContain("Failed: lint");
    expect(out).toContain("Run-notes problem:");
    expect(out).toContain("Summary");
  });

  test("includes the budget cause when it adds info beyond the failed list", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: [
        { step: "lint", ok: true },
        { step: "unit", ok: false },
        { step: "build", ok: true },
        { step: "e2e", ok: true },
      ],
      runNotesIssue: null,
      budgetReason: "wall-clock budget exhausted (360 min)",
    });
    expect(out).toContain("Cause: wall-clock budget exhausted");
  });

  test("does NOT echo the auto-generated 'Claude reported done but gate failed' reason", () => {
    // main() auto-fills budgetReason with the failed-step list whenever
    // Claude finished cleanly but the gate was red. Echoing that back
    // in the announce body would just duplicate the "Failed:" line.
    const out = buildGateResultAnnouncement({
      ...base,
      results: [
        { step: "lint", ok: false },
        { step: "unit", ok: true },
        { step: "build", ok: true },
        { step: "e2e", ok: true },
      ],
      runNotesIssue: null,
      budgetReason: "Claude reported done but gate failed: lint",
    });
    expect(out).toContain("Failed: lint");
    expect(out).not.toContain("Cause:");
  });

  test("clips an absurdly long budgetReason / runNotesIssue", () => {
    const out = buildGateResultAnnouncement({
      ...base,
      results: [{ step: "lint", ok: false }],
      runNotesIssue: "x".repeat(5000),
      budgetReason: "y".repeat(5000),
    });
    expect(out.length).toBeLessThan(2000);
  });
});

describe("buildTestingAnnouncement", () => {
  test("names the version range and the gate steps about to run", () => {
    const out = buildTestingAnnouncement({ prevVersion: "0.3.141", newVersion: "0.3.142" });
    expect(out).toContain("0.3.141 → 0.3.142");
    expect(out).toContain("lint");
    expect(out).toContain("unit");
    expect(out).toContain("build");
    expect(out).toContain("e2e");
    expect(out).toContain("rust");
  });
});

describe("buildFixResultAnnouncement", () => {
  const base = { prNumber: "42", title: "bump", url: "https://github.com/o/r/pull/42" };

  test("green result reports success and the ready transition", () => {
    const out = buildFixResultAnnouncement({
      ...base,
      allGreen: true,
      failedSteps: [],
      markedReady: true,
    });
    expect(out).toContain("all gates pass");
    expect(out).toContain("marked ready for review");
  });

  test("green-but-already-ready omits the ready note", () => {
    const out = buildFixResultAnnouncement({
      ...base,
      allGreen: true,
      failedSteps: [],
      markedReady: false,
    });
    expect(out).toContain("all gates pass");
    expect(out).not.toContain("marked ready");
  });

  test("red result lists the failing gate steps", () => {
    const out = buildFixResultAnnouncement({
      ...base,
      allGreen: false,
      failedSteps: ["lint", "e2e"],
      markedReady: false,
    });
    expect(out).toContain("still red: lint, e2e");
  });
});

describe("buildRunIssue", () => {
  const base = {
    prevVersion: "0.3.161",
    newVersion: "0.3.162",
    reason: "lint failed: 3 errors in app/api/foo/route.ts",
    branch: "sdk-update/0.3.162",
    prUrl: "https://github.com/filipegarcia/claudius/pull/29",
  };

  // Title is the dedup key. The shared `fileOrCommentRunIssueSafe`
  // helper does `gh issue list --state open` and looks for an EXACT
  // title match — if this string drifts, every previous firing's
  // issue is orphaned and a fresh ticket opens every run (the bug
  // this whole refactor exists to fix). Pin it here so the drift is
  // caught at test time, not by a duplicate showing up in the GitHub
  // issue list.
  test("collapses every failure kind for one version onto the SAME title", () => {
    const gates = buildRunIssue({ ...base, kind: "local gates failed" });
    const ciRed = buildRunIssue({ ...base, kind: "CI still red after fix attempts" });
    const crashed = buildRunIssue({ ...base, kind: "crashed" });
    const announce = buildRunIssue({ ...base, kind: "chat-server announce failed" });
    const expected = "SDK update 0.3.161 → 0.3.162 error";
    expect(gates.title).toBe(expected);
    expect(ciRed.title).toBe(expected);
    expect(crashed.title).toBe(expected);
    expect(announce.title).toBe(expected);
  });

  test("uses different titles for different version pairs (no false dedup across upgrades)", () => {
    const a = buildRunIssue({ ...base, kind: "crashed" });
    const b = buildRunIssue({
      ...base,
      prevVersion: "0.3.162",
      newVersion: "0.3.163",
      kind: "crashed",
    });
    expect(a.title).not.toBe(b.title);
  });

  test("body embeds the kind, reason, branch, PR, and the run-log breadcrumb", () => {
    const { body } = buildRunIssue({ ...base, kind: "local gates failed" });
    expect(body).toContain("local gates failed");
    expect(body).toContain("lint failed: 3 errors in app/api/foo/route.ts");
    expect(body).toContain("sdk-update/0.3.162");
    expect(body).toContain("https://github.com/filipegarcia/claudius/pull/29");
    // Run-log path is the on-call breadcrumb; if it disappears the
    // issue is much less actionable.
    expect(body).toContain(".claudius/sdk-updater/logs/");
  });

  test("renders null branch and PR as `(none)` so the report stays readable", () => {
    const { body } = buildRunIssue({
      ...base,
      kind: "crashed",
      branch: null,
      prUrl: null,
    });
    expect(body).toContain("**Branch:** `(none)`");
    expect(body).toContain("**PR:** (none)");
  });

  test("renders extras lines verbatim into both body and comment", () => {
    // The swallowed-announce path uses extras to embed chat-server
    // URL + room slug, which a reviewer needs to triage the outage.
    const { body, commentBody } = buildRunIssue({
      ...base,
      kind: "chat-server announce failed",
      extras: [
        "**Chat-server URL:** `https://chat.claudius.network`",
        "**Room slug:** `sdk-update`",
      ],
    });
    expect(body).toContain("`https://chat.claudius.network`");
    expect(body).toContain("`sdk-update`");
    expect(commentBody).toContain("`https://chat.claudius.network`");
    expect(commentBody).toContain("`sdk-update`");
  });

  test("comment body distinguishes itself from the original issue body", () => {
    const { body, commentBody } = buildRunIssue({ ...base, kind: "crashed" });
    // Each subsequent failure comments rather than refiling — its
    // body says "another failure" so a reviewer scanning the issue
    // page can tell follow-ons apart from the original at a glance.
    expect(commentBody).toContain("Another failure");
    expect(commentBody).toContain(base.reason);
    expect(commentBody).not.toEqual(body);
  });
});

// ── buildGateFailureBanner ────────────────────────────────────────────

describe("buildGateFailureBanner", () => {
  test("returns empty string when no step failed", () => {
    // All-green gate → no banner to render. Callers can pass the result
    // straight through to `{{BUDGET_STATUS}}` / issue extras
    // unconditionally without a `?:` guard.
    expect(
      buildGateFailureBanner([
        { step: "lint", ok: true, tailOutput: "tail" },
        { step: "unit", ok: true, tailOutput: "tail" },
      ]),
    ).toBe("");
  });

  test("skipped steps don't trigger a banner", () => {
    // A step skipped via --skip-gates is marked `ok: true, skipped:
    // true`. We treat skipped as not-a-failure for the banner so an
    // operator running locally with SKIP=e2e doesn't get a banner
    // saying "e2e failed".
    expect(
      buildGateFailureBanner([
        { step: "lint", ok: true, tailOutput: "tail" },
        { step: "e2e", ok: true, skipped: true },
      ]),
    ).toBe("");
  });

  test("single failed step renders one collapsible block with the tail", () => {
    const out = buildGateFailureBanner([
      { step: "lint", ok: true, tailOutput: "all green" },
      { step: "unit", ok: true, tailOutput: "all green" },
      { step: "build", ok: true, tailOutput: "all green" },
      {
        step: "e2e",
        ok: false,
        tailOutput:
          "  3 failed\n    [chromium] › tests/e2e/model-picker.spec.ts:253:7 ‹ clicking a model POSTs the new value",
      },
    ]);
    // Headline banner with the heads-up that we drafted + need-human'd.
    expect(out).toContain("Local gate failed");
    expect(out).toContain("needs-human");
    // Lists which step failed.
    expect(out).toContain("`e2e`");
    // Names the actual command so the reviewer can reproduce.
    expect(out).toContain("bun run test:e2e");
    // Embeds the captured tail in a collapsible `<details>` so the
    // banner stays scannable even with multi-screen tails.
    expect(out).toContain("<details>");
    expect(out).toContain("model-picker.spec.ts:253:7");
    // Wraps the tail in a fenced code block so GH renders it
    // verbatim (no markdown interpretation of test-name punctuation).
    expect(out).toContain("```");
  });

  test("multiple failed steps each get their own collapsible block", () => {
    const out = buildGateFailureBanner([
      {
        step: "lint",
        ok: false,
        tailOutput: "8:1  error  'foo' is defined but never used",
      },
      {
        step: "e2e",
        ok: false,
        tailOutput: "1 failed\n  tests/e2e/foo.spec.ts:42",
      },
    ]);
    // Both steps named in the headline list.
    expect(out).toContain("`lint`");
    expect(out).toContain("`e2e`");
    // Both tails embedded.
    expect(out).toContain("'foo' is defined but never used");
    expect(out).toContain("tests/e2e/foo.spec.ts:42");
    // Two collapsible blocks.
    const detailsCount = out.match(/<details>/g)?.length ?? 0;
    expect(detailsCount).toBe(2);
  });

  test("a failed rust step names the script that reproduces it", () => {
    const out = buildGateFailureBanner([
      { step: "e2e", ok: true, tailOutput: "all green" },
      {
        step: "rust",
        ok: false,
        tailOutput: "  CHANGED versus the committed fixtures (1):\n    crates/claudius-core/tests/fixtures/models_golden.json",
      },
    ]);
    expect(out).toContain("`rust`");
    // The whole command the step ran, flags included, so it reproduces as is.
    expect(out).toContain(`<code>${RUST_GATE_SCRIPT} --changed-since origin/main</code>`);
    expect(out).toContain("models_golden.json");
  });

  test("missing tailOutput degrades to a placeholder, not a blank block", () => {
    // If shStreamCapture's child died before producing any output
    // (e.g. spawn ENOENT — bun missing from PATH), `tailOutput` will be
    // empty. We render a clear placeholder so the reviewer doesn't
    // assume the test passed silently.
    const out = buildGateFailureBanner([
      { step: "build", ok: false, tailOutput: "" },
    ]);
    expect(out).toContain("no output captured");
  });
});

// ── classifyToolResults (dead tool-stream detection) ──────────────────
describe("classifyToolResults", () => {
  const wrap = (blocks: unknown[]) => ({ type: "user", message: { content: blocks } });

  test("counts the 'Stream closed' tool error as a dead-stream signal", () => {
    const msg = wrap([
      { type: "tool_result", is_error: true, content: "Tool permission request failed: Error: Stream closed" },
    ]);
    expect(classifyToolResults(msg)).toEqual({ deadStream: 1, ok: 0 });
  });

  test("recognizes the signature inside a content-array tool_result", () => {
    const msg = wrap([
      { type: "tool_result", is_error: true, content: [{ type: "text", text: "Error: Stream closed" }] },
    ]);
    expect(classifyToolResults(msg).deadStream).toBe(1);
  });

  test("a successful tool_result counts as ok", () => {
    const msg = wrap([{ type: "tool_result", is_error: false, content: "wrote file" }]);
    expect(classifyToolResults(msg)).toEqual({ deadStream: 0, ok: 1 });
  });

  test("interleaved successful reads do NOT mask a dead write stream (cumulative)", () => {
    // The real incident: reads keep working while every write throws
    // "Stream closed". The fast-abort must count cumulatively — a
    // consecutive counter reset by the successful reads would never trip.
    const seq = [
      wrap([{ type: "tool_result", is_error: false, content: "read ok" }]),
      wrap([{ type: "tool_result", is_error: true, content: "Tool permission request failed: Error: Stream closed" }]),
      wrap([{ type: "tool_result", is_error: false, content: "read ok" }]),
      wrap([{ type: "tool_result", is_error: true, content: "Error: Stream closed" }]),
      wrap([{ type: "tool_result", is_error: false, content: "read ok" }]),
      wrap([{ type: "tool_result", is_error: true, content: "Error: Stream closed" }]),
    ];
    const total = seq.reduce((n, m) => n + classifyToolResults(m).deadStream, 0);
    // Three dead writes despite a successful read between every one — a
    // reset-on-ok strategy would have zeroed the run to a max of 1.
    expect(total).toBe(3);
  });

  test("an unrelated tool error is NOT a dead-stream signal", () => {
    const msg = wrap([
      { type: "tool_result", is_error: true, content: "File not found: /nope" },
    ]);
    expect(classifyToolResults(msg)).toEqual({ deadStream: 0, ok: 0 });
  });

  test("non-tool messages and malformed shapes are ignored, not thrown on", () => {
    expect(classifyToolResults({ type: "assistant", message: { content: [{ type: "text", text: "hi" }] } })).toEqual({ deadStream: 0, ok: 0 });
    expect(classifyToolResults(null)).toEqual({ deadStream: 0, ok: 0 });
    expect(classifyToolResults({})).toEqual({ deadStream: 0, ok: 0 });
    expect(classifyToolResults({ message: { content: "not-an-array" } })).toEqual({ deadStream: 0, ok: 0 });
  });
});

// ── shStreamCapture timeout (the load-bearing gate-stall guard) ────────
describe("shStreamCapture timeout", () => {
  test("kills a process that exceeds the timeout and reports exit 124", async () => {
    const started = Date.now();
    const { code, timedOut, tail } = await shStreamCapture("sleep", ["30"], {}, 80, 250);
    const elapsed = Date.now() - started;
    expect(timedOut).toBe(true);
    expect(code).toBe(124);
    expect(tail).toContain("exceeded");
    // Must return promptly after the timeout+grace, not run the full sleep.
    expect(elapsed).toBeLessThan(15_000);
  }, 20_000);

  test("a fast command finishes normally with timedOut=false and its real code", async () => {
    const { code, timedOut } = await shStreamCapture("sh", ["-c", "exit 0"], {}, 80, 10_000);
    expect(timedOut).toBe(false);
    expect(code).toBe(0);
  });

  test("captures a non-zero exit without a timeout", async () => {
    const { code, timedOut } = await shStreamCapture("sh", ["-c", "exit 3"], {}, 80, 10_000);
    expect(timedOut).toBe(false);
    expect(code).toBe(3);
  });
});

describe("classifyResultEnvelope", () => {
  test("catches the real 0.3.224 stalled-stream envelope (is_error with subtype 'success')", () => {
    // Verbatim shape from
    // .claudius/sdk-updater/run-notes/0.3.224.transcript.jsonl (2026-08-07).
    // The run died on a dropped API stream but the SDK still labelled the
    // envelope subtype="success" — before this classifier the orchestrator
    // read it as a clean finish, gated an untouched tree, and shipped an
    // unfilled run-notes template.
    const envelope = {
      type: "result",
      subtype: "success",
      is_error: true,
      terminal_reason: "api_error",
      stop_reason: "stop_sequence",
      num_turns: 21,
      result: "API Error: Response stalled mid-stream. The response above may be incomplete.",
    };
    const failure = classifyResultEnvelope(envelope);
    expect(failure).not.toBeNull();
    expect(failure?.retryable).toBe(true);
    expect(failure?.reason).toContain("terminal_reason=api_error");
    expect(failure?.reason).toContain("stalled mid-stream");
  });

  test("a genuinely successful run classifies as no failure", () => {
    expect(
      classifyResultEnvelope({ type: "result", subtype: "success", is_error: false }),
    ).toBeNull();
  });

  test("a blown turn budget is a failure but NOT retryable", () => {
    // Deterministic: another attempt just burns MAX_TURNS again.
    const failure = classifyResultEnvelope({
      type: "result",
      subtype: "error_max_turns",
      is_error: true,
    });
    expect(failure?.retryable).toBe(false);
  });

  test("a non-success subtype is caught even when is_error is absent", () => {
    const failure = classifyResultEnvelope({
      type: "result",
      subtype: "error_during_execution",
    });
    expect(failure?.retryable).toBe(true);
    expect(failure?.reason).toContain("error_during_execution");
  });

  test("truncates a runaway result string instead of pasting it into the PR body", () => {
    const failure = classifyResultEnvelope({
      type: "result",
      subtype: "success",
      is_error: true,
      result: "x".repeat(5000),
    });
    expect(failure?.reason.length).toBeLessThan(500);
  });
});

describe("classifyResultEnvelope — deterministic failures are not retried", () => {
  test("an expired OAuth session is a failure but NOT retryable", () => {
    // Verbatim envelope observed on 2026-08-07 while probing the SDK.
    // Same is_error/subtype shape as the stalled stream, but retrying it
    // three times only delays the needs-human report.
    const failure = classifyResultEnvelope({
      type: "result",
      subtype: "success",
      is_error: true,
      result: "Failed to authenticate: OAuth session expired and could not be refreshed",
    });
    expect(failure).not.toBeNull();
    expect(failure?.retryable).toBe(false);
  });

  test("a low credit balance is not retryable either", () => {
    expect(
      classifyResultEnvelope({
        type: "result",
        subtype: "success",
        is_error: true,
        result: "Your credit balance is too low to access the Anthropic API.",
      })?.retryable,
    ).toBe(false);
  });

  test("a stalled stream stays retryable alongside those", () => {
    expect(
      classifyResultEnvelope({
        type: "result",
        subtype: "success",
        is_error: true,
        terminal_reason: "api_error",
        result: "API Error: Response stalled mid-stream.",
      })?.retryable,
    ).toBe(true);
  });
});

// ── looksLikeDeadWebServer ────────────────────────────────────────────

/**
 * The gate's e2e step failing does not, on its own, mean the diff is bad.
 *
 * Every update-pipeline firing between 2026-08-07 and 2026-08-20 reported
 * `e2e=FAIL` on the cron host while the identical suite was green on
 * GitHub Actions. `.claudius/logs/e2e-webserver.log` shows the mechanism:
 * a second `next dev` starts, collides with Next 16's exclusive dev lock
 * (shared at `.next-e2e/dev/lock` by BOTH e2e runs), and the losing run's
 * teardown kills the gate's server mid-suite — after which ~110 specs
 * cascade into ERR_CONNECTION_REFUSED behind one genuine failure.
 *
 * This predicate separates that signature from real failures so the gate
 * can retry once instead of writing the whole run off.
 */
describe("looksLikeDeadWebServer", () => {
  test("detects the dev-lock collision message on its own", () => {
    expect(
      looksLikeDeadWebServer("⨯ Another next dev server is already running.\n- PID: 98380"),
    ).toBe(true);
  });

  test("detects a connection-refused burst", () => {
    const tail = Array.from(
      { length: 6 },
      () => "Error: page.goto: net::ERR_CONNECTION_REFUSED at http://localhost:3179/",
    ).join("\n");
    expect(looksLikeDeadWebServer(tail)).toBe(true);
  });

  test("a lone connection-refused is NOT the signature", () => {
    // A spec may legitimately assert offline behavior. Requiring a burst
    // is what keeps this from masking a real single-test failure.
    expect(
      looksLikeDeadWebServer(
        "Error: page.goto: net::ERR_CONNECTION_REFUSED at http://localhost:3179/",
      ),
    ).toBe(false);
  });

  test("ordinary assertion failures are NOT the signature", () => {
    const tail = [
      "Error: expect(received).toBe(expected)",
      "Expected: true",
      "Received: false",
      "  3 failed, 120 passed",
    ].join("\n");
    expect(looksLikeDeadWebServer(tail)).toBe(false);
  });

  test("empty tail is not a false positive", () => {
    expect(looksLikeDeadWebServer("")).toBe(false);
  });
});

// ── looksLikeDeferredFinish ───────────────────────────────────────────

/**
 * The SDK reports `result: success` whenever the model stops cleanly,
 * including when it stops to WAIT. On cc-parity 2.1.237 Claude launched
 * the e2e suite as a background task and ended its turn with "I'll wait
 * for the background e2e run to complete before proceeding" — 23 turns,
 * 142s. The orchestrator read that as done and immediately started a
 * second e2e run on top of Claude's, which is what produced the dev-lock
 * collision above. Detecting the park lets the retry loop RESUME the
 * session instead.
 */
describe("looksLikeDeferredFinish", () => {
  test("catches the verbatim 2.1.237 park", () => {
    expect(
      looksLikeDeferredFinish(
        "I'll wait for the background e2e run to complete before proceeding.",
      ),
    ).toBe(true);
  });

  test("catches a 'waiting on the suite' phrasing", () => {
    expect(
      looksLikeDeferredFinish("Waiting on the Playwright suite to finish before I continue."),
    ).toBe(true);
  });

  test("does NOT fire on a genuine completion that mentions the suite", () => {
    expect(
      looksLikeDeferredFinish(
        "The full e2e suite finished: 350 passed, 0 failed. All bucket-B items are implemented and the run-notes are complete.",
      ),
    ).toBe(false);
  });

  test("does NOT fire on a past-tense wait followed by results", () => {
    expect(
      looksLikeDeferredFinish(
        "I waited for the background run to complete. It came back green, so the work is done.",
      ),
    ).toBe(false);
  });

  test("does NOT fire on parking language with no background work", () => {
    // "I'll wait for your review" is a different ending — no in-flight
    // process the orchestrator would race against.
    expect(looksLikeDeferredFinish("I'll wait for your call on the naming.")).toBe(false);
  });

  test("empty text is not a park", () => {
    expect(looksLikeDeferredFinish("")).toBe(false);
  });
});

// ── assistantText ─────────────────────────────────────────────────────

describe("assistantText", () => {
  test("joins the text blocks of an assistant message", () => {
    const msg = {
      type: "assistant",
      message: {
        content: [
          { type: "text", text: "first" },
          { type: "tool_use", name: "Bash", input: {} },
          { type: "text", text: "second" },
        ],
      },
    };
    expect(assistantText(msg)).toBe("first\nsecond");
  });

  test("returns '' for non-assistant messages", () => {
    expect(assistantText({ type: "result", subtype: "success" })).toBe("");
    expect(assistantText({ type: "user", message: { content: [] } })).toBe("");
  });

  test("survives a malformed message without throwing", () => {
    expect(assistantText({ type: "assistant" })).toBe("");
    expect(assistantText(null)).toBe("");
  });
});

// ── Type-surface diff ─────────────────────────────────────────────────

/**
 * Regression coverage for the mechanism added after the
 * 0.3.241 → 0.3.245 run shipped an empty PR: that window published a
 * four-bullet changelog while adding seven new public fields, and the
 * run reasoned only from the prose. These tests pin the extraction
 * shape against a miniature of that exact diff.
 */
describe("extractDeclarationChanges", () => {
  const diff = `--- a/sdk.d.ts
+++ b/sdk.d.ts
@@ -100,6 +100,10 @@
     suppress_always_allow_rule?: boolean;
+    /**
+     * True when the ask must not be approvable by a single keystroke.
+     */
+    default_to_no?: boolean;
     matched_ask_rule?: {
@@ -200,6 +200,20 @@
     modelOverrides?: {
         [k: string]: string;
+    };
+    /**
+     * Curate the /model picker.
+     */
+    modelPicker?: {
+        options: {
+            model: string;
+            label?: string;
+        }[];
+        replaceBuiltInOptions?: boolean;
     };
`;

  test("extracts added members and skips the JSDoc prose around them", () => {
    const changes = extractDeclarationChanges("sdk.d.ts", diff);
    const names = changes.map((c) => c.identifier);
    expect(names).toContain("default_to_no");
    expect(names).toContain("modelPicker");
    // The doc lines themselves must never become identifiers.
    expect(names).not.toContain("True");
    expect(names).not.toContain("Curate");
  });

  test("marks a new object literal's inner fields as nested, not top-level", () => {
    const byName = Object.fromEntries(
      extractDeclarationChanges("sdk.d.ts", diff).map((c) => [c.identifier, c]),
    );
    expect(byName.modelPicker!.depth).toBe(0);
    expect(byName.default_to_no!.depth).toBe(0);
    // `options` / `model` / `label` are inner fields of modelPicker —
    // gating on names this generic would pass on incidental prose.
    expect(byName.options!.depth).toBeGreaterThan(0);
    expect(byName.model!.depth).toBeGreaterThan(0);
    expect(byName.label!.depth).toBeGreaterThan(0);
  });

  test("flags @internal declarations so the gate can exempt them", () => {
    const internalDiff = `@@ -1,0 +1,8 @@
+      /**
+       * @internal Count of leading harness-authored content blocks
+       */
+      harnessNoteCount?: number;
+      agentType?: string;
`;
    const changes = extractDeclarationChanges("sdk-tools.d.ts", internalDiff);
    const byName = Object.fromEntries(changes.map((c) => [c.identifier, c]));
    expect(byName.harnessNoteCount!.internal).toBe(true);
    // The doc block must not leak onto the NEXT declaration.
    expect(byName.agentType!.internal).toBe(false);
  });

  test("dedupes a field added to several union arms", () => {
    const dupe = `@@ -1,0 +1,4 @@
+    queued_turn_count?: number;
@@ -9,0 +9,4 @@
+    queued_turn_count?: number;
`;
    const changes = extractDeclarationChanges("sdk.d.ts", dupe);
    expect(changes.filter((c) => c.identifier === "queued_turn_count")).toHaveLength(1);
  });

  test("ignores removed lines and diff furniture", () => {
    const removals = `--- a/sdk.d.ts
+++ b/sdk.d.ts
@@ -1,3 +1,2 @@
-    removedField?: string;
     keptField?: string;
`;
    expect(extractDeclarationChanges("sdk.d.ts", removals)).toEqual([]);
  });
});

describe("renderTypeSurfaceBlock", () => {
  test("gates on top-level, non-internal identifiers only", () => {
    const diff = `@@ -1,0 +1,10 @@
+    promptCacheTtl?: '5m' | '1h';
+    modelPricing?: {
+        multiplier?: number;
+    };
+    /**
+     * @internal bookkeeping
+     */
+    harnessTailCount?: number;
`;
    const { identifiers, markdown } = renderTypeSurfaceBlock([
      { file: "sdk.d.ts", diff },
    ]);
    expect(identifiers).toEqual(["promptCacheTtl", "modelPricing"]);
    // Everything is still *listed* for the model to read, gated or not.
    expect(markdown).toContain("harnessTailCount");
    expect(markdown).toContain("multiplier");
  });

  test("reports an empty window without inventing identifiers", () => {
    const { identifiers, markdown } = renderTypeSurfaceBlock([]);
    expect(identifiers).toEqual([]);
    expect(markdown).toContain("none");
  });
});

describe("clipDiffLine", () => {
  test("clips a long changed line but leaves headers and short lines alone", () => {
    const long = `+${"x".repeat(900)}`;
    expect(clipDiffLine(long).length).toBeLessThan(long.length);
    expect(clipDiffLine(long)).toContain("clipped");
    expect(clipDiffLine("+ short")).toBe("+ short");
    expect(clipDiffLine(`+++ b/${"y".repeat(900)}`)).toContain("y".repeat(900));
  });
});

describe("validateTypeSurfaceCoverage", () => {
  const notes = "## SDK changelog highlights\n- `queued_turn_count` — [skipped — we own our own queue]\n";

  test("passes when every identifier is named somewhere in the notes", () => {
    expect(validateTypeSurfaceCoverage(notes, ["queued_turn_count"])).toBeNull();
  });

  test("fails and names the uncovered identifiers", () => {
    const reason = validateTypeSurfaceCoverage(notes, [
      "queued_turn_count",
      "modelPricing",
      "promptCacheTtl",
    ]);
    expect(reason).not.toBeNull();
    expect(reason).toContain("modelPricing");
    expect(reason).toContain("promptCacheTtl");
    expect(reason).not.toContain("queued_turn_count");
  });

  test("is a no-op when the type-surface fetch produced nothing", () => {
    // A network failure must never turn into a false red gate.
    expect(validateTypeSurfaceCoverage("", [])).toBeNull();
  });

  test("would have caught the 0.3.245 empty-PR run", () => {
    // Verbatim shape of that run's reasoning: it took a position on
    // `queued_turn_count` and on nothing else the type surface added.
    const realNotes =
      "## SDK changelog highlights\n" +
      "- Added optional `queued_turn_count` to result messages — [skipped]\n" +
      "- Fixed `mcp_status` reporting a server as connected — [skipped]\n";
    const reason = validateTypeSurfaceCoverage(realNotes, [
      "queued_turn_count",
      "modelPicker",
      "modelPricing",
      "promptCacheTtl",
      "subagentPromptCacheTtl",
      "managedSourcesBehavior",
      "default_to_no",
      "noop",
    ]);
    expect(reason).toContain("7 newly-added");
    expect(reason).toContain("modelPricing");
  });
});

describe("identifierVariants", () => {
  test("bridges snake_case → camelCase", () => {
    expect(identifierVariants("plugin_errors")).toContain("pluginErrors");
  });

  test("bridges camelCase → snake_case", () => {
    expect(identifierVariants("maxProseWidth")).toContain("max_prose_width");
  });

  test("always includes the raw identifier and dedupes a no-op transform", () => {
    expect(identifierVariants("pinned")).toEqual(["pinned"]);
  });
});

describe("isClaimedShipped", () => {
  test("true when the identifier's line carries a [shipped] tag", () => {
    const md = "- `plugin_errors` on `system/init` [shipped — Plugins page section].";
    expect(isClaimedShipped(md, "plugin_errors")).toBe(true);
  });

  test("tolerates markdown emphasis around the tag", () => {
    const md = "- `maxProseWidth` (`Settings`) [**shipped this PR** — Display row].";
    expect(isClaimedShipped(md, "maxProseWidth")).toBe(true);
  });

  test("[skipped — …] does not read as shipped (no 'shipped' substring in 'skipped')", () => {
    const md = "- `view_mode` on `system/init` [skipped — focus view is CLI-only].";
    expect(isClaimedShipped(md, "view_mode")).toBe(false);
  });

  test("false when the identifier is not named on any shipped line", () => {
    const md = "- `plugin_errors` [shipped].\n- `maxProseWidth` [type-only].";
    expect(isClaimedShipped(md, "maxProseWidth")).toBe(false);
  });
});

describe("validateNoPhantomShipped", () => {
  // The exact 0.3.283 failure: notes claim both fields shipped, but the
  // committed product diff contains neither — a phantom implementation.
  const phantomNotes =
    "## SDK changelog highlights\n" +
    "- `plugin_errors` on `system/init` [shipped — new 'Failed to load' section].\n" +
    "- `maxProseWidth` (`Settings`) [shipped — Settings → Display row].\n";

  test("flags a [shipped] identifier with no matching code in the diff", () => {
    const diff = "+  const unrelated = 1;\n+  return unrelated;";
    const reason = validateNoPhantomShipped(
      phantomNotes,
      ["plugin_errors", "maxProseWidth"],
      diff,
    );
    expect(reason).not.toBeNull();
    expect(reason).toContain("2 identifier(s) [shipped]");
    expect(reason).toContain("plugin_errors");
    expect(reason).toContain("maxProseWidth");
    expect(reason).toContain("phantom-implementation gate");
  });

  test("passes a genuine ship via the snake→camel variant bridge", () => {
    // Notes say `plugin_errors`; code binds it camelCase as `pluginErrors`.
    const diff =
      "+  const [pluginErrors, setPluginErrors] = useState([]);\n" +
      "+  maxProseWidth?: number;";
    expect(
      validateNoPhantomShipped(phantomNotes, ["plugin_errors", "maxProseWidth"], diff),
    ).toBeNull();
  });

  test("ignores [skipped] / [type-only] identifiers entirely", () => {
    const notes =
      "- `view_mode` [skipped — CLI-only].\n- `severity` [type-only].\n";
    expect(
      validateNoPhantomShipped(notes, ["view_mode", "severity"], "+ unrelated code"),
    ).toBeNull();
  });

  test("only the phantom half of a mixed list is flagged", () => {
    // plugin_errors is really built (appears in the diff); maxProseWidth is not.
    const diff = "+  this.pluginErrors = init.pluginErrors;";
    const reason = validateNoPhantomShipped(
      phantomNotes,
      ["plugin_errors", "maxProseWidth"],
      diff,
    );
    expect(reason).toContain("1 identifier(s) [shipped]");
    expect(reason).toContain("maxProseWidth");
    expect(reason).not.toContain("plugin_errors");
  });

  test("no identifiers → null", () => {
    expect(validateNoPhantomShipped(phantomNotes, [], "+ anything")).toBeNull();
  });

  test("fails open when the product diff is unavailable (empty)", () => {
    // A git failure must never manufacture a red gate.
    expect(
      validateNoPhantomShipped(phantomNotes, ["plugin_errors"], ""),
    ).toBeNull();
  });
});

describe("isClaimCarryingPath", () => {
  test("excludes the paths that only carry a claim, keeps product + test code", () => {
    expect(isClaimCarryingPath(".claudius/sdk-updater/run-notes/0.3.283.md")).toBe(true);
    expect(isClaimCarryingPath("docs/sdk-updates/0.3.283/x.png")).toBe(true);
    expect(isClaimCarryingPath("site/index.html")).toBe(true);
    expect(isClaimCarryingPath("node_modules/@anthropic-ai/x/sdk.d.ts")).toBe(true);
    expect(isClaimCarryingPath("package.json")).toBe(true);
    expect(isClaimCarryingPath("bun.lock")).toBe(true);
    expect(isClaimCarryingPath("lib/shared/parse-init.ts")).toBe(false);
    expect(isClaimCarryingPath("tests/e2e/x.spec.ts")).toBe(false);
  });

  test("the Rust port's SDK snapshot and recorded fixtures carry claims; its code doesn't", () => {
    // The rust gate step has an SDK bump rewrite these from the SDK, so a
    // new identifier shows up in them without anything being built.
    expect(isClaimCarryingPath("rust/scripts/sdk-snapshot.json")).toBe(true);
    expect(isClaimCarryingPath("rust/crates/claudius-core/tests/fixtures/models_golden.json")).toBe(true);
    expect(isClaimCarryingPath("rust/crates/claudius-agent/tests/fixtures/golden/minimal.json")).toBe(true);
    expect(isClaimCarryingPath("rust/app/crates/claudius-chat/tests/fixtures/tool_cards_golden.json")).toBe(true);
    expect(isClaimCarryingPath("rust/crates/claudius-agent/src/options.rs")).toBe(false);
    expect(isClaimCarryingPath("rust/crates/claudius-agent/tests/golden_wire.rs")).toBe(false);
    expect(isClaimCarryingPath("rust/scripts/models-golden.mjs")).toBe(false);
  });
});

describe("parseAddedProductLines", () => {
  // Guards the silent-no-op failure class: if this ever stops excluding
  // claim-carrying files (or stops emitting product lines), the phantom
  // gate goes permanently green. This is the exact shape that fooled the
  // 0.3.283 run — the fictional `parsePluginErrors` lives only in the
  // run-note and must never count as code evidence.
  const diff = [
    "diff --git a/.claudius/sdk-updater/run-notes/0.3.283.md b/.claudius/sdk-updater/run-notes/0.3.283.md",
    "+++ b/.claudius/sdk-updater/run-notes/0.3.283.md",
    "+parsePluginErrors was shipped end-to-end",
    "diff --git a/docs/sdk-updates/x.md b/docs/sdk-updates/x.md",
    "+PHANTOM_DOCS_ONLY",
    "diff --git a/node_modules/x/sdk.d.ts b/node_modules/x/sdk.d.ts",
    "+plugin_errors?: Foo[];",
    "diff --git a/package.json b/package.json",
    '+    "better-sqlite3": "^13.0.0",',
    "diff --git a/lib/shared/parse-init.ts b/lib/shared/parse-init.ts",
    "+  pluginErrors: pluginErrorArray(m.plugin_errors);",
    "diff --git a/tests/e2e/x.spec.ts b/tests/e2e/x.spec.ts",
    "+  maxProseWidth round-trips",
  ].join("\n");

  test("drops claim-carrying files and keeps product + test added lines", () => {
    const out = parseAddedProductLines(diff);
    expect(out).not.toContain("parsePluginErrors");
    expect(out).not.toContain("PHANTOM_DOCS_ONLY");
    expect(out).not.toContain("better-sqlite3");
    expect(out).not.toContain("Foo[]");
    expect(out).toContain("pluginErrors");
    expect(out).toContain("maxProseWidth");
  });

  test("does not treat the `+++ b/…` file header as an added line", () => {
    const out = parseAddedProductLines(
      "diff --git a/lib/x.ts b/lib/x.ts\n+++ b/lib/x.ts\n+const real = 1;",
    );
    expect(out).toBe("const real = 1;");
  });

  // The whole point caught deterministically: the exact 0.3.283 phantom —
  // notes claim it shipped, but its only mention in the diff is the excluded
  // run-note itself. The PR still ships OTHER real code (so the diff is
  // non-empty and the fail-open guard doesn't trip), yet plugin_errors has
  // no product evidence → flagged. (A docs-only diff is caught separately by
  // the "no real delta — nothing to ship" check, so fail-open is fine here.)
  test("end-to-end: a [shipped] claim whose only evidence is an excluded run-note is a phantom", () => {
    const notes = "- `plugin_errors` on `system/init` `[shipped]` — see Failed to load section.";
    const phantomDiff = [
      "diff --git a/.claudius/sdk-updater/run-notes/0.3.283.md b/.claudius/sdk-updater/run-notes/0.3.283.md",
      "+plugin_errors flows from session init to a Failed to load section",
      // The PR genuinely ships something else — a real, unrelated change.
      "diff --git a/lib/server/session.ts b/lib/server/session.ts",
      "+    this.sdkModel = someUnrelatedField;",
    ].join("\n");
    const productDiff = parseAddedProductLines(phantomDiff);
    expect(productDiff).not.toContain("plugin_errors"); // only the excluded note mentioned it
    const reason = validateNoPhantomShipped(notes, ["plugin_errors"], productDiff);
    expect(reason).toContain("plugin_errors");
    expect(reason).toContain("phantom-implementation gate");
  });
});
