/**
 * Build the content blocks of a user message that carries pasted images.
 *
 * The composer puts an `[Image #N]` token in the text for each pasted image
 * and sends the image with `ordinal: N`. Each token becomes an inline image
 * block at that spot, so Claude sees the picture where the user referred to it.
 *
 * CC 2.1.341 parity — "Fixed images sometimes being dropped from the
 * conversation". An image whose token is no longer in the text (dictation
 * rewrote the draft, the user deleted the token by hand while the chip stayed,
 * a client sent a stale ordinal) used to be dropped silently: only images
 * with no ordinal were appended. Every image the user attached is now sent;
 * the untokened ones go at the end, in ordinal order.
 */

export type UserContentBlock =
  | { type: "text"; text: string }
  | { type: "image"; source: { type: "base64"; media_type: string; data: string } };

export interface UserImage {
  data: string;
  mediaType: string;
  ordinal?: number;
}

function imageBlock(img: { data: string; mediaType: string }): UserContentBlock {
  return { type: "image", source: { type: "base64", media_type: img.mediaType, data: img.data } };
}

export function buildUserImageContent(text: string, images: readonly UserImage[]): UserContentBlock[] {
  const byOrdinal = new Map<number, UserImage>();
  for (const img of images) {
    if (typeof img.ordinal === "number") byOrdinal.set(img.ordinal, img);
  }

  const content: UserContentBlock[] = [];
  const tokenRe = /\[Image #(\d+)\]/g;
  let cursor = 0;
  let m: RegExpExecArray | null;
  while ((m = tokenRe.exec(text))) {
    const ord = Number(m[1]);
    const img = byOrdinal.get(ord);
    if (!img) continue; // unknown (or already used) token stays literal text
    const before = text.slice(cursor, m.index);
    if (before) content.push({ type: "text", text: before });
    content.push(imageBlock(img));
    // Consumed: a duplicate token doesn't inline the same image twice, and
    // the leftover pass below doesn't append it again.
    byOrdinal.delete(ord);
    cursor = m.index + m[0].length;
  }
  const tail = text.slice(cursor);
  if (tail) content.push({ type: "text", text: tail });

  // Images whose token isn't in the text: append rather than drop.
  const leftovers = [...byOrdinal.entries()].sort((a, b) => a[0] - b[0]);
  for (const [, img] of leftovers) content.push(imageBlock(img));
  // Legacy callers that send no ordinal at all.
  for (const img of images) {
    if (typeof img.ordinal !== "number") content.push(imageBlock(img));
  }
  return content;
}
