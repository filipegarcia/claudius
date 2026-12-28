import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, test } from "vitest";
import { parse } from "yaml";

/**
 * electron-builder.yml packs only the packages the Electron main process
 * loads, by name. A package missing from that list would only fail in the
 * packaged app, so work the list out from the source here.
 */
const ROOT = path.resolve(__dirname, "../..");
const config = parse(readFileSync(path.join(ROOT, "electron-builder.yml"), "utf8")) as {
  files: string[];
};

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const full = path.join(dir, e.name);
    if (e.isDirectory()) return sources(full);
    return e.name.endsWith(".ts") ? [full] : [];
  });
}

/** The npm packages `electron/**` imports at runtime. */
function importedPackages(): string[] {
  const found = new Set<string>();
  for (const file of sources(path.join(ROOT, "electron"))) {
    const code = readFileSync(file, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");
    const re = /(?:^|\n)\s*(?:import|export)\s+(?!type\b)[^;]*?from\s+"([^"]+)"|(?:require|import)\(\s*"([^"]+)"\s*\)/g;
    for (const m of code.matchAll(re)) {
      const spec = m[1] ?? m[2];
      if (spec.startsWith(".") || spec.startsWith("node:") || spec === "electron") continue;
      found.add(spec.split("/").slice(0, spec.startsWith("@") ? 2 : 1).join("/"));
    }
  }
  return [...found].sort();
}

/** `names` and everything they depend on, as installed. */
function closure(names: string[]): string[] {
  const seen = new Set<string>();
  const all = new Set<string>();
  const visit = (name: string, from: string) => {
    let dir = from;
    let pkg = path.join(dir, "node_modules", name);
    while (!existsSync(path.join(pkg, "package.json"))) {
      const up = path.dirname(dir);
      if (up === dir) throw new Error(`${name} is not installed (needed by ${from})`);
      dir = up;
      pkg = path.join(dir, "node_modules", name);
    }
    if (seen.has(pkg)) return;
    seen.add(pkg);
    all.add(name);
    const json = JSON.parse(readFileSync(path.join(pkg, "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
    };
    for (const dep of Object.keys(json.dependencies ?? {})) visit(dep, pkg);
  };
  for (const n of names) visit(n, ROOT);
  return [...all].sort();
}

describe("electron-builder.yml packs what the main process loads", () => {
  test("the packed packages are the main process's imports and their dependencies", () => {
    expect(config.files).toContain("!node_modules/**/*");
    const rule = config.files.find((f) => f.startsWith("node_modules/{"));
    const packed = rule?.match(/^node_modules\/\{(.+)\}\/\*\*\/\*$/)?.[1].split(",") ?? [];
    expect([...packed].sort()).toEqual(closure(importedPackages()));
  });
});
