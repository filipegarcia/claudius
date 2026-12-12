"use client";

/**
 * Client plumbing for the "What's new" window and the /changelog history
 * (served at /release-notes).
 *
 *  - `useReleaseNotes()` — the bundled release history (lib/shared/release-notes.ts),
 *    fetched once per page load and shared by every consumer.
 *  - last-seen version in localStorage — per install, like the rest of the UI
 *    state (the desktop app keeps a stable origin port across launches). If
 *    the origin ever changes, the store reads as empty, which
 *    `decideWhatsNew` treats as a first run: quiet, never a stale popup.
 *  - `openWhatsNew()` — fired by the version label, the Help menu
 *    (`app.whatsNew`) and the /release-notes page; the window in
 *    app/layout.tsx listens.
 */
import { useEffect, useState } from "react";
import {
  RELEASE_NOTES_URL,
  advanceSeenVersions,
  isVersion,
  parseReleaseNotes,
  type ReleaseNote,
} from "@/lib/shared/release-notes";

const LAST_SEEN_KEY = "claudius.whatsNew.lastSeen";
/** CC 2.1.345 — the last-seen version before the most recent update (see `advanceSeenVersions`). */
const PREVIOUS_SEEN_KEY = "claudius.whatsNew.previousSeen";
const OPEN_EVENT = "claudius:whats-new:open";

let notesPromise: Promise<ReleaseNote[]> | null = null;

/** Fetch + parse the bundled history once; a failure is retried next call. */
export function loadReleaseNotes(): Promise<ReleaseNote[]> {
  if (!notesPromise) {
    const p = fetch(RELEASE_NOTES_URL).then(async (res) => {
      // 404 = this build shipped without notes (shallow CI clone, non-git tree).
      if (!res.ok) throw new Error(`release notes: HTTP ${res.status}`);
      return parseReleaseNotes(await res.json());
    });
    p.catch(() => {
      if (notesPromise === p) notesPromise = null;
    });
    notesPromise = p;
  }
  return notesPromise;
}

export type ReleaseNotesState =
  | { kind: "loading" }
  | { kind: "ready"; notes: ReleaseNote[] }
  | { kind: "unavailable" };

export function useReleaseNotes(enabled = true): ReleaseNotesState {
  const [state, setState] = useState<ReleaseNotesState>({ kind: "loading" });
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    loadReleaseNotes()
      .then((notes) => live && setState({ kind: "ready", notes }))
      .catch(() => live && setState({ kind: "unavailable" }));
    return () => {
      live = false;
    };
  }, [enabled]);
  return state;
}

function readVersion(key: string): string | null {
  try {
    const v = window.localStorage.getItem(key);
    return isVersion(v) ? v : null;
  } catch {
    return null;
  }
}

export function readLastSeenVersion(): string | null {
  return readVersion(LAST_SEEN_KEY);
}

/**
 * CC 2.1.345 — the version the user was on before their last update, the
 * baseline `/changelog` marks "New since your last update" from.
 */
export function readPreviousSeenVersion(): string | null {
  return readVersion(PREVIOUS_SEEN_KEY);
}

/**
 * Record `version` as seen. Never moves backwards (see `laterVersion`); an
 * upgrade also keeps the version it moved from as previous-seen.
 */
export function rememberSeenVersion(version: string): void {
  try {
    const next = advanceSeenVersions(
      { lastSeen: readLastSeenVersion(), previousSeen: readPreviousSeenVersion() },
      version,
    );
    window.localStorage.setItem(LAST_SEEN_KEY, next.lastSeen);
    if (next.previousSeen) window.localStorage.setItem(PREVIOUS_SEEN_KEY, next.previousSeen);
  } catch {
    // Private mode / quota — worst case the window shows again next launch.
  }
}

export function openWhatsNew(): void {
  window.dispatchEvent(new Event(OPEN_EVENT));
}

export function onOpenWhatsNew(cb: () => void): () => void {
  window.addEventListener(OPEN_EVENT, cb);
  return () => window.removeEventListener(OPEN_EVENT, cb);
}
