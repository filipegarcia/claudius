# Claudius (Rust)

A Rust port of Claudius, in progress. The goal is full parity and, eventually,
a pure-Rust app. The backend comes first; see **[PORT_PLAN.md](PORT_PLAN.md)**
for the strategy, module map, status and known gaps.

Today `claudius` is an HTTP front door. It runs Claude Code sessions natively
in Rust (it spawns the `claude` CLI and speaks the Agent SDK control protocol
directly; there is no Node SDK in the loop). It answers every `app/api/**`
route itself ([ROUTES.md](ROUTES.md)). The React UI (pages, assets, the HMR
socket) is proxied to the existing Next.js app, or served from a static
export with no Next server (below).

## Develop

`next dev` keeps hot reload for the UI, behind the front door:

```sh
# 1. the UI, hot-reloading; its scheduler off, since the Rust one runs the jobs
CLAUDIUS_RUST_SCHEDULER=1 bun run dev           # :3000

# 2. the Rust backend in front of it; open http://localhost:3100
cd rust
cargo run -p claudius-server -- --port 3100 --next http://127.0.0.1:3000
```

- **Open `localhost:3100`**, not `:3000` and not `127.0.0.1:3100`. Live
  sessions exist only in the process that started them, so a tab on `:3000`
  gets Next's own TS backend. Next 16's dev server refuses its HMR socket to
  pages outside `localhost` (and the LAN ranges in `next.config.ts`'s
  `allowedDevOrigins`): on `127.0.0.1` the page renders but never comes
  alive.
- Edits under `app/`, `components/` and `lib/client/` hot-reload through the
  proxy. Edits to `app/api/`, or the `lib/server/` code behind it, don't
  change what the API answers here: Rust answers every route, so port the
  change too (PORT_PLAN's parity rules).
- After a change under `rust/`, stop the front door (Ctrl-C ends its sessions
  first) and `cargo run` again; `bun run dev` can stay up.
- Without `CLAUDIUS_RUST_SCHEDULER=1` both servers fire every scheduled job.
  To leave the jobs to Next instead, run a plain `bun run dev` and add
  `--no-scheduler`. Next keeps its boot tasks (`instrumentation.ts`) in this
  setup either way.

More flags and variables: PORT_PLAN's [Running it](PORT_PLAN.md#running-it).
`make run` / `make up` (`bin/claudiusd`, N12) run the same pair in production
mode, the release binary in front of `bun start`, with no hot reload: see the
root README's [Run](../README.md#run) section.

## Serve the UI without Next

The front door can serve Next's static export (`output: "export"`) itself
(N05). With every API route in Rust, no Next server runs:

```sh
# serve the export from disk; relative paths are the cwd's
cargo run -p claudius-server -- --port 3100 --ui-dir ../out --no-next --boot-tasks

# or build it into the binary: the folder is CLAUDIUS_UI_EMBED_DIR (absolute,
# or from crates/claudius-server), else the repo's out/, and the build fails
# if it holds no export. --ui-dir still wins; --no-ui proxies pages again.
cargo build --release -p claudius-server --features embed-ui
```

- `--no-next` turns `/api/**` that no Rust route takes into a 404. Leave it
  out and those go to `--next`, as before.
- `--boot-tasks` (or `CLAUDIUS_BOOT_TASKS=1`) runs what Next's
  `instrumentation.ts` would: the customization upgrade check, the workspace
  reconcile and the self-updater (`CLAUDIUS_UPDATER_DISABLED=1` keeps the
  updater off). Next isn't there to run them.
- The export is its own opt-in build: `bun run build:export` writes `out/`
  (`CLAUDIUS_STATIC_EXPORT=1`, see `next.config.ts`), checks it, and clears
  its working files out of `.next/`, so run `bun run build` before
  `bun start` again (`make up` rebuilds on its own).
  [Runbook](parity/terminal-runbook.md) step 2 builds it and checks this
  mode against it.
- There is no hot reload in this mode: for UI work, use the Develop setup
  (with `--no-ui` if the binary was built with `embed-ui`).
- `make up` always starts Next behind the front door; it has no static-UI
  mode yet.

## What still needs Node

With the static UI, the `claudius` binary runs no Node server. Node or Bun is
still needed:

- **to build the UI** (`next build`, and N04's export), at build time.
- **to install the `claude` CLI** it drives. The CLI is the SDK's native
  binary (no Node at run time), but it comes from `node_modules`, where
  `bun install` puts it. The lookup mirrors the SDK's: `--claude-bin` /
  `CLAUDIUS_CLAUDE_BIN`, then
  `node_modules/@anthropic-ai/claude-agent-sdk-<platform>-<arch>/claude` up
  from the session's cwd, the process's cwd and the binary's own directory,
  then `claude` on `PATH`.
- **by features that run the TS toolchain on purpose**, whichever server
  answers them: Customize (each preview is a `next dev` in the mirror; "Build
  installable app" runs `scripts/build-app-local.mjs` and a revert runs
  `bin/claudius-revert`, on `node`, else `bun`), and the source install's
  self-updater (`bun install`, `bun run build`, then
  `bin/claudiusd build-rust`).
- `/doctor` still reports a missing `node` as a failed check.

## Tests

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                          # fake-CLI + HTTP end-to-end tests
```

Run the same three in `app/` as well when you touch it or any root crate (it
builds on all of them). The golden recorders, parity e2e and live smoke are in
PORT_PLAN's [Testing](PORT_PLAN.md#testing).

| Crate | Purpose |
|---|---|
| `crates/claudius-agent` | Agent SDK host: CLI transport, control protocol, hooks, SDK MCP servers, fake CLI for tests |
| `crates/claudius-core` | Session engine, session manager, SQLite stores (schema shared with the TS app), settings, workspaces |
| `crates/claudius-server` | axum server (`claudius` binary): the API routes, SSE, reverse proxy to Next, the static UI (`--ui-dir`) |
| `crates/claudius-client` | The native UI's chat state machine (`use-session.ts` as plain Rust) |
| `crates/claudius-transport` | The native UI's I/O: the server in-process or over HTTP, `fetch` / `EventSource` emulation |
| `crates/claudius-theme` | The React UI's design tokens as typed data |
| `app/` | The native GPUI app, a separate cargo workspace (own `Cargo.lock` and `target/`) |

Requires a Rust toolchain ≥ 1.85 (edition 2024); `app/` needs 1.88.
