/**
 * The self-updater prebuilds the Rust front door (N12a).
 *
 * Behind `bin/claudiusd up`, the Rust `claudius` binary
 * (`rust/target/release/claudius`) is the front door, and `up` rebuilds it
 * with cargo when it is missing or older than its sources. After a pull that
 * changed `rust/`, the update's restart would run that build with the app
 * down, for minutes. So the apply's build phase runs it first:
 * `claudiusd build-rust`, after `bun run build` and before the restart, but
 * only when the daemon runs the Rust front door (`daemonRunsRustFrontDoor`).
 * A failed cargo build is a recoverable `build` failure like `bun run
 * build`'s: no restart, the old binary keeps serving. So is a stale binary
 * with no cargo to rebuild it (N12c): `build-rust` exits with its own status
 * (RUST_FRONT_DOOR_STALE_EXIT) and the apply stops with an "install cargo or
 * set CLAUDIUS_RS_BIN" message instead of restarting into an `up` that would
 * stop on that binary and leave the app down.
 *
 * Covered here:
 *   - the gate, over claudiusd's state file and the env the restart inherits;
 *   - `claudiusd build-rust` itself (the real script, a fake cargo or none):
 *     the staleness inputs it shares with `up`, the cargo lookup, the
 *     failures, the stale-without-cargo status; `up`'s own no-cargo error;
 *   - the apply's order and failure handling, with git / settings / restart
 *     mocked and the build commands recorded (or, for the no-cargo cases,
 *     the real claudiusd run).
 *
 * The TS/Rust parity of the apply step is pinned by
 * `rust/scripts/updater-apply-golden.mjs` (the "front door" scenarios).
 */
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { spawn, spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// ---------------------------------------------------------------- mocks

type Call = { cmd: string; args: string[]; env: Partial<NodeJS.ProcessEnv> };
const calls: Call[] = [];
const events: string[] = [];
/**
 * What a spawned command does: an exit code and lines, a spawn error, or
 * `run`: really run it (cwd as given, `env` plus the apply's overrides).
 */
type Behaviour = { code: number; err?: string[] } | Error | { run: Record<string, string> };
let behave: (cmd: string, args: string[]) => Behaviour = () => ({ code: 0 });
const patches: Array<Record<string, unknown>> = [];
let updaterFile: { state: Record<string, unknown> } = { state: {} };

vi.mock("@/lib/server/updater/git", () => ({
  conflictedFiles: async () => [],
  hasConflicts: async () => false,
  hasUnmergedFiles: async () => false,
  headSha: async () => "a".repeat(40),
  isDirty: async () => false,
  pullFastForward: async () => {},
  stashPop: async () => ({ ok: true, output: "" }),
  stashPushIncludeUntracked: async () => ({ stashed: false }),
  UpdaterGitError: class extends Error {},
  spawnStreamed: async (
    cmd: string,
    args: string[],
    cwd: string,
    onLine: (line: string, stream: "out" | "err") => void,
    env: Partial<NodeJS.ProcessEnv> = {},
  ) => {
    calls.push({ cmd, args, env });
    events.push(`spawn ${cmd.split("/").pop()} ${args.join(" ")}`);
    const b = behave(cmd, args);
    if (b instanceof Error) throw b;
    if ("run" in b) {
      const childEnv: Record<string, string> = { ...b.run };
      for (const [k, v] of Object.entries(env)) {
        if (v === undefined) delete childEnv[k];
        else childEnv[k] = v;
      }
      const r = spawnSync(cmd, args, { cwd, encoding: "utf8", env: childEnv as NodeJS.ProcessEnv });
      for (const l of r.stdout.split("\n").slice(0, -1)) onLine(l, "out");
      for (const l of r.stderr.split("\n").slice(0, -1)) onLine(l, "err");
      return r.status ?? 1;
    }
    for (const l of b.err ?? []) onLine(l, "err");
    return b.code;
  },
}));
vi.mock("@/lib/server/updater/detect", () => ({
  checkForUpdates: async () => ({ kind: "up-to-date" }),
}));
vi.mock("@/lib/server/updater/settings", () => ({
  getUpdaterSettings: async () => ({ mode: "cc-merge", remote: "origin", branch: "main" }),
  readUpdaterFile: async () => updaterFile,
  patchUpdaterState: async (p: Record<string, unknown>) => {
    patches.push(p);
  },
  setUpdaterStatus: async () => {},
}));
vi.mock("@/lib/server/updater/restart", () => ({
  triggerRestart: async () => {
    events.push("restart");
    return { kind: "manual", mode: "dev", reason: "test" };
  },
}));

const { applyUpdate, envForRustBuild, RUST_FRONT_DOOR_STALE, RUST_FRONT_DOOR_STALE_EXIT } = await import(
  "@/lib/server/updater/apply"
);
const { daemonRunsRustFrontDoor } = await import("@/lib/server/updater/root");

// ---------------------------------------------------------------- helpers

const made: string[] = [];
function tmp(prefix: string): string {
  const d = mkdtempSync(join(tmpdir(), prefix));
  made.push(d);
  return d;
}
afterEach(() => {
  for (const d of made.splice(0)) rmSync(d, { recursive: true, force: true });
});

/** A root whose claudiusd state file holds `text` (null: none). */
function rootWithState(text: string | null): string {
  const root = tmp("claudius-frontdoor-");
  mkdirSync(join(root, ".claudius"), { recursive: true });
  if (text !== null) writeFileSync(join(root, ".claudius", "claudiusd.state"), text);
  return root;
}

const STATE =
  "MODE=up\nBACKEND=rust\nHOST=127.0.0.1\nPORT=3000\nNEXT_PORT=3001\nRS_BIN=/x/rust/target/release/claudius\n";

// ---------------------------------------------------------------- the gate

describe("daemonRunsRustFrontDoor", () => {
  const runs = (text: string, env: Record<string, string> = {}) =>
    daemonRunsRustFrontDoor(rootWithState(text), env as NodeJS.ProcessEnv);

  test("claudiusd's state file decides", () => {
    expect(runs(STATE)).toBe(true);
    expect(runs("MODE=up\nBACKEND=ts\nRS_BIN=-\n")).toBe(false);
    expect(daemonRunsRustFrontDoor(rootWithState(null), {} as NodeJS.ProcessEnv)).toBe(false);
    // A directory where the file goes is no state (`[ -f ]`).
    const dir = rootWithState(null);
    mkdirSync(join(dir, ".claudius", "claudiusd.state"));
    expect(daemonRunsRustFrontDoor(dir, {} as NodeJS.ProcessEnv)).toBe(false);
    // A symlink to one is followed.
    const link = rootWithState(null);
    writeFileSync(join(link, "real"), STATE);
    symlinkSync(join(link, "real"), join(link, ".claudius", "claudiusd.state"));
    expect(daemonRunsRustFrontDoor(link, {} as NodeJS.ProcessEnv)).toBe(true);
  });

  test("a FIFO where the file goes is no state, and isn't read", () => {
    const root = rootWithState(null);
    const fifo = join(root, ".claudius", "claudiusd.state");
    expect(spawnSync("mkfifo", [fifo]).status).toBe(0);
    // A writer, so a read would get `BACKEND=rust` instead of blocking.
    const writer = spawn("/bin/sh", ["-c", 'printf "BACKEND=rust\\n" > "$1"', "x", fifo], { stdio: "ignore" });
    try {
      expect(daemonRunsRustFrontDoor(root, {} as NodeJS.ProcessEnv)).toBe(false);
    } finally {
      writer.kill("SIGKILL");
    }
  });

  test("the env the restart's `up` inherits", () => {
    expect(runs(STATE, { CLAUDIUS_BACKEND: "rust" })).toBe(true);
    expect(runs(STATE, { CLAUDIUS_BACKEND: "" })).toBe(true);
    expect(runs(STATE, { CLAUDIUS_BACKEND: "ts" })).toBe(false);
    // claudiusd refuses anything else, so nothing would be built.
    expect(runs(STATE, { CLAUDIUS_BACKEND: "Rust" })).toBe(false);
    expect(runs(STATE, { CLAUDIUS_BACKEND: " rust" })).toBe(false);
    // A prebuilt binary is never built.
    expect(runs(STATE, { CLAUDIUS_RS_BIN: "/opt/claudius" })).toBe(false);
    expect(runs(STATE, { CLAUDIUS_RS_BIN: "" })).toBe(true);
  });

  test("defaults to this process's env", () => {
    const saved = { b: process.env.CLAUDIUS_BACKEND, r: process.env.CLAUDIUS_RS_BIN };
    try {
      delete process.env.CLAUDIUS_BACKEND;
      process.env.CLAUDIUS_RS_BIN = "/opt/claudius";
      expect(daemonRunsRustFrontDoor(rootWithState(STATE))).toBe(false);
      delete process.env.CLAUDIUS_RS_BIN;
      expect(daemonRunsRustFrontDoor(rootWithState(STATE))).toBe(true);
    } finally {
      if (saved.b === undefined) delete process.env.CLAUDIUS_BACKEND;
      else process.env.CLAUDIUS_BACKEND = saved.b;
      if (saved.r === undefined) delete process.env.CLAUDIUS_RS_BIN;
      else process.env.CLAUDIUS_RS_BIN = saved.r;
    }
  });

  // Each line as bash 3.2's `while IFS='=' read -r k v` reads it (checked
  // against /bin/bash below).
  const LINES: Array<[string, boolean]> = [
    ["BACKEND=ts\nBACKEND=rust\n", true],
    ["BACKEND=rust\nBACKEND=ts\n", false],
    ["BACKEND=rust\nBACKEND\n", false],
    ["BACKEND=rust\nBACKEND=\n", false],
    ["MODE=up\nBACKEND=rust", false],
    ["BACKEND=rust\nMODE=up", true],
    ["BACKEND=rust=\n", true],
    ["BACKEND=rust==\n", false],
    ["BACKEND=ru=st=\n", false],
    ["BACKEND==rust\n", false],
    ["BACKEND=rust\r\n", false],
    [" BACKEND=rust\n", false],
    ["BACKEND=rust \n", false],
    ["backend=rust\n", false],
  ];
  test.each(LINES)("state %j", (text, want) => {
    expect(runs(text)).toBe(want);
  });
  test("the line cases match bash's read", () => {
    for (const [text, want] of LINES) {
      const root = rootWithState(text);
      const r = spawnSync(
        "/bin/bash",
        ["-c", 'B=""; while IFS="=" read -r k v; do case "$k" in BACKEND) B="$v";; esac; done < "$1"; [ "$B" = rust ]', "x", join(root, ".claudius", "claudiusd.state")],
      );
      expect([text, r.status === 0]).toEqual([text, want]);
    }
  });
});

test("envForRustBuild only scrubs the Next leaks", () => {
  expect(envForRustBuild()).toStrictEqual({
    __NEXT_PRIVATE_STANDALONE_CONFIG: undefined,
    __NEXT_PRIVATE_ORIGIN: undefined,
    TURBOPACK: undefined,
    NEXT_DEPLOYMENT_ID: undefined,
  });
  expect("NODE_ENV" in envForRustBuild()).toBe(false);
});

// ---------------------------------------------------------------- claudiusd build-rust

const CLAUDIUSD = fileURLToPath(new URL("../../bin/claudiusd", import.meta.url));

/** A checkout with claudiusd, the binary's inputs and a fake cargo dir. */
function checkout(): { root: string; home: string; fakebin: string } {
  const root = tmp("claudius-buildrust-");
  const file = (rel: string, text = "x\n") => {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), text);
  };
  mkdirSync(join(root, "bin"));
  copyFileSync(CLAUDIUSD, join(root, "bin", "claudiusd"));
  chmodSync(join(root, "bin", "claudiusd"), 0o755);
  for (const rel of [
    "rust/Cargo.toml",
    "rust/Cargo.lock",
    "rust/crates/claudius-server/src/main.rs",
    "rust/crates/claudius-server/tests/t.rs",
    "rust/crates/claudius-server/benches/b.rs",
    "rust/crates/claudius-server/examples/e.rs",
    "rust/app/src/main.rs",
    "package.json",
    "lib/server/litellm-prices.json",
    "lib/server/other.ts",
  ]) {
    file(rel);
  }
  const home = join(root, "home");
  mkdirSync(home);
  const fakebin = join(root, "fakebin");
  mkdirSync(fakebin);
  return { root, home, fakebin };
}

/** A fake cargo: logs cwd, argv and CARGO_TARGET_DIR, then does `body`. */
function fakeCargo(dir: string, body: string): void {
  mkdirSync(dir, { recursive: true });
  writeFileSync(
    join(dir, "cargo"),
    [
      "#!/bin/sh",
      'printf \'%s|%s|%s\\n\' "$(pwd -P)" "$*" "$CARGO_TARGET_DIR" >> "$FAKE_CARGO_LOG"',
      "echo '   Compiling claudius-server v0.1.0' >&2",
      body,
      "",
    ].join("\n"),
  );
  chmodSync(join(dir, "cargo"), 0o755);
}
const MAKE_BIN = 'mkdir -p "$CARGO_TARGET_DIR/release" && printf bin > "$CARGO_TARGET_DIR/release/claudius" && chmod 755 "$CARGO_TARGET_DIR/release/claudius"';

function buildRust(c: { root: string; home: string; fakebin: string }, env: Record<string, string> = {}) {
  const log = join(c.root, "cargo.log");
  const childEnv: Record<string, string> = {
    PATH: `${c.fakebin}:/usr/bin:/bin:/usr/sbin:/sbin`,
    HOME: c.home,
    FAKE_CARGO_LOG: log,
    ...env,
  };
  const r = spawnSync(join(c.root, "bin", "claudiusd"), ["build-rust"], {
    cwd: c.root,
    encoding: "utf8",
    env: childEnv as NodeJS.ProcessEnv,
  });
  const cargo = existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [];
  rmSync(log, { force: true });
  return { code: r.status, out: r.stdout, err: r.stderr, cargo };
}

const bin = (root: string) => join(root, "rust", "target", "release", "claudius");
/** Every input an hour old, the binary (if any) now. */
function age(root: string, rels: string[]): void {
  const old = new Date(Date.now() - 3600_000);
  for (const rel of rels) utimesSync(join(root, rel), old, old);
}
const INPUTS = [
  "rust/Cargo.toml",
  "rust/Cargo.lock",
  "rust/crates/claudius-server/src/main.rs",
  "rust/crates/claudius-server/tests/t.rs",
  "rust/crates/claudius-server/benches/b.rs",
  "rust/crates/claudius-server/examples/e.rs",
  "rust/app/src/main.rs",
  "package.json",
  "lib/server/litellm-prices.json",
  "lib/server/other.ts",
];

describe("claudiusd build-rust", () => {
  test("no binary yet: cargo builds it in rust/, into rust/target", () => {
    const c = checkout();
    fakeCargo(c.fakebin, MAKE_BIN);
    const r = buildRust(c);
    expect(r.code).toBe(0);
    expect(r.out).toContain(
      "No release build of the Rust front door yet — running `cargo build --release -p claudius-server` (the first build takes a few minutes)",
    );
    expect(r.out).toContain("rust build complete");
    expect(r.err).toContain("Compiling claudius-server");
    expect(r.cargo).toEqual([`${realRoot(c.root)}/rust|build --release -p claudius-server|${c.root}/rust/target`]);
    expect(existsSync(bin(c.root))).toBe(true);
  });

  test("a current binary: nothing to do", () => {
    const c = checkout();
    fakeCargo(c.fakebin, MAKE_BIN);
    expect(buildRust(c).code).toBe(0);
    age(c.root, INPUTS);
    const r = buildRust(c);
    expect(r.code).toBe(0);
    expect(r.cargo).toEqual([]);
    expect(r.out).toContain("the Rust front door is up to date (rust/target/release/claudius)");
  });

  test.each([
    ["rust/Cargo.toml", true],
    ["rust/Cargo.lock", true],
    ["rust/crates/claudius-server/src/main.rs", true],
    ["package.json", true],
    ["lib/server/litellm-prices.json", true],
    // Not inputs: tests, benches, examples, the GUI workspace, other TS.
    ["rust/crates/claudius-server/tests/t.rs", false],
    ["rust/crates/claudius-server/benches/b.rs", false],
    ["rust/crates/claudius-server/examples/e.rs", false],
    ["rust/app/src/main.rs", false],
    ["lib/server/other.ts", false],
  ])("%s newer than the binary: rebuilt %s", (rel, rebuilt) => {
    const c = checkout();
    fakeCargo(c.fakebin, MAKE_BIN);
    expect(buildRust(c).code).toBe(0);
    age(c.root, INPUTS.filter((i) => i !== rel));
    // The binary an hour old too, the one input newer.
    const older = new Date(Date.now() - 1800_000);
    age(c.root, ["rust/target/release/claudius"]);
    utimesSync(join(c.root, rel), older, older);
    const r = buildRust(c);
    expect(r.code).toBe(0);
    expect(r.cargo.length).toBe(rebuilt ? 1 : 0);
    if (rebuilt) {
      expect(r.out).toContain(`Rust sources changed since the last build (${rel}) — running \`cargo build --release -p claudius-server\`\n`);
    }
  });

  test("a build with nothing to do still marks the binary current", () => {
    const c = checkout();
    fakeCargo(c.fakebin, MAKE_BIN);
    expect(buildRust(c).code).toBe(0);
    age(c.root, INPUTS);
    age(c.root, ["rust/target/release/claudius"]);
    const newer = new Date(Date.now() - 1800_000);
    utimesSync(join(c.root, "package.json"), newer, newer);
    // This cargo leaves the binary alone.
    fakeCargo(c.fakebin, ":");
    expect(buildRust(c).cargo.length).toBe(1);
    expect(statSync(bin(c.root)).mtimeMs).toBeGreaterThan(newer.getTime());
    expect(buildRust(c).cargo).toEqual([]);
  });

  test("cargo fails: exit 1, cargo's errors on stderr", () => {
    const c = checkout();
    fakeCargo(c.fakebin, "echo 'error[E0425]: cannot find value' >&2; exit 101");
    const r = buildRust(c);
    expect(r.code).toBe(1);
    expect(r.err).toContain("error[E0425]: cannot find value");
    expect(r.err).toContain("cargo build failed — fix the errors above and re-run");
    expect(existsSync(bin(c.root))).toBe(false);
  });

  test("cargo succeeds without a binary: exit 1", () => {
    const c = checkout();
    fakeCargo(c.fakebin, ":");
    const r = buildRust(c);
    expect(r.code).toBe(1);
    expect(r.err).toContain(`cargo build finished but ${c.root}/rust/target/release/claudius is missing`);
  });

  test("no cargo and no binary: stale, the stale status and one stderr line", () => {
    const c = checkout();
    const r = buildRust(c);
    expect(r.code).toBe(RUST_FRONT_DOOR_STALE_EXIT);
    expect(r.out).toBe("");
    expect(r.err).toBe(
      "✗ No release build of the Rust front door yet, and cargo isn't installed to rebuild it — `claudiusd up` can't start the Rust front door until it is: get cargo from https://rustup.rs, point CLAUDIUS_RS_BIN at a built claudius, or run Next alone with CLAUDIUS_BACKEND=ts\n",
    );
    expect(existsSync(bin(c.root))).toBe(false);
  });

  test("no cargo and a stale binary: the stale status, the binary untouched", () => {
    const c = staleWithoutCargo();
    const before = statSync(bin(c.root)).mtimeMs;
    const r = buildRust(c);
    expect(r.code).toBe(RUST_FRONT_DOOR_STALE_EXIT);
    expect(r.out).toBe("");
    expect(r.err).toBe(
      `✗ ${STALE_WHY}, and cargo isn't installed to rebuild it — \`claudiusd up\` can't start the Rust front door until it is: get cargo from https://rustup.rs, point CLAUDIUS_RS_BIN at a built claudius, or run Next alone with CLAUDIUS_BACKEND=ts\n`,
    );
    expect(statSync(bin(c.root)).mtimeMs).toBe(before);
    expect(readFileSync(bin(c.root), "utf8")).toBe("bin");
  });

  test("no cargo and a current binary: nothing to build, exit 0", () => {
    const c = currentWithoutCargo();
    const r = buildRust(c);
    expect([r.code, r.err]).toEqual([0, ""]);
    expect(r.out).toBe("✓ the Rust front door is up to date (rust/target/release/claudius)\n");
  });

  test("the stale status is build-rust's alone: `up` keeps its exit 1 and its own error", () => {
    const c = staleWithoutCargo();
    // A stub Next (no bun needed) on a port nothing listens on; `up` stops
    // at the binary before either matters.
    const env: Record<string, string> = {
      PATH: "/usr/bin:/bin:/usr/sbin:/sbin",
      HOME: c.home,
      PORT: "1",
      CLAUDIUS_NEXT_CMD: "exit 3",
    };
    const r = spawnSync(join(c.root, "bin", "claudiusd"), ["up"], {
      cwd: c.root,
      encoding: "utf8",
      env: env as NodeJS.ProcessEnv,
    });
    expect(r.status).toBe(1);
    expect(r.stdout).toBe("");
    expect(r.stderr).toBe(
      `✗ ${STALE_WHY}, and cargo isn't installed — get it from https://rustup.rs, point CLAUDIUS_RS_BIN at a built claudius, or run Next alone with CLAUDIUS_BACKEND=ts\n`,
    );
    // Nothing started, nothing recorded.
    expect(existsSync(join(c.root, ".claudius", "claudiusd.state"))).toBe(false);
    expect(existsSync(join(c.root, ".claudius", "logs"))).toBe(false);
  });

  test("cargo only in ~/.cargo/bin (a daemon's PATH has none): found", () => {
    const c = checkout();
    fakeCargo(join(c.home, ".cargo", "bin"), MAKE_BIN);
    const r = buildRust(c);
    expect(r.code).toBe(0);
    expect(r.cargo.length).toBe(1);
    expect(r.out).toContain("rust build complete");
  });

  test("CLAUDIUS_BACKEND=ts or a CLAUDIUS_RS_BIN: nothing to build", () => {
    const c = checkout();
    fakeCargo(c.fakebin, MAKE_BIN);
    const ts = buildRust(c, { CLAUDIUS_BACKEND: "ts" });
    expect([ts.code, ts.cargo]).toEqual([0, []]);
    expect(ts.out).toContain("CLAUDIUS_BACKEND=ts — no Rust front door to build");
    const pre = buildRust(c, { CLAUDIUS_RS_BIN: "/opt/claudius" });
    expect([pre.code, pre.cargo]).toEqual([0, []]);
    expect(pre.out).toContain("CLAUDIUS_RS_BIN is set");
    const bad = buildRust(c, { CLAUDIUS_BACKEND: "go" });
    expect([bad.code, bad.cargo]).toEqual([1, []]);
    expect(bad.err).toContain("CLAUDIUS_BACKEND must be rust or ts (got 'go')");
    // Empty is the default.
    expect(buildRust(c, { CLAUDIUS_BACKEND: "", CLAUDIUS_RS_BIN: "" }).cargo.length).toBe(1);
  });
});

const STALE_WHY = "Rust sources changed since the last build (rust/crates/claudius-server/src/main.rs)";

/** A checkout whose binary got built, then cargo went away. */
function builtWithoutCargo(): { root: string; home: string; fakebin: string } {
  const c = checkout();
  fakeCargo(c.fakebin, MAKE_BIN);
  expect(buildRust(c).code).toBe(0);
  rmSync(join(c.fakebin, "cargo"));
  age(c.root, INPUTS);
  return c;
}
/** ... and a source changed since. */
function staleWithoutCargo(): { root: string; home: string; fakebin: string } {
  const c = builtWithoutCargo();
  age(c.root, ["rust/target/release/claudius"]);
  const newer = new Date(Date.now() - 1800_000);
  utimesSync(join(c.root, "rust/crates/claudius-server/src/main.rs"), newer, newer);
  return c;
}
/** ... or nothing changed. */
function currentWithoutCargo(): { root: string; home: string; fakebin: string } {
  return builtWithoutCargo();
}

function realRoot(p: string): string {
  return spawnSync("/bin/sh", ["-c", 'cd "$1" && pwd -P', "x", p], { encoding: "utf8" }).stdout.trim();
}

// ---------------------------------------------------------------- the apply

describe("apply: the Rust front door in the build phase", () => {
  let root: string;
  const saved: Record<string, string | undefined> = {};
  const KEYS = ["CLAUDIUS_INSTALL_ROOT", "CLAUDIUS_BACKEND", "CLAUDIUS_RS_BIN"];

  beforeEach(() => {
    for (const k of KEYS) saved[k] = process.env[k];
    root = rootWithState(STATE);
    process.env.CLAUDIUS_INSTALL_ROOT = root;
    delete process.env.CLAUDIUS_BACKEND;
    delete process.env.CLAUDIUS_RS_BIN;
    calls.length = 0;
    events.length = 0;
    patches.length = 0;
    behave = () => ({ code: 0 });
    // An unfinished update to resume: no pull, straight to install/build.
    updaterFile = { state: { recovery: { phase: "build", fromSha: "b".repeat(40) } } };
  });
  afterEach(() => {
    for (const k of KEYS) {
      if (saved[k] === undefined) delete process.env[k];
      else process.env[k] = saved[k];
    }
  });

  const claudiusd = () => join(root, "bin", "claudiusd");
  const log = () => readFileSync(join(root, ".claudius", "logs", "updater.log"), "utf8");

  test("after bun run build, before the restart", async () => {
    const out = await applyUpdate();
    expect(out.kind).toBe("applied");
    expect(events).toEqual([
      "spawn git diff --name-only " + "b".repeat(40) + " HEAD -- bun.lock bun.lockb patches",
      "spawn bun install --ignore-scripts",
      "spawn bun run build",
      "spawn claudiusd build-rust",
      "restart",
    ]);
    const call = calls.find((c) => c.cmd === claudiusd());
    expect(call?.args).toEqual(["build-rust"]);
    expect(call?.env).toStrictEqual(envForRustBuild());
    expect(patches.at(-1)).toMatchObject({ recovery: undefined, status: { kind: "restarting" } });
  });

  test("a failed cargo build is a recoverable build failure: no restart", async () => {
    behave = (cmd) =>
      cmd === claudiusd()
        ? { code: 1, err: ["   Compiling claudius-server v0.1.0", "error[E0308]: mismatched types", "✗ cargo build failed — fix the errors above and re-run"] }
        : { code: 0 };
    const out = await applyUpdate();
    const message = `${claudiusd()} build-rust exited with code 1\n   Compiling claudius-server v0.1.0\nerror[E0308]: mismatched types\n✗ cargo build failed — fix the errors above and re-run`;
    expect(out).toEqual({ kind: "error", phase: "build", message });
    expect(events.at(-1)).toBe("spawn claudiusd build-rust");
    expect(events).not.toContain("restart");
    expect(patches.at(-1)).toMatchObject({
      lastError: `build: ${message}`,
      recovery: { phase: "build", fromSha: "b".repeat(40), toSha: "a".repeat(40), detail: message },
      status: { kind: "idle" },
    });
    expect(log()).toContain(`apply failed in build: ${claudiusd()} build-rust exited with code 1\n`);
    expect(log()).toContain(`build failed — recoverable, tree left at aaaaaaa\n`);
    expect(log()).toContain("[build/err] error[E0308]: mismatched types\n");
  });

  test("claudiusd that can't start: a build failure, without bun's hint", async () => {
    behave = (cmd) => (cmd === claudiusd() ? new Error(`spawn ${cmd} ENOENT`) : { code: 0 });
    const out = await applyUpdate();
    expect(out).toEqual({ kind: "error", phase: "build", message: `spawn ${claudiusd()} ENOENT` });
    expect(events).not.toContain("restart");
  });

  const STALE_ERR = `✗ ${STALE_WHY}, and cargo isn't installed to rebuild it — \`claudiusd up\` can't start the Rust front door until it is: get cargo from https://rustup.rs, point CLAUDIUS_RS_BIN at a built claudius, or run Next alone with CLAUDIUS_BACKEND=ts`;

  test("the stale-without-cargo message says what to do", () => {
    expect(RUST_FRONT_DOOR_STALE_EXIT).toBe(75);
    expect(RUST_FRONT_DOOR_STALE).toBe(
      "the Rust front door is out of date and cargo isn't installed to rebuild it — not restarting into a server that can't start (the running one keeps serving). Install cargo (https://rustup.rs) and retry the update, or set CLAUDIUS_RS_BIN to a built claudius and run `bin/claudiusd restart`",
    );
  });

  test("stale without cargo: a recoverable build failure with its own message, no restart", async () => {
    behave = (cmd) => (cmd === claudiusd() ? { code: RUST_FRONT_DOOR_STALE_EXIT, err: [STALE_ERR] } : { code: 0 });
    const out = await applyUpdate();
    const message = `${RUST_FRONT_DOOR_STALE}\n${STALE_ERR}`;
    expect(out).toEqual({ kind: "error", phase: "build", message });
    expect(events.at(-1)).toBe("spawn claudiusd build-rust");
    expect(events).not.toContain("restart");
    expect(patches.at(-1)).toStrictEqual({
      lastError: `build: ${message}`,
      recovery: { phase: "build", fromSha: "b".repeat(40), toSha: "a".repeat(40), detail: message, detectedAt: expect.any(Number) },
      status: { kind: "idle" },
    });
    expect(patches.some((p) => (p.status as { kind?: string } | undefined)?.kind === "restarting")).toBe(false);
    expect(log()).toContain(`apply failed in build: ${RUST_FRONT_DOOR_STALE}\n${STALE_ERR}\n`);
    expect(log()).toContain(`build failed — recoverable, tree left at aaaaaaa\n`);
  });

  test.each([
    ["build-rust, another status", (cmd: string) => cmd.endsWith("/claudiusd"), 74],
    ["build-rust, 1", (cmd: string) => cmd.endsWith("/claudiusd"), 1],
    ["bun run build, the stale status", (cmd: string) => cmd === "bun", RUST_FRONT_DOOR_STALE_EXIT],
  ])("%s: the plain `exited with code` message", async (_label, which, code) => {
    behave = (cmd, args) => (which(cmd) && args[0] !== "install" ? { code, err: ["boom"] } : { code: 0 });
    const out = await applyUpdate();
    const cmd = which("bun") ? "bun run build" : `${claudiusd()} build-rust`;
    expect(out).toEqual({ kind: "error", phase: "build", message: `${cmd} exited with code ${code}\nboom` });
    expect(events).not.toContain("restart");
  });

  test("a failed bun build stops before cargo", async () => {
    behave = (cmd, args) => (cmd === "bun" && args[0] === "run" ? { code: 2 } : { code: 0 });
    const out = await applyUpdate();
    expect(out).toMatchObject({ kind: "error", phase: "build", message: "bun run build exited with code 2" });
    expect(calls.some((c) => c.cmd === claudiusd())).toBe(false);
  });

  /** The apply's root as a checkout (the real claudiusd) the daemon runs from. */
  function useCheckout(c: { root: string; home: string; fakebin: string }) {
    mkdirSync(join(c.root, ".claudius"), { recursive: true });
    writeFileSync(join(c.root, ".claudius", "claudiusd.state"), STATE);
    process.env.CLAUDIUS_INSTALL_ROOT = c.root;
    root = c.root;
    const env = { PATH: `${c.fakebin}:/usr/bin:/bin:/usr/sbin:/sbin`, HOME: c.home, FAKE_CARGO_LOG: join(c.root, "cargo.log") };
    behave = (cmd) => (cmd === claudiusd() ? { run: env } : { code: 0 });
  }

  test("the real claudiusd, stale without cargo: no restart; with cargo, the resume builds and restarts", async () => {
    const c = staleWithoutCargo();
    useCheckout(c);
    const first = await applyUpdate();
    const message = `${RUST_FRONT_DOOR_STALE}\n${STALE_ERR}`;
    expect(first).toEqual({ kind: "error", phase: "build", message });
    expect(events).not.toContain("restart");
    expect(patches.at(-1)).toMatchObject({ recovery: { phase: "build", detail: message }, status: { kind: "idle" } });
    expect(readFileSync(bin(c.root), "utf8")).toBe("bin");
    // cargo installed (where a daemon's PATH finds it): the resume runs
    // build-rust again, builds, then restarts.
    fakeCargo(join(c.home, ".cargo", "bin"), 'printf new > "$CARGO_TARGET_DIR/release/claudius"');
    events.length = 0;
    const second = await applyUpdate();
    expect(second.kind).toBe("applied");
    expect(events.slice(-2)).toEqual(["spawn claudiusd build-rust", "restart"]);
    expect(readFileSync(bin(c.root), "utf8")).toBe("new");
    expect(readFileSync(join(c.root, "cargo.log"), "utf8")).toBe(
      `${realRoot(c.root)}/rust|build --release -p claudius-server|${c.root}/rust/target\n`,
    );
  });

  test("the real claudiusd, a current binary without cargo: the restart", async () => {
    const c = currentWithoutCargo();
    useCheckout(c);
    const out = await applyUpdate();
    expect(out.kind).toBe("applied");
    expect(events.slice(-2)).toEqual(["spawn claudiusd build-rust", "restart"]);
    expect(log()).toContain("[build/out] ✓ the Rust front door is up to date (rust/target/release/claudius)\n");
    expect(existsSync(join(c.root, "cargo.log"))).toBe(false);
  });

  test.each([
    ["the daemon runs ts", () => writeFileSync(join(root, ".claudius", "claudiusd.state"), "MODE=up\nBACKEND=ts\n")],
    ["no daemon (dev)", () => rmSync(join(root, ".claudius", "claudiusd.state"))],
    ["CLAUDIUS_BACKEND=ts", () => void (process.env.CLAUDIUS_BACKEND = "ts")],
    ["a prebuilt CLAUDIUS_RS_BIN", () => void (process.env.CLAUDIUS_RS_BIN = "/opt/claudius")],
  ])("%s: no Rust build", async (_label, setup) => {
    setup();
    const out = await applyUpdate();
    expect(out.kind).toBe("applied");
    expect(calls.some((c) => c.cmd === claudiusd())).toBe(false);
    expect(events.at(-1)).toBe("restart");
  });
});
