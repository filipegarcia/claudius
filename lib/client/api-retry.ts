/**
 * Pure presentation logic for the SDK's `api_retry` system message
 * (`SDKAPIRetryMessage` in `@anthropic-ai/claude-agent-sdk`), emitted when an
 * API request fails with a retryable error and will be retried after a
 * delay — connection drops, 5xx responses, rate limits, and Anthropic's own
 * 529 "Overloaded" status.
 *
 * Mirrors the Claude Code CLI's 2.1.198 "Improved API retry UX": the error
 * reason is shown once the SDK is on its second attempt (the first retry is
 * usually a transient blip not worth naming), and a status-page link
 * replaces the ordinary spinner tip while the API is specifically
 * overloaded — that's the one case where "check back later" is actionable
 * advice rather than noise.
 *
 * Extracted from the rendering components so the attempt/reason logic is
 * unit-testable without mounting React.
 */

/** Mirrors the SDK's `SDKAssistantMessageError` union (sdk.d.ts). */
export type ApiRetryErrorReason =
  | "authentication_failed"
  | "oauth_org_not_allowed"
  | "billing_error"
  | "rate_limit"
  | "overloaded"
  | "invalid_request"
  | "model_not_found"
  | "server_error"
  | "unknown"
  | "max_output_tokens"
  // SDK 0.3.267: cloud-provider (Bedrock/Vertex/Foundry) credential failure —
  // distinct from `authentication_failed` (Anthropic-direct auth).
  | "cloud_credential_error"
  // SDK 0.3.268: the account needs additional verification (e.g. a pending
  // identity/compliance check) before requests will succeed — distinct from
  // `authentication_failed` (bad/missing credentials) and `billing_error`.
  | "verification_required";

/** Client-local mirror of `SDKAPIRetryMessage`'s payload fields. */
export type ApiRetryState = {
  attempt: number;
  maxRetries: number;
  retryDelayMs: number;
  errorStatus: number | null;
  error: ApiRetryErrorReason | (string & {});
  /**
   * Present only when this retry was triggered by the API sending no
   * response headers within the first-byte timeout (SDK 0.3.261's
   * `no_response`), rather than by an HTTP error status. `waitedMs` is how
   * long the failed attempt waited; `retryWaitMs` is how long the upcoming
   * retry will wait. For this cause, `maxRetries` is a small cap of its own
   * (normally one retry) rather than the session's usual retry budget.
   */
  noResponse?: { waitedMs: number; retryWaitMs: number };
  /**
   * Present only while the retry waits for the account's usage limit to reset
   * (SDK 0.3.348's `usage_limit`, sent in unattended retry mode). `resetsAt`
   * is unix **seconds**; `rateLimitType` is absent when the API named no
   * limit. One wait lasts at most six hours, so a retry may come before
   * `resetsAt` and be refused again.
   */
  usageLimit?: { rateLimitType?: string; resetsAt: number };
};

/**
 * Anthropic's public status page. Surfaced only when the retry is due to
 * an overload (529) — "check back later" is genuinely actionable there,
 * unlike a one-off connection blip.
 */
export const ANTHROPIC_STATUS_URL = "https://status.anthropic.com";

/**
 * The SDK's `attempt` counts *retries*, 1-indexed — `attempt: 1` is the
 * first retry after the initial request failed. "After the second attempt"
 * in the CLI's changelog means once the SDK reports `attempt >= 2`.
 */
const SHOW_REASON_AT_ATTEMPT = 2;

const REASON_COPY: Record<string, string> = {
  authentication_failed: "an authentication error",
  oauth_org_not_allowed: "an organization access error",
  billing_error: "a billing error",
  rate_limit: "a rate limit",
  overloaded: "high demand on Anthropic's API",
  invalid_request: "an invalid request error",
  model_not_found: "a model availability error",
  server_error: "a server error",
  max_output_tokens: "an output-length limit",
  unknown: "a temporary error",
  cloud_credential_error: "a cloud provider credential error",
  verification_required: "an account verification requirement",
};

/** Human-readable reason phrase for one of the SDK's retry error codes. */
export function humanizeApiRetryError(error: string): string {
  return REASON_COPY[error] ?? "a temporary error";
}

const USAGE_LIMIT_LABELS: Record<string, string> = {
  five_hour: "5-hour usage limit",
  seven_day: "weekly usage limit",
  seven_day_opus: "weekly Opus usage limit",
  seven_day_sonnet: "weekly Sonnet usage limit",
  seven_day_overage_included: "weekly usage limit",
  overage: "extra-usage limit",
};

/**
 * Copy for a retry that is waiting on a usage-limit reset. `now` is injectable
 * (ms since epoch) so the output is deterministic in tests.
 */
export function describeUsageLimitWait(
  usageLimit: NonNullable<ApiRetryState["usageLimit"]>,
  now: number = Date.now(),
): string {
  const label =
    (usageLimit.rateLimitType && USAGE_LIMIT_LABELS[usageLimit.rateLimitType]) ||
    "usage limit";
  const resetMs = usageLimit.resetsAt * 1000;
  if (!Number.isFinite(resetMs)) return `Waiting for your ${label} to reset…`;
  const when = new Date(resetMs).toLocaleTimeString([], {
    hour: "numeric",
    minute: "2-digit",
  });
  const mins = Math.max(0, Math.round((resetMs - now) / 60_000));
  const rel =
    mins >= 60
      ? `${Math.floor(mins / 60)}h ${mins % 60}m`
      : mins <= 0
        ? "moments"
        : `${mins}m`;
  return `Waiting for your ${label} to reset (~${rel}, ${when}) — Claude will retry automatically.`;
}

export type ApiRetryDescription = {
  /** Line to render in place of the rotating spinner tip. */
  message: string;
  /** When true, render a link to {@link ANTHROPIC_STATUS_URL} alongside the message. */
  showStatusLink: boolean;
};

/**
 * Decide what the "Claude is working…" row should say while a retry is in
 * flight. Pure so the attempt-gating and overload special-case are
 * unit-testable independent of the spinner component.
 */
export function describeApiRetry(
  retry: ApiRetryState,
  now: number = Date.now(),
): ApiRetryDescription {
  // Waiting on a usage-limit reset — a long wait, so say so (and when) rather
  // than showing a generic "retrying" line that implies seconds.
  if (retry.usageLimit) {
    return { message: describeUsageLimitWait(retry.usageLimit, now), showStatusLink: false };
  }
  if (retry.error === "overloaded") {
    return {
      message: "Anthropic's API is overloaded right now — Claude will keep retrying.",
      showStatusLink: true,
    };
  }
  // No response headers arrived within the first-byte timeout — a distinct
  // cause from an HTTP error status, so it gets its own copy rather than
  // falling into the generic/reason-named branches below (an "unknown"/
  // "server_error" `error` tag would otherwise read as a normal HTTP retry).
  if (retry.noResponse) {
    return {
      message: "Anthropic's API didn't respond in time — retrying…",
      showStatusLink: false,
    };
  }
  if (retry.attempt >= SHOW_REASON_AT_ATTEMPT) {
    return {
      message: `Retrying after ${humanizeApiRetryError(retry.error)} (attempt ${retry.attempt}/${retry.maxRetries})…`,
      showStatusLink: false,
    };
  }
  return { message: "Retrying the request…", showStatusLink: false };
}
