//! `lib/shared/voice-language.ts` (CC 2.1.334): the dictation language the
//! stream route hands the upstream, from its `?lang=`.
//!
//! The browser's tag is cut to its primary subtag (trimmed as JS `trim`
//! does, lowercased, split at the first `-` or `_`), Norwegian `nb` / `nn`
//! become the macro-language `no` the endpoint knows, and nothing left is
//! `en`. Any other code passes through.
//!
//! `ALIASES` is a plain object, so `ALIASES[primary]` also finds
//! `Object.prototype`'s members. Lowercased and cut at `_`, `constructor` is
//! the only one a tag can name (`__proto__` cuts to nothing): its value is
//! the `Object` function, which `URLSearchParams` then prints as
//! `function Object() { [native code] }`.

use claudius_agent::js;

/// `normalizeVoiceLanguage(raw)`, as the string the upstream URL carries.
pub fn normalize_voice_language(raw: Option<&str>) -> String {
    let lower = crate::js_string::to_lower(js::trim(raw.unwrap_or_default()));
    let primary = lower.split(['-', '_']).next().unwrap_or_default();
    match primary {
        "" => "en",
        "nb" | "nn" => "no",
        "constructor" => "function Object() { [native code] }",
        other => other,
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::normalize_voice_language as norm;

    /// Each case as node 22 runs the TS (`String(normalizeVoiceLanguage(x))`).
    #[test]
    fn matches_the_ts() {
        for (raw, want) in [
            (None, "en"),
            (Some(""), "en"),
            (Some("  "), "en"),
            (Some("en"), "en"),
            (Some("en-US"), "en"),
            (Some("nb-NO"), "no"),
            (Some("NN_no"), "no"),
            (Some("nb"), "no"),
            (Some(" Pt-BR "), "pt"),
            (Some("ZH_hant"), "zh"),
            (Some("-x"), "en"),
            (Some("_"), "en"),
            (Some("__proto__"), "en"),
            (Some("toString"), "tostring"),
            (Some("constructor"), "function Object() { [native code] }"),
            (Some("Constructor-x"), "function Object() { [native code] }"),
            // JS `trim`: NBSP and the BOM go, NEL stays.
            (Some("\u{a0}nb\u{feff}"), "no"),
            (Some("\u{85}nb"), "\u{85}nb"),
            // Full case mapping, Final_Sigma.
            (Some("\u{130}"), "i\u{307}"),
            (Some("\u{3a3}\u{3a3}"), "\u{3c3}\u{3c2}"),
            (Some("echo \u{e9}+&x"), "echo \u{e9}+&x"),
        ] {
            assert_eq!(norm(raw), want, "{raw:?}");
        }
    }
}
