import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { addAccount, buildEnvForProfile } from "@/lib/server/accounts-store";

type AddAccountInput = Parameters<typeof addAccount>[0];

/**
 * A profile session must use the DEFAULT secure store, not a per-profile one.
 *
 * With `CLAUDE_CONFIG_DIR` set, the CLI keys its keychain item on the config
 * dir (`Claude Code-credentials-<hash>`). That item also holds the MCP
 * servers' OAuth tokens, so a Slack plugin the user had authenticated in
 * plain `claude` showed `needs-auth` in Claudius. `CLAUDE_SECURESTORAGE_CONFIG_DIR=""`
 * puts the secure store back on the default item while the config dir
 * (memory, settings isolation) stays per-profile.
 */
describe("accounts-store: profile sessions share the default secure store", () => {
  let tmp: string;
  let savedParent: string | undefined;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "claudius-accounts-securestorage-"));
    process.env.CLAUDIUS_ACCOUNTS_DIR = tmp;
    savedParent = process.env.CLAUDE_SECURESTORAGE_CONFIG_DIR;
    // A stray value from the parent shell must not leak through.
    process.env.CLAUDE_SECURESTORAGE_CONFIG_DIR = "/parent/securestorage";
  });

  afterEach(() => {
    delete process.env.CLAUDIUS_ACCOUNTS_DIR;
    if (savedParent === undefined) delete process.env.CLAUDE_SECURESTORAGE_CONFIG_DIR;
    else process.env.CLAUDE_SECURESTORAGE_CONFIG_DIR = savedParent;
    rmSync(tmp, { recursive: true, force: true });
  });

  const kinds: [string, AddAccountInput][] = [
    ["oauth-token", { label: "sub", kind: "oauth-token", secret: "sk-ant-oat01-not-real" }],
    ["api-key", { label: "key", kind: "api-key", secret: "sk-ant-api03-not-real" }],
    ["bedrock", { label: "br", kind: "bedrock", bedrock: { auth: "ambient" } }],
  ];

  for (const [kind, input] of kinds) {
    test(`${kind}: secure store is the default one, config dir stays per-profile`, async () => {
      const { profile } = await addAccount(input);
      const env = await buildEnvForProfile(profile);
      expect(env.CLAUDE_SECURESTORAGE_CONFIG_DIR).toBe("");
      expect(env.CLAUDE_CONFIG_DIR).toBe(join(tmp, "profiles", profile.id));
    });
  }
});
