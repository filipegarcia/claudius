import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

/**
 * Where the running Claudius lives on disk. The updater always operates
 * against this directory — never against a workspace cwd.
 *
 * In practice this is `process.cwd()` because both the `claudius` launcher
 * and `bin/claudiusd` chdir into the install root before invoking Next.
 * Override with `CLAUDIUS_INSTALL_ROOT` for tests or unusual setups.
 */
export function installRoot(): string {
  const override = process.env.CLAUDIUS_INSTALL_ROOT;
  if (override && override.trim()) return override.trim();
  return process.cwd();
}

/** Path to the daemon PID file relative to the install root. */
export function daemonPidFile(): string {
  return join(installRoot(), ".claudius", "claudius.pid");
}

/** Path to the daemon log file. */
export function daemonLogFile(): string {
  return join(installRoot(), ".claudius", "logs", "claudius.log");
}

/** Path to the bundled claudiusd script. */
export function claudiusdPath(): string {
  return join(installRoot(), "bin", "claudiusd");
}

/**
 * Whether the daemon serves through the Rust front door that `claudiusd up`
 * builds from this checkout (`rust/target/release/claudius`), so an update
 * that changed its sources must rebuild it before the restart, or `up` does
 * it while the app is down. All of:
 *
 *   - claudiusd's state file (`<root>/.claudius/claudiusd.state`, there while
 *     a `make up` / `make run` daemon runs) says `BACKEND=rust`. Dev mode has
 *     none; `CLAUDIUS_BACKEND=ts` writes `ts`.
 *   - `CLAUDIUS_BACKEND` is unset, empty or `rust`, and `CLAUDIUS_RS_BIN` (a
 *     prebuilt binary, never built) is unset or empty: the env the restart's
 *     `up` inherits from us, read as claudiusd reads it.
 *
 * Whether the binary is actually stale, and where cargo is, is claudiusd's
 * call (`claudiusd build-rust`), so `up` and the updaters share one
 * definition of the build's inputs.
 *
 * The state file is read as claudiusd's `load_state` reads it (`while
 * IFS='=' read -r k v`): a regular file (through a symlink), `KEY=VALUE`
 * lines split at the first `=` (no trimming), a trailing `=` dropped, the
 * last `BACKEND` winning, and a final line without a newline ignored.
 */
export function daemonRunsRustFrontDoor(
  root: string,
  env: NodeJS.ProcessEnv = process.env,
): boolean {
  if ((env.CLAUDIUS_BACKEND || "rust") !== "rust") return false;
  if (env.CLAUDIUS_RS_BIN) return false;
  const statePath = join(root, ".claudius", "claudiusd.state");
  let text: string;
  try {
    if (!statSync(statePath).isFile()) return false;
    text = readFileSync(statePath, "utf8");
  } catch {
    return false;
  }
  let backend = "";
  const lines = text.split("\n");
  lines.pop(); // the text after the last newline: `read` skips it
  for (const line of lines) {
    const eq = line.indexOf("=");
    if ((eq < 0 ? line : line.slice(0, eq)) !== "BACKEND") continue;
    let value = eq < 0 ? "" : line.slice(eq + 1);
    // bash drops one trailing `=` only when the value has no other, but
    // the one value that can then read `rust` is `rust=`.
    if (value.endsWith("=")) value = value.slice(0, -1);
    backend = value;
  }
  return backend === "rust";
}

/**
 * Best-effort detection of how the user is running Claudius:
 *   - "daemon"  background process started via `make up` / `bin/claudiusd up`
 *               (PID file present and points at our process)
 *   - "dev"     foreground `bun run dev` / `claudius` launcher (no PID file)
 *   - "unknown" PID file present but stale or doesn't match us
 *
 * The distinction matters for restart: only the daemon mode can be
 * restarted in-place via `bin/claudiusd restart`. Dev mode would orphan the
 * user's terminal, so we surface a "please restart" notice instead.
 */
export function runtimeMode(): "daemon" | "dev" | "unknown" {
  const pidPath = daemonPidFile();
  if (!existsSync(pidPath)) return "dev";
  try {
    const raw = readFileSync(pidPath, "utf8").trim();
    const pid = Number(raw);
    if (!Number.isFinite(pid) || pid <= 0) return "unknown";
    if (pid === process.pid) return "daemon";
    // Different PID — could be a stale file from a prior run, or a sibling
    // daemon. Either way, we can still trigger `claudiusd restart` safely
    // because that script targets whatever the PID file points at.
    return "daemon";
  } catch {
    return "unknown";
  }
}
