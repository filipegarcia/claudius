import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PermissionResult } from "@anthropic-ai/claude-agent-sdk";

import { PermissionPrompt } from "@/components/chat/PermissionPrompt";
import { PermissionPending } from "@/components/panels/widgets/PermissionPending";
import { Session } from "@/lib/server/session";
import { openDb } from "@/lib/server/db";
import type { PermissionRequestEvent, ServerEvent } from "@/lib/shared/events";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.347 — "Added a prompt to allow an action that auto mode blocked,
 * shown when Claude stops without it". The SDK raises it as an ordinary
 * `canUseTool` call carrying `nonBlocking: true` (sent at runtime, missing
 * from the public type): Claude isn't waiting on the answer, so the host may
 * leave its message box in place.
 *
 * Pinned here: the flag reaches the permission request (and its reconnect
 * re-emit); a non-blocking ask reads "needs_input" on an idle session but
 * doesn't stop the next message being sent, and that turn reads "running";
 * Dismiss doesn't relabel the blocked call as rejected by the user; and the
 * card renders docked (no modal backdrop) with Allow once / Allow for this
 * session / Dismiss, plus the modal's input disclosure and why-rows. The
 * in-browser check is
 * tests/e2e/cc-parity-2.1.347-nonblocking-permission.spec.ts.
 */

describe("Session (session.ts)", () => {
  const CWD = "/tmp/fake-cc-parity-2-1-347-nonblocking-cwd";
  let tmp: TmpHome;
  beforeEach(async () => {
    tmp = makeTempHome();
    await openDb(CWD);
  });
  afterEach(() => tmp.restore());

  type Internals = {
    canUseTool: (toolName: string, input: Record<string, unknown>, ctx: Record<string, unknown>) => Promise<PermissionResult>;
    broadcast: (ev: ServerEvent) => void;
    subscribe: Session["subscribe"];
    resolvePermission: Session["resolvePermission"];
    getStatus: Session["getStatus"];
    hasPendingUserPrompts: Session["hasPendingUserPrompts"];
    isIdleForDispatch: Session["isIdleForDispatch"];
    sendInput: Session["sendInput"];
    userRejectedToolUseIds: Set<string>;
  };

  function makeSession(id: string) {
    const s = new Session({ id, cwd: CWD }) as unknown as Internals;
    const events: ServerEvent[] = [];
    const orig = s.broadcast.bind(s);
    s.broadcast = (ev) => {
      events.push(ev);
      orig(ev);
    };
    const ask = (toolUseID: string, extra: Record<string, unknown> = {}) =>
      s.canUseTool("Bash", { command: "git push" }, {
        signal: new AbortController().signal,
        toolUseID,
        suggestions: [],
        ...extra,
      });
    const requests = () => events.filter((e): e is PermissionRequestEvent => e.type === "permission_request");
    const statuses = () =>
      events.flatMap((e) => (e.type === "turn_status" ? [(e as { status: string }).status] : []));
    return { s, ask, requests, statuses };
  }

  test("nonBlocking is forwarded onto the request only when the SDK sets it to true", async () => {
    const { s, ask, requests } = makeSession("nonblocking-meta");
    const p1 = ask("tu-plain");
    const p2 = ask("tu-nb", { nonBlocking: true });
    const p3 = ask("tu-junk", { nonBlocking: "yes" });
    expect(requests().map((r) => r.nonBlocking)).toEqual([undefined, true, undefined]);

    // The reconnect re-emit carries it too, so a reload shows the docked card.
    const replayed: ServerEvent[] = [];
    const unsub = s.subscribe((ev) => replayed.push(ev));
    const re = replayed.filter((e): e is PermissionRequestEvent => e.type === "permission_request");
    expect(re.find((r) => r.toolUseId === "tu-nb")?.nonBlocking).toBe(true);
    unsub();

    for (const r of requests()) s.resolvePermission(r.requestId, { kind: "deny" });
    await Promise.all([p1, p2, p3]);
  });

  test("a non-blocking ask reads needs_input but doesn't hold up dispatch", async () => {
    const { s, ask, requests } = makeSession("nonblocking-dispatch");
    expect(s.isIdleForDispatch()).toBe(true);

    const p = ask("tu-nb", { nonBlocking: true });
    // Still shown as waiting (tab dot / sessions list), and the reaper still
    // keeps the session alive...
    expect(s.getStatus()).toBe("needs_input");
    expect(s.hasPendingUserPrompts()).toBe(true);
    // ...but the next message goes straight out.
    expect(s.isIdleForDispatch()).toBe(true);

    // A blocking ask on top does hold dispatch.
    const q = ask("tu-block");
    expect(s.isIdleForDispatch()).toBe(false);

    for (const r of requests()) s.resolvePermission(r.requestId, { kind: "allow_once" });
    await Promise.all([p, q]);
    expect(s.getStatus()).toBe("idle");
    expect(s.isIdleForDispatch()).toBe(true);
  });

  test("a message sent while the docked card is up reads running, and says so", async () => {
    const { s, ask, requests, statuses } = makeSession("nonblocking-send");
    const p = ask("tu-nb", { nonBlocking: true });
    expect(s.getStatus()).toBe("needs_input");
    expect(statuses().at(-1)).toBe("needs_input");

    // Review fix: getStatus() used to check every pending prompt before
    // `turnInFlight`, so the new turn kept reading needs_input and no
    // turn_status went out (the sent bubble stayed dimmed, the tab dot said
    // "Needs input" while Claude worked).
    s.sendInput("also tag the release");
    expect(s.getStatus()).toBe("running");
    expect(statuses().at(-1)).toBe("running");
    // The card is still pending, and still keeps the session alive.
    expect(s.hasPendingUserPrompts()).toBe(true);

    // A blocking ask raised in that turn wins over running.
    const q = ask("tu-block");
    expect(s.getStatus()).toBe("needs_input");

    for (const r of requests()) s.resolvePermission(r.requestId, { kind: "allow_once" });
    await Promise.all([p, q]);
    expect(s.getStatus()).toBe("running");
  });

  test("Dismiss denies the engine without relabelling the blocked call as rejected by the user", async () => {
    const { s, ask, requests, statuses } = makeSession("nonblocking-dismiss");
    const p = ask("tu-nb", { nonBlocking: true });
    expect(s.resolvePermission(requests()[0].requestId, { kind: "deny" })).toBe(true);
    await expect(p).resolves.toMatchObject({ behavior: "deny" });
    // No "Not run · rejected" re-stamp armed for the already-blocked call.
    expect(s.userRejectedToolUseIds.has("tu-nb")).toBe(false);
    // Nothing is running, so the session drops to idle and says so.
    expect(s.getStatus()).toBe("idle");
    expect(statuses().at(-1)).toBe("idle");

    // A blocking deny still arms it.
    const q = ask("tu-block");
    s.resolvePermission(requests()[1].requestId, { kind: "deny" });
    await q;
    expect(s.userRejectedToolUseIds.has("tu-block")).toBe(true);
  });
});

describe("PermissionPrompt — docked non-blocking card", () => {
  const base: PermissionRequestEvent = {
    type: "permission_request",
    requestId: "r1",
    toolName: "Bash",
    toolUseId: "t1",
    input: { command: "git push origin main" },
    suggestedRules: [{ toolName: "Bash", ruleContent: "git push:*" }],
    nonBlocking: true,
  };
  const render = (extra: Partial<PermissionRequestEvent> = {}) =>
    renderToStaticMarkup(
      createElement(PermissionPrompt, {
        request: { ...base, ...extra },
        onResolve: () => {},
        autoModeAvailable: true,
        onSwitchToAutoMode: () => {},
      }),
    );

  test("renders the docked card with its three choices, not the modal", () => {
    const html = render();
    expect(html).toContain('data-testid="permission-nonblocking"');
    expect(html).not.toContain("data-permission-modal");
    expect(html).not.toContain("fixed inset-0");
    expect(html).toContain("Auto mode blocked this, so Claude finished without it. Allow it now?");
    expect(html).toContain("Allow for this session");
    expect(html).not.toContain("Always allow");
    expect(html).toContain('data-testid="permission-nonblocking-allow-once"');
    expect(html).toContain('data-testid="permission-nonblocking-always"');
    expect(html).toContain('data-testid="permission-nonblocking-dismiss"');
    expect(html).toContain("git push origin main");
    expect(html).toContain("Bash(git push:*)");
    // No auto-mode tip: the session is already in auto mode.
    expect(html).not.toContain('data-testid="permission-auto-mode-tip"');
    // A Bash command is shown inline; no disclosure, no hidden-char banner.
    expect(html).not.toContain('data-testid="permission-nonblocking-input-toggle"');
    expect(html).not.toContain("permission-nonblocking-hidden-chars");
    // Never the modal's testid (two would collide when a modal is also up).
    expect(html).not.toContain('data-testid="permission-hidden-chars"');
  });

  test("with no command, offers the tool-input disclosure and counts hidden characters in the whole input", () => {
    const html = render({
      toolName: "Edit",
      input: { file_path: "src/a\u202Eb.ts", old_string: "x", new_string: "y\u200B" },
      suggestedRules: [],
    });
    expect(html).toContain('data-testid="permission-nonblocking-input-toggle"');
    expect(html).toContain("Tool input — Edit");
    expect(html).not.toContain('data-testid="permission-nonblocking-command"');
    expect(html).toMatch(/data-testid="permission-nonblocking-hidden-chars"[^>]*>.*Contains 2 hidden/);
    expect(html).not.toContain('data-testid="permission-hidden-chars"');
  });

  test("a command whose input hides characters elsewhere also gets the disclosure", () => {
    const html = render({ input: { command: "git push", description: "Push\u202E" } });
    expect(html).toContain('data-testid="permission-nonblocking-command"');
    expect(html).toContain('data-testid="permission-nonblocking-input-toggle"');
    expect(html).toContain('data-testid="permission-nonblocking-hidden-chars"');
  });

  test("shows the modal's symlink, safety-reason, hook-reason and subagent rows", () => {
    const html = render({
      toolName: "Write",
      input: { file_path: "link.txt", content: "hi" },
      symlink: { target: "/etc/hosts", outsideWorkingDirs: true, operation: "modify" },
      safetyReason: "Writes outside the project",
      hookAsk: { reason: "policy hook wants a look" },
      agentId: "explore-1",
    });
    expect(html).toContain('data-testid="permission-nonblocking-symlink-target"');
    expect(html).toContain("/etc/hosts");
    expect(html).toContain("(outside working directory)");
    expect(html).toContain('data-testid="permission-nonblocking-safety-reason"');
    expect(html).toContain("Writes outside the project");
    expect(html).toContain('data-testid="permission-nonblocking-hook-reason"');
    expect(html).toContain("policy hook wants a look");
    expect(html).toContain('data-testid="permission-nonblocking-agent-badge"');
    expect(html).toContain("Subagent · explore-1");
    // Docked ids only, never the modal's.
    expect(html).not.toContain('data-testid="permission-symlink-target"');
    expect(html).not.toContain('data-testid="permission-agent-badge"');
  });

  test.each([
    ["suppressAlwaysAllowRule", { suppressAlwaysAllowRule: true }],
    ["autoModeUnchecked", { autoModeUnchecked: true as const }],
    ["managedRulesOnly", { managedRulesOnly: true }],
  ])("hides Always allow under %s", (_name, extra) => {
    const html = render(extra);
    expect(html).toContain('data-testid="permission-nonblocking-allow-once"');
    expect(html).not.toContain('data-testid="permission-nonblocking-always"');
    expect(html).toContain('data-testid="permission-nonblocking-dismiss"');
  });

  test("a blocking request still renders the modal", () => {
    const html = render({ nonBlocking: undefined });
    expect(html).toContain("data-permission-modal");
    expect(html).not.toContain('data-testid="permission-nonblocking"');
  });
});

describe("PermissionPending (Activity panel) — non-blocking ask", () => {
  const base: PermissionRequestEvent = {
    type: "permission_request",
    requestId: "r1",
    toolName: "Bash",
    toolUseId: "t1",
    input: { command: "git push" },
  };

  test("doesn't claim Claude is waiting, and has no pulsing hourglass", () => {
    const html = renderToStaticMarkup(createElement(PermissionPending, { request: { ...base, nonBlocking: true } }));
    expect(html).toContain('data-testid="permission-pending-nonblocking"');
    expect(html).toContain("Auto mode blocked an action — review");
    expect(html).not.toContain("Waiting on your approval");
    expect(html).not.toContain("animate-pulse");
  });

  test("a blocking ask keeps the waiting copy", () => {
    const html = renderToStaticMarkup(createElement(PermissionPending, { request: base }));
    expect(html).toContain("Waiting on your approval — open prompt");
    expect(html).not.toContain("permission-pending-nonblocking");
  });
});
