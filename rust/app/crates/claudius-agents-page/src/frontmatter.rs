//! `lib/client/agent-frontmatter.ts`: reading and setting the
//! `isolation: worktree` flag in an agent file's front matter by surgical
//! line editing (the template's comments, the key order and the `\n` /
//! `\r\n` style survive), behind the editor's "Isolated worktree" toggle.
//!
//! The three regexes, as JS runs them (no `u` flag; `m` makes `^` match
//! after any line terminator, `\n` `\r` U+2028 U+2029, and `$` before one):
//! - `FM_BLOCK_RE = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/` ([`fm_block`]);
//! - `ISOLATION_WORKTREE_RE = /^isolation:\s*worktree\s*$/m`
//!   ([`isolation_worktree_line`]): `\s` is JS's ([`js::is_whitespace`]),
//!   so it crosses lines;
//! - `ISOLATION_LINE_RE = /^isolation:.*$/m` ([`isolation_line`]).

use std::ops::Range;

use claudius_agent::js;

/// `FM_BLOCK_RE.exec(raw)`: where the whole match ends, and the inner
/// YAML (`m[1]`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Block {
    end: usize,
    inner: Range<usize>,
}

/// `/^---\r?\n([\s\S]*?)\r?\n---\r?\n?/`: `---` and a line break at the
/// start, the shortest inner text followed by `\r?\n---` (the closing
/// `---` needn't end its line), then an optional `\r` and an optional `\n`.
fn fm_block(raw: &str) -> Option<Block> {
    let b = raw.as_bytes();
    if !raw.starts_with("---") {
        return None;
    }
    let start = if b[3..].starts_with(b"\r\n") {
        5
    } else if b[3..].starts_with(b"\n") {
        4
    } else {
        return None;
    };
    // The lazy `[\s\S]*?`: the first `\r\n---` or `\n---` at or after the
    // opening line. The bytes looked at are ASCII, so every offset is a
    // char boundary.
    let mut k = start;
    while k < b.len() {
        let close = if b[k..].starts_with(b"\r\n---") {
            Some(k + 5)
        } else if b[k..].starts_with(b"\n---") {
            Some(k + 4)
        } else {
            None
        };
        if let Some(mut end) = close {
            // `\r?\n?`, both greedy.
            if b.get(end) == Some(&b'\r') {
                end += 1;
            }
            if b.get(end) == Some(&b'\n') {
                end += 1;
            }
            return Some(Block {
                end,
                inner: start..k,
            });
        }
        k += 1;
    }
    None
}

/// A JS line terminator (what `m`'s `^` / `$` and `.` stop at).
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The byte offsets where `^` matches under the `m` flag: the start, and
/// after each line terminator.
fn line_starts(s: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(
        s.char_indices()
            .filter(|(_, c)| is_line_terminator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    )
}

/// `/^isolation:\s*worktree\s*$/m.test(s)`: a line starting `isolation:`,
/// then whitespace (line breaks too), `worktree`, and only whitespace up to
/// the next line break or the end.
pub fn isolation_worktree_line(s: &str) -> bool {
    line_starts(s).any(|p| {
        let Some(rest) = s[p..].strip_prefix("isolation:") else {
            return false;
        };
        // `\s*` then `worktree`: the greedy run is the only way (a `w`
        // isn't whitespace).
        let Some(after) = rest
            .trim_start_matches(js::is_whitespace)
            .strip_prefix("worktree")
        else {
            return false;
        };
        // `\s*$`: `$` before a line terminator (itself whitespace) or at
        // the end, with only whitespace before it.
        for c in after.chars() {
            if is_line_terminator(c) {
                return true;
            }
            if !js::is_whitespace(c) {
                return false;
            }
        }
        true
    })
}

/// `/^isolation:.*$/m`'s first match: a line starting `isolation:`, up to
/// (not including) its line break.
pub fn isolation_line(s: &str) -> Option<Range<usize>> {
    let p = line_starts(s).find(|p| s[*p..].starts_with("isolation:"))?;
    let end = s[p..]
        .char_indices()
        .find(|(_, c)| is_line_terminator(*c))
        .map_or(s.len(), |(i, _)| p + i);
    Some(p..end)
}

/// `/\r\n/.test(s) ? "\r\n" : "\n"`.
fn line_break(s: &str) -> &'static str {
    if s.contains("\r\n") { "\r\n" } else { "\n" }
}

/// `hasIsolationWorktree(raw)` (agent-frontmatter.ts:23): the front matter
/// block holds a bare `isolation: worktree` line; `false` with no block.
pub fn has_isolation_worktree(raw: &str) -> bool {
    fm_block(raw).is_some_and(|b| isolation_worktree_line(&raw[b.inner]))
}

/// `setIsolationWorktree(raw, on)` (agent-frontmatter.ts:34): `raw` with
/// the flag set (an `isolation:` line replaced in place, else appended
/// before the closing `---`) or cleared (the first `isolation:` line and
/// its line break removed), the block rebuilt as `---`, the inner YAML,
/// `---`, each ending in the block's line break. A file with no block
/// gains one when set, and is returned as is when cleared.
pub fn set_isolation_worktree(raw: &str, on: bool) -> String {
    let Some(block) = fm_block(raw) else {
        if !on {
            return raw.to_owned();
        }
        let nl = line_break(raw);
        return format!("---{nl}isolation: worktree{nl}---{nl}{raw}");
    };
    let inner = &raw[block.inner.clone()];
    let body = &raw[block.end..];
    let nl = line_break(&raw[..block.end]);
    let new_inner = if on {
        match isolation_line(inner) {
            Some(r) => format!(
                "{}isolation: worktree{}",
                &inner[..r.start],
                &inner[r.end..]
            ),
            None if inner.is_empty() => "isolation: worktree".to_owned(),
            None => format!("{inner}{nl}isolation: worktree"),
        }
    } else {
        // `/^isolation:.*(?:\r?\n)?/m` → "": the line and its `\r\n` or
        // `\n` (a lone `\r` stays).
        let Some(r) = isolation_line(inner) else {
            return raw.to_owned();
        };
        let tail = &inner[r.end..];
        let end = if tail.starts_with("\r\n") {
            r.end + 2
        } else if tail.starts_with('\n') {
            r.end + 1
        } else {
            r.end
        };
        let mut s = format!("{}{}", &inner[..r.start], &inner[end..]);
        // `.replace(/(\r?\n)$/, "")`: one trailing line break.
        if s.ends_with("\r\n") {
            s.truncate(s.len() - 2);
        } else if s.ends_with('\n') {
            s.truncate(s.len() - 1);
        }
        s
    };
    format!("---{nl}{new_inner}{nl}---{nl}{body}")
}
