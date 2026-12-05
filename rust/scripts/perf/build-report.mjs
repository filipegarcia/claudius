// Builds the perf report: head (tracker theme) + extra CSS + body with the
// raw results embedded. The body's prose is the 23 Nov 2026 analysis; its
// charts and tables read the embedded results, which need both backends
// (run-all.sh both, plus run-combo.sh).
// usage: node build-report.mjs <out.html> [results-dir]
//   results-dir defaults to results/2026-11-23 beside this script.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const [outFile, dirArg] = process.argv.slice(2);
if (!outFile) {
  console.error("usage: node build-report.mjs <out.html> [results-dir]");
  process.exit(2);
}
const dir = path.resolve(dirArg ?? path.join(here, "results", "2026-11-23"));
const L = (f) => {
  const p = path.join(dir, f);
  if (!existsSync(p)) return [];
  return readFileSync(p, "utf8").split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l));
};
const data = { results: L("perf-results.jsonl"), phases: L("perf-phases.jsonl").filter((x) => x.phases), combo: L("perf-combo.jsonl"), hol: L("perf-hol.jsonl").filter((x) => x.hol) };
const head = readFileSync(path.join(here, "report-head.html"), "utf8").split("\n").slice(0, 207).join("\n")
  .replace(/<title>.*<\/title>/, "<title>Claudius: Rust vs TypeScript backend performance (23 Nov 2026)</title>");
const json = JSON.stringify(data).replace(/</g, "\\u003c");
const body = readFileSync(path.join(here, "report-body.html"), "utf8").replace("__DATA__", () => json);
writeFileSync(outFile, head + "\n" + readFileSync(path.join(here, "report-extra.css"), "utf8") + "</style>\n</head>\n" + body);
console.log("wrote", outFile);
