import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";

import { expect, test } from "../helpers/test";

/**
 * The shared fixture (`tests/helpers/test.ts`) gives every Playwright API
 * request a default `maxRetries`, so a dev-server keep-alive reset
 * (`read ECONNRESET` on a test's first API call: 11 of 16 recent CI runs)
 * retries instead of failing the test.
 *
 * Proven here against a server that destroys the socket of the first request
 * it receives. That is the same failure the client sees when it reuses a
 * pooled socket `next dev` has just closed. Needs no app server state, so it
 * runs anywhere the suite does.
 */

type Resetter = { url: string; hits: () => number; close: () => Promise<void> };

async function serverThatResetsFirstRequest(): Promise<Resetter> {
  let hits = 0;
  const server: Server = createServer((req, res) => {
    hits += 1;
    if (hits === 1) {
      req.socket.destroy();
      return;
    }
    res.end("ok");
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}/`,
    hits: () => hits,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

test.describe("API requests retry a connection reset", () => {
  test("the request fixture retries a reset and succeeds", async ({ request }) => {
    const srv = await serverThatResetsFirstRequest();
    try {
      const res = await request.get(srv.url);
      expect(res.ok()).toBe(true);
      expect(await res.text()).toBe("ok");
      expect(srv.hits()).toBe(2);
    } finally {
      await srv.close();
    }
  });

  test("a context the spec creates itself retries too (POST)", async ({ playwright }) => {
    const srv = await serverThatResetsFirstRequest();
    const ctx = await playwright.request.newContext();
    try {
      const res = await ctx.post(srv.url, { data: { a: 1 } });
      expect(res.ok()).toBe(true);
      expect(srv.hits()).toBe(2);
    } finally {
      await ctx.dispose();
      await srv.close();
    }
  });

  test("a call that sets its own maxRetries keeps it", async ({ request }) => {
    const srv = await serverThatResetsFirstRequest();
    try {
      await expect(request.get(srv.url, { maxRetries: 0 })).rejects.toThrow(
        /ECONNRESET|socket hang up/,
      );
      expect(srv.hits()).toBe(1);
    } finally {
      await srv.close();
    }
  });
});
