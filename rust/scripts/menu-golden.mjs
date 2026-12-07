#!/usr/bin/env node
// Golden fixture for the native app menu bar (U18a): electron/menu.ts's
// `installAppMenu`, run as written against a stub `electron` module that
// captures the template `Menu.buildFromTemplate` gets, and what each item's
// click does (the `menu:action` it sends, the URL it opens, the dialog it
// shows). Recorded for macOS and Linux (`process.platform` is read at call
// time), with no renderer accelerators (the shipped fallbacks) and with a
// synced remap, plus lib/client/useElectronMenuSync.ts's
// MENU_ACCELERATOR_ACTION_IDS and lib/client/shortcuts.ts's
// toElectronAccelerator over the registry defaults.
//
//   node rust/scripts/menu-golden.mjs     (node@22)
//
// Re-runs itself under `--experimental-transform-types` with HOME in a temp
// dir, twice; both recordings must agree byte for byte. The file is ASCII:
// every other character is a \u escape.
//
// Written to rust/app/crates/claudius-app/tests/fixtures/menu_golden.json
// and replayed by app/crates/claudius-app/tests/menu_bar.rs.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rustDir = resolve(here, "..");
const repo = resolve(rustDir, "..");
const out = join(rustDir, "app/crates/claudius-app/tests/fixtures/menu_golden.json");

if (!process.env.MENU_GOLDEN_CHILD) {
  const runs = [0, 1].map(() => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "menu-golden-")));
    try {
      const r = spawnSync(
        process.execPath,
        ["--experimental-transform-types", "--no-warnings", fileURLToPath(import.meta.url)],
        {
          cwd: repo,
          encoding: "utf8",
          maxBuffer: 1 << 26,
          env: { PATH: process.env.PATH, HOME: root, TZ: "UTC", MENU_GOLDEN_CHILD: root },
        },
      );
      if (r.status !== 0) {
        process.stderr.write(r.stderr);
        process.exit(r.status ?? 1);
      }
      return readFileSync(join(root, "out.json"), "utf8");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
  if (runs[0] !== runs[1]) throw new Error("the two recordings differ");
  writeFileSync(out, runs[0]);
  const fixture = JSON.parse(runs[0]);
  console.log(`wrote ${out.slice(repo.length + 1)} (stable): ${Object.keys(fixture).join(", ")}`);
  process.exit(0);
}

const ROOT_DIR = process.env.MENU_GOLDEN_CHILD;

// The stub `electron`: every call lands in `globalThis.__menuCalls`, and the
// template `Menu.buildFromTemplate` is given in `globalThis.__menuTemplate`.
const stub = `
const calls = { push: (c) => (globalThis.__menuCalls ??= []).push(c) };
const webContents = {
  send: (topic, action) => calls.push({ send: [topic, action] }),
  reload: () => calls.push({ webContents: "reload" }),
  reloadIgnoringCache: () => calls.push({ webContents: "reloadIgnoringCache" }),
  toggleDevTools: () => calls.push({ webContents: "toggleDevTools" }),
};
const win = { webContents };
export const app = {
  name: "Claudius",
  getVersion: () => "0.0.0",
  quit: () => calls.push({ app: "quit" }),
};
export const BrowserWindow = {
  getFocusedWindow: () => win,
  getAllWindows: () => [win],
};
export const dialog = {
  showMessageBox: async (opts) => {
    calls.push({ dialog: { type: opts.type, title: opts.title, message: opts.message, buttons: opts.buttons } });
    return { response: 0 };
  },
};
export const shell = {
  openExternal: async (url) => calls.push({ openExternal: url }),
};
export const Menu = {
  buildFromTemplate: (t) => { globalThis.__menuTemplate = t; return {}; },
  setApplicationMenu: () => {},
};
`;
const hook = `
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
const ROOT = ${JSON.stringify(pathToFileURL(repo + "/").href)};
const STUB = ${JSON.stringify(`data:text/javascript,${encodeURIComponent(stub)}`)};
export async function resolve(spec, ctx, next) {
  if (spec === "electron") return { url: STUB, shortCircuit: true };
  const s = spec.startsWith("@/") ? new URL(spec.slice(2), ROOT).href : spec;
  if ((s.startsWith(".") || s.startsWith("file:")) && ctx.parentURL) {
    const p = fileURLToPath(new URL(s, ctx.parentURL));
    if (!existsSync(p)) {
      for (const ext of [".ts", ".tsx", "/index.ts"]) {
        if (existsSync(p + ext)) return next(pathToFileURL(p + ext).href, ctx);
      }
    }
  }
  return next(s, ctx);
}`;
register(`data:text/javascript,${encodeURIComponent(hook)}`);

const menu = await import(join(repo, "electron/menu.ts"));
const ks = await import(join(repo, "lib/client/shortcuts.ts"));
const sync = await import(join(repo, "lib/client/useElectronMenuSync.ts"));

// A clock the recorder moves: each click starts well past the quit chord's
// window, and the chord's own steps set it.
let fakeNow = 1000000;
Date.now = () => fakeNow;

const realPlatform = process.platform;
function setPlatform(p) {
  Object.defineProperty(process, "platform", { value: p, configurable: true });
}

/** An item as the template has it, and what its click does. */
async function item(it) {
  const o = {};
  if (it.type) o.type = it.type;
  if (it.role) o.role = it.role;
  if (it.label !== undefined) o.label = it.label;
  if (it.accelerator !== undefined) o.accelerator = it.accelerator;
  if (it.registerAccelerator !== undefined) o.registerAccelerator = it.registerAccelerator;
  if (typeof it.click === "function") {
    globalThis.__menuCalls = [];
    fakeNow += 10000;
    await it.click();
    o.click = globalThis.__menuCalls;
  }
  if (Array.isArray(it.submenu)) {
    o.submenu = [];
    for (const s of it.submenu) o.submenu.push(await item(s));
  }
  return o;
}

async function record(platform, accelerators, opts) {
  setPlatform(platform);
  menu.installAppMenu(accelerators, opts);
  const template = globalThis.__menuTemplate;
  setPlatform(realPlatform);
  const outMenus = [];
  for (const m of template) outMenus.push(await item(m));
  return outMenus;
}

// A remap as the renderer syncs it: `toElectronAccelerator` of an override.
const remap = {
  "tab.new": ks.toElectronAccelerator({ mod: true, alt: false, shift: true, code: "KeyN" }),
  "nav.commandPalette": ks.toElectronAccelerator({ mod: true, alt: true, shift: false, code: "KeyP" }),
  "tab.next": ks.toElectronAccelerator({ mod: false, alt: true, shift: false, code: "BracketRight" }),
};

/** The quit chord (`handleQuitChord`): presses at the given offsets (ms)
 * after the first, and what each did. */
async function quitChord(offsets) {
  setPlatform("darwin");
  menu.installAppMenu(undefined, undefined);
  setPlatform(realPlatform);
  const quit = globalThis.__menuTemplate[0].submenu.find((i) => i.label === "Quit Claudius");
  fakeNow += 100000;
  const start = fakeNow;
  const steps = [];
  for (const at of offsets) {
    fakeNow = start + at;
    globalThis.__menuCalls = [];
    quit.click();
    steps.push({ at, did: globalThis.__menuCalls });
  }
  return steps;
}

const fixture = {
  mac: await record("darwin", undefined, undefined),
  linux: await record("linux", undefined, undefined),
  macRemapped: await record("darwin", remap, undefined),
  macDisplayOnly: await record("darwin", undefined, { registerAccelerators: false }),
  menuAcceleratorIds: [...sync.MENU_ACCELERATOR_ACTION_IDS],
  // What the renderer syncs with no overrides: each id's default binding as
  // an Electron accelerator (`null` when it has none).
  syncedDefaults: Object.fromEntries(
    sync.MENU_ACCELERATOR_ACTION_IDS.map((id) => [id, ks.toElectronAccelerator(ks.resolveBinding(id, {}))]),
  ),
  remap,
  quitChord: [
    await quitChord([0, 1000]),
    await quitChord([0, 2500]),
    await quitChord([0, 2501, 3000]),
    await quitChord([0, 2600, 9000]),
  ],
};

// ASCII only: every other character as a \u escape.
const json = JSON.stringify(fixture, null, 2).replace(
  /[\u007f-\uffff]/g,
  (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`,
);
writeFileSync(join(ROOT_DIR, "out.json"), `${json}\n`);
process.exit(0);
