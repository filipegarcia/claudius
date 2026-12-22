// U36c2k1a. Run on macOS with node 22 and Playwright's headless Chromium.
// The pair golden uses Geist Mono. Probe the actual chat face at widths
// on either side of each break inside an arrow, without assuming that
// positions inside the unwrapped ligature are usable as prefix widths.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { FIXTURES, lay, withPage } from "./clamp-chromium.mjs";

const lead = "wwwwwwww\u200b";
const cases = [
  ["->", 101],
  ["x->x", 110],
  ["1->1", 108],
  ["(->)", 106],
  ["->", 101, "normal"],
  ["x->", 110, "normal"],
  ...[314, 322].map(width => [
    "error[E0308]: mismatched types --> crates/claudius-chat/src/view.rs:3190:17",
    width,
  ]),
];

async function record(pg) {
  const boxes = cases.map(([text, width, whiteSpace = "pre-wrap"]) => ({
    text: lead + text, width, whiteSpace, family: "Geist", fontPx: 14, lineHeight: 20,
  }));
  const rows = await lay(pg, boxes);
  // All cases are ASCII after lead, so these offsets are also UTF-8 bytes.
  return JSON.stringify(rows.map(({ rects }, i) => {
    const end = rects.findIndex(r => r && r[1] > rects[0][1] + 1);
    if (end <= lead.length) throw Error("No break inside " + boxes[i].text);
    const { width, whiteSpace } = boxes[i];
    return { text: cases[i][0], width, whiteSpace, end: end - lead.length };
  }), null, 2) + "\n";
}

const data = await withPage(record);
if (data !== await withPage(record)) throw Error("Unstable Geist wrap fixture");
writeFileSync(join(FIXTURES, "geist_arrows.json"), data);
