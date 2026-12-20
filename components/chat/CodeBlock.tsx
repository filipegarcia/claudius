"use client";

import { useEffect, useState } from "react";
import { Check, ChevronDown, ChevronRight, Copy, Hourglass, Play } from "lucide-react";
import { highlight } from "@/lib/client/shiki";
import { useActiveSessionId } from "@/lib/client/useActiveSessionId";
import { useChatPane } from "@/lib/client/chat-pane";
import { commandNeedsSudo, sendBash } from "@/lib/client/sendBash";

type Props = {
  code: string;
  lang?: string;
  /**
   * Whether the `!`-mode Execute button may appear at all, independent of
   * the `isExecutable` shell/`!`-prefix check below. Defaults to `true`
   * (assistant messages — the only place this button was designed for; see
   * the comment on `isExecutable`). `Markdown`'s callers that render
   * non-assistant-authored text — `UserMessage.tsx` (the local user's own
   * prompt, or a peer session's text delivered via `SendMessage`) and
   * `TranscriptViewer.tsx`'s historic user-turn view — pass `false`.
   *
   * Caught in adversarial review of the CC 2.1.234 "user prompts render
   * markdown" parity work: before this flag existed, routing user/peer text
   * through the same `Markdown` → `CodeBlock` pipeline as assistant text
   * silently extended the Execute affordance to a message origin it was
   * never scoped for — a user pasting untrusted text containing a ```bash
   * fence starting with `!`, or a peer session in a multi-agent workflow
   * sending one via `SendMessage`, would get a live "run in this session's
   * shell" button rendered as if the model had proposed it.
   */
  allowExecute?: boolean;
};

/** Languages we recognise as shell. Matches what users tend to fence. */
const SHELL_LANGS = new Set(["bash", "sh", "shell", "zsh", "console"]);

type RunResult = {
  stdout: string;
  stderr: string;
  exitCode: number;
  truncated: boolean;
  timedOut: boolean;
};

export function CodeBlock({ code, lang, allowExecute = true }: Props) {
  const [html, setHtml] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  // The session of the chat pane this block renders in. With the split view
  // open the URL-bound session is only the left pane's, so a `!` block in the
  // right pane must run against its own session, not the URL's.
  const urlSessionId = useActiveSessionId();
  const paneSessionId = useChatPane().sessionId;
  const sessionId = paneSessionId ?? urlSessionId;

  // `!`-mode parity: the Execute button only appears when the model
  // EXPLICITLY marked the fence as `!`-mode by prefixing the code with `!`.
  // Plain ```bash fences (recap of a command the model already ran via its
  // Bash tool, a snippet quoted from documentation, etc.) get no button —
  // the user already saw the output upstream in the conversation, and we
  // shouldn't tempt a second execution.
  //
  // Recognition: lang is a shell flavour AND the first non-empty line
  // starts with `!`. The `!` itself is stripped before the command goes
  // to the bash route, mirroring the composer's `!cmd` flow.
  const isShell = allowExecute && !!lang && SHELL_LANGS.has(lang);
  const bangCommand = isShell ? extractBangCommand(code) : null;
  // A bare `!` (no command after the marker) gives `bangCommand === ""`.
  // Treat that as not-executable so the button doesn't fire an empty
  // command at the server — the route would 400 it anyway.
  const isExecutable = bangCommand !== null && bangCommand.trim().length > 0;
  const [sudoOpen, setSudoOpen] = useState(false);
  const [running, setRunning] = useState(false);
  const [lastResult, setLastResult] = useState<RunResult | null>(null);
  const [resultOpen, setResultOpen] = useState(true);

  useEffect(() => {
    let cancelled = false;
    highlight(code, lang).then((h) => {
      if (!cancelled) setHtml(h);
    });
    return () => {
      cancelled = true;
    };
  }, [code, lang]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // ignore
    }
  }

  async function run(password?: string) {
    if (!sessionId || running || bangCommand === null) return;
    setRunning(true);
    try {
      const res = await sendBash(sessionId, {
        // bangCommand has the leading `!` stripped and the body trimmed —
        // mirrors the composer's `!cmd` path so the bash route sees the
        // exact same input shape either way.
        command: bangCommand,
        sudoPassword: password,
      });
      if (res) {
        setLastResult({
          stdout: res.stdout,
          stderr: res.stderr,
          exitCode: res.exitCode,
          truncated: res.truncated,
          timedOut: res.timedOut,
        });
      } else {
        setLastResult({
          stdout: "",
          stderr: "Bash execution failed (network or server error).",
          exitCode: -1,
          truncated: false,
          timedOut: false,
        });
      }
      setResultOpen(true);
    } finally {
      setRunning(false);
    }
  }

  function onExecuteClick() {
    if (!sessionId || running || bangCommand === null) return;
    if (commandNeedsSudo(bangCommand)) {
      setSudoOpen(true);
      return;
    }
    void run();
  }

  return (
    // CC 2.1.216 (F2) — code is LTR; pin direction so a fenced block nested in
    // an RTL list/quote doesn't right-align or reorder its content.
    <div dir="ltr" className="group relative my-2 overflow-hidden rounded-lg border border-[var(--border)] bg-[#0a0a0a]">
      <div className="flex min-h-7 items-center justify-between border-b border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-[0.71em] uppercase tracking-wide text-[var(--muted)]">
        <span>{lang || "text"}</span>
        <div className="flex items-center gap-1">
          {isExecutable && (
            <button
              onClick={onExecuteClick}
              disabled={!sessionId || running}
              data-testid="codeblock-execute"
              className="flex items-center gap-1 rounded px-1.5 py-0.5 text-amber-300 hover:bg-[var(--panel)] disabled:cursor-not-allowed disabled:opacity-40"
              title={
                !sessionId
                  ? "Open a session to execute"
                  : commandNeedsSudo(bangCommand)
                    ? "Run with sudo — you'll be asked for a password"
                    : "Run this command in the session's shell"
              }
            >
              {running ? (
                <Hourglass className="h-[1.2em] w-[1.2em] animate-spin" />
              ) : (
                <Play className="h-[1.2em] w-[1.2em]" />
              )}
              {running ? "Running" : "Execute"}
            </button>
          )}
          <button
            onClick={copy}
            className="flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-[var(--panel)]"
            title="Copy"
          >
            {copied ? <Check className="h-[1.2em] w-[1.2em]" /> : <Copy className="h-[1.2em] w-[1.2em]" />}
            {copied ? "Copied" : "Copy"}
          </button>
        </div>
      </div>
      {/* Code body sized in em (0.86 ≈ 12/14 — the original text-xs vs. the
          chat surface's default text-sm body) so it scales with the user's
          Settings → Chat size slider. The header chrome and the execution
          panel below ride the same variable at their own original ratios
          (10/14, 12/14); everything in the box grows together, and the
          ratios reproduce the old pixel sizes at the default chat-text.
          NB: for the highlighted path this em only lands because
          `.shiki-host pre` in globals.css inherits its font-size — a fixed
          value there wins over this class. */}
      {html ? (
        <div
          className="shiki-host overflow-auto text-[0.86em] leading-[1.5] scroll-thin"
          dangerouslySetInnerHTML={{ __html: html }}
        />
      ) : (
        <pre className="overflow-auto p-3 text-[0.86em] leading-[1.5] scroll-thin">{code}</pre>
      )}
      {lastResult && (
        <ExecutionResult
          result={lastResult}
          open={resultOpen}
          onToggle={() => setResultOpen((o) => !o)}
        />
      )}
      {sudoOpen && bangCommand !== null && (
        <InlineSudoModal
          command={bangCommand}
          running={running}
          onCancel={() => setSudoOpen(false)}
          onSubmit={(pwd) => {
            setSudoOpen(false);
            void run(pwd);
          }}
        />
      )}
    </div>
  );
}

/**
 * Compact, collapsible footer that shows the last `Execute` run's output.
 * stdout in plain text, stderr in red. A truncation badge surfaces the
 * server-side soft-cap; a timeout badge surfaces the per-command deadline.
 */
function ExecutionResult({
  result,
  open,
  onToggle,
}: {
  result: RunResult;
  open: boolean;
  onToggle: () => void;
}) {
  const success = result.exitCode === 0 && !result.timedOut;
  return (
    <div
      data-testid="codeblock-execute-result"
      className="border-t border-[var(--border)] bg-[var(--panel-2)]/40 text-[0.85em]"
    >
      <button
        onClick={onToggle}
        className="flex w-full items-center gap-1 px-2 py-1 text-left text-[0.84em] uppercase tracking-wide text-[var(--muted)] hover:bg-[var(--panel)]"
      >
        {open ? (
          <ChevronDown className="h-[1.2em] w-[1.2em]" />
        ) : (
          <ChevronRight className="h-[1.2em] w-[1.2em]" />
        )}
        <span className={success ? "text-emerald-400" : "text-red-400"}>
          exit {result.exitCode}
        </span>
        {result.timedOut && <span className="text-red-400">· timed out</span>}
        {result.truncated && <span className="text-amber-400">· truncated</span>}
      </button>
      {open && (
        <div className="max-h-64 overflow-auto px-2 pb-2 scroll-thin">
          {result.stdout && (
            <pre className="whitespace-pre-wrap font-mono text-[1em] text-[var(--foreground)]">
              {result.stdout}
            </pre>
          )}
          {result.stderr && (
            <pre className="whitespace-pre-wrap font-mono text-[1em] text-red-400">
              {result.stderr}
            </pre>
          )}
          {!result.stdout && !result.stderr && (
            <div className="text-[1em] italic text-[var(--muted)]">(no output)</div>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * Inline (per-CodeBlock) sudo password modal. Lives inside the block rather
 * than as a top-level portal because each code fence has its own Execute
 * button — opening a fixed full-screen overlay every time would feel
 * disproportionate. The modal portal'd from PromptInput handles the
 * composer `!sudo …` path.
 */
function InlineSudoModal({
  command,
  running,
  onSubmit,
  onCancel,
}: {
  command: string;
  running: boolean;
  onSubmit: (password: string) => void;
  onCancel: () => void;
}) {
  const [pwd, setPwd] = useState("");
  return (
    <div
      role="dialog"
      aria-modal="true"
      data-testid="codeblock-sudo-modal"
      className="absolute inset-0 z-[5] flex items-center justify-center bg-black/70 backdrop-blur-sm"
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!pwd) return;
          const p = pwd;
          setPwd("");
          onSubmit(p);
        }}
        className="mx-3 w-full max-w-sm rounded-lg border border-[var(--border)] bg-[var(--panel)] p-3"
      >
        <div className="mb-2 text-sm font-semibold">Run with sudo</div>
        <div className="mb-2 max-h-16 overflow-auto rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] text-[var(--foreground)]">
          {command.length > 200 ? command.slice(0, 200) + "…" : command}
        </div>
        <input
          autoFocus
          type="password"
          autoComplete="off"
          data-testid="codeblock-sudo-password"
          data-1p-ignore="true"
          data-lpignore="true"
          disabled={running}
          value={pwd}
          onChange={(e) => setPwd(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onCancel();
          }}
          placeholder="Password"
          className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-sm focus:border-[var(--accent)] focus:outline-none disabled:opacity-60"
        />
        <div className="mt-2 flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onCancel}
            className="rounded-md px-3 py-1 text-sm text-[var(--muted)] hover:text-[var(--foreground)]"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={running || !pwd}
            data-testid="codeblock-sudo-run"
            className="rounded-md border border-amber-500/40 bg-amber-500/15 px-3 py-1 text-sm font-medium text-amber-300 hover:bg-amber-500/25 disabled:opacity-50"
          >
            {running ? "Running…" : "Run"}
          </button>
        </div>
      </form>
    </div>
  );
}

/**
 * Inspect a shell-fence body and decide whether it's a model-authored
 * `!`-mode invitation. Returns the command (without the leading `!`)
 * when so; returns `null` otherwise so the caller can hide the Execute
 * button entirely.
 *
 * Rules:
 *   - Strip leading whitespace lines.
 *   - The first non-empty line must start with `!`.
 *   - Strip the `!` (and an optional single space after it) before
 *     handing the command to the bash route. Subsequent lines are
 *     preserved verbatim — multi-line commands are legitimate (`!for
 *     f in *.ts; do …; done`).
 *
 * Examples:
 *   `!ls`                → `"ls"`
 *   `! ls -la`           → `"ls -la"`
 *   `   !pwd`            → `"pwd"`
 *   `!cd app\n!pwd`      → `"cd app\n!pwd"` (one `!`-fence, model-authored)
 *   `ls -la`             → `null` (no marker — this is a recap, not an
 *                          invitation)
 *
 * Multiple bash fences with their own `!` markers are independent —
 * each renders its own Execute button, each strips its own `!`.
 */
export function extractBangCommand(code: string): string | null {
  const trimmedStart = code.replace(/^\s+/, "");
  if (!trimmedStart.startsWith("!")) return null;
  const body = trimmedStart.slice(1);
  // Accept `! cmd` (with a space) as well as `!cmd` (without). Strip
  // just the one optional separator space so we don't accidentally
  // eat into an indented multi-line script.
  return body.startsWith(" ") ? body.slice(1) : body;
}
