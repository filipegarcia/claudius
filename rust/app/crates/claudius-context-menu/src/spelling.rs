//! macOS spelling for editable context menus (U18c1a). Use the system's
//! selected language and default spell document for both calls.
use crate::rules::MAX_SUGGESTIONS;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSRange, NSString};

/// Check one word under the cursor. An empty list still means the word
/// was flagged, so the menu should offer Add to Dictionary.
pub fn suggestions(word: &str) -> Option<Vec<String>> {
    if word.is_empty() {
        return None;
    }
    let checker = NSSpellChecker::sharedSpellChecker();
    let text = NSString::from_str(word);
    let flagged = checker.checkSpellingOfString_startingAt(&text, 0);
    for_word(word, flagged, || {
        let guesses = checker
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(flagged, &text, None, 0);
        guesses
            .into_iter()
            .flat_map(|array| (0..array.count()).map(move |i| array.objectAtIndex(i).to_string()))
    })
}

// A menu replacement applies to the whole supplied word. Never replace
// adjacent punctuation or a second word if AppKit flags only a substring.
fn for_word<I: Iterator<Item = String>>(
    word: &str,
    flagged: NSRange,
    guesses: impl FnOnce() -> I,
) -> Option<Vec<String>> {
    (flagged.length != 0 && flagged == NSRange::new(0, word.encode_utf16().count()))
        .then(|| guesses().take(MAX_SUGGESTIONS).collect())
}

/// Persist a word only in response to an explicit Add to Dictionary action.
pub fn learn(word: &str) {
    if !word.is_empty() {
        NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_full_utf16_match_requests_guesses() {
        for range in [
            NSRange::new(isize::MAX as usize, 0),
            NSRange::new(0, 3),
            NSRange::new(1, 3),
        ] {
            assert_eq!(
                for_word("𐐀bc", range, || std::iter::once_with(|| panic!(
                    "unexpected guess"
                ))),
                None
            );
        }
        let guesses = for_word("𐐀bc", NSRange::new(0, 4), || {
            (1..=7).map(|i| i.to_string())
        });
        assert_eq!(guesses.unwrap(), ["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn no_guesses_still_offers_dictionary() {
        assert_eq!(suggestions(""), None);
        assert_eq!(
            for_word("qwzx", NSRange::new(0, 4), std::iter::empty),
            Some(vec![])
        );
    }
}
