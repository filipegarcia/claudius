//! `lib/client/scroll-gate.ts`'s anchor rule (CC 2.1.354, "Fixed … the new
//! look scrolling away from what you read when a command finished").
//!
//! A `!` shell command (or a code block's Run button) only reaches the chat
//! when it finishes, as a user message whose whole body is a
//! `<bash-input>/<bash-stdout>/<bash-stderr>` block. That makes it the
//! newest user message, and the activation anchor (meant for "the user just
//! typed a prompt") jumped to the bottom and followed the tail again,
//! taking a reader who had scrolled up away from what they were reading.
//! [`crate::TranscriptView`] asks [`should_anchor_to_latest_user`] first.
//!
//! The pin gate itself (`nextPinGate`) is GPUI's `FollowMode::Tail`: the
//! list stops following on a scroll up and follows again at the bottom.

use crate::text::{self, Segment};

/// `isBashIOOnlyText(text)`: `text` is nothing but bash-IO blocks
/// (whitespace between them is fine). A real prompt, including one that
/// quotes a block next to text the user typed, is not; no text is not.
pub fn is_bash_io_only_text(text: &str) -> bool {
    is_bash_io_only(&text::bash_segments(text))
}

/// [`is_bash_io_only_text`] over `parseUserTextWithBashIO`'s segments.
pub(crate) fn is_bash_io_only(segments: &[Segment]) -> bool {
    let mut saw_bash = false;
    for s in segments {
        match s {
            Segment::Bash { .. } => saw_bash = true,
            Segment::Text(t) if !text::js_trim(t).is_empty() => return false,
            Segment::Text(_) => {}
        }
    }
    saw_bash
}

/// `AnchorInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorInput {
    /// The new latest user message is command output, not a typed prompt.
    pub bash_io_only: bool,
    /// The pin gate when the message arrived (the list follows the tail).
    pub near_bottom: bool,
    /// An earlier user message was already anchored in this transcript:
    /// false on the first anchor after a mount or an emptied transcript,
    /// which always lands at the bottom, whatever the gate says.
    pub previously_anchored: bool,
}

/// `shouldAnchorToLatestUser(input)`: whether a new latest user message
/// jumps to the bottom and follows the tail again. A typed prompt always
/// does (the user just acted); command output only for a reader already at
/// the bottom, or on the transcript's first anchor.
pub fn should_anchor_to_latest_user(input: AnchorInput) -> bool {
    if !input.bash_io_only {
        return true;
    }
    if !input.previously_anchored {
        return true;
    }
    input.near_bottom
}

#[cfg(test)]
mod tests {
    //! tests/unit/cc-parity-2.1.354-bash-scroll.test.ts.

    use super::*;

    const IO: &str =
        "<bash-input>ls</bash-input>\n<bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>";

    #[test]
    fn is_bash_io_only_text_cases() {
        // A single block (the live `!cmd` broadcast).
        assert!(is_bash_io_only_text(IO));
        // Several blocks separated by whitespace (JS `trim`'s: U+FEFF too).
        assert!(is_bash_io_only_text(&format!("{IO}\n{IO}\n")));
        assert!(is_bash_io_only_text(&format!(" \u{feff}{IO}\u{3000}")));
        // A typed prompt is not bash output.
        assert!(!is_bash_io_only_text("why does ls show b?"));
        // A block followed by the user's own text is a real prompt.
        assert!(!is_bash_io_only_text(&format!("{IO}\nwhy does ls show b?")));
        // No text, or only whitespace, is not bash output.
        assert!(!is_bash_io_only_text(""));
        assert!(!is_bash_io_only_text(" \n"));
        // An unterminated block is not bash output.
        assert!(!is_bash_io_only_text("<bash-input>ls</bash-input>"));
        // U+0085 isn't JS whitespace: it is text the user typed.
        assert!(!is_bash_io_only_text(&format!("{IO}\u{85}")));
    }

    fn anchor(bash_io_only: bool, near_bottom: bool, previously_anchored: bool) -> bool {
        should_anchor_to_latest_user(AnchorInput {
            bash_io_only,
            near_bottom,
            previously_anchored,
        })
    }

    #[test]
    fn should_anchor_to_latest_user_cases() {
        // Command output doesn't yank a reader scrolled up into history.
        assert!(!anchor(true, false, true));
        // It still anchors a reader already at the bottom.
        assert!(anchor(true, true, true));
        // A typed prompt always anchors, even for a scrolled-up reader.
        assert!(anchor(false, false, true));
        assert!(anchor(false, true, true));
        // The first anchor of a transcript always lands at the bottom.
        assert!(anchor(true, false, false));
    }
}
