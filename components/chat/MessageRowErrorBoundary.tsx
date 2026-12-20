"use client";

import { Component, type ReactNode } from "react";
import { AlertCircle } from "lucide-react";
import type { DisplayMessage } from "@/lib/client/types";

type Props = {
  /**
   * The row's message. The boundary resets when this object changes, so a
   * message that failed mid-stream renders again once a later delta (or the
   * finalized message) replaces it. Note the object is not always stable:
   * `filterMessagesByVerbose` rebuilds `{ ...m, blocks }` wrappers whenever
   * the message list changes, so a failed row may retry on unrelated updates.
   * That's harmless — a row that still throws just shows the placeholder
   * again. A throw caused only by the row's other props (`tasks`,
   * `toolProgress`) is not retried until the message object changes.
   */
  message: DisplayMessage;
  children: ReactNode;
};
type State = { failed: boolean; message: DisplayMessage };

/**
 * CC 2.1.334 parity — "Fixed most cases of Claude Code exiting when a session
 * holds a message it can't display: that message now shows a placeholder."
 *
 * Wraps one transcript row (`UserMessage` / `AssistantMessage` in
 * `MessageList`, a subagent message in `TaskBlock`). Without it, one row
 * that throws while rendering (e.g. a tool input field of an unexpected type
 * reaching JSX as a React child) unmounts the whole app up to
 * `app/global-error.tsx`, the browser's version of the CLI exiting. Modeled
 * on `MarkdownErrorBoundary`; like it, no `componentDidCatch`: React 19
 * already reports caught errors to `console.error`.
 */
export class MessageRowErrorBoundary extends Component<Props, State> {
  state: State = { failed: false, message: this.props.message };

  static getDerivedStateFromProps(props: Props, state: State): Partial<State> | null {
    return props.message === state.message ? null : { failed: false, message: props.message };
  }

  static getDerivedStateFromError(): Partial<State> {
    return { failed: true };
  }

  render() {
    if (this.state.failed) return <MessageRenderFailed />;
    return this.props.children;
  }
}

function MessageRenderFailed() {
  return (
    <div data-testid="message-render-failed" className="my-1 flex items-center gap-2 text-[11px] text-[var(--muted)]">
      <AlertCircle className="h-3 w-3 shrink-0" />
      <span>This message couldn&apos;t be displayed.</span>
    </div>
  );
}
