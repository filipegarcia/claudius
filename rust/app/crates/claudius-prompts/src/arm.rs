//! The focus / keystroke / backdrop guards the cards share.
//!
//! - `lib/client/prompt-arm.ts` (CC 2.1.318 / 2.1.327): an Escape within
//!   [`PROMPT_ARM_GRACE_MS`] of a prompt appearing is ignored only when the
//!   user was typing in a text field within [`FIELD_TYPING_LOOKBACK_MS`]
//!   before (or since) the prompt armed, so a deliberate Esc denies a newly
//!   appeared prompt at once.
//! - `lib/client/typing-focus.ts` (CC 2.1.299): a prompt that appears while
//!   the user is mid-draft doesn't take focus.
//! - `lib/client/backdrop-dismiss.ts` (CC 2.1.330): a backdrop click closes a
//!   dialog only when the pointer press also started on the backdrop itself.

/// `PROMPT_ARM_GRACE_MS` (prompt-arm.ts:27).
pub const PROMPT_ARM_GRACE_MS: f64 = 400.0;

/// `FIELD_TYPING_LOOKBACK_MS` (prompt-arm.ts:34): how far before the prompt
/// armed a keystroke in a text field still counts as "the user was typing".
pub const FIELD_TYPING_LOOKBACK_MS: f64 = 1000.0;

/// `isBeforePromptArmed(eventTimeStamp, armedAt)` (CC 2.1.318): a keystroke at
/// `event_ms` is within [`PROMPT_ARM_GRACE_MS`] of `armed_at`.
pub fn is_before_prompt_armed(event_ms: f64, armed_at: Option<f64>) -> bool {
    match armed_at {
        None => true,
        Some(at) => event_ms - at < PROMPT_ARM_GRACE_MS,
    }
}

/// `isEscapeMeantForField(eventTimeStamp, armedAt, lastFieldKeyAt)`
/// (prompt-arm.ts:48, CC 2.1.327): true when an Escape at `event_ms` should be
/// left alone because it was most likely meant for the field the user was
/// typing in, not for the prompt armed at `armed_at`.
///
/// - `armed_at == None` (not armed yet) -> ignore.
/// - Past [`PROMPT_ARM_GRACE_MS`] -> answer the prompt.
/// - Inside the grace window -> ignore only if `last_field_key_at` is within
///   [`FIELD_TYPING_LOOKBACK_MS`] before `armed_at`, or after it.
pub fn is_escape_meant_for_field(
    event_ms: f64,
    armed_at: Option<f64>,
    last_field_key_at: Option<f64>,
) -> bool {
    let Some(at) = armed_at else {
        return true;
    };
    if event_ms - at >= PROMPT_ARM_GRACE_MS {
        return false;
    }
    let Some(last_key) = last_field_key_at else {
        return false;
    };
    last_key >= at - FIELD_TYPING_LOOKBACK_MS
}

/// Whether `key` is a modifier key that never counts as typing in a field
/// (`MODIFIER_KEYS`, prompt-arm.ts:79).
fn is_modifier_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "shift" | "control" | "alt" | "meta" | "platform" | "capslock" | "fn" | "function"
    )
}

/// Tracks recent text-field keystrokes for the CC 2.1.327 Escape guard
/// (`noteFieldKeydown` / `notePointerdown` / `shouldIgnorePromptEscape` in
/// `lib/client/prompt-arm.ts`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PromptArmTracker {
    last_field_key_at: Option<f64>,
}

impl PromptArmTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The timestamp of the last recorded field keystroke, if any.
    pub fn last_field_key_at(&self) -> Option<f64> {
        self.last_field_key_at
    }

    /// `noteFieldKeydown` (prompt-arm.ts:95): record a keystroke in a text
    /// field as typing evidence. While any prompt is open, Escape writes
    /// nothing so it doesn't suppress itself.
    pub fn note_field_keydown(
        &mut self,
        key: &str,
        in_text_field: bool,
        open_prompts: usize,
        now_ms: f64,
    ) {
        if is_modifier_key(key) {
            return;
        }
        if key.eq_ignore_ascii_case("escape") && open_prompts > 0 {
            return;
        }
        if !in_text_field {
            return;
        }
        self.last_field_key_at = Some(now_ms);
    }

    /// `notePointerdown` (prompt-arm.ts:107): a click while a prompt is open
    /// means the user is dealing with prompts now, so earlier composer typing
    /// no longer explains an Escape.
    pub fn note_pointer_down(&mut self, open_prompts: usize) {
        if open_prompts > 0 {
            self.last_field_key_at = None;
        }
    }

    /// `shouldIgnorePromptEscape` (prompt-arm.ts:140): true -> leave this
    /// Escape alone. When it returns false the caller answers the prompt, so
    /// the typing evidence is cleared — a queued next prompt that mounts right
    /// away then takes a quick second Esc.
    pub fn should_ignore_escape(&mut self, event_ms: f64, armed_at: Option<f64>) -> bool {
        if is_escape_meant_for_field(event_ms, armed_at, self.last_field_key_at) {
            return true;
        }
        self.last_field_key_at = None;
        false
    }
}

/// `shouldDismissOnBackdropClick(pressStartedOnBackdrop, clickOnBackdrop)`
/// (`lib/client/backdrop-dismiss.ts:18`, CC 2.1.330): dismiss only when the
/// press started on the backdrop itself and the click lands on it too.
pub fn should_dismiss_on_backdrop_click(
    press_started_on_backdrop: bool,
    click_on_backdrop: bool,
) -> bool {
    press_started_on_backdrop && click_on_backdrop
}

/// What a host's [`crate::view::FieldProbe`] answers for a focused text
/// field whose text it can't read (a focus handle can't read another
/// view's field): not blank, so [`is_typing_in_field`] holds and no card
/// takes the focus from it. The TS reads every field's `value` and still
/// takes focus from an empty one; erring here keeps a card from being
/// answered by an Enter meant for that field (CC 2.1.299).
pub const UNREAD_FIELD: &str = "\u{2026}";

/// `isTypingInField(el)` (typing-focus.ts:35) for the native app: the
/// focused element is a text field holding non-whitespace text (`value`
/// is its text, `None` when the focus isn't a text field). An empty field
/// isn't mid-draft.
pub fn is_typing_in_field(value: Option<&str>) -> bool {
    value.is_some_and(|v| !claudius_agent::js::trim(v).is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_before_prompt_armed_holds_the_grace_window() {
        assert!(is_before_prompt_armed(0.0, None));
        assert!(is_before_prompt_armed(1_399.9, Some(1_000.0)));
        assert!(!is_before_prompt_armed(1_400.0, Some(1_000.0)));
        assert!(!is_before_prompt_armed(9_000.0, Some(1_000.0)));
        // A keystroke stamped before the arm (a queued event) is too soon.
        assert!(is_before_prompt_armed(900.0, Some(1_000.0)));
    }

    #[test]
    fn is_typing_in_field_needs_non_whitespace_text() {
        assert!(!is_typing_in_field(None));
        assert!(!is_typing_in_field(Some("")));
        assert!(!is_typing_in_field(Some(" \n\t\u{feff}")));
        assert!(is_typing_in_field(Some(" x ")));
        // A field the host can't read counts as typed in.
        assert!(is_typing_in_field(Some(UNREAD_FIELD)));
    }

    #[test]
    fn escape_meant_for_field_only_ignores_within_grace_after_recent_typing() {
        // Not armed yet -> always ignore.
        assert!(is_escape_meant_for_field(1_050.0, None, None));
        // Deliberate Esc right after arm, with no recent typing -> allow!
        assert!(!is_escape_meant_for_field(1_050.0, Some(1_000.0), None));
        // Typing 200ms before arm -> ignore within 400ms grace.
        assert!(is_escape_meant_for_field(
            1_100.0,
            Some(1_000.0),
            Some(800.0)
        ));
        // Typing exactly FIELD_TYPING_LOOKBACK_MS before arm -> still ignored.
        assert!(is_escape_meant_for_field(1_100.0, Some(1_000.0), Some(0.0)));
        // Typing older than FIELD_TYPING_LOOKBACK_MS -> allow.
        assert!(!is_escape_meant_for_field(
            1_100.0,
            Some(2_000.0),
            Some(999.0)
        ));
        // Past grace window -> always allow even with recent typing.
        assert!(!is_escape_meant_for_field(
            1_400.0,
            Some(1_000.0),
            Some(900.0)
        ));
    }

    #[test]
    fn tracker_clears_typing_evidence_on_escape_and_pointerdown() {
        let mut t = PromptArmTracker::new();
        // Modifier keys do not record typing.
        t.note_field_keydown("shift", true, 0, 900.0);
        assert_eq!(t.last_field_key_at(), None);
        // Typing in a field before prompt arms records it.
        t.note_field_keydown("a", true, 0, 900.0);
        assert_eq!(t.last_field_key_at(), Some(900.0));
        // Escape while prompt is open does not overwrite last_field_key_at.
        t.note_field_keydown("escape", true, 1, 1_050.0);
        assert_eq!(t.last_field_key_at(), Some(900.0));
        // Within grace: ignored.
        assert!(t.should_ignore_escape(1_100.0, Some(1_000.0)));
        // Past grace: allowed AND clears evidence so a queued next prompt takes Esc immediately.
        assert!(!t.should_ignore_escape(1_400.0, Some(1_000.0)));
        assert_eq!(t.last_field_key_at(), None);
        assert!(!t.should_ignore_escape(1_450.0, Some(1_400.0)));
        // Pointerdown while a prompt is open also clears typing evidence.
        t.note_field_keydown("x", true, 0, 2_000.0);
        t.note_pointer_down(1);
        assert_eq!(t.last_field_key_at(), None);
        assert!(!t.should_ignore_escape(2_100.0, Some(2_050.0)));
    }

    #[test]
    fn backdrop_dismiss_requires_press_and_click_on_backdrop() {
        assert!(should_dismiss_on_backdrop_click(true, true));
        assert!(!should_dismiss_on_backdrop_click(false, true));
        assert!(!should_dismiss_on_backdrop_click(true, false));
        assert!(!should_dismiss_on_backdrop_click(false, false));
    }
}
