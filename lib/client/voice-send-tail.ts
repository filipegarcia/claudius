/**
 * CC 2.1.335 parity — "[VSCode] Fixed voice dictation dropping the last words
 * spoken just before you stopped it or pressed Send".
 *
 * Stopping dictation already kept the tail: `useVoice.stop()` flushes the
 * buffered audio and keeps the stream open until the upstream's final
 * transcript and close. Send didn't — the message left with what was in the
 * box, then `stop({ discardTranscript: true })` threw away the words not yet
 * transcribed. Now a Send while dictating is held: dictation is stopped the
 * non-discarding way, and the send goes out once dictation has ended (the
 * final transcript is in the box by then), or after a fallback timeout so Send
 * can never hang on a stalled upstream. Pure decision helpers, for unit tests;
 * `PromptInput` owns the refs and the effect.
 */

/** How long a held Send waits for dictation to finish before going out anyway. */
export const VOICE_SEND_TAIL_TIMEOUT_MS = 2500;

/** A Send held until dictation ends, pinned to the session it was pressed in. */
export type PendingVoiceSend = { sessionId: string | null };

/**
 * What a Send press does given the dictation state:
 *   - `ignore` — a held Send is already waiting (no double-send);
 *   - `defer`  — dictating: stop it (keeping the tail) and hold the send;
 *   - `send`   — not dictating: send now.
 */
export function voiceSendAction(state: { listening: boolean; pending: PendingVoiceSend | null }): "ignore" | "defer" | "send" {
  if (state.pending) return "ignore";
  if (state.listening) return "defer";
  return "send";
}

/**
 * Whether a held Send can go out now:
 *   - `wait`     — nothing held, or dictation still finishing;
 *   - `drop`     — the composer moved to another session meanwhile (its box no
 *                  longer holds the dictated message). Checked before the
 *                  dictation state: the caller discards the rest of the
 *                  dictation right away, so the final transcript can't land
 *                  in the other session's box;
 *   - `dispatch` — dictation ended; send what's in the box.
 */
export function heldVoiceSendStep(state: {
  pending: PendingVoiceSend | null;
  listening: boolean;
  sessionId: string | null;
}): "wait" | "drop" | "dispatch" {
  if (!state.pending) return "wait";
  if (state.pending.sessionId !== state.sessionId) return "drop";
  if (state.listening) return "wait";
  return "dispatch";
}
