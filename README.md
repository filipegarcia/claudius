# Claudius

**Claudius gives [Claude Code](./TRADEMARKS.md) a real UI.** Built on the [Claude Agent SDK](https://www.npmjs.com/package/@anthropic-ai/claude-agent-sdk).

Chat, workflows, agents, MCP, and all the rest, in the browser and desktop. It even reshapes itself: code the feature your workflow is missing directly into your workspace. Runs on your machine. Your sessions stay yours.

> Claudius is an independent, open-source project and is not affiliated with, sponsored by, or endorsed by Anthropic, PBC. See [TRADEMARKS.md](./TRADEMARKS.md).

🌐 [**claudius.network**](https://claudius.network/) — overview, screenshots, install command.

![Chat surface](site/screenshots/chat.png)

---

## What's inside

- **Chat** — streaming responses, tool calls, permission prompts, todos banner, `AskUserQuestion` forms, interrupt.
- **Focus & Zen mode** — `⌘.` strips the chrome: Focus hides the side rails and tightens chat to ultra-compact; tap again for Zen — just the conversation, nothing else.
- **Workspaces** — switch project context without losing sessions, schedules, or MCP config. Each workspace has its own SQLite store.
- **Sub-agents** — define specialists (reviewer, planner, debugger) with their own system prompts, models, and tool sets. Launch them from chat.
- **MCP & plugins** — first-class Model Context Protocol support and a plugin system for extending the agent's tool surface. Install community plugins from any marketplace.
- **Skills** — short, opinionated playbooks Claude calls up when the moment is right. Write once, reuse forever.
- **Hooks** — run commands at any lifecycle event: pre-tool, post-tool, session start, stop. Per-workspace.
- **Schedule** — cron-driven agent runs. Wake up at 9am, check the deploy, file a ticket — without you there.
- **Cost & usage** — per-session, per-model, per-day spend. See where the tokens go before the bill arrives.
- **Git & files** — in-app file browser and git operations: stage, diff, commit, with AI-drafted commit messages.
- **Memory** — persistent notes Claude can read and update across sessions.
- **Community** — a shared room for everyone running Claudius. Bring your own server; institutions can self-host and point Claudius at it.
- **Local-first** — sessions, schedules, assets persisted on your machine. No cloud lock-in, no SaaS account required.

---

## Install

One curl, then you're chatting:

```bash
curl -fsSL https://claudius.network/install | bash
```

The script clones into `~/claudius`, runs `bun install`, drops a `claudius` launcher into `~/.local/bin`, and starts the dev server. Re-running pulls the latest commit on `main`. Requires `git`; [Bun](https://bun.sh) auto-installs if missing.

Flags (after `--`):

```bash
curl -fsSL https://claudius.network/install | bash -s -- \
  --prefix=$HOME/code/claudius \
  --branch=main \
  --no-start
```

| Flag | Default | What it does |
| --- | --- | --- |
| `--prefix=DIR` | `~/claudius` | Install destination |
| `--branch=BRANCH` | `main` | Git branch |
| `--bin-dir=DIR` | `~/.local/bin` | Where the `claudius` launcher lands |
| `--no-install` | — | Clone only, skip `bun install` |
| `--no-start` | — | Don't auto-start the dev server |

Prefer to read it first? `curl -o setup.sh …` then `less setup.sh && bash setup.sh`. Or skip the script and clone yourself:

```bash
git clone https://github.com/filipegarcia/claudius.git
cd claudius
bun install
bun run dev      # http://localhost:3000
```

---

## Run

After install, just type `claudius` from any shell — it starts the dev server and opens your browser.

For something you want kept running between shell sessions, use the Make targets. They wrap `bin/claudiusd`, a small PID-file supervisor — no PM2, no systemd, no Docker. It runs two processes: the Rust `claudius` binary is the front door on `HOST:PORT`, and the Next.js server (`bun start`) runs behind it on a free loopback port (`PORT+1` and up). The front door answers the API routes already ported to Rust and proxies pages, assets and everything else to Next. The two start, stop and restart together: if either one exits, the supervisor stops the other, and `make status` says which one went and why.

Both modes build what's missing first: `bun run build` for Next, and `cargo build --release -p claudius-server` for the front door (needs [Rust](https://rustup.rs); it rebuilds when `rust/` changes, and the first build takes a few minutes). `CLAUDIUS_RS_BIN=/path/to/claudius` runs a binary you built elsewhere instead.

| Target | Mode | Behaviour |
| --- | --- | --- |
| `make run` | Foreground | Both logs stream to the terminal; Ctrl-C stops both. |
| `make up` | Background | Detached; logs append to `.claudius/logs/claudius.log` (front door) and `.claudius/logs/next.log`. Survives shell exit. |
| `make down` | — | Stop both and whatever they spawned. SIGTERM, SIGKILL fallback after 10s. |
| `make restart` | — | `down` then `up`. |
| `make status` | — | Both pids and ports, the Rust health check (`/api/rust/health`), last 10 lines of each log; when it's down, why it stopped. |
| `make logs` | — | `tail -F` both logs (`bin/claudiusd logs rust` or `bin/claudiusd logs next` for one). |

Both bind to **`127.0.0.1:3000`** by default (so does `bun run dev`) — Claudius drives the SDK with filesystem and tool access, so LAN exposure is opt-in. The internal Next port is always loopback-only (`CLAUDIUS_NEXT_PORT` pins it).

```bash
PORT=8080 make up                  # different port, still loopback
HOST=0.0.0.0 PORT=8080 make up     # reachable from your LAN, token required
```

Set `HOST`/`PORT` in your shell (or export them from your profile); `claudiusd` reads its environment, not `.env.local`.

**LAN access needs a token.** With a non-loopback `HOST`, every request must carry `CLAUDIUS_ACCESS_TOKEN` (16+ characters); the Rust front door won't even listen beyond loopback without one. If you don't set one, `make up` generates it into `.claudius/access-token` and prints a one-time login link — open `http://<this-machine>:<port>/?token=<token>` once on each device and a cookie takes over. Scripts can send `Authorization: Bearer <token>` instead. For the dev server, run `CLAUDIUS_ACCESS_TOKEN=… bun run dev --hostname 0.0.0.0`.

Independently of the token, the server refuses requests whose `Host` isn't this machine (DNS rebinding) and cross-site requests to `/api` (another tab driving Claudius). See `lib/server/request-guard.ts`.

**Next alone.** `CLAUDIUS_BACKEND=ts make up` runs only the Next.js server on `HOST:PORT`, as before the Rust front door. It stays supported until the Rust backend serves alone.

**Without Next.** The Rust binary can also serve the UI itself, from a static export, so no Next server runs at all. It isn't ready for everyday use yet: the export is its own build (`bun run build:export`), not yet checked end to end, and `make up` always starts Next. [rust/README.md](rust/README.md#serve-the-ui-without-next) covers it, and what still needs Node.

Started from inside the Claudius desktop app or a Claude Code session, `claudiusd` doesn't pass that parent's own environment on (`CLAUDE_*`, `CLAUDECODE`, the packaged app's `__NEXT_PRIVATE_*` config) — otherwise every Claude Code process the daemon spawns would run under that session and its profile. From a plain terminal your `CLAUDE_*` settings (for example `CLAUDE_CODE_USE_VERTEX`) pass through as usual; `CLAUDIUSD_KEEP_ENV=1` keeps them in the other case too.

Runtime state lives in `./.claudius/` (gitignored): `claudiusd.state` (pids, ports), `claudius.pid`, `claudiusd.last` (why it last stopped), `access-token` (LAN mode) and `logs/`.

**Sandboxing.** Want the agent's `Bash`, edits, dev servers, and MCP calls boxed in? Run Claudius inside a container, devcontainer, or VM — the SDK spawns `claude` as a local subprocess, so keep Claudius and Claude in the same box, mount your workspace, and expose only `:3000`.

---

## Using Claudius

### Bring your own key

Claudius does not ship with Anthropic credentials and the maintainers do not relay traffic through any shared account. You supply credentials yourself:

- an **Anthropic API key**,
- an **Anthropic OAuth session** (via Claude Code), or
- a provider such as **Amazon Bedrock** or **Google Vertex AI**.

All three of the first kinds are managed in-app under **Usage → Accounts**: add an OAuth token, an API key, or an **Amazon Bedrock** profile (AWS profile / access keys / Bedrock API key / ambient AWS credentials, plus region and an optional default model or inference-profile ARN) and pick which one new sessions spawn under. A Bedrock profile keeps the same Claude Code harness — tools, hooks, MCP, permissions — and only moves inference and billing to your AWS account. Note that Claude Code's `WebSearch` tool is unavailable on Bedrock. Vertex AI is still env-only (`CLAUDE_CODE_USE_VERTEX=1` in the shell that launches Claudius).

When using Anthropic's API you are bound by their [Commercial Terms](https://www.anthropic.com/legal/commercial-terms), [Usage Policy](https://www.anthropic.com/legal/aup), and [Privacy Policy](https://www.anthropic.com/legal/privacy).

### Workspaces

![Workspace switcher](site/screenshots/workspace.png)

A workspace is one project. Each has its own SQLite database (sessions, schedules, MCP config, hooks, skills, agents) under `~/.claude/.claudius/workspaces/<id>/`. Switching workspaces in the rail switches everything — chat history, scheduled jobs, the file tree the agent sees.

Add a workspace via **`/workspace`**; the rail keeps your recent ones one click away.

### Chat

The main surface. Type, Claude streams a response, tool calls render inline, permission prompts pause for your call. Hit `Esc` (or the Stop button) to interrupt.

![Todos banner during a multi-step plan](site/screenshots/todos.png)

The todos banner shows multi-step plans as Claude works through them.

![AskUserQuestion form](site/screenshots/ask-user-question.png)

When Claude needs a decision, it asks via `AskUserQuestion` and you pick from typed options.

![Sessions history](site/screenshots/sessions.png)

Every conversation is kept under **`/sessions`** — search, resume, duplicate, or export.

### Focus & Zen mode

![Focus mode — distraction-free chat](site/screenshots/focus-mode.png)

When you want to disappear into a single thread, press **`⌘.`** (or the **Focus** button in the header). It cycles three levels:

- **Focus** — hides the nav-icon rail and the right activity panel, and tightens the transcript to ultra-compact (prompt + final answer per turn). Tabs, the workspace rail, and the header stay.
- **Zen** — everything Focus does, plus it hides the workspace rail, the session header, and every other header control. All that's left is the conversation and a single **Zen Mode** button to bring it all back.
- **Off** — the full UI.

The level is remembered across reloads and synced across tabs, and your saved per-workspace verbosity is restored the moment you leave Focus.

### Sub-agents

![Sub-agents config](site/screenshots/agents.png)

Define a sub-agent at **`/agents`** with a name, system prompt, tools, and model. Claude can hand off to it mid-conversation (`@code-reviewer`, `@migration-engineer`) or you can launch one directly. Useful for narrow, repeatable roles that benefit from a focused prompt.

### MCP servers

![MCP servers](site/screenshots/mcp.png)

Plug in tools from anywhere. At **`/mcp`**, add stdio or SSE servers, set env vars, and watch the status badges go green when they connect. Once a server is registered for a workspace, its tools appear to Claude automatically. The `mcp-server-add` skill ships with the right shape for common servers (Linear, Slack, Postgres, …).

### Plugins

![Plugins page](site/screenshots/plugins.png)

**`/plugins`** lets you install community plugins straight from any marketplace you trust. Each plugin can ship skills, sub-agents, MCP servers, hooks, and commands. Toggle per scope (user / workspace / project) and pull new ones without leaving the page.

### Skills

![Skills editor](site/screenshots/skills.png)

**`/skills`** holds short, opinionated playbooks scoped to a project. They're just markdown with a YAML front-matter trigger — Claude picks them up when a relevant request comes in. Great for "always do X this way in this repo" without rewriting your system prompt.

### Hooks

**`/hooks`** runs shell commands at lifecycle events — `PreToolUse`, `PostToolUse`, `SessionStart`, `SessionEnd`, `Stop`, etc. Use them for guardrails (block writes outside the repo), notifications (Slack ping when a job finishes), or automation (re-run the formatter after every edit).

### Schedule

Cron without leaving the browser. At **`/schedule`**, define a routine: a prompt or slash command, a cron expression, the workspace it runs in. Claudius wakes up, runs the agent, files the result. Good for daily standups, deploy checks, log triage. One-time runs ("remind me to look at this at 3pm tomorrow") work too.

### Cost & usage

![Cost dashboard](site/screenshots/cost.png)

**`/cost`** breaks down spend per session, per model, per day. Set warnings, spot which sub-agent is burning your budget, and export raw events for your own dashboards.

### Git & files

![Git view](site/screenshots/git.png)

**`/git`** stages, diffs, commits — no shelling out. Stuck on a commit message? Hit "Draft" and Claude writes one from the diff.

![File browser](site/screenshots/files.png)

**`/files`** browses the project the agent is working in, with quick previews.

### Memory

Notes that persist across sessions, scoped per project or per user. Claude can read and write them, so "the user prefers tabs" or "the deploy script is at scripts/deploy.sh" sticks without re-explaining every conversation.

### Community

![Community chat](site/screenshots/community.png)

A shared room for everyone running Claudius — ask, share what you built, get notified when someone replies. Bring your own server; institutions can self-host and point Claudius at it.

### Self-update

Claudius checks upstream for new commits on **boot** (a few seconds after the server is up) and **once a day** while it's running. What happens when something new is found depends on the mode set at **`/updater`**:

| Mode | Background behaviour |
| --- | --- |
| **Auto + Claude merge** *(default)* | Auto-pull. If the working tree is clean and the update is a fast-forward, just `git pull --ff-only` + `bun install` + `bun run build` + restart. If the tree is dirty (e.g. you have a published customization), spawn a Claude Code session with shell + file tools to resolve the merge before rebuilding. Costs API credits when conflicts trigger. |
| **Auto, fast-forward only** | Auto-apply only the clean fast-forward case. Dirty trees and divergent branches surface a banner with an "Apply" button — nothing happens without your click. |
| **Notify only** | Background check still runs; banner shows. Never auto-applies. |
| **Disabled** | No checks at all. |

The banner at the top of every page surfaces pending updates and in-progress runs. Manual "Check now" / "Apply" / "Apply with Claude merge" buttons live on **`/updater`** regardless of mode.

**Restart behaviour.** When running via `make up` / `bin/claudiusd up` (the production daemon), the updater spawns a detached child that waits for the current process to exit, then re-runs `bin/claudiusd up`, which stops the other process and starts both again (rebuilding the Rust front door first when the update changed `rust/`). You'll see the connection drop briefly and reconnect on the new build. When running via `bun run dev` / the `claudius` launcher (foreground terminal), the updater applies the changes but won't kill your tty — Ctrl-C and re-run `claudius` to pick up the new build.

**Customizations + auto-update.** This is the use-case the Claude-merge mode is designed for: you've published one or more customizations (which means the source tree has your edits in it, not just upstream's), and you want upstream bug fixes without losing them. Each Claude merge run is bounded (~10 min, no MCP, no sub-agents, no network beyond `git`) and writes a transcript to `.claudius/logs/updater.log`. If anything fails (merge conflicts unresolved, build fails) the apply aborts cleanly and the previous build keeps serving. Settings live at `~/.claude/.claudius/updater.json`.

### Customize — edit Claudius from inside Claudius

This is the one that surprises people. Hit **New customization** and Claudius mirrors its own source into a private folder, opens a workspace pointing there, and spawns a preview on a separate port. Chat with the agent like normal — *it edits the mirror, not the running app*. When you're happy, hit **Publish**. If something breaks, **Revert** — or run `make claudius-revert` from a terminal if the UI itself is broken.

![The /customize management page](site/screenshots/customize-list.png)

One page lists every customization you've started. Toggle one on, open its workspace, or wipe it — snapshots make every publish reversible.

![Customizations drawer in the rail](site/screenshots/customize-drawer-open.png)

All your customizations collapse into one wand tile in the rail, with a count badge. Click it and the most-recently-opened ones spill out — chat history and sessions stay scoped to each.

Every publish takes byte-level snapshots indexed in a plain JSON manifest under `~/.claude/.claudius/customizations/`. The revert CLI has zero runtime dependencies, so it works even when Claudius itself won't boot.

#### Nine demos, one afternoon

People have built all of these by just asking the agent. Each lives in its own mirror — toggle on, toggle off, independent of the others.

![Live data-pipeline DAG](site/screenshots/customization-pipeline-graph.png)

A new `/pipeline` route with full DAG observability — nine stages from Kafka to a Feature store, gradient-curve edges with throughput labels, per-node sparklines, p95 latency, and a run-history strip showing the last 24 runs as green/amber/red chips.

![DataGrip-style SQL console](site/screenshots/customization-database.png)

A new `/database` route — a JetBrains-DataGrip-style SQL console without the JetBrains. Multi-tab editor, real SQL syntax highlighting, error/warning gutter, and a tree of every Postgres + Clickhouse connection. Stop alt-tabbing.

![Jupyter-style notebook runner](site/screenshots/customization-notebooks.png)

A new `/notebooks` route — run `.ipynb` files right in Claudius. Code cells with Python syntax highlighting, pandas tables, matplotlib plots, a running-cell indicator, kernel status, and an AI-assist pill so the agent can rewrite the cell you're stuck on without leaving the workbench.

![Docker monitoring](site/screenshots/customization-docker.png)

A `/docker` route that polls `docker ps` + `docker stats` every five seconds. Aggregate cards, per-container CPU/MEM gradient bars, healthy/unhealthy/starting badges.

![Synthwave repaint](site/screenshots/customization-synthwave.png)

Two-file repaint — `app/globals.css` + `lib/client/theme.ts`. Hot-pink accent, deep-violet panels, sunset gradient behind the whole UI.

![DOOM-themed Cost page](site/screenshots/customization-doom-hud.png)

The Cost page becomes a 1993 DOOM HUD. Tokens are ammo, budget is health, the pixel face bloodies up as the day's spend climbs.

![Minecraft parkour next to the thinking block](site/screenshots/customization-minecraft.png)

Edits the `ThinkingBlock` so Claude's reasoning streams next to a live Minecraft parkour clip — complete with mute and pause. Subway-Surfers attention assist™.

![Konami party](site/screenshots/customization-konami.png)

↑ ↑ ↓ ↓ ← → ← → B A — chunky 8-bit banner, eighty confetti particles, four seconds of nonsense. Worth it.

![Clippy mascot](site/screenshots/customization-clippy.png)

A paperclip mascot with route-aware speech bubbles. "It looks like you're writing a prompt!" Yes. Yes it does.

---

## Electron

Claudius runs as a plain web app **and** as a native desktop app (Electron). The
same Next.js renderer powers both; the desktop build adds a native menu, custom
title bar, OS notifications, deep links, and an auto-updater.

### The `isElectron()` flag — branch behavior once, everywhere

When a feature needs to behave differently on desktop vs. web, branch on the one
canonical flag:

```ts
import { isElectron } from "@/lib/shared/runtime";

if (isElectron()) {
  // desktop-only path (native dialog, menu accelerator, …)
} else {
  // web path
}
```

`isElectron()` works in **both realms** by reading whichever signal exists:

| Realm | Signal | Set by |
| --- | --- | --- |
| Renderer / browser | `window.claudius?.isElectron` | the preload bridge (`electron/preload.ts`) |
| Server / Node | `process.env.CLAUDIUS_ELECTRON === "1"` | the main process (`electron/main.ts`) |

A plain browser tab and a standalone `next dev` / `next start` both report
`false` — that's the web build.

Two rules of thumb:

- **Inside React components, use the `useIsElectron()` hook**
  (`lib/client/useElectron.ts`) instead — it's SSR-safe and re-renders when the
  bridge resolves, so it won't cause a hydration mismatch. Everywhere else
  (event handlers, utilities, server code), call `isElectron()`.
- **Server-side detection is packaged-only.** In `electron:dev` the renderer
  points at a separate `next dev` process that doesn't inherit
  `CLAUDIUS_ELECTRON`, so `isElectron()` is `true` in the renderer but `false`
  on the dev server. In the packaged build the Next server runs *inside* the
  Electron main process, so both agree.

To call a native affordance directly (with a web fallback), reach for the typed
bridge instead — `useClaudius()` returns `window.claudius` (or `null` on web);
the full contract lives in `lib/shared/electron.d.ts`.

### Running the desktop build

| Command | What it does |
| --- | --- |
| `bun run electron:dev` | Rebuild the native module for Electron, compile `electron/`, then run `next dev` + Electron |
| `bun run electron:build` | Production Next build + compile `electron/` |
| `bun run electron:dist` | Build signed/packaged artifacts (mac/win/linux) via electron-builder |

> **Native-module ABI mode-lock.** `better-sqlite3` is a native module; its
> compiled binary can't be loaded by both plain Node and Electron at once.
> `electron:dev` rebuilds it for Electron; run `bun run
> electron:rebuild-native-for-node` to switch back before `bun run dev` /
> `bun run test`. `scripts/native-abi.mjs` records the current side and warns
> on mismatch.

### macOS auto-update on unsigned builds — how it works

Our public release pipeline **ad-hoc signs** the macOS bundle (certless —
`codesign --sign -` in `build/after-pack.js`, `-c.mac.notarize=false` in
`.github/workflows/release.yml`). Squirrel.Mac (`electron-updater`'s
`quitAndInstall()` → `ShipIt`) validates that a downloaded update satisfies the
*installed* app's designated code requirement; ad-hoc signatures have no Team ID
anchor, so no two builds satisfy each other and every ShipIt swap is rejected
post-quit with *"code failed to satisfy specified code requirement(s)"*.

So `electron/ipc/updater.ts` probes the running bundle at runtime
(`codesign --display` → `isDeveloperIdSigned` / `autoUpdateIsSafe`) and picks
one of two paths:

- **Developer ID signed** → the stock electron-updater flow (`autoDownload` +
  `quitAndInstall()`).
- **Ad-hoc / unsigned (today's releases)** → a custom self-replace
  (`startMacSelfReplace` + `electron/ipc/self-replace-mac.ts`): download the
  arch-matching `.zip` from GitHub Releases, verify its sha512 against
  `latest-mac.yml`, extract with `ditto`, strip quarantine, and on "Restart to
  update" hand off to a detached helper that swaps the `.app` in place and
  relaunches. **No Apple certificate involved.** If any step fails it degrades
  to the `manual-download` banner (link to the Releases DMG).

Both paths depend on the release carrying a **`latest-mac.yml`**. That file is
produced by the `macos-manifest-merge` job in `release.yml`, *not* by the
per-arch build jobs — if that job fails, the zips still upload and the release
still publishes, but clients get a 404 on the manifest. The updater reports that
as `feed-unavailable` rather than pretending the app is up to date
(v0.3.259.0 – v0.3.268.2 shipped without a manifest for exactly this reason).

A real Developer ID cert + notarization would still buy: no Gatekeeper
"unidentified developer" prompt on first launch, native notifications without
the ad-hoc trick, and retiring the custom swap helper. To flip to it, wire the
`CSC_*` / `APPLE_*` secrets into the two mac release jobs and drop the
`notarize=false` / `CSC_IDENTITY_AUTO_DISCOVERY=false` overrides — the runtime
probe re-enables the stock path with no code change.

## Dev commands

| Command | What it does |
| --- | --- |
| `bun run dev` | Dev server on `:3000` |
| `bun run lint` | ESLint (scope by passing file paths) |
| `bun run test:e2e` | Playwright |
| `make documentation` | Generate/refresh [`docs/SITEMAP.md`](docs/SITEMAP.md) — the interface map |

Working on the Rust port? [`rust/README.md`](rust/README.md) shows how to run `bun run dev` behind the Rust front door so hot reload keeps working, and lists the cargo checks.

See `AGENTS.md` and `CLAUDE.md` for codebase conventions before contributing.

### Interface map

[`docs/SITEMAP.md`](docs/SITEMAP.md) catalogs every UI screen, navigation menu, and HTTP endpoint, with a short description of each. Run `make documentation` to (re)generate it: the route structure is discovered from `app/**`, and per-interface descriptions are written by Claude (via the bundled agent SDK — uses your existing Claude Code login, no API key) and cached in `docs/.sitemap-cache.json`, so re-runs only re-describe the screens whose source changed. Use `make documentation NO_AI=1` for a structure-only pass with no Claude calls, or `FORCE=1` to regenerate everything.

---

## License & trademarks

Claudius is released under the [MIT License](./LICENSE) — use it, modify it, fork it, ship it, just keep the copyright notice.

**Claude®**, **Claude Code®**, and the **Claude Agent SDK** are trademarks of Anthropic, PBC. References here are descriptive ([nominative fair use](https://en.wikipedia.org/wiki/Nominative_use)) — the same way a project might say "for Node.js" or "works with PostgreSQL." See [TRADEMARKS.md](./TRADEMARKS.md) for the full notice.
