import { beforeEach, describe, expect, test, vi } from "vitest";

/**
 * U24a2 — `POST /api/accounts/oauth` `{action: "complete"}` with an empty
 * label. The welcome page's sign-in sends `label: ""` (WelcomeSplash.tsx)
 * so the account is named after the email the token exchange returns
 * (`Claude (<email>)`); the route used to refuse it with
 * `flowId, code, label required` before exchanging, so that sign-in never
 * completed. Now only a missing or non-string label is refused (same error
 * string), and the refusal still comes before any token exchange.
 *
 * The OAuth module and the account store are mocked: no flow, no fetch, no
 * file is touched.
 */

const exchangeOAuthCode = vi.fn();
const addAccount = vi.fn();
const readAccountsPublic = vi.fn();
const invalidateProfileCache = vi.fn();

vi.mock("@/lib/server/account-oauth", () => ({
  AccountOnHoldError: class AccountOnHoldError extends Error {
    appealUrl = "";
  },
  exchangeOAuthCode,
  startOAuthFlow: vi.fn(),
}));
vi.mock("@/lib/server/accounts-store", () => ({ addAccount, readAccountsPublic }));
vi.mock("@/lib/server/account-profile", () => ({ invalidateProfileCache }));

const { POST } = await import("@/app/api/accounts/oauth/route");

function post(body: unknown): Promise<Response> {
  return POST(
    new Request("http://localhost/api/accounts/oauth", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    }),
  );
}

const complete = (extra: Record<string, unknown>) => ({ action: "complete", flowId: "oauth_1", code: "c#s", ...extra });

beforeEach(() => {
  vi.clearAllMocks();
  exchangeOAuthCode.mockResolvedValue({ accessToken: "sk-ant-oat01-FAKE", emailAddress: "fake.user@example.com" });
  addAccount.mockImplementation(async (input: { label: string }) => ({ profile: { id: "acc_new", label: input.label } }));
  readAccountsPublic.mockResolvedValue({ profiles: [] });
});

describe("POST /api/accounts/oauth complete — the label", () => {
  test("an empty label signs in and falls through to Claude (<email>)", async () => {
    const res = await post(complete({ label: "" }));
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ state: { profiles: [] }, emailAddress: "fake.user@example.com" });
    expect(exchangeOAuthCode).toHaveBeenCalledWith("oauth_1", "c#s");
    expect(addAccount).toHaveBeenCalledWith(expect.objectContaining({ label: "Claude (fake.user@example.com)" }));
    expect(invalidateProfileCache).toHaveBeenCalledWith("acc_new");
  });

  test("an empty label without an email falls through to Claude", async () => {
    exchangeOAuthCode.mockResolvedValue({ accessToken: "sk-ant-oat01-FAKE" });
    const res = await post(complete({ label: "" }));
    expect(res.status).toBe(200);
    expect(addAccount).toHaveBeenCalledWith(expect.objectContaining({ label: "Claude" }));
  });

  test("a given label is kept, trimmed", async () => {
    const res = await post(complete({ label: "  Work  " }));
    expect(res.status).toBe(200);
    expect(addAccount).toHaveBeenCalledWith(expect.objectContaining({ label: "Work" }));
  });

  test("a missing or non-string label is refused before any exchange", async () => {
    for (const extra of [{}, { label: null }, { label: 5 }, { label: true }, { label: ["a"] }, { label: { a: 1 } }]) {
      const res = await post(complete(extra));
      expect(res.status, JSON.stringify(extra)).toBe(400);
      expect(await res.json()).toEqual({ error: "flowId, code, label required" });
    }
    expect(exchangeOAuthCode).not.toHaveBeenCalled();
    expect(addAccount).not.toHaveBeenCalled();
  });

  test("a missing flowId or code is still refused, whatever the label", async () => {
    for (const body of [
      { action: "complete", code: "c#s", label: "" },
      { action: "complete", flowId: "oauth_1", label: "" },
      { action: "complete", flowId: "", code: "c#s", label: "Work" },
      { action: "complete", flowId: "oauth_1", code: "", label: "Work" },
    ]) {
      const res = await post(body);
      expect(res.status, JSON.stringify(body)).toBe(400);
      expect(await res.json()).toEqual({ error: "flowId, code, label required" });
    }
    expect(exchangeOAuthCode).not.toHaveBeenCalled();
  });
});
