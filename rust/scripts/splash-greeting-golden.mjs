#!/usr/bin/env node
// Golden fixture for the new-session splash's greeting (T07b2d):
// lib/client/greeting.ts's `timeBand` and `greetingFor`, as
// components/chat/SplashScreen.tsx calls them (`greetingFor(displayName,
// { hour, seed })`).
//
//   node rust/scripts/splash-greeting-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-strip-types` twice; both recordings
// must agree byte for byte. greeting.ts has no imports and reads no clock,
// so the cases are plain (hour, seed, name) triples:
// - `bands`: `timeBand(hour)` for every hour of the day;
// - `cases`: `[hour, seed, name, greetingFor(name, { hour, seed })]` for an
//   hour in each band, seeds -1..40 (the largest pool has 40 lines), and
//   names that are none, empty, plain, or carry `replaceAll`'s `$`
//   patterns, the token itself, or a whole phrase.
//
// Written to rust/app/crates/claudius-chat/tests/fixtures/splash_greeting_golden.json
// and replayed by rust/app/crates/claudius-chat/tests/splash_greeting_golden.rs.
import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = process.env.CLAUDIUS_REPO ? resolve(process.env.CLAUDIUS_REPO) : resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-chat/tests/fixtures/splash_greeting_golden.json");
const SOURCE = "lib/client/greeting.ts";

const HOURS = [3, 8, 14, 19];
const NAMES = [null, "", "Ada", "$&", "a$$b$'", "{name}", "Look who's back \u2014 Ada"];

if (!process.env.SPLASH_GREETING_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const r = spawnSync(
      process.execPath,
      ["--experimental-strip-types", "--no-warnings", fileURLToPath(import.meta.url)],
      {
        cwd: repo,
        encoding: "utf8",
        env: { ...process.env, SPLASH_GREETING_GOLDEN_CHILD: "1" },
        maxBuffer: 1 << 26,
      },
    );
    if (r.status !== 0) {
      process.stderr.write(r.stderr);
      throw new Error(`the recording failed (${r.status})`);
    }
    return r.stdout;
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  console.log(`wrote ${out}`);
} else {
  const { greetingFor, timeBand } = await import(pathToFileURL(join(repo, SOURCE)).href);
  const bands = [];
  for (let hour = 0; hour < 24; hour++) bands.push(timeBand(hour));
  const cases = [];
  for (const hour of HOURS)
    for (const name of NAMES)
      for (let seed = -1; seed <= 40; seed++) cases.push([hour, seed, name, greetingFor(name, { hour, seed })]);
  // One case a line.
  const head = `{"source":${JSON.stringify(SOURCE)},"bands":${JSON.stringify(bands)},"cases":[\n`;
  process.stdout.write(head + cases.map((c) => JSON.stringify(c)).join(",\n") + "\n]}\n");
}
