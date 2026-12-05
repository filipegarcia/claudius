#!/usr/bin/env node
// Third-party licence notices for the `claudius` binary (N09b).
//
//   node rust/scripts/third-party-notices.mjs --target aarch64-apple-darwin --out-dir DIR
//     [--manifest-path rust/Cargo.toml] [--package claudius-server]
//     [--config rust/scripts/third-party-notices.json]
//
// Writes into DIR (release.yml stages DIR as Claudius.app's
// Contents/Resources/bin/licenses):
//   THIRD-PARTY-NOTICES.txt  every third-party crate compiled into `claudius`
//                            for that target (name, version, licence
//                            expression), then the full text of every
//                            licence, copyright and notice file those crates
//                            ship, each distinct text once, with the crates
//                            it applies to.
//   jemalloc-COPYING         the config's `copy` entries: single files that
//                            also ship on their own.
//   rust-std-COPYRIGHT.html  the Rust standard library's notices (every Rust
//                            binary links std), from the toolchain's
//                            share/doc/rust/COPYRIGHT-library.html.
//
// Which crates. `cargo tree -p claudius-server -e normal,no-proc-macro
// --target T` is the resolver's own answer for what `cargo build --release -p
// claudius-server --target T` links: default features, no dev-dependencies,
// no build-dependencies, no other platform's crates (cargo metadata's
// resolve can't say this: it unifies features across the whole workspace).
// Also listed, in their own section: the procedural macros those crates use
// (in `-e normal` but not in the above, and a proc-macro package). They run
// inside the compiler, but the code they expand to is compiled in. Not
// listed: build-dependencies (`cc`, `pkg-config`, ...) and the proc macros'
// own dependencies (`syn`, `quote`, ...). They only run on the build
// machine and put none of their own code in the binary; the C that `cc`
// compiles belongs to the -sys crate (jemalloc, SQLite, ring), and that
// crate's files are listed. The workspace's own crates (Claudius itself) are
// not third-party.
//
// Which files. Every file in the crate's package (cargo's registry source)
// named LICENSE* / LICENCE* / COPYING* / COPYRIGHT* / NOTICE* / UNLICENSE*,
// or inside a LICENSES/ folder, at any depth (ring's BoringSSL and fiat
// notices, tikv-jemalloc-sys's jemalloc/COPYING), skipping tests/, benches/,
// examples/ and fuzz/ and source files (`license.rs`), plus the manifest's
// `license-file`. All of them are included, not only the chosen
// alternative's.
//
// Fails (exit 1, nothing written) when a crate has no licence expression,
// uses a licence this script doesn't classify, or ships no text for a
// licence that requires one in a binary distribution (NEEDS_TEXT: MIT,
// Apache-2.0, BSD, ISC, Unicode, OpenSSL, ...). An OR needs one satisfied
// alternative, an AND all of them; old-style `MIT/Apache-2.0` is an OR. A
// file counts for a licence when its text has that licence's wording
// (SIGNATURES), whatever its name. Justified exceptions go in the config's
// `allow` list, pinned to the crate's version, with the reason.
//
// Deterministic: crates sorted by name and version, files by path, texts
// numbered by first use, no dates and no absolute paths. Needs no compile:
// cargo metadata and cargo tree only (they may download crates the registry
// lacks; `cargo fetch --locked` first, or CARGO_NET_OFFLINE=true, to avoid).

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const NOTICES_FILE = "THIRD-PARTY-NOTICES.txt";
const STD_FILE = "rust-std-COPYRIGHT.html";
const RULE = "=".repeat(80);

// SPDX id -> whether a binary distribution must carry the licence's text.
// An id missing here fails the run: classify it before shipping it.
const NEEDS_TEXT = new Map([
  ["0BSD", false],
  ["Apache-2.0", true], // 4(a) a copy of the licence, 4(d) any NOTICE file
  ["BSD-2-Clause", true],
  ["BSD-3-Clause", true],
  ["BSL-1.0", false], // exempts "machine-executable object code"
  ["CC0-1.0", false],
  ["CDLA-Permissive-2.0", true],
  ["ISC", true],
  ["MIT", true],
  ["MIT-0", false],
  ["MPL-2.0", true],
  ["OpenSSL", true],
  ["Unicode-3.0", true],
  ["Unicode-DFS-2016", true],
  ["Unlicense", false],
  ["Zlib", false], // only source distributions must keep the notice
]);
// `<id> WITH <exception>` -> as NEEDS_TEXT. The LLVM exception waives 4(a),
// 4(b) and 4(d) for code compiled into an object form.
const NEEDS_TEXT_WITH = new Map([["Apache-2.0 WITH LLVM-exception", false]]);

// Wording that identifies a licence's text, matched case-insensitively on
// whitespace-collapsed text. Every pattern of an entry must match.
const SIGNATURES = [
  ["MIT", [/permission is hereby granted, free of charge, to any person obtaining a copy of this software/i]],
  ["Apache-2.0", [/apache license/i, /terms and conditions for use, reproduction, and distribution/i]],
  [
    "ISC",
    [
      /permission to use, copy, modify, and(\/or)? distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies/i,
    ],
  ],
  ["BSD-3-Clause", [/redistribution and use in source and binary forms, with or without modification, are permitted provided that/i, /neither the name|may not be used to endorse/i]],
  ["BSD-2-Clause", [/redistribution and use in source and binary forms, with or without modification, are permitted provided that/i]],
  ["OpenSSL", [/openssl project/i, /redistribution and use in source and binary forms/i]],
  ["Unicode-3.0", [/unicode license v3/i]],
  ["Unicode-DFS-2016", [/unicode, inc\. license agreement - data files and software/i]],
  ["MPL-2.0", [/mozilla public license,? (version|v\.?) ?2\.0/i]],
  ["CDLA-Permissive-2.0", [/community data license agreement - permissive - version 2\.0/i]],
  // Labels only: these need no text.
  ["Zlib", [/this software is provided 'as-is', without any express or implied warranty/i]],
  ["BSL-1.0", [/boost software license - version 1\.0/i]],
  ["Unlicense", [/this is free and unencumbered software released into the public domain/i]],
  ["CC0-1.0", [/cc0 1\.0 universal/i]],
];

const NAME_RE = /^(licen[cs]e|copying|copyright|notice|unlicense)/i;
const LICENSES_DIR_RE = /^licen[cs]es$/i;
const SKIP_DIRS = new Set([".git", ".github", "benches", "examples", "fuzz", "target", "tests"]);
const CODE_EXT = new Set(
  (
    "asm bash bat c cc cfg cjs cmake cpp css cxx gif go h hh hpp htm html ico in java jpeg jpg js json " +
    "lock m mjs mk mm pl png ps1 py rb rs s sh svg toml ts wasm xml yaml yml"
  ).split(" "),
);

class Failure extends Error {}

function byteCmp(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

// Numeric-aware, for ordering two versions of one crate.
function versionCmp(a, b) {
  const pa = a.split(/[.+-]/);
  const pb = b.split(/[.+-]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    if (pa[i] === undefined) return -1;
    if (pb[i] === undefined) return 1;
    if (/^\d+$/.test(pa[i]) && /^\d+$/.test(pb[i])) {
      const d = Number(pa[i]) - Number(pb[i]);
      if (d !== 0) return d;
    } else if (pa[i] !== pb[i]) {
      return byteCmp(pa[i], pb[i]);
    }
  }
  return 0;
}

function crateCmp(a, b) {
  return byteCmp(a.name, b.name) || versionCmp(a.version, b.version);
}

function parseArgs(argv) {
  const opts = {
    target: "",
    outDir: "",
    manifestPath: path.resolve(HERE, "..", "Cargo.toml"),
    package: "claudius-server",
    config: path.resolve(HERE, "third-party-notices.json"),
  };
  const flags = { "--target": "target", "--out-dir": "outDir", "--manifest-path": "manifestPath", "--package": "package", "--config": "config" };
  for (let i = 0; i < argv.length; i++) {
    const key = flags[argv[i]];
    if (!key || i + 1 >= argv.length) throw new Failure(`usage: third-party-notices.mjs --target <triple> --out-dir <dir> [--manifest-path <Cargo.toml>] [--package <name>] [--config <json>] (bad argument ${JSON.stringify(argv[i])})`);
    opts[key] = argv[++i];
  }
  if (!opts.target || !opts.outDir) throw new Failure("--target and --out-dir are required");
  return opts;
}

function run(cmd, args, cwd) {
  try {
    return execFileSync(cmd, args, { cwd, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] });
  } catch (err) {
    throw new Failure(`${cmd} ${args.join(" ")} failed: ${err.message.split("\n")[0]}`);
  }
}

function loadConfig(file) {
  const cfg = JSON.parse(fs.readFileSync(file, "utf8"));
  const allow = cfg.allow ?? [];
  const copy = cfg.copy ?? [];
  const notes = cfg.notes ?? {};
  for (const a of allow) {
    for (const k of ["crate", "version", "reason"]) {
      if (typeof a[k] !== "string" || !a[k]) throw new Failure(`${file}: every allow entry needs a "${k}"`);
    }
    if (a.text !== undefined && typeof a.text !== "string") throw new Failure(`${file}: allow "text" must be a path`);
  }
  for (const c of copy) {
    for (const k of ["crate", "file", "as", "about"]) {
      if (typeof c[k] !== "string" || !c[k]) throw new Failure(`${file}: every copy entry needs a "${k}"`);
    }
    if (c.as !== path.basename(c.as) || c.as === NOTICES_FILE || c.as === STD_FILE) throw new Failure(`${file}: copy "as" must be a plain, unused file name: ${c.as}`);
  }
  return { allow, copy, notes, file, dir: path.dirname(file) };
}

// One file's text: line endings and trailing spaces normalised, outer blank
// lines dropped. Null for binary or empty files.
function readText(file) {
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) return null;
  let s;
  try {
    s = new TextDecoder("utf-8", { fatal: true }).decode(buf);
  } catch {
    s = buf.toString("latin1");
  }
  if (s.charCodeAt(0) === 0xfeff) s = s.slice(1);
  const lines = s.split(/\r\n|\r|\n/).map((l) => l.replace(/\s+$/, ""));
  while (lines.length && lines[0] === "") lines.shift();
  while (lines.length && lines[lines.length - 1] === "") lines.pop();
  return lines.length ? lines.join("\n") : null;
}

// Matching ignores comment markers at line starts (untrusted's LICENSE.txt is
// a `//` comment block).
function licenceIds(text) {
  const flat = text
    .replace(/^[ \t]*(\/\/+|\/\*+|\*+\/?|#+)/gm, "")
    .replace(/\*+\/[ \t]*$/gm, "")
    .replace(/\s+/g, " ");
  const ids = SIGNATURES.filter(([, res]) => res.every((re) => re.test(flat))).map(([id]) => id);
  // A BSD-3-Clause text also has BSD-2-Clause's wording; it covers both.
  return ids.includes("BSD-3-Clause") ? [...ids, "BSD-2-Clause"].filter((id, i, all) => all.indexOf(id) === i) : ids;
}

function findLicenceFiles(root) {
  const found = [];
  const walk = (rel, inLicensesDir) => {
    const entries = fs.readdirSync(path.join(root, rel), { withFileTypes: true }).sort((a, b) => byteCmp(a.name, b.name));
    for (const e of entries) {
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) {
        if (!SKIP_DIRS.has(e.name)) walk(r, inLicensesDir || LICENSES_DIR_RE.test(e.name));
      } else if (e.isFile()) {
        const dot = e.name.lastIndexOf(".");
        const ext = dot > 0 ? e.name.slice(dot + 1).toLowerCase() : "";
        if (!CODE_EXT.has(ext) && (inLicensesDir || NAME_RE.test(e.name))) found.push(r);
      }
    }
  };
  walk("", false);
  return found;
}

// SPDX expression -> tree: { id } | { op: "AND" | "OR", items }.
function parseExpression(expr) {
  const tokens = [];
  const re = /\s*(\(|\)|\/|[A-Za-z0-9.+-]+)\s*/y;
  const s = expr.trim();
  while (re.lastIndex < s.length) {
    const at = re.lastIndex;
    const m = re.exec(s);
    if (!m) throw new Failure(`can't parse the licence expression ${JSON.stringify(expr)} at offset ${at}`);
    tokens.push(m[1]);
  }
  let pos = 0;
  const bad = () => new Failure(`can't parse the licence expression ${JSON.stringify(expr)}`);
  const isOp = (t, op) => typeof t === "string" && t.toUpperCase() === op;
  const isWord = (t) => typeof t === "string" && !["(", ")", "/"].includes(t) && !["AND", "OR", "WITH"].includes(t.toUpperCase());
  const atom = () => {
    const t = tokens[pos++];
    if (t === "(") {
      const e = or();
      if (tokens[pos++] !== ")") throw bad();
      return e;
    }
    if (!isWord(t)) throw bad();
    if (isOp(tokens[pos], "WITH")) {
      const exception = tokens[pos + 1];
      if (!isWord(exception)) throw bad();
      pos += 2;
      return { id: `${t} WITH ${exception}`, with: true };
    }
    return { id: t };
  };
  const and = () => {
    const items = [atom()];
    while (isOp(tokens[pos], "AND")) {
      pos++;
      items.push(atom());
    }
    return items.length === 1 ? items[0] : { op: "AND", items };
  };
  const or = () => {
    const items = [and()];
    while (isOp(tokens[pos], "OR") || tokens[pos] === "/") {
      pos++;
      items.push(and());
    }
    return items.length === 1 ? items[0] : { op: "OR", items };
  };
  const tree = or();
  if (pos !== tokens.length) throw bad();
  return tree;
}

// Whether `node` is satisfied by the licences `covered` has texts for; the
// reasons it isn't go to `problems`.
function satisfied(node, covered, problems) {
  if (node.op === "OR") {
    const why = [];
    const ok = node.items.map((n) => satisfied(n, covered, why)).some(Boolean);
    if (!ok) problems.push(...why);
    return ok;
  }
  if (node.op === "AND") return node.items.map((n) => satisfied(n, covered, problems)).every(Boolean);
  const needs = (node.with ? NEEDS_TEXT_WITH : NEEDS_TEXT).get(node.id);
  if (needs === undefined) {
    problems.push(`${node.id} isn't classified (add it to NEEDS_TEXT in third-party-notices.mjs once you know what a binary distribution owes it)`);
    return false;
  }
  if (!needs || covered.has(node.id)) return true;
  problems.push(`no file with ${node.id}'s text`);
  return false;
}

function treeKeys(out) {
  const keys = new Set();
  for (const line of out.split("\n")) {
    if (!line.trim()) continue;
    const m = /^(\S+) v(\S+)/.exec(line);
    if (!m) throw new Failure(`unexpected cargo tree line: ${JSON.stringify(line)}`);
    keys.add(`${m[1]} ${m[2]}`);
  }
  return keys;
}

// `text` filled to `width` columns; every line starts with `indent`, the
// first with `first`.
function wrap(text, width, first = "", indent = first) {
  const lines = [];
  let line = first;
  let empty = true;
  for (const w of text.split(" ").filter(Boolean)) {
    if (!empty && line.length + 1 + w.length > width) {
      lines.push(line);
      line = indent + w;
    } else {
      line = empty ? line + w : `${line} ${w}`;
    }
    empty = false;
  }
  if (!empty) lines.push(line);
  return lines.join("\n");
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const manifest = path.resolve(opts.manifestPath);
  const wsDir = path.dirname(manifest);
  const outDir = path.resolve(opts.outDir);
  const cfg = loadConfig(path.resolve(opts.config));
  const cargo = process.env.CARGO || "cargo";
  const errors = [];
  const warnings = [];

  const meta = JSON.parse(run(cargo, ["metadata", "--format-version", "1", "--locked", "--filter-platform", opts.target, "--manifest-path", manifest], wsDir));
  const members = new Set(meta.workspace_members);
  const byKey = new Map();
  for (const p of meta.packages) {
    const key = `${p.name} ${p.version}`;
    byKey.set(key, [...(byKey.get(key) ?? []), p]);
  }
  const lookup = (key) => {
    const found = byKey.get(key) ?? [];
    if (found.length !== 1) throw new Failure(`cargo tree lists ${key}, which cargo metadata has ${found.length} packages for`);
    return found[0];
  };
  const tree = (edges) =>
    treeKeys(run(cargo, ["tree", "--locked", "--manifest-path", manifest, "-p", opts.package, "-e", edges, "--target", opts.target, "--prefix", "none", "--format", "{p}"], wsDir));
  const linkedKeys = tree("normal,no-proc-macro");
  const normalKeys = tree("normal");

  const root = [...linkedKeys].map(lookup).find((p) => p.name === opts.package && members.has(p.id));
  if (!root) throw new Failure(`cargo tree for ${opts.package} doesn't list the package itself`);
  const isProcMacro = (p) => p.targets.some((t) => t.kind.includes("proc-macro"));
  const linked = [];
  const macros = [];
  const hostOnly = [];
  for (const key of linkedKeys) {
    const p = lookup(key);
    if (!members.has(p.id)) linked.push(p);
  }
  for (const key of normalKeys) {
    if (linkedKeys.has(key)) continue;
    const p = lookup(key);
    if (members.has(p.id)) continue;
    (isProcMacro(p) ? macros : hostOnly).push(p);
  }
  for (const list of [linked, macros, hostOnly]) list.sort(crateCmp);
  if (!linked.length) throw new Failure(`cargo tree lists no third-party crate for ${opts.package}`);

  const usedAllow = new Set();
  const allowed = [];
  const crates = [...linked, ...macros].map((p) => {
    const dir = path.dirname(p.manifest_path);
    const label = `${p.name} ${p.version}`;
    if (!fs.existsSync(p.manifest_path)) {
      errors.push(`${label}: no package source at ${dir} (run \`cargo fetch --locked\`)`);
      return { p, files: [] };
    }
    const rels = findLicenceFiles(dir);
    if (p.license_file) {
      const lf = path.resolve(dir, p.license_file);
      const rel = path.relative(dir, lf);
      if (!fs.existsSync(lf)) errors.push(`${label}: its license-file ${p.license_file} is missing`);
      else if (!rels.includes(rel)) rels.push(rel);
    }
    const files = [];
    for (const rel of rels) {
      const text = readText(path.join(dir, rel));
      if (text !== null) files.push({ rel, text, ids: licenceIds(text) });
    }
    const covered = new Set(files.flatMap((f) => f.ids));
    const problems = [];
    if (!p.license) {
      problems.push(`no licence expression in its Cargo.toml${p.license_file ? ` (only license-file = ${p.license_file})` : ""}`);
    } else {
      try {
        satisfied(parseExpression(p.license), covered, problems);
      } catch (err) {
        if (!(err instanceof Failure)) throw err;
        problems.push(err.message);
      }
    }
    const allow = cfg.allow.find((a) => a.crate === p.name && a.version === p.version);
    if (allow) usedAllow.add(allow);
    if (problems.length && allow) {
      allowed.push(`${label}: ${problems.join("; ")} -- allowed: ${allow.reason}`);
    } else if (problems.length) {
      const names = files.map((f) => f.rel).join(", ") || "none";
      errors.push(`${label} (${p.license ?? "no licence"}): ${problems.join("; ")}. Files: ${names}. Fix it, or add an allow entry with the reason to ${path.relative(process.cwd(), cfg.file)}`);
    } else if (allow) {
      warnings.push(`${label}: the allow entry isn't needed (the crate passes without it)`);
    }
    if (allow?.text) {
      const text = readText(path.resolve(cfg.dir, allow.text));
      if (text === null) errors.push(`${label}: the allow entry's text ${allow.text} is empty or binary`);
      else files.push({ rel: `supplied: ${path.basename(allow.text)}`, text, ids: licenceIds(text) });
    }
    return { p, files };
  });
  for (const a of cfg.allow) if (!usedAllow.has(a)) warnings.push(`allow entry ${a.crate} ${a.version} matches no crate for ${opts.target}`);
  for (const name of Object.keys(cfg.notes).sort(byteCmp)) {
    if (!crates.some((c) => c.p.name === name)) warnings.push(`note for ${name} matches no crate for ${opts.target}`);
  }

  const copies = [];
  for (const c of cfg.copy) {
    const crate = crates.find((x) => x.p.name === c.crate);
    if (!crate) {
      errors.push(`copy ${c.as}: ${c.crate} isn't compiled into ${opts.package} for ${opts.target}`);
      continue;
    }
    const dir = path.dirname(crate.p.manifest_path);
    const src = path.resolve(dir, c.file);
    if (!src.startsWith(dir + path.sep) || !fs.existsSync(src)) {
      errors.push(`copy ${c.as}: ${crate.p.name} ${crate.p.version} has no ${c.file}`);
      continue;
    }
    copies.push({ as: c.as, about: c.about, bytes: fs.readFileSync(src) });
  }

  const rustc = process.env.RUSTC || "rustc";
  const rustcVersion = run(rustc, ["-V"], wsDir).trim();
  const stdNotices = path.join(run(rustc, ["--print", "sysroot"], wsDir).trim(), "share", "doc", "rust", "COPYRIGHT-library.html");
  if (!fs.existsSync(stdNotices)) errors.push(`the toolchain has no ${stdNotices} (the standard library's notices; ${rustcVersion})`);

  const tag = process.env.GITHUB_ACTIONS === "true" ? "::warning::" : "warning: ";
  for (const w of warnings) console.error(`${tag}third-party-notices: ${w}`);
  if (errors.length) {
    const etag = process.env.GITHUB_ACTIONS === "true" ? "::error::" : "error: ";
    for (const e of errors) console.error(`${etag}third-party-notices: ${e}`);
    console.error(`third-party-notices: ${errors.length} error(s); nothing written`);
    return 1;
  }

  // Distinct texts, numbered by first use; whitespace-only differences merge.
  const blocks = new Map();
  for (const c of crates) {
    c.refs = [];
    for (const f of c.files) {
      const key = f.text.replace(/\s+/g, " ").trim();
      let b = blocks.get(key);
      if (!b) {
        b = { n: blocks.size + 1, text: f.text, ids: f.ids, uses: [] };
        blocks.set(key, b);
      }
      b.uses.push(`${c.p.name} ${c.p.version} (${f.rel})`);
      if (!c.refs.includes(b.n)) c.refs.push(b.n);
    }
    c.refs.sort((a, b) => a - b);
  }

  const nameWidth = Math.min(34, Math.max(...crates.map((c) => `${c.p.name} ${c.p.version}`.length)));
  const exprWidth = Math.min(26, Math.max(...crates.map((c) => (c.p.license ?? "").length)));
  const crateLine = (c) => {
    const nv = `${c.p.name} ${c.p.version}`;
    const refs = c.refs.length ? `texts ${c.refs.join(", ")}` : "no text";
    const line = `${nv.padEnd(nameWidth)}  ${(c.p.license ?? "(none)").padEnd(exprWidth)}  ${refs}`.trimEnd();
    const note = cfg.notes[c.p.name];
    return note ? `${line}\n${wrap(note, 80, "  ")}` : line;
  };
  const section = (title) => `${title}\n${"-".repeat(title.length)}`;
  const files = [
    `  ${NOTICES_FILE.padEnd(24)} this file`,
    ...copies.map((c) => `  ${c.as.padEnd(24)} ${c.about}`),
    `  ${STD_FILE.padEnd(24)} the Rust standard library's notices (${rustcVersion})`,
  ];
  const linkedCrates = crates.slice(0, linked.length);
  const macroCrates = crates.slice(linked.length);
  const out = [
    "THIRD-PARTY SOFTWARE NOTICES",
    "============================",
    "",
    `Binary: claudius (${root.name} ${root.version}, the Claudius Rust backend)`,
    `Target: ${opts.target}`,
    `Rust: ${rustcVersion}`,
    "",
    wrap(
      "This binary is built from Claudius's own code (MIT) and the third-party Rust crates listed below, " +
        "with their licences as SPDX expressions from each crate's Cargo.toml. After the lists comes the full " +
        "text of every licence, copyright and notice file those crates ship (identical texts once, with the " +
        "crates they apply to). Where a crate offers a choice of licences (OR), Claudius may use it under " +
        "any one of them; every text the crate ships is reproduced all the same. Generated by " +
        "rust/scripts/third-party-notices.mjs from rust/Cargo.lock; do not edit.",
      80,
    ),
    "",
    "Files in this folder:",
    ...files,
    "",
    section(`CRATES COMPILED INTO THE BINARY (${linkedCrates.length})`),
    "",
    ...linkedCrates.map(crateLine),
    "",
    section(`PROCEDURAL MACROS (${macroCrates.length})`),
    "",
    wrap("Compiler plugins the crates above use: they run on the build machine, and the code they expand to is compiled into the binary.", 80),
    "",
    ...macroCrates.map(crateLine),
    "",
    section(`LICENCE, COPYRIGHT AND NOTICE TEXTS (${blocks.size})`),
    "",
  ];
  for (const b of blocks.values()) {
    out.push(RULE, `[${b.n}] ${b.ids.join(", ") || "notice"}`, wrap(`Applies to: ${b.uses.join(", ")}`, 80, "", "  "), RULE, "", b.text, "");
  }
  const notices = out.join("\n");

  fs.mkdirSync(outDir, { recursive: true });
  fs.writeFileSync(path.join(outDir, NOTICES_FILE), notices);
  for (const c of copies) fs.writeFileSync(path.join(outDir, c.as), c.bytes);
  fs.copyFileSync(stdNotices, path.join(outDir, STD_FILE));

  const histogram = new Map();
  for (const c of crates) histogram.set(c.p.license ?? "(none)", (histogram.get(c.p.license ?? "(none)") ?? 0) + 1);
  const size = (f) => `${f} (${fs.statSync(path.join(outDir, f)).size} bytes)`;
  const fileCount = crates.reduce((n, c) => n + c.files.length, 0);
  console.error(
    [
      `third-party-notices: ${opts.target}: ${linked.length} linked crates + ${macros.length} proc macros; ${blocks.size} distinct texts from ${fileCount} files`,
      `  not listed (build-machine only, used by the proc macros): ${hostOnly.map((p) => `${p.name} ${p.version}`).join(", ") || "none"}`,
      ...allowed.map((a) => `  allowed: ${a}`),
      "  licence expressions:",
      ...[...histogram].sort((a, b) => b[1] - a[1] || byteCmp(a[0], b[0])).map(([expr, n]) => `  ${String(n).padStart(5)}  ${expr}`),
      `  wrote ${[NOTICES_FILE, ...copies.map((c) => c.as), STD_FILE].map(size).join(", ")} to ${outDir}`,
    ].join("\n"),
  );
  return 0;
}

try {
  process.exitCode = main();
} catch (err) {
  if (!(err instanceof Failure)) throw err;
  console.error(`${process.env.GITHUB_ACTIONS === "true" ? "::error::" : "error: "}third-party-notices: ${err.message}`);
  process.exitCode = 1;
}
