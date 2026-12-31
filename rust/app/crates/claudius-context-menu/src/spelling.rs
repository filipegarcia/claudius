//! The spelling service (U18c1a): what Electron's spell checker did for the
//! TS app's fields, behind gpui-base's [`SpellChecker`] trait. The inputs
//! underline the words it flags (gpui-base, U18c1b) and the field menu
//! offers its corrections and "Add to Dictionary" ([`crate::native`]).
//!
//! - [`System`] (macOS): `NSSpellChecker`'s shared checker, with the
//!   system's languages and the user's dictionary, as Electron uses on
//!   macOS. "Add to Dictionary" writes to that dictionary, as
//!   `session.addWordToSpellCheckerDictionary` did.
//! - [`WordList`]: a fixed dictionary, for tests and demos.
//!
//! [`install_system`] makes the system's checker the app's (`main.rs`
//! calls it). Nothing else installs one, so the tests' windows and the
//! screenshots check nothing unless a test sets a [`WordList`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui_kit::App;
pub use gpui_kit::base::input::SpellChecker;

#[cfg(target_os = "macos")]
use crate::rules::MAX_SUGGESTIONS;

/// Makes the OS's spell checker every input's ([`System`] on macOS;
/// elsewhere there is none, and nothing is checked).
pub fn install_system(cx: &mut App) {
    #[cfg(target_os = "macos")]
    gpui_kit::base::input::set_spell_checker(Some(Rc::new(System)), cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// Makes `checker` every input's.
pub fn install(checker: Rc<dyn SpellChecker>, cx: &mut App) {
    gpui_kit::base::input::set_spell_checker(Some(checker), cx);
}

/// macOS's spell checker: `NSSpellChecker.sharedSpellChecker`, the
/// system's selected languages and the default spell document.
#[cfg(target_os = "macos")]
pub struct System;

#[cfg(target_os = "macos")]
impl SpellChecker for System {
    /// The call Chromium makes (`spellcheck_platform_mac.mm`), so its marks:
    /// AppKit checks in the background and answers on a thread of its own.
    fn check(&self, text: String) -> oneshot::Receiver<Vec<Range<usize>>> {
        use std::ptr::NonNull;
        use std::sync::Mutex;

        use objc2_app_kit::NSSpellChecker;
        use objc2_foundation::{
            NSArray, NSInteger, NSOrthography, NSRange, NSString, NSTextCheckingResult,
            NSTextCheckingType,
        };

        let (tx, rx) = oneshot::channel();
        if text.is_empty() {
            let _ = tx.send(Vec::new());
            return rx;
        }
        let string = NSString::from_str(&text);
        let whole = NSRange::new(0, string.length());
        let asked = Mutex::new(Some((tx, text)));
        let answer = block2::RcBlock::new(
            move |_: NSInteger,
                  results: NonNull<NSArray<NSTextCheckingResult>>,
                  _: NonNull<NSOrthography>,
                  _: NSInteger| {
                let Some((tx, text)) = asked.lock().ok().and_then(|mut asked| asked.take()) else {
                    return;
                };
                // SAFETY: AppKit passes an array that lives for the call.
                let results = unsafe { results.as_ref() };
                let flagged = (0..results.count())
                    .map(|i| results.objectAtIndex(i).range())
                    .map(|r| r.location..r.location + r.length)
                    .collect();
                let _ = tx.send(utf16_to_utf8(&text, flagged));
            },
        );
        // SAFETY: no options, so none of a wrong type; the block may run on
        // any thread, and what it holds is `Send`.
        unsafe {
            NSSpellChecker::sharedSpellChecker()
                .requestCheckingOfString_range_types_options_inSpellDocumentWithTag_completionHandler(
                    &string,
                    whole,
                    NSTextCheckingType::Spelling.0,
                    None,
                    0,
                    Some(&answer),
                );
        }
        rx
    }

    fn suggestions(&self, word: &str) -> Vec<String> {
        use objc2_app_kit::NSSpellChecker;
        use objc2_foundation::{NSRange, NSString};

        if word.is_empty() {
            return Vec::new();
        }
        let checker = NSSpellChecker::sharedSpellChecker();
        let string = NSString::from_str(word);
        let whole = NSRange::new(0, word.encode_utf16().count());
        checker
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(whole, &string, None, 0)
            .map(|guesses| {
                (0..guesses.count())
                    .map(|i| guesses.objectAtIndex(i).to_string())
                    .take(MAX_SUGGESTIONS)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Persists `word`: only on an explicit "Add to Dictionary".
    fn learn(&self, word: &str) {
        use objc2_app_kit::NSSpellChecker;
        use objc2_foundation::NSString;

        if !word.is_empty() {
            NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
        }
    }
}

/// UTF-16 ranges of `text` (AppKit's) as UTF-8 byte ranges.
pub fn utf16_to_utf8(text: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut bytes_at = Vec::with_capacity(text.len() + 1);
    for (byte, c) in text.char_indices() {
        for _ in 0..c.len_utf16() {
            bytes_at.push(byte);
        }
    }
    bytes_at.push(text.len());
    let at = |unit: usize| bytes_at.get(unit).copied().unwrap_or(text.len());
    ranges
        .into_iter()
        .map(|r| at(r.start)..at(r.end))
        .filter(|r| !r.is_empty())
        .collect()
}

/// A dictionary of fixed words, compared without case: any other word is
/// misspelt. A word is a run of letters, with apostrophes inside it
/// (`don't`); digits and other characters split words and are never
/// flagged. Suggestions come from [`WordList::suggest`], and a learnt word
/// joins the list ([`WordList::learnt`] lists them).
#[derive(Default)]
pub struct WordList {
    words: RefCell<HashSet<String>>,
    suggestions: HashMap<String, Vec<String>>,
    learnt: RefCell<Vec<String>>,
}

impl WordList {
    pub fn new<'a>(words: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            words: RefCell::new(words.into_iter().map(str::to_lowercase).collect()),
            ..Self::default()
        }
    }

    /// The suggestions for the misspelt `word`.
    pub fn suggest(mut self, word: &str, suggestions: &[&str]) -> Self {
        self.suggestions.insert(
            word.to_lowercase(),
            suggestions.iter().map(|s| (*s).to_owned()).collect(),
        );
        self
    }

    /// The words learnt so far, in order.
    pub fn learnt(&self) -> Vec<String> {
        self.learnt.borrow().clone()
    }

    /// The words of `text` the list lacks.
    pub fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        let words = self.words.borrow();
        Self::words(text)
            .into_iter()
            .filter(|r| !words.contains(&text[r.clone()].to_lowercase()))
            .collect()
    }

    fn words(text: &str) -> Vec<Range<usize>> {
        let mut words = Vec::new();
        let mut start = None;
        let mut chars = text.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let inner_apostrophe = c == '\''
                && start.is_some()
                && chars.peek().is_some_and(|(_, next)| next.is_alphabetic());
            if c.is_alphabetic() || inner_apostrophe {
                start.get_or_insert(i);
            } else if let Some(s) = start.take() {
                words.push(s..i);
            }
        }
        if let Some(s) = start {
            words.push(s..text.len());
        }
        words
    }
}

impl SpellChecker for WordList {
    fn check(&self, text: String) -> oneshot::Receiver<Vec<Range<usize>>> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(self.misspelled(&text));
        rx
    }

    fn suggestions(&self, word: &str) -> Vec<String> {
        self.suggestions
            .get(&word.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    fn learn(&self, word: &str) {
        self.words.borrow_mut().insert(word.to_lowercase());
        self.learnt.borrow_mut().push(word.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_ranges_map_to_utf8_bytes() {
        // "𐐀" is two UTF-16 units and four bytes; "é" one unit, two bytes.
        let text = "𐐀bc é teh";
        assert_eq!(
            utf16_to_utf8(text, vec![0..4, 5..6, 7..10, 10..10]),
            vec![0..6, 7..9, 10..13]
        );
    }

    #[test]
    fn a_word_list_flags_the_words_it_lacks_whatever_their_case() {
        let list = WordList::new(["the", "quick", "don't"]).suggest("teh", &["the", "tea"]);
        let text = "The quikc fox, don't 42 teh'";
        let flagged: Vec<&str> = list
            .misspelled(text)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        assert_eq!(flagged, ["quikc", "fox", "teh"]);
        assert_eq!(list.suggestions("Teh"), ["the", "tea"]);
        assert!(list.suggestions("fox").is_empty());
        list.learn("Fox");
        assert_eq!(list.learnt(), ["Fox"]);
        assert_eq!(list.misspelled("fox FOX"), Vec::<Range<usize>>::new());
    }

    /// The real checker, on words whose verdict doesn't depend on the
    /// system's language or the user's dictionary. It learns nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_checker_flags_a_jumbled_word() {
        // The answer comes on another thread; a test has no run loop to wait in.
        let check = |text: &str| {
            let mut answer = System.check(text.to_owned());
            for _ in 0..3000 {
                match answer.try_recv() {
                    Ok(Some(flagged)) => return flagged,
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(_) => panic!("no answer for {text:?}"),
                }
            }
            panic!("the answer for {text:?} took over 30 s");
        };
        assert_eq!(check("hello qzxvbq world"), vec![6..12]);
        assert_eq!(check("é qzxvbq"), vec![3..9]);
        assert!(check("").is_empty());
        assert!(System.suggestions("").is_empty());
        assert!(System.suggestions("helo").len() <= MAX_SUGGESTIONS);
    }
}
