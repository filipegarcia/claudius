#!/usr/bin/env node
// Golden fixture for `describeCron` (`lib/shared/cron.ts`): cronstrue 3.14.0's
// English `toString(cron, { use24HourTimeFormat: false })`, a throw mapped to
// "invalid expression".
//
//   node rust/scripts/cron-describe-golden.mjs      (node@22)
//
// Records `[{ cron, out }, ...]` over the schedule page's presets, every field
// form cronstrue reads (lists, ranges, steps, names, L, W, #, ?), 6- and
// 7-field input, the @specials, padding, and the inputs cronstrue rejects or
// describes oddly (`undefined`, `null`, `NaN` in the text). Written to
// rust/app/crates/claudius-schedule/tests/fixtures/describe_cron.json and
// replayed by crates/claudius-schedule/tests/describe_golden.rs.
//
// ASCII-only: non-ASCII inputs are \u escapes.
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const out = join(rustDir, "app/crates/claudius-schedule/tests/fixtures/describe_cron.json");

let cronstrue;
try {
  cronstrue = (await import("cronstrue")).default;
} catch {
  cronstrue = createRequire(join(resolve(rustDir, ".."), "package.json"))("cronstrue");
}

// The wrapper, as in lib/shared/cron.ts.
function describeCron(cron) {
  try {
    return cronstrue.toString(cron, { use24HourTimeFormat: false });
  } catch {
    return "invalid expression";
  }
}

const CASES = [
  // The schedule page's presets.
  "*/5 * * * *",
  "*/15 * * * *",
  "0 * * * *",
  "0 9 * * *",
  "0 9 * * 1-5",
  "0 9 * * 1",
  // Every minute, single values per field.
  "* * * * *",
  "5 * * * *",
  "30 * * * *",
  "59 * * * *",
  "* 9 * * *",
  "* 0 * * *",
  "* * 15 * *",
  "* * * 6 *",
  "* * * * 3",
  "0 0 * * *",
  "0 12 * * *",
  "0 23 * * *",
  "59 23 * * *",
  "1 0 * * *",
  "30 12 * * *",
  "45 11 * * *",
  "0 13 * * *",
  "15 0 * * *",
  // Mixed.
  "30 1 * * *",
  "0 0 1 1 *",
  "*/10 9-17 * * 1-5",
  "0 0,12 1,15 * *",
  "5 4 * * sun",
  "0 9 1 * *",
  "0 0 31 12 *",
  "0 9 15 6 *",
  "0 9 * 6 1",
  "0 9 1 * 1",
  "0 9 1-7 * 1",
  "30 8 * * 1,3,5",
  "0 8-18/2 * * *",
  "15,45 * * * *",
  "0 6,18 * * *",
  "0 6,12,18 * * *",
  "0 1,2,3,4 * * *",
  "0 */2 * * *",
  "0 */6 * * *",
  "0 0 */3 * *",
  "0 0 1 */2 *",
  "0 0 * * */2",
  "*/1 * * * *",
  "0 */1 * * *",
  "0 0 */1 * *",
  "0 0 1 */1 *",
  "0 0 * * */1",
  // Lists.
  "0,30 * * * *",
  "0,15,30,45 * * * *",
  "5,10,15 * * * *",
  "30,5,15 * * * *",
  "0 9 * * 1,2",
  "0 9 * * 0,6",
  "0 9 * 1,6,12 *",
  "0 9 1,15,28 * *",
  "0 9 * * MON,WED,FRI",
  "0 9 * JAN,JUL *",
  "0 9-11,14-16 * * *",
  "0 1-3,5 * * *",
  "15 1-3,5 * * *",
  "0 1,3-5 * * *",
  "1-5,10 * * * *",
  "1-5,10-15 * * * *",
  "*/5,30 * * * *",
  "0 9 1-5,20 * *",
  "0 9 * * 1-3,5",
  "0 9 * 1-3,6 *",
  // Ranges.
  "0-30 * * * *",
  "10-40 9 * * *",
  "10-40 * * * *",
  "0 9-17 * * *",
  "30 9-17 * * *",
  "* 9-17 * * *",
  "0 22-2 * * *",
  "0 9 1-15 * *",
  "0 9 * 3-9 *",
  "0 9 * * 0-6",
  "0 9 * * 5-1",
  // Steps on ranges and starts.
  "10-40/5 * * * *",
  "0 1-23/2 * * *",
  "0 9 1-20/5 * *",
  "0 9 * 1-12/3 *",
  "0 9 * * 1-5/2",
  "5/15 * * * *",
  "0/15 * * * *",
  "0 3/4 * * *",
  "0 0 2/3 * *",
  "0 0 1/3 * *",
  "0 0 1 2/3 *",
  "0 0 1 1/3 *",
  "0 0 * * 1/2",
  "0 0 * * 0/3",
  "*/7 * * * *",
  "*/60 * * * *",
  "*/90 * * * *",
  "0 */25 * * *",
  "0 0 * * */7",
  // Names.
  "0 9 * * MON",
  "0 9 * * mon",
  "0 9 * * Mon-Fri",
  "0 9 * * SUN",
  "0 9 * * SAT",
  "0 9 * * sat-sun",
  "0 9 * JAN *",
  "0 9 * dec *",
  "0 9 * JAN-MAR *",
  "0 9 1 FEB MON",
  "0 9 * jan-dec/2 *",
  "0 9 * * TUE#2",
  "0 9 * * FRIL",
  // Day 7 as Sunday.
  "0 9 * * 7",
  "0 9 * * 1-7",
  "0 9 * * 5-7",
  "0 9 * * 7-7",
  "0 9 * * 6,7",
  "0 9 * * 7,1",
  "0 9 * * 0,7",
  "0 9 * * 77",
  "0 9 * * 17",
  "0 9 * * 7L",
  "0 9 * * 7#2",
  "0 9 * * 1#7",
  // L, W, #, ?.
  "0 0 L * *",
  "0 0 LW * *",
  "0 0 WL * *",
  "0 0 15W * *",
  "0 0 1W * *",
  "0 0 01W * *",
  "0 0 W15 * *",
  "0 0 W * *",
  "0 0 L-3 * *",
  "0 0 L-15 * *",
  "0 0 l * *",
  "0 0 lw * *",
  "0 0 15w * *",
  "0 0 1,15W * *",
  "0 0 1-15W * *",
  "0 0 * * L",
  "0 0 * * 5L",
  "0 0 * * 0L",
  "0 0 * * l",
  "0 0 * * 5#3",
  "0 0 * * 1#1",
  "0 0 * * 1#4",
  "0 0 * * 1#5",
  "0 0 * * 1#6",
  "0 0 * * 1#",
  "0 0 * * #1",
  "0 0 * * 1#2#3",
  "0 0 * * 1#2,5",
  "0 0 1 * 5#3",
  "0 0 L * 5",
  "0 0 ? * *",
  "0 0 * * ?",
  "0 0 ? * 1",
  "0 0 1 * ?",
  "0 0 ?? * *",
  "0 0 L * 5L",
  // 6- and 7-field forms.
  "0 0 9 * * *",
  "30 0 9 * * *",
  "*/10 * * * * *",
  "* * * * * *",
  "0 * * * * *",
  "15 30 10 * * *",
  "5,10 * * * * *",
  "10-20 * * * * *",
  "0/5 * * * * *",
  "3/5 * * * * *",
  "00 0 9 * * *",
  "30 * 9 * * *",
  "0 0 9 * * 2024",
  "0 9 * * ? 2024",
  "0 9 ? * 1 2024",
  "0 9 1 1 * 2024-2026",
  "0 0 9 1 1 * 2024",
  "0 0 9 1 1 * 2024,2026",
  "0 0 9 1 1 * */2",
  "0 0 9 1 1 * 2024/2",
  "0 0 9 1 1 * 1/2",
  "0 0 9 1 1 * 2020-2030/5",
  "0 0 9 1 1 * 50",
  "0 0 9 1 1 * 0099",
  "0 0 9 1 1 * 275760",
  "0 0 9 1 1 * 275761",
  "0 0 9 1 1 * 99999999999999999999",
  "0 0 9 1 1 * 2020,-5",
  "0 0 9 1 1 * *",
  "0 0 9 1 1 * ?",
  "1 2 3 4 5 6 7 8",
  // Specials.
  "@yearly",
  "@annually",
  "@monthly",
  "@weekly",
  "@daily",
  "@midnight",
  "@hourly",
  "@reboot",
  "@every",
  "@DAILY",
  "@daily ",
  " @daily",
  "@",
  // Whitespace and padding.
  "  0  9 * * *  ",
  "0 9 * * *\n",
  "\t0 9 * * *",
  "0\t9 * * *",
  "0 9\t* * * *",
  "\u00a00 9 * * *\u00a0",
  "\ufeff0 9 * * *",
  "1,\u00a02 * * * *",
  "1 , 2 * * * *",
  "1,\t2 * * * *",
  "",
  " ",
  "   ",
  // Garbage and out of range.
  "foo",
  "* * *",
  "* * * *",
  "60 * * * *",
  "* 24 * * *",
  "* * 32 * *",
  "* * 0 * *",
  "* * * 13 *",
  "* * * 0 *",
  "* * * * 8",
  "-1 * * * *",
  "a * * * *",
  "* * * foo *",
  "* * * * mon-xyz",
  "* * * * MAR",
  "* * * JAN-MON *",
  "1.5 * * * *",
  "H * * * *",
  "\uff10 * * * *",
  "*/0 * * * *",
  "1-2-3 * * * *",
  "1/2/3 * * * *",
  "0 0 1 2/3/4 *",
  // Odd but accepted: the text carries JS's undefined / null / NaN.
  "5- 9 * * *",
  "*-5 9 * * *",
  "5-99 9 * * *",
  "5-99999999999999999999 9 * * *",
  "0 *,5 * * *",
  "0 5,* * * *",
  "* * * * -",
  "0 0 1 1-13 *",
  "0 0 * * 1-9",
  "0 9-30 * * *",
  "0 9 * * L7",
  "0 0 * 1-12/0 *",
  "*/ * * * *",
  "- * * * *",
  "0 0 1-31W * *",
  // Lists through Number() and V8's sort.
  "5,1,3 * * * *",
  "59,0,30 * * * *",
  "0x1F,1 * * * *",
  "1e1,5 * * * *",
  "05,4 * * * *",
  "+5,4 * * * *",
  "-0,5 * * * *",
  "1.0,2 * * * *",
  ",,, * * * *",
  ",5 * * * *",
  "5,, * * * *",
  "0 9 * * MON,3,1",
  "0 9 * * 5,MON,1",
  "0 9 * * 5,1-2,3",
  "0 9 * * 3,1-2,0",
  "10-20,5,1 * * * *",
  "0 9 * JAN,3,2 *",
  "0 9 * 9,MAR-MAY,1 *",
  "0 9 * * 2,1,L",
  "0 9 1,L * *",
  "0 9 * * 0,1,2,3,4,5,6",
  "0 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23 * * *",
  "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,0,1,2,3,4,5 * * * *",
  "0 9 * * 1/2,3",
  "*/5,10-20/2 * * * *",
  "0 */2,5 * * *",
  "0 9 */5,10 * *",
];

function record() {
  const seen = new Set();
  return CASES.map((cron) => {
    if (seen.has(cron)) throw new Error(`duplicate case ${JSON.stringify(cron)}`);
    seen.add(cron);
    return { cron, out: describeCron(cron) };
  });
}

const serialize = (cases) => "[\n" + cases.map((c) => JSON.stringify(c)).join(",\n") + "\n]\n";
const text = serialize(record());
if (serialize(record()) !== text) throw new Error("recording is not deterministic");
writeFileSync(out, text);
console.log(`wrote ${out}: ${CASES.length} cases`);
