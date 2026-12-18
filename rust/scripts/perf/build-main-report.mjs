// Builds the "main against the port" HTML report from a compare-main.sh
// results dir: the 23 Nov report's head (theme, tiles, tooltip) and extra CSS,
// then report-main-body.html with the results embedded. Every figure and
// chart is computed from the embedded data, so any compare-main.sh run
// rebuilds it.
// usage: node build-main-report.mjs <out.html> <results-dir>
//   The dir needs perf-results.jsonl, perf-phases.jsonl, perf-hol.jsonl,
//   perf-ab.jsonl and meta.json (a full compare-main.sh run writes them all).
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const [outFile, dirArg] = process.argv.slice(2);
if (!outFile || !dirArg) {
  console.error("usage: node build-main-report.mjs <out.html> <results-dir>");
  process.exit(2);
}
const dir = path.resolve(dirArg);
const need = ["perf-results.jsonl", "perf-phases.jsonl", "perf-hol.jsonl", "perf-ab.jsonl", "meta.json"];
const missing = need.filter((f) => !existsSync(path.join(dir, f)));
if (missing.length) {
  console.error(`missing in ${dir}: ${missing.join(", ")} (run compare-main.sh without SKIP_ALL and with AB_RUNS >= 1)`);
  process.exit(1);
}
const L = (f) => readFileSync(path.join(dir, f), "utf8").split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l));
const data = {
  dir: path.basename(dir),
  meta: JSON.parse(readFileSync(path.join(dir, "meta.json"), "utf8")),
  results: L("perf-results.jsonl"),
  phases: L("perf-phases.jsonl").filter((x) => x.phases),
  hol: L("perf-hol.jsonl").filter((x) => x.hol),
  ab: L("perf-ab.jsonl").filter((x) => x.labels),
};
for (const k of ["ts", "rust"]) {
  if (!data.phases.some((p) => p.label === k) || !data.hol.some((h) => h.label === k) || !data.results.some((r) => r.label === k && r.seq)) {
    console.error(`no ${k} results in ${dir}: the report needs both backends`);
    process.exit(1);
  }
}
const date = data.meta.date.slice(0, 10);
const head = readFileSync(path.join(here, "report-head.html"), "utf8").split("\n").slice(0, 207).join("\n")
  .replace(/<title>.*<\/title>/, `<title>Claudius: the Rust port against main's TypeScript backend (${date})</title>`);
const json = JSON.stringify(data).replace(/</g, "\\u003c");
const body = readFileSync(path.join(here, "report-main-body.html"), "utf8").replace("__DATA__", () => json);
writeFileSync(outFile, head + "\n" + readFileSync(path.join(here, "report-extra.css"), "utf8") + "</style>\n</head>\n" + body);
console.log("wrote", outFile);
