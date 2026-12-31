// A process that runs the real TS updater on `$CLAUDIUS_INSTALL_ROOT`, for the
// tests that need two of them (updater-lock.test.ts, and the Rust server's
// tests/updater_lock.rs):
//
//   node --experimental-transform-types --no-warnings updater-process.mjs
//
// Prints `ready`, then for each `apply` / `check` line on stdin one JSON line
// `{op, result}` or `{op, threw}`. A daemon-mode apply really restarts: it
// SIGTERMs this process. No Claude: the SDK is a stub that throws.
import { existsSync } from "node:fs";
import { register } from "node:module";
import { createInterface } from "node:readline";

const root = process.env.CLAUDIUS_INSTALL_ROOT;
if (!root || !process.env.HOME || !existsSync(`${root}/../test-world`)) {
  throw new Error("not a test world: refusing to run an update");
}

const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
export async function resolve(spec, ctx, next) {
  if (spec === "@anthropic-ai/claude-agent-sdk") {
    return { url: "data:text/javascript,export function query() { throw new Error('no claude') }", shortCircuit: true };
  }
  if (spec.startsWith(".") && ctx.parentURL && !existsSync(fileURLToPath(new URL(spec, ctx.parentURL)))) {
    return next(new URL(spec + ".ts", ctx.parentURL).href, ctx);
  }
  return next(spec, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const updater = new URL("../../../lib/server/updater/", import.meta.url);
const { applyUpdate } = await import(new URL("apply.ts", updater).href);
const { checkForUpdates } = await import(new URL("detect.ts", updater).href);

const say = (v) => process.stdout.write(`${JSON.stringify(v)}\n`);
createInterface({ input: process.stdin }).on("line", (op) => {
  const run = op === "apply" ? applyUpdate() : checkForUpdates();
  run.then(
    (result) => say({ op, result }),
    (err) => say({ op, threw: err.message }),
  );
});
process.stdout.write("ready\n");
