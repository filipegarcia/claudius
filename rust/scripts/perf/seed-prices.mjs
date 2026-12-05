// The perf world's LiteLLM price cache, written from the repo's bundled
// snapshot (lib/server/litellm-prices.json), so no server fetches LiteLLM's
// table from the network during a run and every cost answer is priced alike.
//
// Without it a fresh world has no cache file: the first cost call prices with
// the bundle and starts a background fetch, and once that lands the next
// calls price with LiteLLM's current table (and need the network).
//
// The file is what lib/server/litellm-pricing.ts's persistTable writes after
// a fetch: JSON.stringify(filterToClaude(normalizeTable(raw))), with the two
// functions mirrored below (the Rust port, claudius_core::litellm_pricing,
// reads and writes the same). Both backends overlay it on the bundle, so the
// prices are the bundle's. They refetch only when the file's mtime is more
// than 24 h old (REFRESH_TTL_MS), so run-backend.sh, run-combo.sh and
// run-ab.sh touch it before each server starts.
//
// usage: node seed-prices.mjs <litellm-prices.json> <out-file>
// Prints one JSON line: the models written and the output's bytes.
import { readFileSync, writeFileSync } from "node:fs";

const [src, out] = process.argv.slice(2);
if (!src || !out) {
  console.error("usage: node seed-prices.mjs <litellm-prices.json> <out-file>");
  process.exit(2);
}

// PRICE_FIELDS, in the TS order (the order an entry is written in).
const PRICE_FIELDS = [
  "input_cost_per_token",
  "output_cost_per_token",
  "cache_creation_input_token_cost",
  "cache_read_input_token_cost",
  "input_cost_per_token_above_100k_tokens",
  "output_cost_per_token_above_100k_tokens",
  "cache_creation_input_token_cost_above_100k_tokens",
  "cache_read_input_token_cost_above_100k_tokens",
  "input_cost_per_token_above_200k_tokens",
  "output_cost_per_token_above_200k_tokens",
  "cache_creation_input_token_cost_above_200k_tokens",
  "cache_read_input_token_cost_above_200k_tokens",
];

// normalizeTable: drop `_` keys and unpriced entries, keep the numeric fields.
function normalizeTable(raw) {
  const table = {};
  if (!raw || typeof raw !== "object") return table;
  for (const [model, entry] of Object.entries(raw)) {
    if (model.startsWith("_")) continue;
    if (!entry || typeof entry !== "object") continue;
    if (typeof entry.input_cost_per_token !== "number") continue;
    const picked = {};
    for (const f of PRICE_FIELDS) {
      if (typeof entry[f] === "number") picked[f] = entry[f];
    }
    table[model] = picked;
  }
  return table;
}

// filterToClaude: the ids that name a Claude model.
function filterToClaude(table) {
  const claude = {};
  for (const [model, pricing] of Object.entries(table)) {
    if (model.toLowerCase().includes("claude")) claude[model] = pricing;
  }
  return claude;
}

const table = filterToClaude(normalizeTable(JSON.parse(readFileSync(src, "utf8"))));
const models = Object.keys(table).length;
if (models === 0) {
  console.error(`no priced Claude models in ${src}`);
  process.exit(1);
}
const text = JSON.stringify(table);
writeFileSync(out, text, "utf8");
console.log(JSON.stringify({ models, bytes: Buffer.byteLength(text) }));
