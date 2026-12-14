import { describe, expect, test } from "vitest";

import {
  isAuthFailedErrorText,
  isAuthFailedSignal,
  isRequestRefusedText,
} from "@/lib/server/auth-failed-detector";

/**
 * CC 2.1.347 — "Fixed Claude Code telling you to run /login or sign in when a
 * firewall, proxy or organization policy refuses a request (403)".
 *
 * The 0.3.347 bundled CLI words that refusal as below, and the assistant
 * error frame can still carry `error: "authentication_failed"`. Claudius's
 * sign-in nudge (AuthFailedPanel) keys on that tag, so the detector now lets
 * the refusal text win over the tag. A genuine 401/403 credential failure
 * still fires.
 *
 * Text copied from the 0.3.347 bundled CLI, with the "API Error: " prefix.
 */
const REFUSAL =
  "API Error: api.anthropic.com, or a proxy in front of it, refused the request (HTTP 403) · Fix: if you use a web proxy make sure it allows api.anthropic.com; if your organization restricts by IP, check this machine is allowed";

function frame(error: string | undefined, text: string) {
  return {
    type: "assistant",
    ...(error ? { error } : {}),
    message: { content: [{ type: "text", text }] },
  };
}

describe("firewall / proxy / org-policy 403 refusal is not a sign-in failure", () => {
  test("the refusal wording is recognised", () => {
    expect(isRequestRefusedText(REFUSAL)).toBe(true);
    expect(isRequestRefusedText("")).toBe(false);
    // A bare 403 or another "refused the request" variant is not this refusal.
    expect(isRequestRefusedText("API Error: 403 · Failed to authenticate.")).toBe(false);
    expect(isRequestRefusedText("Gateway refused the request")).toBe(false);
  });

  test("the refusal text does not read as an auth failure", () => {
    expect(isAuthFailedErrorText(REFUSAL)).toBe(false);
  });

  test("the refusal frame does not fire the nudge, whatever its error tag", () => {
    expect(isAuthFailedSignal(frame("authentication_failed", REFUSAL))).toBe(false);
    expect(isAuthFailedSignal(frame("cloud_credential_error", REFUSAL))).toBe(false);
    expect(isAuthFailedSignal(frame("invalid_request", REFUSAL))).toBe(false);
    expect(isAuthFailedSignal(frame(undefined, REFUSAL))).toBe(false);
    expect(isAuthFailedSignal({ type: "assistant", error: "authentication_failed", message: { content: REFUSAL } })).toBe(
      false,
    );
  });

  test("a real 401 / 403 auth failure still fires", () => {
    expect(isAuthFailedErrorText("API Error: 403 · Failed to authenticate. Check your credentials.")).toBe(true);
    expect(isAuthFailedErrorText("API Error: 401 authentication_error: invalid x-api-key")).toBe(true);
    expect(isAuthFailedSignal(frame(undefined, "Failed to authenticate. API Error: 401"))).toBe(true);
  });

  test("a plain authentication_failed tag with no refusal text still fires", () => {
    expect(isAuthFailedSignal({ type: "assistant", error: "authentication_failed", message: { content: [] } })).toBe(true);
    expect(isAuthFailedSignal(frame("authentication_failed", "Invalid API key · Please run /login"))).toBe(true);
  });
});
