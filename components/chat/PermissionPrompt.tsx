"use client";

import { useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronRight, GitBranch, Lightbulb, Link2, Shield, ShieldAlert, Webhook } from "lucide-react";
import type { PermissionDecision, PermissionRequestEvent } from "@/lib/shared/events";
import { visualizeHiddenNameUnicode, visualizeInvisibleUnicode } from "@/lib/shared/invisible-unicode";
import { cn } from "@/lib/utils/cn";
import { isTypingInField } from "@/lib/client/typing-focus";
import { armPrompt, shouldIgnorePromptEscape } from "@/lib/client/prompt-arm";
import { isImeComposing } from "@/lib/client/key-match";
import { useChatPaneActiveRef } from "@/lib/client/chat-pane";

type Props = {
  request: PermissionRequestEvent;
  onResolve: (decision: PermissionDecision) => void;
  /**
   * Claude Code 2.1.247 — "Added a tip on Bash permission prompts pointing to
   * auto mode, with a one-keystroke 'Yes, and switch to auto mode' option."
   * True when Auto mode is available for this session (the `disableAutoMode`
   * settings escape hatch — see `useDisableAutoMode` — hasn't hidden it and
   * the user isn't already in it). Omit/false hides the tip entirely rather
   * than showing a button that would just get coerced back server-side.
   */
  autoModeAvailable?: boolean;
  /**
   * Allow this request once AND switch the session into Auto mode, in one
   * click. Only called from the tip button below — never wired to a
   * keyboard shortcut, since Escape is already claimed for "deny" on this
   * modal.
   */
  onSwitchToAutoMode?: () => void;
  /**
   * How many permission requests are waiting, including this one (Claude
   * Code 2.1.286 parity: "2 of 5" when several stack up — e.g. parallel
   * subagents each asking). This prompt is always the oldest, so it is "1 of
   * N"; answering it brings up the next. Hidden when 1 or omitted.
   */
  queueTotal?: number;
};

export function PermissionPrompt({ request, onResolve, autoModeAvailable, onSwitchToAutoMode, queueTotal }: Props) {
  // SDK 0.3.268 `defaultToNo` — the prompt must not be approvable by a
  // single stray keystroke: open straight on the decline panel instead of
  // requiring a click on "Deny…" first.
  const [showDeny, setShowDeny] = useState(!!request.defaultToNo);
  const [feedback, setFeedback] = useState("");
  const [showInput, setShowInput] = useState(false);

  // CC 2.1.211 — the title/description are untrusted text (a tool-authored
  // prompt, an MCP server's label) the user reads first, so they get the same
  // bidi/zero-width visualization as the tool input below.
  const summaryVis = visualizeInvisibleUnicode(
    request.title ?? `Claude wants to use ${request.displayName ?? request.toolName}`,
  );
  const summary = summaryVis.visualized;
  const descriptionVis = request.description
    ? visualizeInvisibleUnicode(request.description)
    : null;
  // CC 2.1.301 — a hook raised this ask. The row shows for every hook ask;
  // the reason only when the hook gave one. It's hook-authored (untrusted)
  // text, so it gets the same invisible-character treatment.
  const hookAsk = request.hookAsk;
  const hookReasonVis = hookAsk?.reason ? visualizeInvisibleUnicode(hookAsk.reason) : null;
  // CC 2.1.329 — "Fixed the permission prompt for Bash, Edit, Write and other
  // built-in tools not showing why a safety check asks". The engine's warning
  // (a sensitive path, an unparseable or compound command) rides
  // `safetyReason`. It quotes model-chosen paths and commands, so it gets the
  // invisible-character treatment; skipped when it only repeats the subtitle.
  const safetyReason =
    request.safetyReason && request.safetyReason.trim() !== request.description?.trim()
      ? request.safetyReason
      : undefined;
  const safetyReasonVis = safetyReason ? visualizeInvisibleUnicode(safetyReason) : null;
  // CC 2.1.336 — "warn before a worktree removal discards work". An
  // ExitWorktree removal always says that work may be lost; the engine's own
  // reason (uncommitted files, commits not on the base branch) is quoted when
  // it gave one. It names branches and counts, so it gets the same
  // invisible-character treatment; skipped when it only repeats the subtitle.
  const worktreeRemoval = request.worktreeRemoval;
  const worktreeReason =
    worktreeRemoval?.reason && worktreeRemoval.reason.trim() !== request.description?.trim()
      ? worktreeRemoval.reason
      : undefined;
  const worktreeReasonVis = worktreeReason ? visualizeInvisibleUnicode(worktreeReason) : null;
  // CC 2.1.310 — the file this ask is about is a symlink; say where it leads
  // (resolved server-side, see `resolvePermissionSymlink`). The target is a
  // filesystem name the model chose, so it gets the invisible-character
  // treatment too.
  const symlink = request.symlink;
  const symlinkTargetVis = symlink ? visualizeInvisibleUnicode(symlink.target) : null;
  // CC 2.1.321 parity — "[VSCode] Fixed a plugin's permission request
  // showing a name with hidden characters". The source badge's server name is
  // untrusted (sdk.d.ts: a non-`sdk` server's name, including one a plugin
  // ships, is "untrusted text, escape it before display"), so it gets the
  // same treatment as every other name on this card — the engine's wider
  // *name* set (`visualizeHiddenNameUnicode`: LRM/RLM, ZWJ, Hangul fillers,
  // NBSP, U+16910, …), since a name that merely looks like another one is the
  // risk here, not just bidi overrides.
  const mcpNameVis = request.mcpServer ? visualizeHiddenNameUnicode(request.mcpServer.name) : null;
  // SDK 0.3.268 `suppressAlwaysAllowRule` — the rule an "Always allow" click
  // would write grants more than this ask's own action, so hide all three
  // standing-grant buttons. The auto-mode tip button is itself a one-click
  // standing grant (switches the whole session into Auto mode), so it's
  // hidden under the same flag — and also under `defaultToNo`, since it's a
  // one-key approve shortcut that flag explicitly rules out.
  //
  // CC 2.1.331 — "Changed permission cards to show only Yes and No when
  // `allowManagedPermissionRulesOnly` is set and the card would offer an allow
  // rule". Under that managed policy the engine ignores the rule an Always
  // click writes, so the next identical call would ask again; hide them (and
  // the rule hint and auto-mode tip with them) the same way.
  //
  // SDK 0.3.339 `autoModeUnchecked` — an allow covers this call only (the SDK
  // drops permission updates sent with it), so the standing grants go too.
  const hideAlwaysButtons =
    !!request.suppressAlwaysAllowRule || !!request.managedRulesOnly || !!request.autoModeUnchecked;
  // CC 2.1.235 — the narrow rule(s) an "Always allow" click will actually
  // write, from the SDK's suggestions. Rendered as `Tool(ruleContent)` so the
  // user sees they're granting `Bash(git status:*)`, not all of `Bash`.
  const alwaysRuleLabels = (request.suggestedRules ?? []).map((r) =>
    r.ruleContent ? `${r.toolName}(${r.ruleContent})` : r.toolName,
  );
  // CC 2.1.211 — the tool input is untrusted text the user is about to
  // authorise; surface any bidi-override / zero-width characters as visible
  // `‹U+XXXX›` tokens so a Trojan-Source command can't disguise what it runs.
  const { visualized: inputText, count: inputHiddenCount } = visualizeInvisibleUnicode(
    JSON.stringify(request.input, null, 2),
  );
  // Fire the banner if hidden/bidi chars appear anywhere the user reads: the
  // title, the description, the tool input, or a hook's reason (CC 2.1.301).
  const hiddenCharCount =
    summaryVis.count + (descriptionVis?.count ?? 0) + inputHiddenCount + (hookReasonVis?.count ?? 0) +
    (safetyReasonVis?.count ?? 0) + (symlinkTargetVis?.count ?? 0) + (mcpNameVis?.count ?? 0) +
    (worktreeReasonVis?.count ?? 0);
  const hideAutoModeTip = hideAlwaysButtons || !!request.defaultToNo;
  const denyButtonRef = useRef<HTMLButtonElement | null>(null);

  // CC 2.1.318 / 2.1.327 — when this request appeared (see `prompt-arm.ts`).
  // Set in an effect keyed by requestId, not the listener effect below: that
  // one re-runs on every render because `onResolve` is a fresh arrow each time.
  const armedAtRef = useRef<number | null>(null);
  useEffect(() => {
    armedAtRef.current = performance.now();
    return armPrompt();
  }, [request.requestId]);

  // Split view: two panes can each be showing a prompt; a keypress belongs to
  // the pane the user is working in, never to both.
  const paneActiveRef = useChatPaneActiveRef();
  // CC 2.1.347 — the docked non-blocking card binds no window Escape: the
  // composer stays usable under it, and an Esc meant for the composer must
  // not dismiss an ask Claude isn't even waiting on.
  const nonBlocking = !!request.nonBlocking;
  useEffect(() => {
    if (nonBlocking) return;
    function onKey(e: KeyboardEvent) {
      if (isImeComposing(e)) return; // CC 2.1.329: the IME owns a composing key
      if (!paneActiveRef.current) return;
      // Ignore auto-repeat: with a queue, a held Escape would otherwise deny
      // every stacked request in a row, including ones never seen.
      if (e.key !== "Escape" || e.repeat) return;
      // CC 2.1.318 — an Escape typed (for the composer) just before this
      // prompt appeared must not deny it unseen. CC 2.1.327 — but a
      // deliberate Esc on a just-shown prompt still denies.
      if (shouldIgnorePromptEscape(e, armedAtRef.current)) return;
      onResolve({ kind: "deny" });
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onResolve, paneActiveRef, nonBlocking]);

  // `defaultToNo`: put focus on the decline action explicitly rather than
  // relying on the `autoFocus` DOM attribute, which is unreliable once this
  // modal (and its already-autofocused composer sibling) mounts after the
  // initial page load — a second competing `autoFocus` element doesn't
  // reliably win the browser's autofocus processing at that point.
  //
  // CC 2.1.299 parity — "Fixed Enter answering a question or permission
  // prompt that had been held back while you typed an unsent message". If the
  // prompt pops up while the user is mid-draft in the composer (or any text
  // field), leave focus where it is: stealing it would make the Enter they
  // press to send their message deny this request unseen. They can still
  // click / Tab to the buttons, and Escape still denies.
  useEffect(() => {
    if (!request.defaultToNo) return;
    if (request.nonBlocking) return; // CC 2.1.347 — docked card never takes focus
    if (isTypingInField(document.activeElement)) return;
    denyButtonRef.current?.focus();
    // Runs once per request — `requestId` is a stable per-prompt identity.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request.requestId]);

  // CC 2.1.347 — "Added a prompt to allow an action that auto mode blocked,
  // shown when Claude stops without it". Claude already moved on, so this
  // isn't a modal: a card docked above the composer (which stays usable)
  // offering Allow once / Allow for this session, plus Dismiss (a deny, so
  // the session doesn't read "needs input" forever). The engine runs the
  // action itself once the ask resolves to allow.
  if (nonBlocking) {
    const command = typeof request.input.command === "string" ? request.input.command : null;
    const commandVis = command ? visualizeInvisibleUnicode(command) : null;
    // CC 2.1.353 — "Improved the prompt after auto mode blocks a command: it
    // shows Claude's description of the command". That's the tool input's own
    // `description` (model-written, so it gets the invisible-character
    // treatment); skipped when it only repeats the bridge's subtitle.
    const claudeDescription =
      command && typeof request.input.description === "string" && request.input.description.trim()
        ? request.input.description.trim()
        : null;
    const claudeDescriptionVis =
      claudeDescription && claudeDescription !== request.description?.trim()
        ? visualizeInvisibleUnicode(claudeDescription)
        : null;
    // The whole input is what an allow authorises, so the CC 2.1.211 hidden
    // character count covers all of it (plus every untrusted row shown here),
    // same as the modal's — not just the command. When there's no command
    // (Edit, Write, WebFetch, MCP…), or the input hides characters outside
    // it, offer the modal's collapsible "Tool input" disclosure so the
    // arguments can be read before allowing.
    const showInputDisclosure = !commandVis || inputHiddenCount > commandVis.count;
    const rowClass =
      "mt-1 flex items-start gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 text-[11px] text-amber-200";
    return (
      <div
        data-testid="permission-nonblocking"
        data-permission-docked
        // Focus target for the Activity panel's "review" link: the card
        // itself, never Allow once, so a stray Enter can't approve it.
        tabIndex={-1}
        role="region"
        aria-label="Action auto mode blocked"
        className="mx-auto mb-2 w-full max-w-[var(--chat-col)] rounded-lg border border-amber-500/40 bg-[var(--panel)] shadow-lg focus:outline-none focus:ring-1 focus:ring-amber-400/60"
      >
        <div className="flex items-start gap-2.5 px-3 py-2.5">
          <div className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-amber-500/15 text-amber-300">
            <ShieldAlert className="h-3.5 w-3.5" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5 text-[11px] font-medium text-amber-200">
              <span>Auto mode blocked this, so Claude finished without it. Allow it now?</span>
              {request.agentId && (
                <span
                  data-testid="permission-nonblocking-agent-badge"
                  className="inline-flex items-center rounded-full border border-[var(--accent)]/30 bg-[var(--accent)]/10 px-1.5 py-0.5 font-mono text-[9px] font-normal text-[var(--accent)]"
                >
                  Subagent · {request.agentId}
                </span>
              )}
            </div>
            <div
              data-testid="permission-nonblocking-title"
              className="mt-0.5 text-sm [overflow-wrap:anywhere]"
            >
              {summary}
              {request.mcpServer && (
                <span className="ml-1.5 font-mono text-[10px] text-[var(--muted)]">
                  (MCP · {mcpNameVis?.visualized ?? request.mcpServer.name})
                </span>
              )}
            </div>
            {descriptionVis && (
              <div className="mt-0.5 max-h-16 overflow-y-auto text-xs text-[var(--muted)] [overflow-wrap:anywhere] scroll-thin">
                {descriptionVis.visualized}
              </div>
            )}
            {claudeDescriptionVis && (
              <div
                data-testid="permission-nonblocking-claude-description"
                className="mt-1 text-xs [overflow-wrap:anywhere]"
              >
                <span className="text-[var(--muted)]">Claude: </span>
                {claudeDescriptionVis.visualized}
              </div>
            )}
            {commandVis && (
              <pre
                data-testid="permission-nonblocking-command"
                className="mt-1 max-h-24 overflow-auto rounded bg-[var(--panel-2)] px-2 py-1 font-mono text-xs whitespace-pre-wrap [overflow-wrap:anywhere] scroll-thin"
              >
                {commandVis.visualized}
              </pre>
            )}
            {/* CC 2.1.347 — the modal's why-is-this-asking rows, compacted. */}
            {hookAsk && (
              <div
                data-testid="permission-nonblocking-hook-reason"
                title="A PreToolUse hook answered 'ask' for this call"
                className={cn(rowClass, "border-sky-500/30 bg-sky-500/10 text-sky-200")}
              >
                <Webhook className="mt-0.5 h-3 w-3 shrink-0" />
                <span className="min-w-0 break-words">
                  <span className="font-medium">Asked by a hook{hookReasonVis ? ":" : ""}</span>
                  {hookReasonVis && <>{" "}{hookReasonVis.visualized}</>}
                </span>
              </div>
            )}
            {safetyReasonVis && (
              <div
                data-testid="permission-nonblocking-safety-reason"
                title="One of Claude Code's safety checks flagged this call"
                className={rowClass}
              >
                <ShieldAlert className="mt-0.5 h-3 w-3 shrink-0" />
                <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
                  <span className="font-medium">Why:</span> {safetyReasonVis.visualized}
                </span>
              </div>
            )}
            {worktreeRemoval && (
              <div data-testid="permission-nonblocking-worktree-removal" className={rowClass}>
                <GitBranch className="mt-0.5 h-3 w-3 shrink-0" />
                <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
                  {worktreeReasonVis ? (
                    <>
                      <span className="font-medium">Remove this worktree?</span> {worktreeReasonVis.visualized}
                    </>
                  ) : (
                    <span className="font-medium">Removing this worktree may discard any work in it.</span>
                  )}
                </span>
              </div>
            )}
            {symlink && symlinkTargetVis && (
              <div
                data-testid="permission-nonblocking-symlink-target"
                data-outside-working-dirs={symlink.outsideWorkingDirs ? "true" : undefined}
                title="The path in this request is a symbolic link — this is the file it actually resolves to"
                className={rowClass}
              >
                <Link2 className="mt-0.5 h-3 w-3 shrink-0" />
                <span className="min-w-0 break-all">
                  {symlink.outsideWorkingDirs ? (
                    <>
                      Will {symlink.operation} <code className="font-mono text-amber-100">{symlinkTargetVis.visualized}</code>{" "}
                      <span className="font-medium">(outside working directory)</span> via a symlink
                    </>
                  ) : (
                    <>
                      Symlink target: <code className="font-mono text-amber-100">{symlinkTargetVis.visualized}</code>
                    </>
                  )}
                </span>
              </div>
            )}
            {showInputDisclosure && (
              <>
                <button
                  type="button"
                  data-testid="permission-nonblocking-input-toggle"
                  aria-expanded={showInput}
                  onClick={() => setShowInput((s) => !s)}
                  className="mt-1 flex items-center gap-1 text-[10px] uppercase tracking-wide text-[var(--muted)] hover:text-[var(--foreground)]"
                >
                  {showInput ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}
                  Tool input — {request.toolName}
                </button>
                {showInput && (
                  <pre
                    data-testid="permission-nonblocking-input"
                    className="mt-1 max-h-40 overflow-auto rounded bg-[var(--panel-2)] px-2 py-1 font-mono text-xs whitespace-pre-wrap [overflow-wrap:anywhere] scroll-thin"
                  >
                    {inputText}
                  </pre>
                )}
              </>
            )}
            {hiddenCharCount > 0 && (
              <div
                data-testid="permission-nonblocking-hidden-chars"
                className="mt-1 flex items-center gap-1.5 text-[11px] text-amber-300"
              >
                <Shield className="h-3 w-3 shrink-0" />
                Contains {hiddenCharCount} hidden/bidi character{hiddenCharCount === 1 ? "" : "s"}, shown as{" "}
                <code className="font-mono">‹U+…›</code> — read it carefully.
              </div>
            )}
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/50 px-3 py-2">
          <button
            data-testid="permission-nonblocking-allow-once"
            onClick={() => onResolve({ kind: "allow_once" })}
            className="rounded-md bg-[var(--accent)] px-2.5 py-1 text-xs text-white hover:opacity-90"
          >
            Allow once
          </button>
          {!hideAlwaysButtons && (
            <button
              data-testid="permission-nonblocking-always"
              onClick={() => onResolve({ kind: "allow_always_session" })}
              title={
                alwaysRuleLabels.length > 0
                  ? `Allow ${alwaysRuleLabels.join(", ")} for the rest of this session`
                  : `Allow every ${request.toolName} call for the rest of this session`
              }
              className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-2.5 py-1 text-xs hover:bg-[var(--panel-2)]"
            >
              {/* CC 2.1.347 — same scope as the modal's "Always (session)";
                  a bare "Always allow" would read as a permanent grant. */}
              Allow for this session
              {alwaysRuleLabels.length > 0 && (
                <code className="ml-1.5 font-mono text-[10px] text-[var(--muted)]">{alwaysRuleLabels.join(", ")}</code>
              )}
            </button>
          )}
          <button
            data-testid="permission-nonblocking-dismiss"
            onClick={() => onResolve({ kind: "deny" })}
            title="Leave it blocked"
            className="ml-auto rounded-md border border-[var(--border)] bg-[var(--panel)] px-2.5 py-1 text-xs text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
          >
            Dismiss
          </button>
        </div>
      </div>
    );
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      data-permission-modal
      data-default-to-no={request.defaultToNo ? "true" : undefined}
    >
      {/* CC 2.1.328 — "Fixed the permission prompt cutting off its No button,
          reply field or title when the panel is low or a command, URL or
          description is long". The card is capped to the window. The answer
          buttons and the deny field stay put at the bottom; everything above
          them scrolls, starting at the title, and a long path or URL wraps
          instead of running off the side. (A fixed header would not do: the
          deny button takes focus under `defaultToNo`, and a card too tall to
          fit was scrolled to it, pushing the title out of view.) */}
      <div
        data-testid="permission-card"
        className="flex max-h-[calc(100dvh-2rem)] w-[min(620px,92vw)] flex-col overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--panel)] shadow-2xl"
      >
        <div data-testid="permission-scroll" className="min-h-0 flex-1 overflow-y-auto scroll-thin">
          <div className="flex items-start gap-3 border-b border-[var(--border)] px-4 py-3">
            <div className="mt-0.5 flex h-7 w-7 items-center justify-center rounded-md bg-[var(--accent)]/15 text-[var(--accent)]">
              <Shield className="h-3.5 w-3.5" />
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-[11px] uppercase tracking-wide text-[var(--muted)]">
                <span>Permission required</span>
                {queueTotal !== undefined && queueTotal > 1 && (
                  <span
                    data-testid="permission-queue-count"
                    title={`${queueTotal - 1} more waiting after this one`}
                    className="rounded-full border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-0.5 font-mono text-[9px] normal-case tracking-normal text-[var(--foreground)]"
                  >
                    1 of {queueTotal}
                  </span>
                )}
                {request.agentId && (
                  <span
                    data-testid="permission-agent-badge"
                    className="inline-flex items-center gap-1 rounded-full border border-[var(--accent)]/30 bg-[var(--accent)]/10 px-1.5 py-0.5 font-mono text-[9px] normal-case tracking-normal text-[var(--accent)]"
                  >
                    Subagent · {request.agentId}
                  </span>
                )}
                {request.mcpServer && (
                  <span
                    data-testid="permission-mcp-source-badge"
                    title="Which MCP server is serving this tool, and where its definition came from"
                    className={cn(
                      "inline-flex items-center gap-1 rounded-full border px-1.5 py-0.5 font-mono text-[9px] normal-case tracking-normal",
                      request.mcpServer.source === "sdk"
                        ? "border-[var(--accent)]/30 bg-[var(--accent)]/10 text-[var(--accent)]"
                        : "border-amber-500/30 bg-amber-500/10 text-amber-300",
                    )}
                  >
                    MCP · {mcpNameVis?.visualized ?? request.mcpServer.name} ({request.mcpServer.source})
                  </span>
                )}
              </div>
              <div data-testid="permission-title" className="mt-0.5 text-sm font-medium [overflow-wrap:anywhere]">
                {summary}
              </div>
              {descriptionVis && (
                <div className="mt-1 max-h-32 overflow-y-auto text-xs text-[var(--muted)] [overflow-wrap:anywhere] scroll-thin">
                  {descriptionVis.visualized}
                </div>
              )}
              {hookAsk && (
                <div
                  data-testid="permission-hook-reason"
                  title="A PreToolUse hook answered 'ask' for this call, so Claude Code is asking you"
                  className="mt-1.5 flex items-start gap-1.5 rounded border border-sky-500/30 bg-sky-500/10 px-2 py-1 text-xs text-sky-200"
                >
                  <Webhook className="mt-0.5 h-3 w-3 shrink-0" />
                  <span className="min-w-0 break-words">
                    <span className="font-medium">Asked by a hook{hookReasonVis ? ":" : ""}</span>
                    {hookReasonVis && <>{" "}{hookReasonVis.visualized}</>}
                  </span>
                </div>
              )}
              {request.autoModeUnchecked && (
                <div
                  data-testid="permission-auto-mode-unchecked"
                  title="Auto mode could not run its safety check for this call, so it is asking you instead of refusing"
                  className="mt-1.5 flex items-start gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-xs text-amber-200"
                >
                  <ShieldAlert className="mt-0.5 h-3 w-3 shrink-0" />
                  <span className="min-w-0 [overflow-wrap:anywhere]">
                    <span className="font-medium">Auto mode&apos;s safety check didn&apos;t run.</span>{" "}
                    Allowing covers this call only.
                  </span>
                </div>
              )}
              {safetyReasonVis && (
                <div
                  data-testid="permission-safety-reason"
                  title="One of Claude Code's safety checks flagged this call, so it is asking you"
                  className="mt-1.5 flex items-start gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-xs text-amber-200"
                >
                  <ShieldAlert className="mt-0.5 h-3 w-3 shrink-0" />
                  <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
                    <span className="font-medium">Why Claude Code is asking:</span> {safetyReasonVis.visualized}
                  </span>
                </div>
              )}
              {worktreeRemoval && (
                <div
                  data-testid="permission-worktree-removal"
                  title="Removing a worktree deletes its folder and branch checkout; uncommitted files and unmerged commits in it can be lost"
                  className="mt-1.5 flex items-start gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-xs text-amber-200"
                >
                  <GitBranch className="mt-0.5 h-3 w-3 shrink-0" />
                  {/* The engine's reason already says what will be lost (and
                      that it's permanent); the generic line stands in when
                      it gave none. */}
                  <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
                    {worktreeReasonVis ? (
                      <>
                        <span className="font-medium">Remove this worktree?</span>{" "}
                        <span data-testid="permission-worktree-removal-reason">{worktreeReasonVis.visualized}</span>
                      </>
                    ) : (
                      <span className="font-medium">Removing this worktree may discard any work in it.</span>
                    )}
                  </span>
                </div>
              )}
              {symlink && symlinkTargetVis && (
                <div
                  data-testid="permission-symlink-target"
                  data-outside-working-dirs={symlink.outsideWorkingDirs ? "true" : undefined}
                  title="The path in this request is a symbolic link — this is the file it actually resolves to"
                  className="mt-1.5 flex items-start gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-xs text-amber-200"
                >
                  <Link2 className="mt-0.5 h-3 w-3 shrink-0" />
                  <span className="min-w-0 break-all">
                    {symlink.outsideWorkingDirs ? (
                      <>
                        This will {symlink.operation}{" "}
                        <code className="font-mono text-amber-100">{symlinkTargetVis.visualized}</code>{" "}
                        <span className="font-medium">(outside working directory)</span> via a symlink
                      </>
                    ) : (
                      <>
                        Symlink target:{" "}
                        <code className="font-mono text-amber-100">{symlinkTargetVis.visualized}</code>
                      </>
                    )}
                  </span>
                </div>
              )}
            </div>
          </div>

          <div className="px-4 py-3">
            <button
              onClick={() => setShowInput((s) => !s)}
              className="mb-2 flex items-center gap-1.5 text-[10px] uppercase tracking-wide text-[var(--muted)] hover:text-[var(--foreground)]"
            >
              {showInput ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}
              Tool input — {request.toolName}
            </button>
            {hiddenCharCount > 0 && (
              <div
                data-testid="permission-hidden-chars"
                className="mb-2 flex items-center gap-1.5 rounded border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-[11px] text-amber-300"
              >
                <Shield className="h-3 w-3 shrink-0" />
                Contains {hiddenCharCount} hidden/bidi character{hiddenCharCount === 1 ? "" : "s"}, shown
                below as <code className="font-mono">‹U+…›</code> — read the command carefully.
              </div>
            )}
            {showInput && (
              <pre className="max-h-60 overflow-auto rounded bg-[var(--panel-2)] p-2 font-mono text-xs whitespace-pre-wrap scroll-thin">
                {inputText}
              </pre>
            )}
          </div>

          {request.toolName === "Bash" && autoModeAvailable && onSwitchToAutoMode && !hideAutoModeTip && (
            <div
              data-testid="permission-auto-mode-tip"
              className="flex flex-wrap items-center gap-2 border-t border-[var(--border)] bg-[var(--accent)]/5 px-4 py-2 text-xs text-[var(--muted)]"
            >
              <Lightbulb className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
              <span>Tip: Auto mode runs safe commands like this without asking each time.</span>
              <button
                onClick={() => {
                  onSwitchToAutoMode();
                  onResolve({ kind: "allow_once" });
                }}
                className="ml-auto shrink-0 rounded-md border border-[var(--accent)]/40 bg-[var(--accent)]/10 px-2 py-1 font-medium text-[var(--accent)] hover:bg-[var(--accent)]/20"
              >
                Yes, and switch to auto mode
              </button>
            </div>
          )}

          {!hideAlwaysButtons && (
            <div
              data-testid="permission-always-rule"
              className="border-t border-[var(--border)] bg-[var(--panel-2)]/50 px-4 pt-2 text-[11px] text-[var(--muted)]"
            >
              {alwaysRuleLabels.length > 0 ? (
                <>
                  “Always” saves{" "}
                  {alwaysRuleLabels.map((label, i) => (
                    <span key={label}>
                      {i > 0 && ", "}
                      <code className="rounded bg-[var(--panel)] px-1 font-mono text-[var(--foreground)]">
                        {label}
                      </code>
                    </span>
                  ))}
                  {" "}— not the whole tool.
                </>
              ) : (
                // CC 2.1.235 — the SDK offered no narrow rule for this call, so
                // "Always" can only grant the whole tool. Say so explicitly
                // rather than letting the broad grant happen silently.
                <span className="text-amber-400">
                  “Always” saves the whole{" "}
                  <code className="rounded bg-[var(--panel)] px-1 font-mono">{request.toolName}</code>{" "}
                  tool — every call it can make, not just this one.
                </span>
              )}
            </div>
          )}
        </div>

        <div className="shrink-0">
          <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/50 px-4 py-3">
            <button
              onClick={() => onResolve({ kind: "allow_once" })}
              className="rounded-md bg-[var(--accent)] px-3 py-1.5 text-sm text-white hover:opacity-90"
            >
              Allow once
            </button>
            {!hideAlwaysButtons && (
              <>
                <button
                  onClick={() => onResolve({ kind: "allow_always_session" })}
                  className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
                  title="Allow this tool for the rest of this session"
                >
                  Always (session)
                </button>
                <button
                  onClick={() => onResolve({ kind: "allow_always_save", destination: "projectSettings" })}
                  className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
                  title="Save an allow rule to .claude/settings.json"
                >
                  Always (project)
                </button>
                <button
                  onClick={() => onResolve({ kind: "allow_always_save", destination: "userSettings" })}
                  className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
                  title="Save an allow rule to ~/.claude/settings.json"
                >
                  Always (user)
                </button>
              </>
            )}
            <div className="ml-auto flex items-center gap-2">
              <button
                onClick={() => setShowDeny((s) => !s)}
                className="rounded-md border border-red-500/40 bg-red-500/10 px-3 py-1.5 text-sm text-red-300 hover:bg-red-500/20"
              >
                {showDeny ? "Cancel deny" : "Deny…"}
              </button>
            </div>
          </div>

          {showDeny && (
            <div className="border-t border-[var(--border)] bg-[var(--panel)]/60 px-4 py-3">
              <label className="mb-1 block text-[10px] uppercase tracking-wide text-[var(--muted)]">
                Optional feedback for Claude
              </label>
              <textarea
                // Skip the native autofocus when `defaultToNo` puts explicit
                // focus on the deny button instead (see the ref effect above)
                // — two competing autoFocus elements is unreliable.
                autoFocus={!request.defaultToNo}
                value={feedback}
                onChange={(e) => setFeedback(e.target.value)}
                placeholder="Why are you denying this? (sent back to Claude as the deny message)"
                rows={2}
                className="w-full resize-none rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-2 text-xs focus:border-[var(--accent)]/60 focus:outline-none"
              />
              <div className="mt-2 flex justify-end gap-2">
                <button
                  ref={denyButtonRef}
                  onClick={() => onResolve({ kind: "deny" })}
                  // `defaultToNo`: this is the prompt's decline option — see
                  // the ref effect above, which focuses it explicitly so
                  // Enter denies rather than approves.
                  className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-xs hover:bg-[var(--panel-2)]"
                >
                  Deny without feedback
                </button>
                <button
                  onClick={() => onResolve({ kind: "deny", message: feedback || undefined })}
                  className="rounded-md bg-red-500/90 px-3 py-1.5 text-xs text-white hover:bg-red-500"
                >
                  Deny with feedback
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
