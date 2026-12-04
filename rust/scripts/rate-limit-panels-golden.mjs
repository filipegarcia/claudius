#!/usr/bin/env node
// Golden fixture for the transcript's rate-limit countdown and panels
// (U06e): lib/client/use-countdown.ts's `useResetCountdown` and
// `formatResetClock`, components/chat/RateLimitHitPanel.tsx, the countdown
// line of SystemPill.tsx's RateLimitPill, and OpusHighDemandPanel.tsx.
//
//   node rust/scripts/rate-limit-panels-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir, TZ=UTC and a resolve / load hook for the `@/` and extensionless
// imports and the `.tsx` (compiled with the repo's `typescript`, `jsx:
// react-jsx`, as tool-cards-golden.mjs does), twice; both recordings must
// agree byte for byte. The components are drawn by react-dom/server's
// `renderToStaticMarkup` with `Date.now` pinned to each case's clock (the
// hook reads it once, in its `useState` initializer; effects don't run).
//
// Every section is a list of `{ args, out }`: `args` went through
// `JSON.stringify` / `JSON.parse` before the call, `out` is the result with
// `undefined` as `null`; the file is ASCII, every other code unit written as
// a `\u` escape.
// - `resetCountdown`: `useResetCountdown(resetsAtSec)` at `nowMs`.
// - `formatResetClock`: the reset's wall clock (UTC, en-US).
// - `hitPanel`: `RateLimitHitPanel` for a hit, a clock and the
//   `autoContinueAtUsageLimit` setting (MessageList always passes
//   `onCancelAutoContinue`): the title (`needsCredits`, its text and the
//   " - resets" part), the countdown, the fallback line, the auto-continue
//   line and its Cancel, and the last line's test id and parts (a muted
//   `span` or a link, with its text, `href` and test id), in order.
// - `pillCountdown`: `SystemPill` over a `rate_limit` entry (each one shown
//   at the default 50% threshold): the countdown line's text and the reset
//   clock's part of the headline.
// - `opusHighDemand`: `OpusHighDemandPanel`'s title and its second line's
//   pieces.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/rate_limit_panels_golden.json
// and replayed by app/crates/claudius-chat/tests/rate_limit_panels_golden.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/rate_limit_panels_golden.json");

if (!process.env.RATE_LIMIT_PANELS_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "rate-limit-panels-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: {
            PATH: process.env.PATH,
            HOME: root,
            TZ: "UTC",
            NODE_ENV: "production",
            RATE_LIMIT_PANELS_GOLDEN_CHILD: root,
          },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  const counts = Object.entries(fixture.sections).map(([k, v]) => `${k} ${v.length}`);
  const total = Object.values(fixture.sections).reduce((n, v) => n + v.length, 0);
  console.log(`wrote ${out.slice(repo.length + 1)}: ${total} cases (stable)\n  ${counts.join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.RATE_LIMIT_PANELS_GOLDEN_CHILD;

const hook = `
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from ${JSON.stringify(pathToFileURL(join(repo, "node_modules/typescript/lib/typescript.js")).href)};
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
export async function resolve(spec, ctx, next) {
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  try {
    return await next(s, ctx);
  } catch (e) {
    if (e?.code === "ERR_MODULE_NOT_FOUND" && !s.includes(":") && !s.startsWith(".")) return next(s + ".js", ctx);
    throw e;
  }
}
export async function load(url, ctx, next) {
  if (url.startsWith("file:") && url.endsWith(".tsx") && !url.includes("/node_modules/")) {
    const js = ts.transpileModule(readFileSync(fileURLToPath(url), "utf8"), {
      compilerOptions: { jsx: ts.JsxEmit.ReactJSX, module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
      fileName: fileURLToPath(url),
    }).outputText;
    return { format: "module", source: js, shortCircuit: true };
  }
  if (url.endsWith(".json")) {
    return next(url, { ...ctx, importAttributes: { ...ctx.importAttributes, type: "json" } });
  }
  return next(url, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const sections = {};
function record(name, fn, argsList) {
  sections[name] = argsList.map((a) => {
    const args = JSON.parse(JSON.stringify(a));
    const r = fn(...args);
    return { args, out: r === undefined ? null : r };
  });
}
const one = (xs) => xs.map((x) => [x]);

// The hook's clock: `Date.now` answers the case's time.
let NOW_MS = 0;
Date.now = () => NOW_MS;

const { createElement } = await import("react");
const { renderToStaticMarkup } = await import("react-dom/server");
const { useResetCountdown, formatResetClock } = await import(join(repo, "lib/client/use-countdown.ts"));
const { RateLimitHitPanel } = await import(join(repo, "components/chat/RateLimitHitPanel.tsx"));
const { OpusHighDemandPanel } = await import(join(repo, "components/chat/OpusHighDemandPanel.tsx"));
const { SystemPill } = await import(join(repo, "components/chat/SystemPill.tsx"));

const VOID = new Set(["input", "br", "img", "hr", "meta", "link"]);
function decode(t) {
  return t
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}
/** React's static markup as a tree of `{ tag, attrs, children }` / strings. */
function parse(html) {
  const root = { tag: "#root", attrs: {}, children: [] };
  const stack = [root];
  const re = /<(\/?)([a-zA-Z][\w-]*)((?:\s+[\w:-]+(?:="[^"]*")?)*)\s*(\/?)>|([^<]+)/g;
  let m;
  while ((m = re.exec(html))) {
    const top = stack[stack.length - 1];
    if (m[5] !== undefined) {
      top.children.push(decode(m[5]));
      continue;
    }
    const [, close, tag, rawAttrs, selfClose] = m;
    if (close) {
      if (top.tag !== tag) throw new Error(`markup: </${tag}> closes <${top.tag}>`);
      stack.pop();
      continue;
    }
    const attrs = {};
    for (const a of rawAttrs.matchAll(/([\w:-]+)(?:="([^"]*)")?/g)) attrs[a[1]] = a[2] === undefined ? "" : decode(a[2]);
    const node = { tag, attrs, children: [] };
    top.children.push(node);
    if (!selfClose && !VOID.has(tag)) stack.push(node);
  }
  if (stack.length !== 1) throw new Error("markup: unclosed elements");
  return root;
}
const textOf = (n) => (typeof n === "string" ? n : n.children.map(textOf).join(""));
function all(n, pred, outList = []) {
  if (typeof n === "string") return outList;
  if (pred(n)) outList.push(n);
  for (const c of n.children) all(c, pred, outList);
  return outList;
}
const classes = (n) => (n.attrs.class ?? "").split(/\s+/).filter(Boolean);
const hasClass = (n, cls) => classes(n).includes(cls);
const elements = (n) => n.children.filter((c) => typeof c !== "string");
const isTimer = (n) => all(n, (x) => x.tag === "svg" && hasClass(x, "lucide-timer")).length > 0;

// ------------------------------------------------------------ the countdown

const NOW = 1_800_000_000_000;
const S = NOW / 1000;

record(
  "resetCountdown",
  (resetsAtSec, nowMs) => {
    NOW_MS = nowMs;
    let got = null;
    function Probe() {
      got = useResetCountdown(resetsAtSec ?? undefined);
      return null;
    }
    renderToStaticMarkup(createElement(Probe));
    return got;
  },
  (() => {
    const resets = [
      null, 0, -5, 1.5, S - 86400, S - 1, S - 0.5, S, S + 0.25, S + 0.999, S + 1, S + 1.5, S + 9, S + 59,
      S + 60, S + 61, S + 599.9, S + 3599, S + 3600, S + 3601, S + 7509, S + 86399, S + 86400,
      S + 6 * 86400 + 5 * 3600 + 7 * 60 + 9, S + 400 * 86400, 1e12, 1e15, 1e20, 1e22,
    ];
    return [NOW, NOW + 999, NOW + 1000, NOW - 0.5].flatMap((n) => resets.map((r) => [r, n]));
  })(),
);

record(
  "formatResetClock",
  (sec) => formatResetClock(sec),
  one([S, S + 13 * 3600 + 5 * 60, 0.5, -3600, 1795921200, 43200, 1e13, -1e13]),
);

// ------------------------------------------------------------ the hit panel

/** What `RateLimitHitPanel` shows, line by line. */
function hitPanel(hit, nowMs, autoContinue) {
  NOW_MS = nowMs;
  const html = renderToStaticMarkup(
    createElement(RateLimitHitPanel, { hit, autoContinue, onCancelAutoContinue: () => {} }),
  );
  const root = parse(html).children[0];
  const lines = elements(root);
  const [header, ...rest] = lines;
  const last = rest.pop();
  const spans = elements(header).filter((n) => n.tag === "span");
  const needs = spans.find((n) => n.attrs["data-testid"] === "model-needs-credits-title");
  const title = needs
    ? { needsCredits: true, text: textOf(needs), resets: null }
    : {
        needsCredits: false,
        text: textOf(spans.find((n) => hasClass(n, "font-medium"))),
        resets: spans.find((n) => hasClass(n, "opacity-80")) ? textOf(spans.find((n) => hasClass(n, "opacity-80"))) : null,
      };
  let countdown = null;
  let fallback = null;
  let autoLine = null;
  for (const line of rest) {
    if (isTimer(line)) {
      const mono = all(line, (n) => n.tag === "span" && hasClass(n, "font-mono"))[0];
      const tail = elements(line).filter((n) => n.tag === "span").map(textOf);
      if (tail.length !== 2 || tail[1] !== "until reset") throw new Error(`countdown line: ${tail}`);
      countdown = textOf(mono);
    } else if (line.attrs["data-testid"] === "auto-continue-notice") {
      const parts = elements(line);
      autoLine = {
        text: textOf(parts[0]),
        cancel: parts.some((n) => n.tag === "button" && n.attrs["data-testid"] === "auto-continue-cancel" && textOf(n) === "Cancel"),
      };
    } else if (textOf(line).startsWith("Now using ")) {
      fallback = textOf(line);
    } else {
      throw new Error(`hit panel: an unknown line ${JSON.stringify(textOf(line))}`);
    }
  }
  const parts = elements(last).map((n) => {
    if (n.tag === "span") {
      if (!hasClass(n, "opacity-70")) throw new Error("a muted part without opacity-70");
      return { kind: "muted", text: textOf(n), testid: n.attrs["data-testid"] ?? null };
    }
    if (n.tag === "a") {
      if (n.attrs.target !== "_blank" || !hasClass(n, "underline")) throw new Error("a link that isn't external");
      return { kind: "link", text: textOf(n), href: n.attrs.href, testid: n.attrs["data-testid"] ?? null };
    }
    throw new Error(`hit panel: a <${n.tag}> in the last line`);
  });
  return { title, countdown, fallback, autoContinue: autoLine, next: { testid: last.attrs["data-testid"] ?? null, parts } };
}

const FUTURE = S + 3661;
const PAST = S - 60;
const HITS = [
  // The tiers and their labels.
  ...[undefined, "", "five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet", "seven_day_overage_included", "overage", "mystery"].map(
    (t) => ({ rateLimitType: t, resetsAt: FUTURE }),
  ),
  // No reset, a zero one, a past one.
  { rateLimitType: "five_hour" },
  { rateLimitType: "five_hour", resetsAt: 0 },
  { rateLimitType: "five_hour", resetsAt: PAST },
  { rateLimitType: "seven_day", resetsAt: S + 6 * 86400 + 3600 },
  // The plans.
  ...["pro", "max", "team", "enterprise", "free", ""].map((p) => ({ rateLimitType: "five_hour", resetsAt: FUTURE, subscriptionType: p })),
  ...["max", "team"].map((p) => ({ rateLimitType: "five_hour", resetsAt: PAST, subscriptionType: p })),
  // Credits.
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "credits_required" },
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "credits_required", hasChargeableSavedPaymentMethod: true },
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "credits_required", canUserPurchaseCredits: true, hasChargeableSavedPaymentMethod: false },
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "credits_required", canUserPurchaseCredits: false },
  { rateLimitType: "five_hour", resetsAt: PAST, errorCode: "credits_required", canUserPurchaseCredits: false },
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "credits_required", limitScope: "group_pool", subscriptionType: "team" },
  { rateLimitType: "five_hour", resetsAt: FUTURE, errorCode: "other_code", subscriptionType: "team" },
  // A pooled team budget.
  { rateLimitType: "seven_day", resetsAt: FUTURE, limitScope: "group_pool" },
  { rateLimitType: "seven_day", resetsAt: FUTURE, limitScope: "group_pool", subscriptionType: "enterprise" },
  { rateLimitType: "seven_day", resetsAt: FUTURE, limitScope: "personal", subscriptionType: "enterprise" },
  // A credits-only model (CC 2.1.323).
  { modelNeedsCredits: "Opus 4.5" },
  { modelNeedsCredits: "Opus 4.5", canUserPurchaseCredits: false },
  { modelNeedsCredits: "Opus 4.5", canUserPurchaseCredits: true, subscriptionType: "team" },
  { modelNeedsCredits: "Fable 5.2", subscriptionType: "max" },
  { modelNeedsCredits: "Fable 5.2", subscriptionType: "enterprise", errorCode: "credits_required" },
  { modelNeedsCredits: "Sonnet", resetsAt: PAST, rateLimitType: "five_hour" },
  { modelNeedsCredits: "Sonnet", resetsAt: FUTURE, rateLimitType: "five_hour" },
  { modelNeedsCredits: "", rateLimitType: "five_hour", resetsAt: FUTURE },
  // The per-model fallback.
  ...["seven_day_opus", "seven_day_sonnet", "five_hour", "seven_day"].map((t) => ({
    rateLimitType: t,
    resetsAt: FUTURE,
    fallbackModel: "claude-sonnet-4-5",
  })),
  { rateLimitType: "seven_day_opus", resetsAt: FUTURE, fallbackModel: "" },
  { rateLimitType: "seven_day_opus", resetsAt: PAST, fallbackModel: "claude-sonnet-4-5" },
];
record(
  "hitPanel",
  hitPanel,
  HITS.flatMap((hit) => [false, true].map((auto) => [hit, NOW, auto])).concat([
    // Seconds from the reset, and past it.
    [{ rateLimitType: "five_hour", resetsAt: S + 3 }, NOW, true],
    [{ rateLimitType: "five_hour", resetsAt: S + 3 }, NOW + 2000, true],
    [{ rateLimitType: "five_hour", resetsAt: S + 3 }, NOW + 3000, true],
    [{ rateLimitType: "five_hour", resetsAt: S + 3 }, NOW + 4000, true],
    [{ rateLimitType: "five_hour", resetsAt: S + 3.5, errorCode: "credits_required" }, NOW + 3000, false],
    [{ rateLimitType: "five_hour", resetsAt: S + 3.5, errorCode: "credits_required" }, NOW + 3499, false],
    [{ rateLimitType: "five_hour", resetsAt: S + 3.5, errorCode: "credits_required" }, NOW + 4000, false],
    [{ rateLimitType: "five_hour", resetsAt: -5 }, NOW, true],
    [{ rateLimitType: "five_hour", resetsAt: 1e13 }, NOW, true],
  ]),
);

// ------------------------------------------------------- the pill's line

/** `SystemPill` over a `rate_limit` entry: its countdown and reset clock. */
function pillCountdown(info, nowMs) {
  NOW_MS = nowMs;
  const entry = { uuid: "rl-1", kind: "rate_limit", label: "Rate limit", afterMessageUuid: "", rateLimit: info };
  const html = renderToStaticMarkup(createElement(SystemPill, { entry }));
  if (!html) throw new Error(`the pill hides ${JSON.stringify(info)}`);
  const root = parse(html).children[0];
  const lines = elements(root);
  const header = lines[0];
  const resets = elements(header).find((n) => n.tag === "span" && hasClass(n, "opacity-80"));
  const timer = lines.find(isTimer);
  return {
    countdown: timer ? textOf(all(timer, (n) => n.tag === "span" && hasClass(n, "font-mono"))[0]) : null,
    resets: resets ? textOf(resets) : null,
  };
}

record(
  "pillCountdown",
  pillCountdown,
  (() => {
    const cases = [];
    for (const status of ["allowed", "allowed_warning", "rejected", undefined]) {
      for (const resetsAt of [undefined, 0, FUTURE, PAST, S + 59, -5]) {
        cases.push([{ status, rateLimitType: "five_hour", utilization: 0.9, resetsAt }, NOW]);
      }
    }
    // Both buckets out: the later window counts (none when both are 0).
    for (const [resetsAt, overageResetsAt] of [
      [FUTURE, S + 7200],
      [S + 7200, FUTURE],
      [PAST, FUTURE],
      [FUTURE, PAST],
      [PAST, PAST - 10],
      [undefined, FUTURE],
      [FUTURE, undefined],
      [undefined, undefined],
      [0, 0],
      [-5, -10],
    ]) {
      for (const overageStatus of ["rejected", "allowed"]) {
        cases.push([{ status: "rejected", rateLimitType: "seven_day", resetsAt, overageResetsAt, overageStatus }, NOW]);
      }
    }
    // The pill at the second of its reset, and after.
    for (const n of [NOW, NOW + 1000, NOW + 2000, NOW + 3000]) {
      cases.push([{ status: "rejected", rateLimitType: "five_hour", resetsAt: S + 2 }, n]);
      cases.push([{ status: "allowed_warning", rateLimitType: "five_hour", utilization: 0.8, resetsAt: S + 2 }, n]);
    }
    return cases;
  })(),
);

// ------------------------------------------------------ high demand

record(
  "opusHighDemand",
  () => {
    const root = parse(renderToStaticMarkup(createElement(OpusHighDemandPanel))).children[0];
    const [header, body] = elements(root);
    return {
      title: textOf(elements(header).find((n) => n.tag === "span")),
      body: body.children.map((c) => (typeof c === "string" ? c : { code: textOf(c) })),
    };
  },
  [[]],
);

// ASCII only: every other code unit (all inside strings) as a \u escape.
const ascii = JSON.stringify({ sections }, null, 1).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), ascii + "\n");
