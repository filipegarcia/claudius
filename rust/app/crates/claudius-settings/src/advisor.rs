//! The `advisorModel` catalog field (`AdvisorCatalogField`, page.tsx:2580):
//! the Claude Code advisor picker's rows and copy (`lib/shared/advisor.ts`),
//! and which row it checks for a saved value.

use serde_json::Value;

/// `ADVISOR_OPUS_55_VALUE` (advisor.ts:33).
pub const ADVISOR_OPUS_55_VALUE: &str = "claude-opus-5-5";
/// `ADVISOR_OPUS_VALUE` (advisor.ts:35).
pub const ADVISOR_OPUS_VALUE: &str = "claude-opus-4-8";
/// `ADVISOR_SONNET_VALUE` (advisor.ts:37).
pub const ADVISOR_SONNET_VALUE: &str = "claude-sonnet-5";
/// `ADVISOR_FABLE_VALUE` (advisor.ts:46).
pub const ADVISOR_FABLE_VALUE: &str = "claude-fable-5";

/// `AdvisorOption` (advisor.ts:55): the value written (`None` clears the
/// key), the row's label, and the "recommended" tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvisorOption {
    pub value: Option<&'static str>,
    pub label: &'static str,
    pub recommended: bool,
}

/// `ADVISOR_OPTIONS` (advisor.ts:74), in order.
pub const ADVISOR_OPTIONS: [AdvisorOption; 4] = [
    AdvisorOption {
        value: Some(ADVISOR_OPUS_55_VALUE),
        label: "Opus 5.5",
        recommended: true,
    },
    AdvisorOption {
        value: Some(ADVISOR_OPUS_VALUE),
        label: "Opus 4.8",
        recommended: false,
    },
    AdvisorOption {
        value: Some(ADVISOR_SONNET_VALUE),
        label: "Sonnet 5",
        recommended: false,
    },
    AdvisorOption {
        value: None,
        label: "No advisor",
        recommended: false,
    },
];

/// `ADVISOR_FABLE_OPTION` (advisor.ts:86).
pub const ADVISOR_FABLE_OPTION: AdvisorOption = AdvisorOption {
    value: Some(ADVISOR_FABLE_VALUE),
    label: "Fable 5",
    recommended: false,
};

/// `ADVISOR_COPY.header`.
pub const ADVISOR_HEADER: &str = "Advisor (experimental)";
/// `ADVISOR_COPY.paragraph`.
pub const ADVISOR_PARAGRAPH: &str = "When Claude needs stronger judgment — a complex decision, an ambiguous failure, a problem it's circling without progress — it escalates to the advisor model for guidance, then resumes. The advisor runs server-side and uses additional tokens.";
/// `ADVISOR_COPY.recommended`.
pub const ADVISOR_RECOMMENDED: &str = "Recommended setup: Sonnet as the main model with Opus as the advisor. For certain workloads this gives near-Opus performance with reduced token usage.";
/// `ADVISOR_COPY.learnMoreLabel`.
pub const ADVISOR_LEARN_MORE_LABEL: &str = "Learn more";
/// `ADVISOR_COPY.learnMoreUrl`.
pub const ADVISOR_LEARN_MORE_URL: &str = "https://claude.com/blog/the-advisor-strategy";

/// `advisorOptions(includeFable)` (advisor.ts:114): Fable goes just before
/// "No advisor".
pub fn advisor_options(include_fable: bool) -> Vec<AdvisorOption> {
    let mut out = ADVISOR_OPTIONS.to_vec();
    if include_fable {
        out.insert(out.len() - 1, ADVISOR_FABLE_OPTION);
    }
    out
}

/// `normalizeAdvisorChoice(raw)` (advisor.ts:171): one of the four
/// product-blessed ids, verbatim, else `None`.
pub fn normalize_advisor_choice(raw: Option<&Value>) -> Option<&'static str> {
    let raw = raw?.as_str()?;
    [
        ADVISOR_OPUS_55_VALUE,
        ADVISOR_OPUS_VALUE,
        ADVISOR_SONNET_VALUE,
        ADVISOR_FABLE_VALUE,
    ]
    .into_iter()
    .find(|v| *v == raw)
}

/// `hasFableModel(models)` (advisor.ts:131): a `supportedModels()` row
/// whose `value` or `resolvedModel` is `fable`, `claude-fable…` or
/// `fable-…` (any case).
pub fn has_fable_model(models: Option<&Value>) -> bool {
    let Some(Value::Array(models)) = models else {
        return false;
    };
    let is_fable = |raw: Option<&Value>| {
        raw.and_then(Value::as_str).is_some_and(|s| {
            let id = s.to_lowercase();
            !id.is_empty()
                && (id == "fable" || id.starts_with("claude-fable") || id.starts_with("fable-"))
        })
    };
    models
        .iter()
        .any(|m| is_fable(m.get("value")) || is_fable(m.get("resolvedModel")))
}

/// `AdvisorPickerState` (advisor.ts:241).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvisorPickerState {
    /// The row checked (`None`: "No advisor").
    pub current: Option<&'static str>,
    /// Whether the Fable row shows.
    pub include_fable: bool,
    /// A saved advisor this account can't use ("Fable 5").
    pub unavailable: Option<&'static str>,
}

/// `advisorPickerState(advisorModel, {fableAccess, authoritative})`
/// (advisor.ts:270, CC 2.1.295): a saved Fable that a live model list says
/// the account lacks opens on "No advisor", with a note.
pub fn advisor_picker_state(
    advisor_model: Option<&Value>,
    fable_access: bool,
    authoritative: bool,
) -> AdvisorPickerState {
    let current = normalize_advisor_choice(advisor_model);
    if current == Some(ADVISOR_FABLE_VALUE) && authoritative && !fable_access {
        return AdvisorPickerState {
            current: None,
            include_fable: false,
            unavailable: Some(ADVISOR_FABLE_OPTION.label),
        };
    }
    AdvisorPickerState {
        current,
        include_fable: fable_access || current == Some(ADVISOR_FABLE_VALUE),
        unavailable: None,
    }
}

/// The field's "custom" row (page.tsx:2593): a non-empty saved string that
/// isn't one of the blessed ids.
pub fn custom_advisor(value: Option<&Value>) -> Option<String> {
    let s = value?.as_str().filter(|s| !s.is_empty())?;
    normalize_advisor_choice(value)
        .is_none()
        .then(|| s.to_owned())
}

/// The `/api/models` probe (page.tsx:2608): `(authoritative, fableAccess)`.
/// Only a live session's list (`source: "session"`) is proof either way.
pub fn read_models_probe(body: &Value) -> (bool, bool) {
    let live = body.get("source").and_then(Value::as_str) == Some("session");
    (live, live && has_fable_model(body.get("models")))
}
