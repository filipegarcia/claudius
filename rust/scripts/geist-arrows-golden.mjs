// U36c2k1a. Run on macOS with node 22 and Playwright's headless Chromium.
// The pair golden uses Geist Mono. Probe the actual chat face at widths
// on either side of each break inside an arrow, without assuming that
// positions inside the unwrapped ligature are usable as prefix widths.
// U36c2k1b: also each character's x on its line, where Chromium draws the
// broken arrow's two sides apart (gpui_wrap.rs checks GPUI's against it).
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
  const json = JSON.stringify(rows.map(({ rects }, i) => {
    const end = rects.findIndex(r => r && r[1] > rects[0][1] + 1);
    if (end <= lead.length) throw Error("No break inside " + boxes[i].text);
    const second = rects[end][1];
    if (rects.slice(end).some(r => !r || Math.abs(r[1] - second) > 1)) {
      throw Error("More than two lines: " + boxes[i].text);
    }
    const { width, whiteSpace } = boxes[i];
    // Each character's x from its line's start (the box's left edge).
    const xs = rects.slice(lead.length).map(r => r[0]);
    return { text: cases[i][0], width, whiteSpace, end: end - lead.length, xs };
  }), null, 2);
  // One line per case's `xs`.
  return json.replace(/"xs": \[([^\]]*)\]/g, (_, xs) => `"xs": [${xs.trim().split(/,\s*/).join(", ")}]`) + "\n";
}

const data = await withPage(record);
if (data !== await withPage(record)) throw Error("Unstable Geist wrap fixture");
writeFileSync(join(FIXTURES, "geist_arrows.json"), data);
