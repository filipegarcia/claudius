//! Type-ahead: Blink's `TypeAhead`
//! (`third_party/blink/renderer/core/html/forms/type_ahead.cc`), with the
//! flags the select passes (`kMatchPrefix | kCycleFirstChar`,
//! `HTMLSelectElement::TypeAheadFind`).
//!
//! - Typed characters gather in a buffer; a pause of more than
//!   [`TIMEOUT`] (`kTypeAheadTimeout = base::Seconds(1)`) starts it over.
//! - The search starts one past the selected option (at it once the buffer
//!   holds two or more characters) and wraps through every option.
//! - An option matches when its text, leading white space dropped, starts
//!   with the buffer, ignoring case and accents
//!   (`StartsWithIgnoringCaseAndAccents`).
//! - The same first character again (`kCycleFirstChar`) searches for that
//!   character alone: "aa" steps to the next option starting with "a".

use std::time::{Duration, Instant};

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

/// `kTypeAheadTimeout`.
pub const TIMEOUT: Duration = Duration::from_secs(1);

/// One select's type-ahead session.
#[derive(Clone, Debug, Default)]
pub struct TypeAhead {
    buffer: String,
    last: Option<Instant>,
    repeating: Option<char>,
}

impl TypeAhead {
    /// `HasActiveSession`: a character came in the last [`TIMEOUT`]. While
    /// one is active, Space is a typed space, not the key that opens the
    /// list (`ShouldOpenPopupForKeyPressEvent`).
    pub fn has_active_session(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|t| now.checked_duration_since(t).is_some_and(|d| d <= TIMEOUT))
    }

    /// `ResetSession` (the select lost focus).
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.last = None;
        self.repeating = None;
    }

    /// `HandleEvent`: the option `c` (typed at `now`) moves to, searching
    /// `labels` from `selected` (`None`: no option is selected).
    pub fn handle<S: AsRef<str>>(
        &mut self,
        c: char,
        now: Instant,
        selected: Option<usize>,
        labels: &[S],
    ) -> Option<usize> {
        if let Some(last) = self.last {
            // A clock that went back: ignored, as Blink does.
            let since = now.checked_duration_since(last)?;
            if since > TIMEOUT {
                self.buffer.clear();
            }
        }
        self.last = Some(now);
        self.buffer.push(c);
        let count = labels.len();
        if count == 0 {
            return None;
        }
        let mut offset = 1;
        let prefix = if self.repeating == Some(c) {
            // Cycling through the options that start with this character.
            c.to_string()
        } else {
            if self.buffer.chars().count() > 1 {
                self.repeating = None;
                offset = 0;
            } else {
                self.repeating = Some(c);
            }
            self.buffer.clone()
        };
        let prefix = fold(&prefix);
        let start = (selected.unwrap_or(0) + offset) % count;
        (0..count)
            .map(|i| (start + i) % count)
            .find(|&i| fold(strip(labels[i].as_ref())).starts_with(&prefix))
    }
}

/// The option's text without its leading white space (no-break spaces
/// included).
fn strip(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{a0}')
}

/// Case- and accent-folded text: NFD without the combining marks,
/// lowercased.
fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}
