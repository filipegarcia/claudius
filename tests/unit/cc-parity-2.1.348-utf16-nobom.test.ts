import { describe, expect, test } from "vitest";
import { bomlessUtf16Order, decodePreview, detectTextEncoding } from "@/lib/shared/text-encoding";

/**
 * CC 2.1.348 parity — "Fixed the Read tool showing garbled text for many
 * UTF-16 files that have no byte-order mark". Claudius's own viewers (/files,
 * /memory, rules) treated BOM-less UTF-16 as binary: /files hid it behind
 * "Binary file", /memory decoded it as UTF-8 garbage. It now previews as text,
 * read-only (a save would add a BOM).
 */
const utf16le = (s: string) => new Uint8Array(Buffer.from(s, "utf16le"));
const utf16be = (s: string) => {
  const le = utf16le(s);
  const out = new Uint8Array(le.length);
  for (let i = 0; i < le.length; i += 2) {
    out[i] = le[i + 1];
    out[i + 1] = le[i];
  }
  return out;
};

describe("BOM-less UTF-16 detection", () => {
  test("little-endian text is a read-only UTF-16LE (no BOM) preview", () => {
    const b = utf16le("Name,Value\r\nfoo,1\r\ncafé,2\r\n");
    const d = detectTextEncoding(b);
    expect(d).toMatchObject({ encoding: "unsupported", editable: false, guess: "utf-16le-nobom", label: "UTF-16LE (no BOM)" });
    if (!d.editable) {
      expect(d.reason).toMatch(/read-only/i);
      expect(decodePreview(b, d.guess)).toBe("Name,Value\r\nfoo,1\r\ncafé,2\r\n");
    }
  });

  test("big-endian text is detected and byte-swapped", () => {
    const b = utf16be("# Rules\n- be nice\n");
    const d = detectTextEncoding(b);
    expect(d).toMatchObject({ guess: "utf-16be-nobom", label: "UTF-16BE (no BOM)" });
    if (!d.editable) expect(decodePreview(b, d.guess)).toBe("# Rules\n- be nice\n");
  });

  test("binary data with NULs on both sides stays binary", () => {
    expect(detectTextEncoding(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x00, 0x00]))).toMatchObject({ guess: "binary" });
    const scattered = new Uint8Array(64).map((_, i) => (i % 3 === 0 ? 0 : 0x41 + (i % 26)));
    expect(detectTextEncoding(scattered)).toMatchObject({ guess: "binary" });
  });

  test("an odd byte count is never UTF-16", () => {
    const b = new Uint8Array([...utf16le("hello"), 0x41]);
    expect(bomlessUtf16Order(b)).toBeNull();
  });

  test("a U+0000 code unit or control characters reject the UTF-16 reading", () => {
    expect(bomlessUtf16Order(utf16le("ab\u0000cd"))).toBeNull();
    expect(bomlessUtf16Order(utf16le("ab\u0001\u0002\u0003cd"))).toBeNull();
  });

  test("an unpaired surrogate fails the strict decode", () => {
    // "hi", a lone high surrogate (D801), "j" — invalid UTF-16.
    expect(bomlessUtf16Order(new Uint8Array([0x68, 0, 0x69, 0, 0x01, 0xd8, 0x6a, 0]))).toBeNull();
  });

  test("valid UTF-8 without NULs is untouched", () => {
    expect(detectTextEncoding(new TextEncoder().encode("plain text"))).toMatchObject({ encoding: "utf-8" });
  });
});
