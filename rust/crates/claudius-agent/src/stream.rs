//! The byte-level half of the SDK's `ProcessTransport`: Node's `readline`
//! over the CLI's stdout, and a `StringDecoder` plus a bounded tail over its
//! stderr. Both decode UTF-8 the way Node does, with U+FFFD for each maximal
//! invalid subpart, so a stray byte never stops the reader.

use crate::js;
use crate::redact::redact;

/// How much stderr the exit error quotes, in UTF-16 code units (`bw`). The
/// buffer is trimmed back to this once it passes twice as much.
pub(crate) const STDERR_TAIL_UNITS: usize = 2048;

/// The longest stdout line the SDK's transport passes on, in bytes with its
/// `\n` (`ddt`, 500 MiB); a longer one is dropped whole.
pub(crate) const MAX_LINE_BYTES: usize = 524_288_000;

/// The most room the splitter keeps between two lines.
const KEPT_BYTES: usize = 1 << 20;

/// How the SDK's `ProcessTransport` reads stdout (0.3.352): through `JM`,
/// which passes on only whole `\n`-terminated lines, dropping one longer
/// than [`MAX_LINE_BYTES`] and whatever is left unterminated at the end;
/// then `readline`, which splits what it gets at `\n`, `\r\n` or a bare
/// `\r`. So a bare `\r` still ends a line, but only once a `\n` follows
/// somewhere. Each line is decoded as UTF-8 with replacement characters. The
/// separators are ASCII, so splitting before decoding gives the same lines
/// as Node's decode-then-split.
pub(crate) struct LineSplitter {
    /// `held`: the bytes since the last `\n` (none once past the limit).
    held: Vec<u8>,
    /// `lineBytes`: how many there were, counted past the limit too.
    line_bytes: usize,
    max_line_bytes: usize,
}

impl Default for LineSplitter {
    fn default() -> Self {
        Self::with_max_line_bytes(MAX_LINE_BYTES)
    }
}

impl LineSplitter {
    pub(crate) fn with_max_line_bytes(max_line_bytes: usize) -> Self {
        LineSplitter {
            held: Vec::new(),
            line_bytes: 0,
            max_line_bytes,
        }
    }

    pub(crate) fn push(&mut self, chunk: &[u8], emit: &mut impl FnMut(String)) {
        let mut rest = chunk;
        while let Some(i) = rest.iter().position(|&b| b == b'\n') {
            self.hold(&rest[..=i]);
            self.pass_on_held_line(emit);
            rest = &rest[i + 1..];
        }
        self.hold(rest);
    }

    /// End of input: an unterminated last line is dropped (`_flush`).
    pub(crate) fn finish(&mut self) {
        if self.line_bytes > 0 {
            tracing::debug!(
                "dropped the last {} bytes of Claude Code's output because they didn't end with a newline",
                self.line_bytes
            );
        }
        self.held.clear();
        self.line_bytes = 0;
    }

    fn hold(&mut self, piece: &[u8]) {
        self.line_bytes += piece.len();
        if self.line_bytes > self.max_line_bytes {
            self.held = Vec::new();
        } else {
            self.held.extend_from_slice(piece);
        }
    }

    /// A whole line reached `readline`, unless it was over the limit.
    fn pass_on_held_line(&mut self, emit: &mut impl FnMut(String)) {
        if self.line_bytes > self.max_line_bytes {
            tracing::debug!(
                "dropped a message from Claude Code because its {} bytes are over the limit of {}",
                self.line_bytes,
                self.max_line_bytes
            );
        }
        let held = std::mem::take(&mut self.held);
        let mut start = 0;
        let mut i = 0;
        while i < held.len() {
            let b = held[i];
            i += 1;
            if b != b'\n' && b != b'\r' {
                continue;
            }
            emit(String::from_utf8_lossy(&held[start..i - 1]).into_owned());
            if b == b'\r' && held.get(i) == Some(&b'\n') {
                i += 1;
            }
            start = i;
        }
        // What `readline` got ended with `\n`, so nothing is left over.
        debug_assert_eq!(start, held.len());
        // Used again for the next line, unless one picture would keep its
        // size for as long as the chat lives.
        if held.capacity() <= KEPT_BYTES {
            self.held = held;
            self.held.clear();
        }
        self.line_bytes = 0;
    }
}

/// Node's `StringDecoder("utf8")`: decodes chunk by chunk, holding back a
/// code point split across chunks instead of mangling it.
#[derive(Default)]
pub struct Utf8Decoder {
    pending: Vec<u8>,
}

impl Utf8Decoder {
    pub fn write(&mut self, chunk: &[u8]) -> String {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(chunk);
        let mut out = String::with_capacity(bytes.len());
        let mut rest = &bytes[..];
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let (valid, after) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &after[n..];
                        }
                        // Incomplete at the end: wait for the next chunk.
                        None => {
                            self.pending = after.to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// `end()`: an incomplete trailing code point becomes one U+FFFD.
    pub fn end(&mut self) -> &'static str {
        if std::mem::take(&mut self.pending).is_empty() {
            ""
        } else {
            "\u{fffd}"
        }
    }
}

/// Append decoded stderr to the tail. Once it passes twice
/// [`STDERR_TAIL_UNITS`], it's redacted and cut back to the last
/// [`STDERR_TAIL_UNITS`], like the SDK's buffer.
pub(crate) fn push_stderr(tail: &mut String, text: &str) {
    tail.push_str(text);
    if tail.encode_utf16().count() > 2 * STDERR_TAIL_UNITS {
        let redacted = redact(tail);
        *tail = js::utf16_tail(&redacted, STDERR_TAIL_UNITS).to_owned();
    }
}

/// `shownStderrTail()`'s text (SDK 0.3.352): redacted, its
/// `cli_exit_cause=` lines blanked, then the last [`STDERR_TAIL_UNITS`],
/// JS-trimmed.
pub(crate) fn format_stderr_tail(tail: &str) -> String {
    let shown = strip_exit_cause_lines(&redact(tail));
    js::trim(js::utf16_tail(&shown, STDERR_TAIL_UNITS)).to_owned()
}

/// `.replace(/^cli_exit_cause=.*$/gm, "")`: every line that starts with
/// `cli_exit_cause=` loses its text, up to the next JS line terminator
/// (`\n`, `\r`, U+2028, U+2029), which stays.
fn strip_exit_cause_lines(text: &str) -> String {
    const MARK: &str = "cli_exit_cause=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let end = rest
            .find(['\n', '\r', '\u{2028}', '\u{2029}'])
            .unwrap_or(rest.len());
        let (line, tail) = rest.split_at(end);
        if !line.starts_with(MARK) {
            out.push_str(line);
        }
        let Some(term) = tail.chars().next() else {
            return out;
        };
        out.push(term);
        rest = &tail[term.len_utf8()..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF882: a line of 10 MB (a picture) doesn't keep its room.
    #[test]
    fn a_long_line_gives_its_room_back() {
        let mut lines = LineSplitter::default();
        let mut got = Vec::new();
        let long = "x".repeat(10 << 20);
        for chunk in format!("{long}\nshort\n").as_bytes().chunks(64 << 10) {
            lines.push(chunk, &mut |l| got.push(l.len()));
        }
        assert_eq!(got, [10 << 20, 5]);
        assert!(lines.held.capacity() <= KEPT_BYTES);
        lines.push(b"half", &mut |_| {});
        lines.push(b" a line\n", &mut |l| got.push(l.len()));
        assert_eq!(got[2], 11);
    }

    fn split(chunks: &[&[u8]]) -> Vec<String> {
        split_max(chunks, MAX_LINE_BYTES)
    }

    fn split_max(chunks: &[&[u8]], max: usize) -> Vec<String> {
        let mut s = LineSplitter::with_max_line_bytes(max);
        let mut lines = Vec::new();
        for c in chunks {
            s.push(c, &mut |l| lines.push(l));
        }
        s.finish();
        lines
    }

    #[test]
    fn exit_cause_lines_are_blanked() {
        let strip = strip_exit_cause_lines;
        assert_eq!(strip("cli_exit_cause=oom"), "");
        assert_eq!(strip("boom\ncli_exit_cause=oom\nafter"), "boom\n\nafter");
        // Every JS line terminator starts a line; the terminators stay.
        assert_eq!(
            strip("a\rcli_exit_cause=x\u{2028}cli_exit_cause=y\u{2029}b\r\ncli_exit_cause="),
            "a\r\u{2028}\u{2029}b\r\n"
        );
        // Only at the start of a line, and only with the `=`.
        assert_eq!(strip(" cli_exit_cause=x"), " cli_exit_cause=x");
        assert_eq!(strip("x cli_exit_cause=y"), "x cli_exit_cause=y");
        assert_eq!(strip("cli_exit_cause\n"), "cli_exit_cause\n");
        assert_eq!(strip(""), "");
        // Blanked, then trimmed with the rest of the tail.
        assert_eq!(format_stderr_tail("boom\ncli_exit_cause=signal\n"), "boom");
        assert_eq!(format_stderr_tail("cli_exit_cause=signal"), "");
    }

    #[test]
    fn lines_end_at_lf_crlf_and_bare_cr() {
        assert_eq!(split(&[b"a\nb\r\nc\rd\n"]), ["a", "b", "c", "d"]);
        assert_eq!(split(&[b"a\r\r\nb\n\n"]), ["a", "", "b", ""]);
        // A `\r\n` split across reads is one ending.
        assert_eq!(split(&[b"a\r", b"\nb\n"]), ["a", "b"]);
        assert_eq!(split(&[b"a\r", b"b\n"]), ["a", "b"]);
        assert_eq!(split(&[b"a\r", b"", b"\nb\n"]), ["a", "b"]);
        assert_eq!(split(&[b"a\r", b"\n", b"\n"]), ["a", ""]);
        assert_eq!(split(&[b"ab", b"c\n"]), ["abc"]);
        assert_eq!(split(&[b"\n"]), [""]);
        assert!(split(&[b""]).is_empty());
    }

    #[test]
    fn only_newline_terminated_lines_are_passed_on() {
        // SDK 0.3.352: the unterminated rest is dropped, and a bare `\r`
        // only ends a line once a `\n` follows.
        assert_eq!(split(&[b"a\nb"]), ["a"]);
        assert_eq!(split(&[b"a\nb\r"]), ["a"]);
        assert_eq!(split(&[b"a\rb"]), Vec::<String>::new());
        assert_eq!(split(&[b"a\rb", b"c\rd"]), Vec::<String>::new());
        assert_eq!(split(&[b"a\rb", b"c\nd"]), ["a", "bc"]);
    }

    #[test]
    fn lines_over_the_limit_are_dropped_whole() {
        // The limit counts the `\n`; `\r` doesn't end a line for it.
        assert_eq!(split_max(&[b"abc\nabcd\nab\n"], 4), ["abc", "ab"]);
        assert_eq!(split_max(&[b"ab", b"cd", b"\nx\n"], 4), ["x"]);
        assert_eq!(split_max(&[b"a\rbcd\ny\n"], 4), ["y"]);
        assert_eq!(split_max(&[b"a\rb\n"], 4), ["a", "b"]);
        assert!(split_max(&[b"abcdef"], 4).is_empty());
    }

    #[test]
    fn lines_decode_lossily_across_chunks() {
        assert_eq!(split(&[b"caf\xc3", b"\xa9\n"]), ["caf\u{e9}"]);
        assert_eq!(
            split(&[b"a\xffb\xc3(\xf0\x9f\x98\n"]),
            ["a\u{fffd}b\u{fffd}(\u{fffd}"]
        );
        assert_eq!(split(&[b"\xc3\n\xa9\n"]), ["\u{fffd}", "\u{fffd}"]);
    }

    #[test]
    fn decoder_holds_split_code_points() {
        let mut d = Utf8Decoder::default();
        assert_eq!(d.write(b"caf\xc3"), "caf");
        assert_eq!(d.write(b"\xa9!"), "\u{e9}!");
        assert_eq!(d.write(b"\xf0\x9f"), "");
        assert_eq!(d.write(b"\x98"), "");
        assert_eq!(d.write(b"\x80"), "\u{1f600}");
        // An incomplete sequence the next chunk can't finish.
        assert_eq!(d.write(b"\xf0\x9f"), "");
        assert_eq!(d.write(b"A"), "\u{fffd}A");
        assert_eq!(d.write(b"\xff\xfe x"), "\u{fffd}\u{fffd} x");
        assert_eq!(d.end(), "");
        assert_eq!(d.write(b"\xe2\x82"), "");
        assert_eq!(d.end(), "\u{fffd}");
        assert_eq!(d.end(), "");
    }

    #[test]
    fn stderr_tail_keeps_the_last_units() {
        let mut tail = String::new();
        push_stderr(&mut tail, &"a".repeat(4096));
        assert_eq!(tail.len(), 4096, "not trimmed until past 2 * 2048");
        push_stderr(&mut tail, "b");
        assert_eq!(tail, format!("{}b", "a".repeat(2047)));
        // The limit is in UTF-16 units, not bytes.
        let mut tail = String::new();
        push_stderr(&mut tail, &"\u{e9}".repeat(3000));
        assert_eq!(tail.chars().count(), 3000);
        // Astral characters count two units; a pair cut in half is dropped.
        let mut tail = String::new();
        push_stderr(&mut tail, &format!("x{}", "\u{1f600}".repeat(2100)));
        assert_eq!(tail, "\u{1f600}".repeat(1024));
        assert_eq!(
            format_stderr_tail(&format!("{}\n", "\u{1f600}".repeat(1100))),
            "\u{1f600}".repeat(1023)
        );
        assert_eq!(format_stderr_tail(" \u{a0}oops\u{feff}\n"), "oops");
        assert_eq!(format_stderr_tail("\u{85}x\u{85}"), "\u{85}x\u{85}");
    }

    #[test]
    fn stderr_tail_is_redacted() {
        let key = format!("sk-ant-api03-{}", "a1B2".repeat(10));
        assert_eq!(
            format_stderr_tail(&format!("auth failed for {key}\n")),
            "auth failed for <token>"
        );
        let straddling = format!("{}{key} {}", "x".repeat(2100), "y".repeat(2039));
        assert_eq!(
            format_stderr_tail(&straddling),
            format!("x<token> {}", "y".repeat(2039))
        );
        // Redacted before the cut: cutting first would keep the key's last
        // 8 characters, which no longer look like a key.
        let mut tail = String::new();
        push_stderr(&mut tail, &"x".repeat(2100));
        push_stderr(&mut tail, &format!("{key} {}", "y".repeat(2039)));
        assert_eq!(tail, format!("x<token> {}", "y".repeat(2039)));
    }
}
