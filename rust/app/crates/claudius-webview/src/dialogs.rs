//! A page's own dialogs (`alert`, `confirm`, `prompt`) in the in-app browser, as data
//! (GF852): what the question says, when a page may ask again, and that every question
//! gets one answer. `crate::page_ui` asks them on macOS, `crate::sheets` shows them; on
//! Linux and Windows the web engine shows its own.

/// What a page's dialog asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Alert,
    Confirm,
    /// With the text its field starts with.
    Prompt(String),
}

/// A dialog as the user sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Who asks: the app's own words, never the page's.
    pub title: String,
    /// What the page says, cut to what fits ([`fitted`]).
    pub message: String,
    pub kind: Kind,
}

impl Question {
    /// `host` and `port` are those of the frame that asks (no port: 0).
    pub fn new(host: &str, port: isize, message: &str, kind: Kind) -> Self {
        Self {
            title: title(host, port),
            message: fitted(message),
            kind,
        }
    }
}

/// `example.com says`, as Chromium's dialogs; a page with no site (a `data:` document,
/// a sandboxed frame) is just a page.
fn title(host: &str, port: isize) -> String {
    match (host, port) {
        ("", _) => "This page says".into(),
        (host, 0) => format!("{host} says"),
        (host, port) => format!("{host}:{port} says"),
    }
}

/// The rows of page text a dialog shows, and the characters a row is taken to hold.
const ROWS: usize = 24;
const ROW: usize = 40;

/// `text`, cut (with an ellipsis) where it would push the dialog's buttons off the
/// screen: at [`ROWS`] rows, a line break taking the rest of its row.
fn fitted(text: &str) -> String {
    let mut used = 0;
    for (at, c) in text.char_indices() {
        used += match c {
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                ROW - used % ROW
            }
            _ => 1,
        };
        if used > ROWS * ROW {
            return format!("{}…", &text[..at]);
        }
    }
    text.to_owned()
}

/// What the user answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// OK, as opposed to Cancel or no answer at all.
    pub ok: bool,
    /// A prompt's text.
    pub text: String,
    /// Whether the window's pages may show no more dialogs.
    pub silence: bool,
}

/// The dialogs of one window. Its pages can't start it afresh: a reload or another site
/// keeps the count and the user's choice, which last until the window closes.
#[derive(Debug, Default)]
pub struct Dialogs {
    shown: bool,
    silenced: bool,
}

impl Dialogs {
    /// Whether a page may show a dialog now, and then whether the dialog offers to be
    /// the last: from the second one on (in Electron only with `safeDialogs`).
    pub fn may_ask(&mut self) -> Option<bool> {
        (!self.silenced).then(|| std::mem::replace(&mut self.shown, true))
    }

    pub fn silence(&mut self) {
        self.silenced = true;
    }
}

/// The one answer a page waits for. Dropped without one, it gives the answer for a
/// dialog that was closed (WebKit raises an exception for one that never comes).
pub struct Reply<T>(Option<(T, Send<T>)>);

type Send<T> = Box<dyn FnOnce(T)>;

impl<T> Reply<T> {
    pub fn new(closed: T, send: impl FnOnce(T) + 'static) -> Self {
        Self(Some((closed, Box::new(send))))
    }

    pub fn send(mut self, answer: T) {
        if let Some((_, send)) = self.0.take() {
            send(answer);
        }
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if let Some((closed, send)) = self.0.take() {
            send(closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn a_dialog_names_the_site_that_asks() {
        let title = |host, port| Question::new(host, port, "Delete?", Kind::Confirm).title;
        assert_eq!(title("example.com", 0), "example.com says");
        assert_eq!(title("localhost", 3000), "localhost:3000 says");
        assert_eq!(title("", 0), "This page says");
    }

    #[test]
    fn a_long_message_is_cut_to_what_fits() {
        assert_eq!(fitted("Delete?\nReally?"), "Delete?\nReally?");
        assert_eq!(fitted(&"x".repeat(ROWS * ROW)).len(), ROWS * ROW);
        let cut = fitted(&"é".repeat(100_000));
        assert_eq!(cut, "é".repeat(ROWS * ROW) + "…");
        for line in ["\n", "\r", "\u{2028}", "a\n"] {
            let cut = fitted(&line.repeat(5_000));
            assert_eq!(cut, line.repeat(ROWS) + "…");
        }
    }

    #[test]
    fn the_second_dialog_offers_to_be_the_last() {
        let mut dialogs = Dialogs::default();
        assert_eq!(dialogs.may_ask(), Some(false));
        assert_eq!(dialogs.may_ask(), Some(true));
        assert_eq!(dialogs.may_ask(), Some(true));
        dialogs.silence();
        assert_eq!(dialogs.may_ask(), None);
    }

    #[test]
    fn a_page_gets_one_answer() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let reply = || {
            let got = got.clone();
            Reply::new("closed", move |a| got.borrow_mut().push(a))
        };
        reply().send("ok");
        assert_eq!(*got.borrow(), ["ok"]);
        drop(reply());
        assert_eq!(*got.borrow(), ["ok", "closed"]);
    }
}
