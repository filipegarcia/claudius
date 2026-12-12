import { redirect } from "next/navigation";

/**
 * CC 2.1.345 — `/release-notes` was renamed `/changelog`. The page itself
 * stays at /release-notes (existing links, the What's new window's "All
 * release notes"); this path just forwards there.
 */
export default function ChangelogPage() {
  redirect("/release-notes");
}
