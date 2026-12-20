/**
 * CC 2.1.334 parity — "Fixed most cases of Claude Code exiting when a session
 * holds a message it can't display: that message now shows a placeholder."
 *
 * The unit suite runs in node (no DOM), so this covers the boundary's state
 * transitions directly; tests/e2e/cc-parity-2.1.334-message-placeholder.spec.ts
 * drives a real crashing row.
 */
import { describe, expect, it } from "vitest";
import { MessageRowErrorBoundary } from "@/components/chat/MessageRowErrorBoundary";
import type { DisplayMessage } from "@/lib/client/types";

const msg = (uuid: string): DisplayMessage =>
  ({ uuid, role: "assistant", blocks: [{ kind: "text", text: "hi" }] }) as unknown as DisplayMessage;

describe("MessageRowErrorBoundary", () => {
  it("fails on a render error", () => {
    expect(MessageRowErrorBoundary.getDerivedStateFromError()).toEqual({ failed: true });
  });

  it("stays failed while the same message object is passed again", () => {
    const m = msg("a1");
    expect(MessageRowErrorBoundary.getDerivedStateFromProps({ message: m, children: null }, { failed: true, message: m })).toBeNull();
  });

  it("resets when the message is replaced (a later delta or the finalized message)", () => {
    const streaming = msg("a1");
    const finalized = { ...streaming };
    expect(
      MessageRowErrorBoundary.getDerivedStateFromProps(
        { message: finalized, children: null },
        { failed: true, message: streaming },
      ),
    ).toEqual({ failed: false, message: finalized });
  });
});
