import { promises as fs } from "node:fs";
import { dirname } from "node:path";

/**
 * CC 2.1.354 parity — "Fixed the late or missing warning when a broken link
 * or a file in ~/.claude/projects stops a conversation from being saved: it
 * now shows at the first failed save and names the folder."
 *
 * The SDK's only save-failure frame (`system/session_writes_lost`) covers a
 * full disk / quota, arrives as the CLI exits, and names no path, so in
 * Claudius a broken link or a file where the project's transcript folder
 * should be produced no warning at all. This check runs at session start
 * and finds the same causes before the first save fails.
 *
 * Walks from `~/.claude` down to the project's transcript folder. A missing
 * entry is fine (the engine creates it on first write), as is a symlink to a
 * directory (e.g. a per-profile mirror of `projects/`). Returns the first
 * entry that would make the write fail.
 */
export type TranscriptDirProblem = {
  path: string;
  kind: "dangling_link" | "not_a_directory";
};

export async function findTranscriptDirProblem(
  projectDir: string,
  stopAt: string,
): Promise<TranscriptDirProblem | null> {
  // `projectDir` is `projectRoot(cwd)` (already confined to
  // ~/.claude/projects); `stopAt` is the top of the chain (~/.claude).
  const chain: string[] = [];
  for (let p = projectDir; ; p = dirname(p)) {
    chain.unshift(p);
    if (p === stopAt || dirname(p) === p) break;
  }
  for (const path of chain) {
    let st;
    try {
      st = await fs.lstat(path);
    } catch {
      return null; // missing: everything below is missing too; the engine creates it
    }
    if (st.isSymbolicLink()) {
      try {
        const target = await fs.stat(path);
        if (!target.isDirectory()) return { path, kind: "not_a_directory" };
      } catch {
        return { path, kind: "dangling_link" };
      }
    } else if (!st.isDirectory()) {
      return { path, kind: "not_a_directory" };
    }
  }
  return null;
}

/** The warning line for a problem, naming the folder. */
export function transcriptDirProblemNotice(p: TranscriptDirProblem): string {
  const why =
    p.kind === "dangling_link" ? "is a broken link" : "is a file, not a folder";
  return `This conversation can't be saved: ${p.path} ${why}. Fix or remove it, or resuming this session later will miss the conversation.`;
}
