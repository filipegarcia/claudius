//! A text field's `maxLength`, as Chromium keeps it.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Window};

/// UTF-16 units.
fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// An edit that leaves the field longer than `max` UTF-16 units, cut as
/// Chromium cuts a `maxLength` input's insertion (`TextFieldInputType`'s
/// `HandleBeforeTextInsertedEvent`): what was there and stays is kept, the
/// inserted text is cut to the room left (never between a surrogate
/// pair's halves). `old` is the field before the edit and `new` after it;
/// the inserted text is what `new` has between their common head and
/// tail. `None` when the edit fits (or only removed text); else the
/// field's text and the caret's byte offset after the kept insertion.
pub fn cap_insert(old: &str, new: &str, max: usize) -> Option<(String, usize)> {
    if units(new) <= max {
        return None;
    }
    let head = old
        .char_indices()
        .zip(new.chars())
        .take_while(|((_, a), b)| a == b)
        .last()
        .map_or(0, |((i, a), _)| i + a.len_utf8());
    let room_tail = old.len().min(new.len()) - head;
    let tail = old[head..]
        .chars()
        .rev()
        .zip(new[head..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .scan(0, |n, l| {
            *n += l;
            (*n <= room_tail).then_some(*n)
        })
        .last()
        .unwrap_or(0);
    let inserted = &new[head..new.len() - tail];
    let kept = units(&old[..head]) + units(&old[old.len() - tail..]);
    let room = max.saturating_sub(kept);
    let mut cut = 0;
    let mut used = 0;
    for c in inserted.chars() {
        if used + c.len_utf16() > room {
            break;
        }
        used += c.len_utf16();
        cut += c.len_utf8();
    }
    let text = format!(
        "{}{}{}",
        &new[..head],
        &inserted[..cut],
        &new[new.len() - tail..]
    );
    (text != new).then_some((text, head + cut))
}

/// On a field's every change: its text, cut to `max` in the field too, so it
/// shows what is used (GF761). `old` is what this gave for the change before.
pub fn keep(
    input: &Entity<InputState>,
    old: &str,
    max: usize,
    window: &mut Window,
    cx: &mut App,
) -> String {
    let value = input.read(cx).value().to_string();
    let Some((text, caret)) = cap_insert(old, &value, max) else {
        return value;
    };
    input.update(cx, |s, cx| {
        s.set_value(text.clone(), window, cx);
        s.set_selected_range(caret..caret, cx);
    });
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_insertion_past_max_length_is_cut_as_chromium_cuts_it() {
        // Fits: nothing to do.
        assert_eq!(cap_insert("abc", "abcd", 4), None);
        // Typed at the end of a full field: refused.
        assert_eq!(cap_insert("abcd", "abcde", 4), Some(("abcd".into(), 4)));
        // Typed in the middle: refused there, the end kept.
        assert_eq!(cap_insert("abcd", "abXcd", 4), Some(("abcd".into(), 2)));
        // A paste cut to the room left, the caret after what was kept.
        assert_eq!(cap_insert("ab", "aXYZb", 4), Some(("aXYb".into(), 3)));
        // Over a selection: its room counts.
        assert_eq!(cap_insert("abcd", "aXYZd", 4), Some(("aXYd".into(), 3)));
        // Never half a pair: UTF-16 units, the pair dropped whole.
        assert_eq!(
            cap_insert("abc", "abc\u{1F600}", 4),
            Some(("abc".into(), 3))
        );
        assert_eq!(
            cap_insert("ab", "ab\u{1F600}\u{1F600}", 4),
            Some(("ab\u{1F600}".into(), 6))
        );
        // A field already past the limit (a longer saved chip) can lose
        // text, never gain it.
        assert_eq!(cap_insert("abcdef", "abcde", 4), None);
        assert_eq!(
            cap_insert("abcdef", "abcdefg", 4),
            Some(("abcdef".into(), 6))
        );
        // A repeated letter: the head and tail don't overlap.
        assert_eq!(cap_insert("aa", "aaa", 2), Some(("aa".into(), 2)));
    }
}
