import { describe, expect, test } from "vitest";
import { buildUserImageContent } from "@/lib/shared/user-image-content";

/**
 * CC 2.1.341 parity — "Fixed images sometimes being dropped from the
 * conversation". Claudius's own send path used to drop an image whose
 * `[Image #N]` token was gone from the text.
 */
const img = (ordinal: number | undefined, data = `d${ordinal}`) => ({ data, mediaType: "image/png", ordinal });
const kinds = (blocks: ReturnType<typeof buildUserImageContent>) =>
  blocks.map((b) => (b.type === "text" ? `t:${b.text}` : `i:${b.source.data}`));

describe("buildUserImageContent", () => {
  test("inlines each token's image where it appears", () => {
    expect(kinds(buildUserImageContent("see [Image #1] and [Image #2]!", [img(1), img(2)]))).toEqual([
      "t:see ",
      "i:d1",
      "t: and ",
      "i:d2",
      "t:!",
    ]);
  });

  test("an image whose token is missing is appended, not dropped", () => {
    expect(kinds(buildUserImageContent("hello world", [img(1)]))).toEqual(["t:hello world", "i:d1"]);
  });

  test("only the untokened image is appended, in ordinal order, without duplicates", () => {
    expect(kinds(buildUserImageContent("see [Image #2]", [img(3), img(1), img(2)]))).toEqual([
      "t:see ",
      "i:d2",
      "i:d1",
      "i:d3",
    ]);
  });

  test("a duplicate token inlines the image once and stays literal the second time", () => {
    expect(kinds(buildUserImageContent("[Image #1] [Image #1]", [img(1)]))).toEqual(["i:d1", "t: [Image #1]"]);
  });

  test("ordinal-less legacy images still go at the end", () => {
    expect(kinds(buildUserImageContent("hi", [img(undefined, "legacy")]))).toEqual(["t:hi", "i:legacy"]);
  });
});
