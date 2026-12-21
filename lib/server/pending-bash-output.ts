/**
 * Pending `<bash-input>` / `<bash-stdout>` / `<bash-stderr>` blocks for the
 * `!` input-box mode.
 *
 * Mirrors the queue/drain shape of `system-reminders.ts` but emits RAW XML
 * (no `<system-reminder>` wrapper) — the model reads these blocks as plain
 * prior conversation context, the same way Claude Code's TUI surfaces them.
 *
 * Lifecycle:
 *   1. The `!cmd` route handler runs the command on the session's
 *      BashSession.
 *   2. Result + the original command are serialised into a single block:
 *        `<bash-input>cmd</bash-input>\n<bash-stdout>…</bash-stdout><bash-stderr>…</bash-stderr>`
 *      and queued via `queueBashBlock`.
 *   3. The next real user turn (`Session.sendInput`) drains via
 *      `takePendingBashBlocks(this)` at the same drain site as
 *      `takePendingReminders` and prepends the concatenated blocks to the
 *      inputQueue content (NOT the broadcast echo — the UI already showed
 *      the result via a synthetic SDK user event broadcast at exec time).
 *
 * Why a separate queue from system-reminders:
 *   - We don't want the `<system-reminder>` wrapper around bash output —
 *     that would imply "this is a one-shot nudge the user shouldn't see",
 *     but bash IO is real prior conversation the model should treat as
 *     committed history.
 *   - `cleanReminders` in `customization-description.ts` strips the
 *     reminder wrapper from derived strings (title summaries, etc.). Bash
 *     blocks get their own sibling `cleanBashBlocks` so derived strings
 *     are clean too.
 *
 * Stored as a `WeakMap` keyed on the host so an evicted Session GCs its
 * queue alongside the instance — identical pattern to the reminder queue.
 */

import { stripAnsi } from "@/lib/shared/hook-ask";
import type { ReminderHost } from "./system-reminders";

const queues = new WeakMap<ReminderHost, string[]>();

/**
 * Queue a serialized bash IO block onto the host's next-turn channel. The
 * caller is responsible for the full block shape, e.g.
 *   `<bash-input>ls</bash-input>\n<bash-stdout>file.txt</bash-stdout><bash-stderr></bash-stderr>`
 *
 * NEVER include the sudo password (or any secret) in `block` — the
 * caller's route handler is the trust boundary; this module just stores
 * what it's given, including it in the next prompt to the model.
 */
export function queueBashBlock(host: ReminderHost, block: string): void {
  const existing = queues.get(host);
  if (existing) {
    existing.push(block);
    return;
  }
  queues.set(host, [block]);
}

/**
 * Drain every queued bash block for the host. Blocks are joined with a
 * single newline (each block already terminates with `</bash-stderr>` so
 * there's no trailing whitespace to clean up). Returns `null` when
 * nothing is pending — callers branch the same way they branch on
 * `takePendingReminders` returning `null`.
 */
export function takePendingBashBlocks(host: ReminderHost): string | null {
  const entries = queues.get(host);
  if (!entries || entries.length === 0) return null;
  queues.delete(host);
  // Trailing newline so the block has clear separation from the user's
  // typed text when concatenated below.
  return entries.join("\n") + "\n";
}

/** Test seam — peek without draining. */
export function pendingBashBlockCount(host: ReminderHost): number {
  return queues.get(host)?.length ?? 0;
}

/**
 * Build a `<bash-input>…</bash-input>\n<bash-stdout>…</bash-stdout><bash-stderr>…</bash-stderr>`
 * block from a command + execution result. Mirrors the wrapper format the
 * leaked Claude Code source uses (`processBashCommand` in the Bun bundle),
 * so when the session JSONL replays on reload the renderer can recognise
 * and re-render these blocks specially via the same matcher used for live
 * broadcasts.
 *
 * Truncated bytes don't get a special marker here — the model can see the
 * raw cut-off; the UI rendering side surfaces the truncation flag visually.
 */
export function formatBashIOBlock(
  command: string,
  result: { stdout: string; stderr: string },
): string {
  // CC 2.1.337 parity — "Fixed ordinary text showing as codes … in command
  // output". `git -c color.ui=always`, `ls --color=always`, `grep --color`
  // etc. write ANSI escapes even into a pipe; the chat showed them as
  // `[31m…[0m` and the model got them too. Strip once here so the echo and
  // the model-facing copy stay byte-identical (see `Session.runBash`).
  return (
    `<bash-input>${command}</bash-input>\n` +
    `<bash-stdout>${cleanBashOutput(result.stdout)}</bash-stdout>` +
    `<bash-stderr>${cleanBashOutput(result.stderr)}</bash-stderr>`
  );
}

/**
 * Command output as the chat and the model see it: ANSI escapes stripped
 * (CC 2.1.337) and NUL bytes turned into newlines (CC 2.1.354 — "Fixed every
 * later message failing behind some gateways after a command printed NUL
 * bytes, as `find -print0` does"). The `!` output block is prepended to the
 * next prompt and stays in the transcript, so a NUL in it rode along on every
 * later request. A newline, not deletion, keeps `-print0` paths apart.
 */
export function cleanBashOutput(text: string): string {
  return stripAnsi(text).replace(/\u0000/g, "\n");
}
