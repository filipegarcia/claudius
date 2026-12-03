import { X509Certificate } from "node:crypto";
import { createSecureContext } from "node:tls";
import { describe, expect, it } from "vitest";

import { resolveExtraCaCerts, splitPemCertificates } from "@/lib/server/extra-ca-certs";

/**
 * CC 2.1.335 parity — "Fixed sandboxed `git` on macOS failing on every HTTPS
 * host when a certificate in `NODE_EXTRA_CA_CERTS` has blank lines in it".
 *
 * Claudius hands the settings-only CA bundle to its own TLS socket (dictation).
 * It used to pass the file's raw PEM as one `ca` string; a blank line inside a
 * certificate's base64 body makes Node silently trust none of the bundle.
 * The bundle is now split into one cleaned PEM per certificate.
 */

// Two throwaway self-signed P-256 certificates (CN=claudius-test-1/2, no keys
// kept). Only used to check that Node parses each cleaned block.
const CERT_1 = `-----BEGIN CERTIFICATE-----
MIIBjDCCATGgAwIBAgIUIb7PKIh9Dcu9LpHZvfUwvOPnjAQwCgYIKoZIzj0EAwIw
GjEYMBYGA1UEAwwPY2xhdWRpdXMtdGVzdC0xMCAXDTI2MTIwMzAxMzMyMVoYDzIx
MjYxMTA5MDEzMzIxWjAaMRgwFgYDVQQDDA9jbGF1ZGl1cy10ZXN0LTEwWTATBgcq
hkjOPQIBBggqhkjOPQMBBwNCAATaavVw4L59kGepuX8idggdpfTyvpdFuXc5pRFq
N+WV5//N33ZofhVsCVcT9O78YAFS1mO8nVvJwqw5u0a2Gt1xo1MwUTAdBgNVHQ4E
FgQUuJG3F9iR8sKkIy+u00jhkKePo8IwHwYDVR0jBBgwFoAUuJG3F9iR8sKkIy+u
00jhkKePo8IwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEAmpcy
vRFbsysFcr+dGANCvcperfwqOAHAjcJYKOMwb8ICIQDqDJKogqNdTfyN3fSJaFw0
Vq6fxCgSzV+jBFOuyOp0qA==
-----END CERTIFICATE-----
`;

const CERT_2 = `-----BEGIN CERTIFICATE-----
MIIBjDCCATGgAwIBAgIUSjAN5l3D7j/2Z+bSa/ybgcx0LRQwCgYIKoZIzj0EAwIw
GjEYMBYGA1UEAwwPY2xhdWRpdXMtdGVzdC0yMCAXDTI2MTIwMzAxMzMyMVoYDzIx
MjYxMTA5MDEzMzIxWjAaMRgwFgYDVQQDDA9jbGF1ZGl1cy10ZXN0LTIwWTATBgcq
hkjOPQIBBggqhkjOPQMBBwNCAASBZ8SgrFPA9xoOLeW2gA3+sK3q+BfO79cwxMUS
iktMadqSENI4MiUg7+3UWnAhTDfTlnzpWSMxcZd15zIOPeT8o1MwUTAdBgNVHQ4E
FgQU78vXUNvVVYerI4f5/EWG1P0IuO8wHwYDVR0jBBgwFoAU78vXUNvVVYerI4f5
/EWG1P0IuO8wDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEAleUx
z7Bqfb6Dq0G8rwH5M09TZ25XFSoKlTc8HzqV4Y0CIQC0zvSCy6QV8z5DeismnCLR
2zZU28wlMaVNTd21+dPoFQ==
-----END CERTIFICATE-----
`;

/** Insert blank / whitespace-only lines inside the base64 body. */
function withBlankLines(pem: string): string {
  const lines = pem.split("\n");
  lines.splice(4, 0, "");
  lines.splice(7, 0, "   \t");
  return lines.join("\n");
}

describe("splitPemCertificates (CC 2.1.335 — blank lines in an extra CA bundle)", () => {
  it("keeps TRUSTED CERTIFICATE / X509 CERTIFICATE blocks with their own label", () => {
    const trusted = CERT_1.replace(/BEGIN CERTIFICATE/, "BEGIN TRUSTED CERTIFICATE").replace(/END CERTIFICATE/, "END TRUSTED CERTIFICATE");
    const legacy = CERT_2.replace(/BEGIN CERTIFICATE/, "BEGIN X509 CERTIFICATE").replace(/END CERTIFICATE/, "END X509 CERTIFICATE");
    const out = splitPemCertificates(`${trusted}\n${legacy}`);
    expect(out).toHaveLength(2);
    expect(out[0]).toMatch(/^-----BEGIN TRUSTED CERTIFICATE-----\n[\s\S]+\n-----END TRUSTED CERTIFICATE-----\n$/);
    expect(out[1]).toMatch(/^-----BEGIN X509 CERTIFICATE-----\n[\s\S]+\n-----END X509 CERTIFICATE-----\n$/);
  });

  it("ignores non-certificate blocks and a mismatched END label", () => {
    const key = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
    const mismatched = CERT_1.replace(/END CERTIFICATE/, "END TRUSTED CERTIFICATE");
    expect(splitPemCertificates(`${key}${mismatched}`)).toEqual([]);
  });

  it("a blank line inside a certificate body is what breaks Node's PEM parse", () => {
    expect(() => new X509Certificate(withBlankLines(CERT_1))).toThrow();
  });

  it("drops blank lines inside each certificate and returns one clean PEM per cert", () => {
    const bundle = `# corporate roots\n\n${withBlankLines(CERT_1)}\n\n\n${withBlankLines(CERT_2)}\n`;
    const certs = splitPemCertificates(bundle);
    expect(certs).toEqual([CERT_1, CERT_2]);
    const subjects = certs.map((c) => new X509Certificate(c).subject);
    expect(subjects).toEqual(["CN=claudius-test-1", "CN=claudius-test-2"]);
    // And the cleaned set loads as a TLS trust store.
    expect(() => createSecureContext({ ca: certs })).not.toThrow();
  });

  it("normalizes CRLF line endings and surrounding whitespace", () => {
    const crlf = withBlankLines(CERT_2)
      .split("\n")
      .map((l) => `  ${l}  `)
      .join("\r\n");
    expect(splitPemCertificates(crlf)).toEqual([CERT_2]);
  });

  it("ignores text outside blocks, unterminated blocks and empty blocks", () => {
    expect(splitPemCertificates("hello")).toEqual([]);
    expect(splitPemCertificates("-----BEGIN CERTIFICATE-----\nMIIB\n")).toEqual([]);
    expect(splitPemCertificates("-----BEGIN CERTIFICATE-----\n\n-----END CERTIFICATE-----\n")).toEqual([]);
    // A BEGIN with no END restarts at the next BEGIN.
    expect(splitPemCertificates(`-----BEGIN CERTIFICATE-----\nAAAA\n${CERT_1}`)).toEqual([CERT_1]);
  });

  it("resolveExtraCaCerts returns the roots plus each cleaned certificate", async () => {
    const roots = ["ROOT-A"];
    const ca = await resolveExtraCaCerts({
      processEnv: {},
      readUserSettingsEnv: async () => ({ NODE_EXTRA_CA_CERTS: "/corp.pem" }),
      readFile: async () => `${withBlankLines(CERT_1)}\r\n${withBlankLines(CERT_2)}`,
      home: "/h",
      roots,
    });
    expect(ca).toEqual([...roots, CERT_1, CERT_2]);
  });
});
