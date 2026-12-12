import { describe, expect, test } from "vitest";
import {
  advanceSeenVersions,
  filterReleaseNotes,
  isNewSince,
  parseReleaseNotes,
  sinceLastUpdate,
} from "@/lib/shared/release-notes";
import { findSlashCommand, mergeSuggestions } from "@/lib/shared/slash-commands";

/**
 * CC 2.1.345 — "Changed /release-notes to /changelog, which shows what's new
 * since your last update and can be searched; the old name still works".
 */

const NOTES = parseReleaseNotes({
  releases: [
    {
      tag: "v0.0.1.3",
      previous: "v0.0.1.2",
      date: "2026-11-10T07:43:41Z",
      commits: [
        { sha: "c3000001", subject: "feat(chat): show the rename shortcut on hover" },
        { sha: "c3000002", subject: "fix(release): pin Linux jobs" },
      ],
    },
    {
      tag: "v0.0.1.2",
      previous: "v0.0.1.1",
      date: "2026-11-09T07:43:41Z",
      commits: [{ sha: "c2000001", subject: "chore: refresh analytics [skip ci]" }],
    },
    {
      tag: "v0.0.1.1",
      previous: "v0.0.1.0",
      date: "2026-11-08T07:43:41Z",
      commits: [{ sha: "c1000001", subject: "fix(files): stop the tree flickering" }],
    },
  ],
});
const tags = (notes: { tag: string }[]) => notes.map((n) => n.tag);

describe("slash command registry", () => {
  test("/changelog is the name, /release-notes still resolves to it", () => {
    const byNew = findSlashCommand("changelog");
    expect(byNew?.name).toBe("changelog");
    // The id is unchanged so ChatSurface's `case "release-notes"` still runs.
    expect(byNew?.id).toBe("release-notes");
    expect(findSlashCommand("release-notes")).toBe(byNew);
    expect(byNew?.description).toMatch(/since your last update/i);
    expect(byNew?.description).toMatch(/search/i);
  });

  test("the picker lists one row, named changelog, with release-notes as an alias", () => {
    const rows = mergeSuggestions(undefined, undefined).filter(
      (r) => r.name === "changelog" || r.name === "release-notes",
    );
    expect(rows).toHaveLength(1);
    expect(rows[0].name).toBe("changelog");
    expect(rows[0].aliases).toEqual(["release-notes"]);
  });
});

describe("advanceSeenVersions", () => {
  test("first run records last-seen only", () => {
    expect(advanceSeenVersions({ lastSeen: null, previousSeen: null }, "0.3.346")).toEqual({
      lastSeen: "0.3.346",
      previousSeen: null,
    });
  });

  test("an upgrade keeps the version it moved from", () => {
    expect(advanceSeenVersions({ lastSeen: "0.3.340", previousSeen: null }, "0.3.346")).toEqual({
      lastSeen: "0.3.346",
      previousSeen: "0.3.340",
    });
    expect(
      advanceSeenVersions({ lastSeen: "0.3.346", previousSeen: "0.3.340" }, "0.3.350"),
    ).toEqual({ lastSeen: "0.3.350", previousSeen: "0.3.346" });
  });

  test("re-recording the same or an older version changes nothing", () => {
    const seen = { lastSeen: "0.3.346", previousSeen: "0.3.340" };
    expect(advanceSeenVersions(seen, "0.3.346")).toEqual(seen);
    expect(advanceSeenVersions(seen, "0.3.300")).toEqual(seen);
  });

  test("a junk stored value is dropped, not carried forward", () => {
    expect(advanceSeenVersions({ lastSeen: "garbage", previousSeen: "nope" }, "0.3.346")).toEqual({
      lastSeen: "0.3.346",
      previousSeen: null,
    });
  });
});

describe("sinceLastUpdate / isNewSince", () => {
  test("after the window advanced last-seen, the baseline is the previous version", () => {
    expect(sinceLastUpdate({ lastSeen: "0.3.346", previousSeen: "0.3.340" }, "0.3.346")).toBe(
      "0.3.340",
    );
  });

  test("before last-seen is advanced, last-seen itself is the baseline", () => {
    expect(sinceLastUpdate({ lastSeen: "0.3.340", previousSeen: "0.3.330" }, "0.3.346")).toBe(
      "0.3.340",
    );
  });

  test("no recorded update → no baseline", () => {
    expect(sinceLastUpdate({ lastSeen: "0.3.346", previousSeen: null }, "0.3.346")).toBeNull();
    expect(sinceLastUpdate({ lastSeen: null, previousSeen: null }, "0.3.346")).toBeNull();
  });

  test("new = after the baseline and part of the running build", () => {
    expect(isNewSince("v0.0.1.3", "0.0.1.1", "0.0.1.3")).toBe(true);
    expect(isNewSince("v0.0.1.2", "0.0.1.1", "0.0.1.3")).toBe(true);
    expect(isNewSince("v0.0.1.1", "0.0.1.1", "0.0.1.3")).toBe(false);
    expect(isNewSince("v0.0.1.4", "0.0.1.1", "0.0.1.3")).toBe(false);
    expect(isNewSince("v0.0.1.3", null, "0.0.1.3")).toBe(false);
  });
});

describe("filterReleaseNotes", () => {
  test("blank query returns everything", () => {
    expect(filterReleaseNotes(NOTES, "   ")).toBe(NOTES);
  });

  test("matches entry text case-insensitively", () => {
    expect(tags(filterReleaseNotes(NOTES, "RENAME shortcut"))).toEqual(["v0.0.1.3"]);
    expect(tags(filterReleaseNotes(NOTES, "flicker"))).toEqual(["v0.0.1.1"]);
  });

  test("matches entry scope", () => {
    expect(tags(filterReleaseNotes(NOTES, "files"))).toEqual(["v0.0.1.1"]);
  });

  test("matches tags with or without the v — including maintenance releases", () => {
    expect(tags(filterReleaseNotes(NOTES, "0.0.1.2"))).toEqual(["v0.0.1.2"]);
    expect(tags(filterReleaseNotes(NOTES, "V0.0.1.3"))).toEqual(["v0.0.1.3"]);
  });

  test("regex metacharacters are literal, not a pattern", () => {
    expect(filterReleaseNotes(NOTES, "(a+)+$")).toEqual([]);
    expect(filterReleaseNotes(NOTES, ".*")).toEqual([]);
  });
});
