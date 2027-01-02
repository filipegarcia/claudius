//! `BASH_IO_RE` of `lib/shared/bash-io.ts`: the block a `!` command leaves in
//! a message,
//! `<bash-input>...</bash-input>\n?<bash-stdout>...</bash-stdout>\n?<bash-stderr>...</bash-stderr>`
//! with lazy bodies, read in one pass (GF752).

/// A block: its bytes in the text, and its three parts.
#[derive(Debug, PartialEq, Eq)]
pub struct Block<'a> {
    pub start: usize,
    pub end: usize,
    pub command: &'a str,
    pub stdout: &'a str,
    pub stderr: &'a str,
}

/// The first `close` at or after `from` that `open` follows, a newline
/// between them or not: where `close` begins, and where `open` ends.
fn joint(s: &str, mut from: usize, close: &str, open: &str) -> Option<(usize, usize)> {
    while let Some(at) = s[from..].find(close) {
        let at = from + at;
        let after = at + close.len();
        let next = after + usize::from(s[after..].starts_with('\n'));
        if s[next..].starts_with(open) {
            return Some((at, next + open.len()));
        }
        from = after;
    }
    None
}

/// The leftmost block at or after `from`. A lazy body ends at the first
/// closing tag the rest can follow. What a later opening tag would need comes
/// after what the first one needs, so if that isn't there, there is none.
pub fn next_block(s: &str, from: usize) -> Option<Block<'_>> {
    const OPEN: &str = "<bash-input>";
    const CLOSE: &str = "</bash-stderr>";
    let start = from + s[from..].find(OPEN)?;
    let command = start + OPEN.len();
    let (command_end, stdout) = joint(s, command, "</bash-input>", "<bash-stdout>")?;
    let (stdout_end, stderr) = joint(s, stdout, "</bash-stdout>", "<bash-stderr>")?;
    let stderr_end = stderr + s[stderr..].find(CLOSE)?;
    Some(Block {
        start,
        end: stderr_end + CLOSE.len(),
        command: &s[command..command_end],
        stdout: &s[stdout..stdout_end],
        stderr: &s[stderr..stderr_end],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_ends_where_the_rest_can_follow() {
        let s = "a<bash-input>x</bash-input>y</bash-input>\n<bash-stdout>o</bash-stdout>p</bash-stdout><bash-stderr>e</bash-stderr>z";
        let b = next_block(s, 0).unwrap();
        assert_eq!(
            (b.command, b.stdout, b.stderr),
            ("x</bash-input>y", "o</bash-stdout>p", "e")
        );
        assert_eq!((&s[..b.start], &s[b.end..]), ("a", "z"));
        assert_eq!(next_block(s, b.end), None);
    }

    #[test]
    fn many_unfinished_tags_are_read_at_once() {
        for unit in [
            "<bash-input>",
            "<bash-input></bash-input><bash-stdout>",
            "<bash-input></bash-input><bash-stdout></bash-stdout><bash-stderr>",
        ] {
            let s = unit.repeat(1_000_000 / unit.len());
            let t = std::time::Instant::now();
            assert_eq!(next_block(&s, 0), None);
            // Far more than one pass takes in a debug build.
            assert!(t.elapsed().as_secs() < 2, "{unit}: {:?}", t.elapsed());
        }
    }
}
