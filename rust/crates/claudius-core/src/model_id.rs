//! `lib/shared/model-id.ts`: model-id spellings the pricing tables must
//! treat alike.
//!
//! [`normalize_dotted_model_version`] (CC 2.1.314, the cost side of "dotted
//! model ids behind a gateway priced as an older model") and
//! [`strip_one_m_tag`], which the server's unknown-model warning
//! (`model_recognition`, CC 2.1.316) compares ids by. The file's other
//! `[1m]`-tag helpers are picker lookups on the client (R14), and
//! [`is_repick_of_current_model`] the pickers' re-pick rule (CC 2.1.354).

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

/// `findModelEntry(models, current)` (`lib/shared/model-id.ts`): exact `value`
/// match first; only when `current` carries `[1m]`, case-insensitive stripped
/// `value` match, then `resolvedModel` match (preferring any non-`default` row).
pub fn find_model_entry<'a>(
    models: &'a [serde_json::Value],
    current: &str,
) -> Option<&'a serde_json::Value> {
    if current.is_empty() {
        return None;
    }
    fn val_of(m: &serde_json::Value) -> Option<&str> {
        m.get("value").and_then(serde_json::Value::as_str)
    }
    if let Some(exact) = models.iter().find(|m| val_of(m) == Some(current)) {
        return Some(exact);
    }
    if !ends_with_one_m_tag(js::trim(current)) {
        return None;
    }
    let bare = strip_one_m_tag(current).to_lowercase();
    if let Some(by_val) = models
        .iter()
        .find(|m| val_of(m).is_some_and(|v| strip_one_m_tag(v).to_lowercase() == bare))
    {
        return Some(by_val);
    }
    let by_resolved: Vec<&serde_json::Value> = models
        .iter()
        .filter(|m| {
            m.get("resolvedModel")
                .and_then(serde_json::Value::as_str)
                .filter(|r| !r.is_empty())
                .is_some_and(|r| strip_one_m_tag(r).to_lowercase() == bare)
        })
        .collect();
    by_resolved
        .iter()
        .copied()
        .find(|m| val_of(m) != Some("default"))
        .or_else(|| by_resolved.first().copied())
}

/// `isRepickOfCurrentModel(rowValue, current)` (`lib/shared/model-id.ts`,
/// CC 2.1.354): a click on the picker row `row_value` is the current
/// setting again (the same `value`, or it with a `[1m]` tag: `opus[1m]` on
/// the `opus` row), so it saves nothing and keeps a saved alias such as
/// `opus[1m]`. A row checked only through its `resolvedModel` (a pinned
/// `claude-opus-5-6[1m]` checks the `opus` alias row) is a different
/// setting: clicking it still switches to the alias.
pub fn is_repick_of_current_model(row_value: &str, current: Option<&str>) -> bool {
    let Some(current) = current.filter(|c| !c.is_empty()) else {
        return false;
    };
    row_value == current
        || strip_one_m_tag(current).to_lowercase() == strip_one_m_tag(row_value).to_lowercase()
}

/// `savedModelAfterPick(pick, saved, catalog)` (`lib/shared/default-model-pick.ts`,
/// CC 2.1.329): what picking `pick` does to the user-settings `model` key.
///
/// Returns `None` to leave the file untouched, `Some(Some(s))` to write `s`,
/// or `Some(None)` to delete the `model` key.
pub fn saved_model_after_pick(
    pick: Option<&str>,
    saved: Option<&str>,
    catalog: Option<&[serde_json::Value]>,
) -> Option<Option<String>> {
    if pick != Some("default") {
        let desired = pick.filter(|p| !p.is_empty());
        return if saved == desired {
            None
        } else {
            Some(desired.map(str::to_owned))
        };
    }
    let saved = saved.filter(|s| !s.is_empty())?;
    if let Some(catalog) = catalog
        && let Some(default_id) = catalog
            .iter()
            .find(|m| m.get("value").and_then(serde_json::Value::as_str) == Some("default"))
            .and_then(|m| m.get("resolvedModel").and_then(serde_json::Value::as_str))
            .filter(|id| !id.is_empty())
    {
        let non_default: Vec<serde_json::Value> = catalog
            .iter()
            .filter(|m| m.get("value").and_then(serde_json::Value::as_str) != Some("default"))
            .cloned()
            .collect();
        let saved_id = find_model_entry(&non_default, saved)
            .and_then(|row| row.get("resolvedModel").and_then(serde_json::Value::as_str))
            .filter(|r| !r.is_empty())
            .unwrap_or(saved);
        if js::trim(saved_id).to_lowercase() == js::trim(default_id).to_lowercase() {
            return None;
        }
    }
    Some(None)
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

    #[test]
    fn saved_model_after_pick_preserves_saved_when_default_matches() {
        use super::saved_model_after_pick;
        use serde_json::json;

        let catalog = vec![
            json!({"value": "default", "resolvedModel": "claude-sonnet-4-6"}),
            json!({"value": "sonnet", "resolvedModel": "claude-sonnet-4-6"}),
            json!({"value": "opus", "resolvedModel": "claude-opus-4-6"}),
        ];
        // Default row resolves to the saved model (alias or full id) → untouched (None).
        assert_eq!(
            saved_model_after_pick(Some("default"), Some("sonnet"), Some(&catalog)),
            None
        );
        assert_eq!(
            saved_model_after_pick(Some("default"), Some("claude-sonnet-4-6"), Some(&catalog)),
            None
        );
        // Saved model differs from Default row → delete key (Some(None)).
        assert_eq!(
            saved_model_after_pick(Some("default"), Some("opus"), Some(&catalog)),
            Some(None)
        );
        // No catalog → delete key (never write literal "default").
        assert_eq!(
            saved_model_after_pick(Some("default"), Some("sonnet"), None),
            Some(None)
        );
        // Nothing saved → untouched.
        assert_eq!(
            saved_model_after_pick(Some("default"), None, Some(&catalog)),
            None
        );
        // Explicit pick writes when different, untouched when same.
        assert_eq!(
            saved_model_after_pick(Some("opus"), Some("sonnet"), Some(&catalog)),
            Some(Some("opus".into()))
        );
        assert_eq!(
            saved_model_after_pick(Some("opus"), Some("opus"), Some(&catalog)),
            None
        );
    }

    /// `tests/unit/cc-parity-2.1.354-model-repick.test.ts`: only the row
    /// that IS the current setting (its value, or it with `[1m]`) is a
    /// re-pick; a row checked through its `resolvedModel` still switches.
    #[test]
    fn cc_2_1_354_a_repick_is_the_current_setting_only() {
        use super::{find_model_entry, is_repick_of_current_model as repick};
        let rows = [
            serde_json::json!({"value": "default", "resolvedModel": "claude-opus-5-6"}),
            serde_json::json!({"value": "opus", "resolvedModel": "claude-opus-5-6"}),
            serde_json::json!({"value": "sonnet", "resolvedModel": "claude-sonnet-5-6"}),
        ];
        let checked = |current: &str| find_model_entry(&rows, current).map(|m| m["value"].clone());
        assert!(repick("opus", Some("opus")));
        assert_eq!(checked("opus[1m]"), Some("opus".into()));
        assert!(repick("opus", Some("opus[1m]")));
        assert!(repick("Opus", Some(" opus[1M] ")));
        assert_eq!(checked("claude-opus-5-6[1m]"), Some("opus".into()));
        assert!(!repick("opus", Some("claude-opus-5-6[1m]")));
        assert!(!repick("sonnet", Some("opus")));
        assert!(!repick("opus", None));
        assert!(!repick("opus", Some("")));
        // As the TS compares: both sides strip to "".
        assert!(repick("", Some("[1m]")));
    }
}
