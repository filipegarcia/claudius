//! What a key does to a select, open or closed: Chromium's on macOS.
//!
//! **Closed** (Blink's `MenuListSelectType::DefaultEventHandler`,
//! `third_party/blink/renderer/core/html/forms/select_type.cc`, with
//! `LayoutThemeMac`'s `PopsMenuByArrowKeys() == true` and
//! `PopsMenuByReturnKey() == false`):
//! - Up / Down open the list (`ShouldOpenPopupForKeyDownEvent`: "the key
//!   handling below shouldn't be used for non spatial navigation mode Mac");
//!   so do Alt+Up / Alt+Down and F4, on every platform;
//! - Space opens it, unless a type-ahead session is active: then it is a
//!   typed space (`key_code == ' ' && !type_ahead_.HasActiveSession(event)`);
//! - Enter doesn't open it on macOS: it submits the form
//!   (`form->SubmitImplicitly(event, false)`), [`Answer::Submit`];
//! - a printable character picks the option type-ahead finds
//!   (`TypeAheadFind`, which selects it and fires `input` / `change`, Mac
//!   included);
//! - Home, End, Escape and Tab are the page's (Blink returns `false`).
//!
//! **Open** (the list; on macOS Chromium shows a native menu):
//! - Up / Down move the active option, stopping at the ends; Home / End go
//!   to the first / last;
//! - Enter, or Space outside a type-ahead session, picks the active option;
//! - a printable character moves the active option by type-ahead;
//! - Escape closes without picking; Tab closes and moves on.
//!
//! Picking the option that is already selected changes nothing (Blink's
//! `SelectOptionByPopup`: "Bail out if this index is already the selected
//! one"): it is [`Answer::Close`], not [`Answer::Pick`].

use std::time::Instant;

use crate::type_ahead::TypeAhead;

/// What the select asks its page for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Open the list (a press on the trigger, Space, Up / Down, ...).
    Open,
    /// Close it without picking (Escape, a press outside, Tab, the trigger
    /// again, or the selected option picked again).
    Close,
    /// The option at this index was picked (the page's `onChange`); the
    /// list closes.
    Pick(usize),
    /// Enter on the closed select: the form's implicit submission.
    Submit,
}

/// A key the select handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    AltUp,
    AltDown,
    F4,
    Home,
    End,
    Enter,
    Space,
    Escape,
    Tab,
    /// A printable character (no Control, Alt or Command).
    Char(char),
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// What to tell the page.
    pub answer: Option<Answer>,
    /// Whether the key goes on to the page (and the app) too.
    pub propagate: bool,
}

impl Outcome {
    const IGNORED: Outcome = Outcome {
        answer: None,
        propagate: true,
    };
    const HANDLED: Outcome = Outcome {
        answer: None,
        propagate: false,
    };

    fn answer(a: Answer) -> Outcome {
        Outcome {
            answer: Some(a),
            propagate: false,
        }
    }
}

/// The select's own state: the active option while the list is open, and
/// the type-ahead session.
#[derive(Clone, Debug, Default)]
pub struct Core {
    /// The option the keys and the mouse are on while the list is open.
    pub active: usize,
    pub type_ahead: TypeAhead,
}

impl Core {
    /// The list opens on the selected option.
    pub fn opened(&mut self, selected: Option<usize>) {
        self.active = selected.unwrap_or(0);
    }

    /// `key` at `now` on a select whose list is `open`, over `labels` with
    /// `selected` picked.
    pub fn key<S: AsRef<str>>(
        &mut self,
        key: Key,
        now: Instant,
        open: bool,
        selected: Option<usize>,
        labels: &[S],
    ) -> Outcome {
        if open {
            self.key_open(key, now, selected, labels)
        } else {
            self.key_closed(key, now, selected, labels)
        }
    }

    fn key_closed<S: AsRef<str>>(
        &mut self,
        key: Key,
        now: Instant,
        selected: Option<usize>,
        labels: &[S],
    ) -> Outcome {
        match key {
            Key::Up | Key::Down | Key::AltUp | Key::AltDown | Key::F4 => {
                Outcome::answer(Answer::Open)
            }
            Key::Space if self.type_ahead.has_active_session(now) => {
                self.find_closed(' ', now, selected, labels)
            }
            Key::Space => Outcome::answer(Answer::Open),
            Key::Enter => Outcome::answer(Answer::Submit),
            Key::Char(c) => self.find_closed(c, now, selected, labels),
            Key::Home | Key::End | Key::Escape | Key::Tab => Outcome::IGNORED,
        }
    }

    /// Type-ahead on the closed select picks what it finds.
    fn find_closed<S: AsRef<str>>(
        &mut self,
        c: char,
        now: Instant,
        selected: Option<usize>,
        labels: &[S],
    ) -> Outcome {
        match self.type_ahead.handle(c, now, selected, labels) {
            Some(i) if Some(i) != selected => Outcome::answer(Answer::Pick(i)),
            _ => Outcome::HANDLED,
        }
    }

    fn key_open<S: AsRef<str>>(
        &mut self,
        key: Key,
        now: Instant,
        selected: Option<usize>,
        labels: &[S],
    ) -> Outcome {
        let last = labels.len().saturating_sub(1);
        match key {
            Key::Up | Key::AltUp => {
                self.active = self.active.saturating_sub(1).min(last);
                Outcome::HANDLED
            }
            Key::Down | Key::AltDown => {
                self.active = (self.active + 1).min(last);
                Outcome::HANDLED
            }
            Key::Home => {
                self.active = 0;
                Outcome::HANDLED
            }
            Key::End => {
                self.active = last;
                Outcome::HANDLED
            }
            Key::F4 => Outcome::HANDLED,
            Key::Space if self.type_ahead.has_active_session(now) => {
                self.find_open(' ', now, labels)
            }
            Key::Enter | Key::Space => Outcome::answer(self.pick(self.active, selected, labels)),
            Key::Escape => Outcome::answer(Answer::Close),
            Key::Tab => Outcome {
                answer: Some(Answer::Close),
                propagate: true,
            },
            Key::Char(c) => self.find_open(c, now, labels),
        }
    }

    /// Type-ahead in the open list moves the active option.
    fn find_open<S: AsRef<str>>(&mut self, c: char, now: Instant, labels: &[S]) -> Outcome {
        if let Some(i) = self.type_ahead.handle(c, now, Some(self.active), labels) {
            self.active = i;
        }
        Outcome::HANDLED
    }

    /// Picking option `i` (Enter, Space, a click): a change only when it
    /// isn't the selected one already.
    pub fn pick<S>(&self, i: usize, selected: Option<usize>, labels: &[S]) -> Answer {
        if i >= labels.len() || Some(i) == selected {
            Answer::Close
        } else {
            Answer::Pick(i)
        }
    }
}
