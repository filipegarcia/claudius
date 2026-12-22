/**
 * CC 2.1.354 parity — "Fixed /goal not setting a goal, or losing the file,
 * when sent with a file attached".
 *
 * The chat composer only slash-dispatches text with no images attached, so
 * `/goal fix the layout` with a pasted screenshot went out as a plain message
 * (no goal set), and the goal-banner composer turned an image-only submit
 * into `setGoal("")` — clearing the goal. These pure helpers decide what a
 * goal submit with attachments means; `ChatSurface` runs the result through
 * its one `startGoal` path (set the goal, then send WITH the images).
 */

import { findSlashCommand, isSlashCommandHead } from "./slash-commands";
import { isGoalClear, isHelpRequest } from "./slash-help";

/**
 * The goal text for a submit carrying images: its `[Image #N]` attachment
 * tokens removed (the goal is shown in the banner and the model's reminder,
 * where a dangling token means nothing) along with the one space the composer
 * put before each, then trimmed. Other whitespace — indentation in a
 * multi-line goal — is left alone. The SENT text keeps its tokens: the server
 * inlines each image where its token sits.
 */
export function goalTextOf(text: string): string {
  return text.replace(/ ?\[Image #\d+\]/g, "").trim();
}

/** Leading `[Image #N]` tokens — an image pasted before `/goal` was typed. */
const LEADING_IMAGE_TOKENS_RE = /^(?:\[Image #\d+\][ \t]*)*/;

export type GoalWithImages = {
  /** The objective to record (attachment tokens stripped). */
  goalText: string;
  /** What to send to Claude alongside the images (tokens kept). */
  sendText: string;
};

/**
 * Whether a composer submit carrying images is `/goal <objective>` (or its
 * alias `/objective`) that Claudius should run natively — set the goal and
 * start Claude with the images. Returns null to leave the submit on today's
 * path (a plain send that keeps the images) when:
 *
 *   - there are no images (the regular slash dispatch handles it),
 *   - the head isn't the goal command, or a user/project/plugin command owns
 *     that name or alias (`userOwnsHead` — the user's own `/goal` wins),
 *   - the arguments are `clear` or `--help`, or empty once attachment tokens
 *     are removed (there's no objective to set; the goal is left alone).
 *
 * `[Image #1] /goal …` (image pasted first) counts too: the leading tokens
 * are carried into the sent text.
 */
export function goalCommandWithImages(
  text: string,
  imageCount: number,
  userOwnsHead: (head: string) => boolean,
): GoalWithImages | null {
  if (imageCount <= 0) return null;
  const trimmed = text.trim();
  const lead = LEADING_IMAGE_TOKENS_RE.exec(trimmed)?.[0] ?? "";
  const rest = trimmed.slice(lead.length);
  if (!rest.startsWith("/")) return null;
  const head = rest.slice(1).split(/\s+/, 1)[0] ?? "";
  if (!head || !isSlashCommandHead(head)) return null;
  if (userOwnsHead(head)) return null;
  if (findSlashCommand(head)?.id !== "goal") return null;
  const args = rest.slice(1 + head.length).trim();
  const sendText = `${lead}${args}`.trim();
  const goalText = goalTextOf(sendText);
  if (!goalText || isGoalClear(goalText) || isHelpRequest(goalText)) return null;
  return { goalText, sendText };
}

export type GoalSubmitPlan =
  /** Nothing to do. */
  | { kind: "none" }
  /** Images with no objective text: send them, leave the goal untouched. */
  | { kind: "send-only" }
  /** Record `goalText` as the goal and start Claude on the submit. */
  | { kind: "set-goal"; goalText: string };

/**
 * What a goal-banner composer submit does. An image-only submit (no text, or
 * only `[Image #N]` tokens) used to call `setGoal("")`, which CLEARS the goal;
 * now it just sends the images.
 */
export function planGoalSubmit(text: string, imageCount: number): GoalSubmitPlan {
  // Without images there are no tokens to strip — the goal is the text as
  // typed (trimmed), exactly as before.
  const goalText = imageCount > 0 ? goalTextOf(text) : text.trim();
  if (goalText) return { kind: "set-goal", goalText };
  return imageCount > 0 ? { kind: "send-only" } : { kind: "none" };
}
