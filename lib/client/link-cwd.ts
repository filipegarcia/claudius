/**
 * CC 2.1.337 parity — "Fixed clicking a file path in a reply showing 'File
 * could not be read' after Claude had changed folder".
 *
 * A relative path in a reply is relative to the folder Claude was in *when it
 * wrote that reply*. Each main-thread `cd` (a `cwd_changed` event with
 * `source: "cd"`) is recorded as a marker anchored on the latest top-level
 * message at that moment; every message after the anchor resolves its links
 * against the marker's folder, and messages before it keep theirs. One live
 * value for the whole transcript would re-point older links after each move.
 */

export type CwdMarker = {
  /**
   * Uuid of the latest top-level message when the move happened (the bubble
   * whose Bash call ran the `cd`), or null when there was none yet.
   */
  afterUuid: string | null;
  /** Absolute folder Claude moved into. */
  cwd: string;
};

/** Append a marker, skipping an exact repeat (a reconnect replays the buffer). */
export function addCwdMarker(markers: readonly CwdMarker[], next: CwdMarker): CwdMarker[] {
  const last = markers[markers.length - 1];
  if (last && last.afterUuid === next.afterUuid && last.cwd === next.cwd) return markers as CwdMarker[];
  if (markers.some((m) => m.afterUuid === next.afterUuid && m.cwd === next.cwd)) return markers as CwdMarker[];
  return [...markers, next];
}

/**
 * The folder each message's links resolve against (null = the workspace
 * root). `uuids` is the transcript in display order.
 *
 * A marker whose anchor isn't in `uuids` (the anchor is in older history that
 * isn't loaded) applies from the start of what is loaded — the move happened
 * before all of it.
 */
export function linkCwdByMessage(uuids: readonly string[], markers: readonly CwdMarker[]): Map<string, string | null> {
  const out = new Map<string, string | null>();
  if (markers.length === 0) return out;
  const present = new Set(uuids);
  const byAnchor = new Map<string, string>();
  let start: string | null = null;
  for (const m of markers) {
    if (m.afterUuid !== null && present.has(m.afterUuid)) byAnchor.set(m.afterUuid, m.cwd);
    else start = m.cwd;
  }
  let cur = start;
  for (const id of uuids) {
    out.set(id, cur);
    const moved = byAnchor.get(id);
    if (moved !== undefined) cur = moved;
  }
  return out;
}
