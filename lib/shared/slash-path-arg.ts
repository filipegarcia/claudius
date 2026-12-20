/**
 * Normalise the path argument of a path-taking slash command (`/add-dir`).
 *
 * CC 2.1.339 parity — "Fixed `/add-dir`, `/cd` and `/export` not accepting a
 * quoted or dragged-in path". People paste a path the way a shell wants it,
 * or drop a folder onto the composer. Before this, Claudius stored the
 * argument verbatim, so `"/tmp/My Dir"` kept its quotes, `/tmp/My\ Dir`
 * kept its backslash, and a drop (which the composer inserts as `@<path>`)
 * kept its `@`. The resulting directory never matched anything.
 *
 * Accepted shapes, after trimming:
 *  - one matching pair of surrounding `"…"` or `'…'` quotes
 *  - the composer's drop token, `@/abs/path` (also `@"/a b"`)
 *  - shell backslash escapes (`My\ Dir` → `My Dir`), outside single quotes
 *    and only on POSIX-looking paths, so a Windows `C:\Users\x` is untouched
 *  - a `file://` URL, percent-decoded
 */
export function normalizePathArg(raw: string): string {
  let s = raw.trim();
  // The composer's drop token comes first: `@/path` or `@"/a b"`.
  if (s.startsWith("@") && s.length > 1) s = s.slice(1);

  let singleQuoted = false;
  if (s.length >= 2) {
    const q = s[0];
    if ((q === '"' || q === "'") && s[s.length - 1] === q) {
      singleQuoted = q === "'";
      s = s.slice(1, -1);
    }
  }

  if (/^file:\/\//i.test(s)) {
    try {
      const url = new URL(s);
      let p = decodeURIComponent(url.pathname);
      // file:///C:/x → C:/x on Windows-style URLs.
      if (/^\/[A-Za-z]:\//.test(p)) p = p.slice(1);
      return p;
    } catch {
      return s;
    }
  }

  // Shell escapes: only for POSIX paths (a Windows path uses `\` as its
  // separator), and never inside single quotes, where the shell keeps them.
  if (!singleQuoted && !/^[A-Za-z]:[\\/]/.test(s) && !s.startsWith("\\\\")) {
    s = s.replace(/\\(.)/g, "$1");
  }
  return s;
}
