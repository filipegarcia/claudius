import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PermissionResult } from "@anthropic-ai/claude-agent-sdk";

import { PermissionPrompt } from "@/components/chat/PermissionPrompt";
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
 * re-emit); a non-blocking ask still reads "needs_input" but doesn't stop
 * the next message being sent; and the card renders docked (no modal
 * backdrop) with Allow once / Always allow / Dismiss. The in-browser check is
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
    return { s, ask, requests };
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
    expect(html).toContain("Auto mode blocked this — Claude continued without it.");
    expect(html).toContain('data-testid="permission-nonblocking-allow-once"');
    expect(html).toContain('data-testid="permission-nonblocking-always"');
    expect(html).toContain('data-testid="permission-nonblocking-dismiss"');
    expect(html).toContain("git push origin main");
    expect(html).toContain("Bash(git push:*)");
    // No auto-mode tip: the session is already in auto mode.
    expect(html).not.toContain('data-testid="permission-auto-mode-tip"');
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
