import { describe, expect, test } from "vitest";
import {
  ANTHROPIC_STATUS_URL,
  describeApiRetry,
  humanizeApiRetryError,
  type ApiRetryState,
} from "@/lib/client/api-retry";

function retry(overrides: Partial<ApiRetryState> = {}): ApiRetryState {
  return {
    attempt: 1,
    maxRetries: 5,
    retryDelayMs: 1000,
    errorStatus: null,
    error: "server_error",
    ...overrides,
  };
}

describe("humanizeApiRetryError", () => {
  test("maps known SDK error codes to friendly phrases", () => {
    expect(humanizeApiRetryError("overloaded")).toBe("high demand on Anthropic's API");
    expect(humanizeApiRetryError("rate_limit")).toBe("a rate limit");
    expect(humanizeApiRetryError("server_error")).toBe("a server error");
  });

  test("falls back to a generic phrase for unrecognized codes", () => {
    expect(humanizeApiRetryError("some_future_code")).toBe("a temporary error");
    expect(humanizeApiRetryError("")).toBe("a temporary error");
  });

  // SDK 0.3.267: `cloud_credential_error` added to `SDKAssistantMessageError`.
  test("maps cloud_credential_error to a dedicated phrase", () => {
    expect(humanizeApiRetryError("cloud_credential_error")).toBe(
      "a cloud provider credential error",
    );
  });

  // SDK 0.3.268: `verification_required` added to `SDKAssistantMessageError`.
  test("maps verification_required to a dedicated phrase", () => {
    expect(humanizeApiRetryError("verification_required")).toBe(
      "an account verification requirement",
    );
  });
});

describe("describeApiRetry", () => {
  test("first attempt (non-overload) shows a generic retrying line, no reason", () => {
    const { message, showStatusLink } = describeApiRetry(retry({ attempt: 1, error: "server_error" }));
    expect(message).toBe("Retrying the request…");
    expect(showStatusLink).toBe(false);
  });

  test("second attempt (non-overload) names the reason and attempt count", () => {
    const { message, showStatusLink } = describeApiRetry(
      retry({ attempt: 2, maxRetries: 5, error: "rate_limit" }),
    );
    expect(message).toBe("Retrying after a rate limit (attempt 2/5)…");
    expect(showStatusLink).toBe(false);
  });

  test("third+ attempt keeps naming the reason", () => {
    const { message } = describeApiRetry(retry({ attempt: 4, maxRetries: 8, error: "server_error" }));
    expect(message).toBe("Retrying after a server error (attempt 4/8)…");
  });

  test("overload replaces the tip with a status-page link, even on the first attempt", () => {
    const { message, showStatusLink } = describeApiRetry(retry({ attempt: 1, error: "overloaded" }));
    expect(message).toMatch(/overloaded/i);
    expect(showStatusLink).toBe(true);
  });

  test("overload stays on the status-page link regardless of attempt number", () => {
    const { showStatusLink } = describeApiRetry(retry({ attempt: 3, error: "overloaded" }));
    expect(showStatusLink).toBe(true);
  });

  // SDK 0.3.261: `no_response` marks a retry caused by no response headers
  // arriving within the first-byte timeout, rather than an HTTP error.
  test("no_response gets its own copy, even on the first attempt", () => {
    const { message, showStatusLink } = describeApiRetry(
      retry({ attempt: 1, error: "unknown", noResponse: { waitedMs: 30_000, retryWaitMs: 5_000 } }),
    );
    expect(message).toBe("Anthropic's API didn't respond in time — retrying…");
    expect(showStatusLink).toBe(false);
  });

  test("no_response takes priority over the attempt-based reason copy", () => {
    const { message } = describeApiRetry(
      retry({
        attempt: 3,
        maxRetries: 1,
        error: "server_error",
        noResponse: { waitedMs: 30_000, retryWaitMs: 5_000 },
      }),
    );
    expect(message).toBe("Anthropic's API didn't respond in time — retrying…");
  });

  test("overload still wins over no_response if the SDK ever pairs them", () => {
    const { message, showStatusLink } = describeApiRetry(
      retry({ attempt: 1, error: "overloaded", noResponse: { waitedMs: 30_000, retryWaitMs: 5_000 } }),
    );
    expect(message).toMatch(/overloaded/i);
    expect(showStatusLink).toBe(true);
  });
});

// SDK 0.3.348: `usage_limit` on SDKAPIRetryMessage.
describe("describeApiRetry — usage_limit", () => {
  const now = Date.UTC(2026, 0, 1, 12, 0, 0);
  const resetsAt = Math.floor(now / 1000) + 2 * 3600 + 5 * 60;

  test("names the limit type and the remaining wait", () => {
    const { message, showStatusLink } = describeApiRetry(
      retry({ usageLimit: { rateLimitType: "five_hour", resetsAt } }),
      now,
    );
    expect(message).toMatch(/^Waiting for your 5-hour usage limit to reset \(~2h 5m, /);
    expect(showStatusLink).toBe(false);
  });

  test("falls back to a generic label when no limit type is named", () => {
    const { message } = describeApiRetry(
      retry({ usageLimit: { resetsAt: Math.floor(now / 1000) + 600 } }),
      now,
    );
    expect(message).toMatch(/^Waiting for your usage limit to reset \(~10m, /);
  });

  test("unknown future limit types use the generic label", () => {
    const { message } = describeApiRetry(
      retry({ usageLimit: { rateLimitType: "some_new_limit", resetsAt } }),
      now,
    );
    expect(message).toContain("your usage limit");
  });

  test("a reset time already in the past reads as moments", () => {
    const { message } = describeApiRetry(
      retry({ usageLimit: { rateLimitType: "seven_day", resetsAt: Math.floor(now / 1000) - 30 } }),
      now,
    );
    expect(message).toContain("weekly usage limit");
    expect(message).toContain("~moments");
  });

  test("usage_limit takes priority over attempt-based and overload copy", () => {
    const { message, showStatusLink } = describeApiRetry(
      retry({ attempt: 3, error: "overloaded", usageLimit: { resetsAt } }),
      now,
    );
    expect(message).toMatch(/^Waiting for your usage limit/);
    expect(showStatusLink).toBe(false);
  });
});

test("ANTHROPIC_STATUS_URL is the public status page", () => {
  expect(ANTHROPIC_STATUS_URL).toBe("https://status.anthropic.com");
});
