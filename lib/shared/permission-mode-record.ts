/**
 * CC 2.1.317 — "Fixed a background session sometimes losing a just-made
 * change of permission mode when it was upgraded or retired".
 *
 * An SDK host's `setPermissionMode` never reaches the transcript: the engine
 * writes a `permission-mode` line only for the terminal UI, so the only
 * record is the stamp on the *next* prompt. A switch with no prompt after it
 * (Default → Plan, then close the tab) was lost when the idle reaper retired
 * the session or Claudius restarted. So `Session` records every committed
 * switch in the session's state bag (`mergeSessionState`), and a revive
 * (`resumePermissionMode`) picks whichever record is newer: that one or the
 * transcript's last stamp.
 */

/**
 * The state-bag patch recording that the session switched to `mode` at `now`.
 *
 * CC 2.1.352 — `userPicked`: the switch came from the user's mode selector
 * (the /mode route), not a host-forced change (auto unsupported by the
 * model, a resume reconcile, plan acceptance). Always written, so a later
 * host switch clears an earlier pick. `resumePermissionMode` carries Manual
 * (`default`) over only when the user picked it.
 */
export function permissionModeRecord(
  mode: string,
  now: number = Date.now(),
  userPicked = false,
): { permissionMode: string; permissionModeAt: number; permissionModeUserPicked: boolean } {
  return { permissionMode: mode, permissionModeAt: now, permissionModeUserPicked: userPicked };
}

/** Read a record written by `permissionModeRecord` back out of a state bag. */
export function readPermissionModeRecord(
  state: Record<string, unknown>,
): { mode: string; at: number; userPicked?: true } | null {
  const mode = state.permissionMode;
  const at = state.permissionModeAt;
  if (typeof mode !== "string" || !mode) return null;
  if (typeof at !== "number" || !Number.isFinite(at)) return null;
  return state.permissionModeUserPicked === true ? { mode, at, userPicked: true } : { mode, at };
}

/**
 * The mode a session last ran in or was switched to, given the transcript's
 * last stamp (`at` in epoch ms, null when undated) and the persisted switch.
 *
 * - Dated: the newer wins; the transcript wins a tie (a prompt stamp is the
 *   mode the engine actually ran a turn in).
 * - Undated transcript stamp (only the terminal CLI writes those, at an
 *   unknown time — a session also used from `claude --resume`): which is
 *   newer can't be told, so plan wins if either side says plan. The revive
 *   only carries plan, or a Manual the user picked (CC 2.1.352), over
 *   (`resumePermissionMode`), so this can only keep a session more
 *   restricted, never widen what it may do.
 */
export function pickRecordedPermissionMode(
  transcript: { mode: string; at: number | null } | null,
  persisted: { mode: string; at: number } | null,
): string | null {
  if (!persisted) return transcript?.mode ?? null;
  if (!transcript) return persisted.mode;
  if (transcript.at === null) {
    return transcript.mode === "plan" || persisted.mode === "plan" ? "plan" : transcript.mode;
  }
  return persisted.at > transcript.at ? persisted.mode : transcript.mode;
}
