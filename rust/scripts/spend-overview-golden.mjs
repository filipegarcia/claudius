#!/usr/bin/env node
// Golden fixture for the Account page's spend overview (U14b):
// components/cost/SpendOverview.tsx's number and date formats and the value
// axis' ticks, which recharts picks itself.
//
//   node rust/scripts/spend-overview-golden.mjs     (node@22)
//
// Records, into
// rust/app/crates/claudius-usage/tests/fixtures/spend_overview.json:
// - `ticks`: recharts' own getNiceTickValues([0, max], 5, true) (the
//   YAxis' domain [0, the tallest stack], tickCount 5, allowDecimals) for a
//   table of maxes, and SpendOverview's fmtAxisUsd of each tick;
// - `usd`: its fmtUsd (Intl currency) of a table of amounts;
// - `days`: its fmtDay of a table of date keys.
//
// The three formats are module-private in the .tsx, so they are cut out of
// its source text (with the usdFmt they use), stripped of their types by
// node's own stripTypeScriptTypes, and evaluated as they are, but for one
// change: fmtDay's locale `undefined` becomes "en-US", the native app's.
// Runs twice; both recordings must agree byte for byte.

import fs from "node:fs";
import path from "node:path";
import { createRequire, stripTypeScriptTypes } from "node:module";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const require = createRequire(import.meta.url);
const { getNiceTickValues } = require(
  path.join(repo, "node_modules/recharts/lib/util/scale/getNiceTickValues.js"),
);
const out = path.join(
  repo,
  "rust/app/crates/claudius-usage/tests/fixtures/spend_overview.json",
);

const tsx = fs.readFileSync(path.join(repo, "components/cost/SpendOverview.tsx"), "utf8");

// The statement starting at `head`, through its closing brace (or `;`).
function cut(head) {
  const at = tsx.indexOf(head);
  if (at < 0) throw new Error("not in SpendOverview.tsx: " + head);
  if (!head.startsWith("function ")) return tsx.slice(at, tsx.indexOf(";", at) + 1);
  let depth = 0;
  for (let i = tsx.indexOf("{", at); i < tsx.length; i++) {
    if (tsx[i] === "{") depth++;
    if (tsx[i] === "}" && --depth === 0) return tsx.slice(at, i + 1);
  }
  throw new Error("unbalanced: " + head);
}

const fmtDaySrc = cut("function fmtDay(");
const localeAt = fmtDaySrc.indexOf("toLocaleDateString(undefined,");
if (localeAt < 0) throw new Error("fmtDay no longer formats with the default locale");
const source = [
  cut("const usdFmt ="),
  cut("function fmtUsd("),
  cut("function fmtAxisUsd("),
  fmtDaySrc.replace("toLocaleDateString(undefined,", 'toLocaleDateString("en-US",'),
].join("\n");
const { fmtUsd, fmtAxisUsd, fmtDay } = new Function(
  stripTypeScriptTypes(source) + "\nreturn { fmtUsd, fmtAxisUsd, fmtDay };",
)();

const maxes = [
  0, 0.001, 0.0042, 0.01, 0.05, 0.1, 0.123, 0.5, 0.99, 1, 1.5, 2, 2.0000000000000004,
  2.4, 3.1, 3.7199999999999998, 4, 4.4, 5, 6.8, 7.5, 9.99, 10, 11.11, 12.34, 15, 19.9, 20,
  23.456, 25, 33.3, 47.5, 50, 64.2, 99, 100, 123.45, 250, 512.3, 999, 1000, 1234.5,
  4321, 9999, 10000, 12345.6, 98765.4321, 0.30000000000000004, 8.881, 13.37, 0.07,
  0.75, 1.25, 17.6, 42, 60.01, 80, 160.5, 0.0001, 3, 7, 1e-7, 123456789,
];
const amounts = [
  0, 0.0042, 0.00999, 0.01, 0.015, 0.125, 1, 1.005, 1.255, 2.675, 9.995, 12.5, 99.995,
  999.999, 1234.5678, 100000, 1234567.891, 0.30000000000000004,
];
const dates = [
  "2026-12-05", "2026-12-06", "2027-01-01", "2024-02-29", "2026-11-07", "2026-02-30",
  "2026-13-01", "2026-12-00", "nope",
];

function record() {
  return JSON.stringify({
    ticks: maxes.map((m) => {
      const ticks = getNiceTickValues([0, m], 5, true);
      return { max: m, ticks, labels: ticks.map(fmtAxisUsd) };
    }),
    usd: amounts.map((n) => ({ n, s: fmtUsd(n) })),
    days: dates.map((d) => ({ date: d, s: fmtDay(d) })),
  }) + "\n";
}

const first = record();
if (record() !== first) throw new Error("two recordings differ");
fs.writeFileSync(out, first);
console.log("wrote " + path.relative(repo, out));
