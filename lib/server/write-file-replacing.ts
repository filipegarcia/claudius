import { constants as fsConstants, promises as fs } from "node:fs";
import { basename, dirname, parse, resolve, sep } from "node:path";

/**
 * CC 2.1.354 parity — "Fixed saves over sshfs emptying or corrupting a file
 * when the server could not store the new content; the save now fails and
 * the old file is kept".
 *
 * `fs.writeFile(target, …)` truncates `target` before it writes. If the write
 * then fails (sshfs reporting the server's ENOSPC/EDQUOT/EIO late, a full
 * disk, a dropped mount), the user is left with an empty or partial file and
 * the old content is gone. This writes a sibling temp file, fsyncs and closes
 * it (a network file system reports a failed store on either), and only then
 * renames it over `target`. On any failure before the rename the temp file
 * is removed and `target` is untouched. The stored-size check before the
 * rename is a sanity check on top of that: on some network mounts an open
 * file's size is the client's cached view, so it can't prove the server
 * stored every byte.
 *
 * Kept the way the in-place write behaved:
 * - **Mode.** The replaced file's permission bits are copied to the temp file,
 *   so an executable script stays executable. A read-only file is still
 *   refused (EACCES), although a rename would only need the folder writable.
 * - **Symlinks.** A link is never replaced by a regular file: the file it
 *   points at is the one replaced, beside itself. A dangling link is written
 *   through, which creates its target, as `fs.writeFile` does.
 * - **Hard links.** A file with more than one name is written in place, since
 *   a rename would split it from its other names.
 * - **Folders that won't take a new file.** If the folder refuses the temp
 *   file (EACCES/EPERM/EROFS) while the file itself may still be writable, the
 *   save falls back to the in-place write instead of failing a save that used
 *   to work. Same for a rename refused by a lock (Windows EPERM/EBUSY/EACCES).
 *   These fallbacks lose the keep-the-old-file guarantee, so they're logged.
 *
 * Path safety (CLAUDE.md "Path safety and CodeQL"): a caller whose path came
 * from a request passes `within`, its base directory. The `resolve` +
 * `startsWith(base + sep)` guard then runs inline here, in the same function
 * as the `fs.*` sinks, since CodeQL's sanitizer doesn't follow a check made in
 * the caller across the call. The temp path gets its own inline guard.
 */

let tempSeq = 0;

/** The folder won't take a sibling file, though the file may be writable. */
const TEMP_REFUSED = new Set(["EACCES", "EPERM", "EROFS"]);
/** The rename was refused by a lock or permission, not by the content. */
const RENAME_REFUSED = new Set(["EACCES", "EPERM", "EBUSY"]);
/** `fsync` isn't offered by this file system; the size check still runs. */
const SYNC_UNSUPPORTED = new Set(["EINVAL", "ENOTSUP", "ENOSYS", "EOPNOTSUPP"]);

/** A save the file system acknowledged but didn't fully store. */
export class ShortWriteError extends Error {
  readonly code = "ESHORTWRITE";
  constructor(path: string, wrote: number, expected: number) {
    super(
      `Couldn't save ${basename(path)}: the file system stored ${wrote} of ${expected} bytes. The old file was kept.`,
    );
    this.name = "ShortWriteError";
  }
}

function errCode(err: unknown): string | undefined {
  return (err as NodeJS.ErrnoException | null)?.code;
}

function warnInPlace(path: string, why: string): void {
  console.warn(`[save] ${basename(path)}: ${why}; wrote it in place, so a failed write could leave it partial`);
}

/**
 * Replace `target`'s content with `data`, keeping the old file if the new
 * content can't be fully stored. Strings are written as UTF-8. With
 * `within`, a `target` that resolves outside that directory is refused.
 */
export async function writeFileReplacing(
  target: string,
  data: string | Uint8Array,
  opts: { within?: string } = {},
): Promise<void> {
  const bytes = typeof data === "string" ? Buffer.from(data, "utf8") : data;

  // The guard is unconditional: CodeQL doesn't track that `within` is set on
  // the request-driven call, so an `if (within)` guard leaves a tainted `else`
  // path reaching every `fs.*` sink below. Without `within`, the base is the
  // target's own filesystem root (minus its trailing separator, so `base +
  // sep` is the root itself), which any absolute path stays inside.
  const root = parse(resolve(target)).root;
  const base = opts.within !== undefined ? resolve(opts.within) : root.slice(0, -1);
  const path = resolve(base, target);
  if (!path.startsWith(base + sep)) throw new Error("path escapes its base directory");

  const link = await fs.lstat(path).catch(() => null);
  let dest = path;
  if (link?.isSymbolicLink()) {
    const real = await fs.realpath(path).catch(() => null);
    // Dangling link: write through it, which creates the file it names.
    if (!real) return fs.writeFile(path, bytes);
    dest = real;
  }
  const existing = dest === path ? link : await fs.stat(dest).catch(() => null);
  if (existing && existing.nlink > 1) return fs.writeFile(dest, bytes);
  // A rename only needs the folder to be writable, so it would replace a
  // read-only file the in-place write refused. Keep refusing it.
  if (existing) await fs.access(dest, fsConstants.W_OK);

  const dir = dirname(dest);
  const tmp = resolve(dir, `.${basename(dest)}.claudius-save-${process.pid}-${tempSeq++}`);
  if (!tmp.startsWith(dir + sep)) throw new Error("temp path escapes the file's folder");

  let handle: fs.FileHandle;
  try {
    handle = await fs.open(tmp, "wx", existing ? existing.mode & 0o777 : 0o666);
  } catch (err) {
    const code = errCode(err);
    if (code && TEMP_REFUSED.has(code)) {
      warnInPlace(dest, `its folder refused a temp file (${code})`);
      return fs.writeFile(dest, bytes);
    }
    throw err;
  }
  try {
    try {
      // `open`'s mode is masked by the umask; set the old file's bits exactly.
      if (existing) await handle.chmod(existing.mode & 0o777);
      await handle.writeFile(bytes);
      try {
        await handle.sync();
      } catch (err) {
        const code = errCode(err);
        if (!code || !SYNC_UNSUPPORTED.has(code)) throw err;
      }
      const stored = (await handle.stat()).size;
      if (stored !== bytes.byteLength) throw new ShortWriteError(dest, stored, bytes.byteLength);
    } finally {
      // A network file system may report the failed store only here, on close.
      await handle.close();
    }
  } catch (err) {
    await fs.rm(tmp, { force: true }).catch(() => {});
    throw err;
  }

  try {
    await fs.rename(tmp, dest);
  } catch (err) {
    await fs.rm(tmp, { force: true }).catch(() => {});
    const code = errCode(err);
    if (code && RENAME_REFUSED.has(code)) {
      warnInPlace(dest, `the rename was refused (${code})`);
      return fs.writeFile(dest, bytes);
    }
    throw err;
  }
}
