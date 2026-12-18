//! `lib/shared/model-id.ts`: model-id spellings the pricing tables must
//! treat alike.
//!
//! [`normalize_dotted_model_version`] (CC 2.1.314, the cost side of "dotted
//! model ids behind a gateway priced as an older model") and
//! [`strip_one_m_tag`], which the server's unknown-model warning
//! (`model_recognition`, CC 2.1.316) compares ids by. The file's other
//! `[1m]`-tag helpers are picker lookups on the client (R14).

use std::borrow::Cow;
use std::sync::LazyLock;

use claudius_agent::js;
use regex::Regex;

/// `DOTTED_VERSION`, `/\b((?:claude-)?(?:opus|sonnet|haiku|fable|mythos)-\d+)\.(\d+)/gi`.
///
/// A JS regex without the `u` flag matches case-insensitively, at word
/// boundaries and on `\d` in ASCII only, so every part here is ASCII-only:
/// `ſonnet` (U+017F) and the Kelvin sign don't fold, and other scripts'
/// digits aren't `\d`. A fixed pattern, never built from input.
static DOTTED_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)((?i-u:(?:claude-)?(?:opus|sonnet|haiku|fable|mythos))-[0-9]+)\.([0-9]+)")
        .expect("DOTTED_VERSION compiles")
});

/// `normalizeDottedModelVersion(model)`: rewrites a
/// `[claude-]<family>-<major>.<minor>` version dot to a dash, everywhere it
/// occurs (`claude-opus-5.5` → `claude-opus-5-5`, `us.anthropic.claude-opus-4.8-v1:0`
/// → `us.anthropic.claude-opus-4-8-v1:0`), keeping the case of what it
/// copies. Every other dot stays: provider prefixes, `-v1:0` suffixes and
/// legacy ids such as `claude-2.1` or `claude-instant-1.2`.
pub fn normalize_dotted_model_version(model: &str) -> Cow<'_, str> {
    DOTTED_VERSION.replace_all(model, "${1}-${2}")
}

/// `ONE_M_TAG.test(model)`, `/\[1m\]$/i`: `model` ends with a `[1m]` tag
/// (`[1M]` too; without the `u` flag only ASCII letters fold).
pub fn ends_with_one_m_tag(model: &str) -> bool {
    model
        .len()
        .checked_sub(4)
        .and_then(|i| model.get(i..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case("[1m]"))
}

/// `stripOneMTag(model)`: `model.trim().replace(ONE_M_TAG, "")`, the id
/// trimmed as JS trims (U+FEFF too, U+0085 not) without one trailing
/// `[1m]` / `[1M]` tag.
pub fn strip_one_m_tag(model: &str) -> &str {
    let t = js::trim(model);
    if ends_with_one_m_tag(t) {
        &t[..t.len() - 4]
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_dotted_model_version as n;
    use super::{ends_with_one_m_tag, strip_one_m_tag};

    #[test]
    fn strips_one_trailing_one_m_tag_after_a_js_trim() {
        assert_eq!(strip_one_m_tag("opus[1m]"), "opus");
        assert_eq!(strip_one_m_tag("  Opus[1M]\u{a0}"), "Opus");
        assert_eq!(strip_one_m_tag("\u{feff}opus\u{3000}"), "opus");
        // U+0085 isn't JS whitespace.
        assert_eq!(strip_one_m_tag("opus[1m]\u{85}"), "opus[1m]\u{85}");
        assert_eq!(strip_one_m_tag("opus[1m][1m]"), "opus[1m]");
        assert_eq!(strip_one_m_tag("opus [1m]"), "opus ");
        assert_eq!(strip_one_m_tag("[1m]"), "");
        for kept in [
            "opus",
            "opus[1m]x",
            "opus[2m]",
            "opus[1\u{41c}]",
            "\u{e9}[1m",
            "1m]",
        ] {
            assert_eq!(strip_one_m_tag(kept), kept);
        }
        assert!(ends_with_one_m_tag("x[1M]"));
        assert!(!ends_with_one_m_tag("x[1m] "));
        assert!(!ends_with_one_m_tag("\u{e9}1m]"));
    }

    #[test]
    fn rewrites_only_a_family_version_dot() {
        assert_eq!(n("claude-opus-5.5"), "claude-opus-5-5");
        assert_eq!(n("sonnet-5.5"), "sonnet-5-5");
        assert_eq!(n("CLAUDE-Opus-4.8"), "CLAUDE-Opus-4-8");
        assert_eq!(
            n("us.anthropic.claude-opus-4.8-v1:0"),
            "us.anthropic.claude-opus-4-8-v1:0"
        );
        assert_eq!(
            n("claude-opus-5.5 and haiku-4.5"),
            "claude-opus-5-5 and haiku-4-5"
        );
        assert_eq!(n("claude-opus-5.5.1"), "claude-opus-5-5.1");
        for kept in [
            "claude-2.1",
            "claude-instant-1.2",
            "xopus-5.5",
            "opus-.5",
            "opus-5.",
            "claude-\u{17f}onnet-5.5",
            "opus-\u{665}.5",
        ] {
            assert_eq!(n(kept), kept);
        }
    }
}
