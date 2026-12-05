//! The model picker's advisor section (U09d): `lib/shared/advisor.ts`'s
//! option list, copy, family matching and pairing table, and the section
//! `ModelPicker.tsx:738` draws from them, as data.
//!
//! A pick is `onPickAdvisor(choice)` → `setAdvisorModel(choice)`
//! (`POST /api/sessions/<id>/advisor {model}`, SessionCard.tsx:350); the
//! picker stays open.

use claudius_agent::js;
use claudius_client::shared::{ADVISOR_ACTIVE_SENTINEL, canonical_model_id, pretty_model_name};

use crate::picker::{ModelInfo, find_model_entry};

/// "Opus 5.5", the recommended advisor (`ADVISOR_OPUS_55_VALUE`).
pub const ADVISOR_OPUS_55_VALUE: &str = "claude-opus-5-5";
/// "Opus 4.8" (`ADVISOR_OPUS_VALUE`).
pub const ADVISOR_OPUS_VALUE: &str = "claude-opus-4-8";
/// "Sonnet 5" (`ADVISOR_SONNET_VALUE`).
pub const ADVISOR_SONNET_VALUE: &str = "claude-sonnet-5";
/// "Fable 5", offered only to orgs with Fable (`ADVISOR_FABLE_VALUE`).
pub const ADVISOR_FABLE_VALUE: &str = "claude-fable-5";

/// An advisor row (`AdvisorOption`): `None` is "No advisor".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvisorOption {
    pub value: Option<&'static str>,
    pub label: &'static str,
    pub recommended: bool,
}

/// `ADVISOR_OPTIONS` (advisor.ts:74), in their stable order.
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

/// `ADVISOR_COPY` (advisor.ts:142), verbatim.
pub const ADVISOR_HEADER: &str = "Advisor (experimental)";
pub const ADVISOR_PARAGRAPH: &str = "When Claude needs stronger judgment \u{2014} a complex decision, an ambiguous failure, a problem it's circling without progress \u{2014} it escalates to the advisor model for guidance, then resumes. The advisor runs server-side and uses additional tokens.";
pub const ADVISOR_RECOMMENDED: &str = "Recommended setup: Sonnet as the main model with Opus as the advisor. For certain workloads this gives near-Opus performance with reduced token usage.";
pub const ADVISOR_LEARN_MORE_LABEL: &str = "Learn more";
pub const ADVISOR_LEARN_MORE_URL: &str = "https://claude.com/blog/the-advisor-strategy";
pub const ADVISOR_PER_SESSION_NOTE: &str = "Applies to this session immediately and persists as the global default \u{2014} same value as Settings \u{2192} Model & behavior.";

/// `advisorOptions(includeFable)` (advisor.ts:114): Fable goes just before
/// "No advisor".
pub fn advisor_options(include_fable: bool) -> Vec<AdvisorOption> {
    let mut rows = ADVISOR_OPTIONS.to_vec();
    if include_fable {
        rows.insert(rows.len() - 1, ADVISOR_FABLE_OPTION);
    }
    rows
}

/// `isFable(raw)` inside `hasFableModel`: the `fable` alias or a Fable id.
fn is_fable(raw: Option<&str>) -> bool {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return false;
    };
    let id = raw.to_lowercase();
    id == "fable" || id.starts_with("claude-fable") || id.starts_with("fable-")
}

/// `hasFableModel(models)` (advisor.ts:131): the model list advertises a
/// Fable model (its `value` or `resolvedModel`); `None` (not loaded) is no.
pub fn has_fable_model(models: Option<&[ModelInfo]>) -> bool {
    models.is_some_and(|ms| {
        ms.iter()
            .any(|m| is_fable(Some(&m.value)) || is_fable(m.resolved_model.as_deref()))
    })
}

/// `normalizeAdvisorChoice(raw)` (advisor.ts:171): a product-blessed id
/// exactly.
fn normalize_advisor_choice(raw: &str) -> Option<&'static str> {
    [
        ADVISOR_OPUS_55_VALUE,
        ADVISOR_OPUS_VALUE,
        ADVISOR_SONNET_VALUE,
        ADVISOR_FABLE_VALUE,
    ]
    .into_iter()
    .find(|v| *v == raw)
}

/// `advisorFamily(raw)` (advisor.ts:193): the row an advisor value checks.
/// Aliases and older ids map to their family's row (Opus 4.x to Opus 4.8,
/// any other Opus to Opus 5.5); the sentinel, another family or nothing
/// check none.
pub fn advisor_family(raw: Option<&str>) -> Option<&'static str> {
    let raw = raw.filter(|r| !r.is_empty())?;
    if let Some(v) = normalize_advisor_choice(raw) {
        return Some(v);
    }
    if raw == ADVISOR_ACTIVE_SENTINEL {
        return None;
    }
    // `raw.toLowerCase().replace(/^claude-/, "")`.
    let low = raw.to_lowercase();
    let lower = low.strip_prefix("claude-").unwrap_or(&low);
    if lower == "opus" {
        return Some(ADVISOR_OPUS_55_VALUE);
    }
    if lower.starts_with("opus-") || lower.starts_with("opus.") {
        let major = js::parse_int(&lower[5..]);
        return Some(if major.is_finite() && major <= 4.0 {
            ADVISOR_OPUS_VALUE
        } else {
            ADVISOR_OPUS_55_VALUE
        });
    }
    let family = |f: &str| {
        lower == f
            || lower
                .strip_prefix(f)
                .is_some_and(|rest| rest.starts_with('-') || rest.starts_with('.'))
    };
    if family("sonnet") {
        return Some(ADVISOR_SONNET_VALUE);
    }
    if family("fable") {
        return Some(ADVISOR_FABLE_VALUE);
    }
    None
}

/// `isCustomAdvisor(raw)` (advisor.ts:234): a set advisor outside the
/// rows' families (Haiku, a plugin id).
pub fn is_custom_advisor(raw: Option<&str>) -> bool {
    match raw {
        None | Some("") => false,
        Some(r) if r == ADVISOR_ACTIVE_SENTINEL => false,
        Some(r) => advisor_family(Some(r)).is_none(),
    }
}

/// `GEN5_ADVISORS` (advisor.ts:385).
const GEN5_ADVISORS: [&str; 8] = [
    "claude-mythos-5-2",
    "claude-fable-5-2",
    "claude-mythos-5-1",
    "claude-fable-5-1",
    "claude-mythos-5",
    "claude-fable-5",
    "claude-opus-5-5",
    "claude-opus-5",
];

/// `ADVISOR_PAIRS[executor]` (advisor.ts:417): the advisors the API
/// accepts for a main model, or `None` for one the table doesn't know.
fn allowed_advisors(executor: &str) -> Option<Vec<&'static str>> {
    let with = |extra: &[&'static str]| {
        let mut v = GEN5_ADVISORS.to_vec();
        v.extend_from_slice(extra);
        v
    };
    let up_to_46 = || {
        with(&[
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-opus-4-6",
            "claude-sonnet-5-5",
            "claude-sonnet-5",
            "claude-haiku-5-5",
            "claude-sonnet-4-6",
        ])
    };
    let sonnet5 = || {
        with(&[
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-sonnet-5-5",
            "claude-sonnet-5",
            "claude-haiku-5-5",
        ])
    };
    let opus47 = || with(&["claude-opus-4-8", "claude-opus-4-7", "claude-sonnet-5-5"]);
    let gen51 = || {
        vec![
            "claude-mythos-5-2",
            "claude-fable-5-2",
            "claude-mythos-5-1",
            "claude-fable-5-1",
        ]
    };
    let gen52 = || vec!["claude-mythos-5-2", "claude-fable-5-2"];
    Some(match executor {
        "claude-haiku-4-5" | "claude-sonnet-4-6" => up_to_46(),
        "claude-sonnet-5" | "claude-haiku-5-5" => sonnet5(),
        "claude-opus-4-6" => with(&[
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-opus-4-6",
            "claude-sonnet-5-5",
            "claude-sonnet-5",
            "claude-haiku-5-5",
        ]),
        "claude-opus-4-7" | "claude-opus-4-8" => opus47(),
        "claude-opus-5-5" | "claude-opus-5" | "claude-fable-5" | "claude-mythos-5" => {
            GEN5_ADVISORS.to_vec()
        }
        "claude-fable-5-1" | "claude-mythos-5-1" => gen51(),
        "claude-fable-5-2" | "claude-mythos-5-2" => gen52(),
        "claude-sonnet-5-5" => with(&["claude-sonnet-5-5"]),
        _ => return None,
    })
}

/// `advisorPairingRejected(executor, advisor)` (advisor.ts:449): the API
/// is known to refuse this advisor for this main model. Ids the table
/// can't resolve are never flagged.
pub fn advisor_pairing_rejected(executor: Option<&str>, advisor: Option<&str>) -> bool {
    let (Some(exec), Some(adv)) = (canonical_model_id(executor), canonical_model_id(advisor))
    else {
        return false;
    };
    allowed_advisors(&exec).is_some_and(|allowed| !allowed.contains(&adv.as_str()))
}

/// A row's chip: the refusal, else "recommended".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdvisorBadge {
    /// `not for <executor>` (amber).
    Rejected(String),
    Recommended,
}

/// An advisor row (ModelPicker.tsx:797).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvisorRow {
    /// What a pick writes (`None`: "No advisor").
    pub value: Option<&'static str>,
    pub label: &'static str,
    /// `aria-checked`.
    pub current: bool,
    /// The tooltip of a refused row.
    pub title: Option<String>,
    pub badge: Option<AdvisorBadge>,
}

/// The advisor section (ModelPicker.tsx:749).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvisorSection {
    pub rows: Vec<AdvisorRow>,
    /// The read-only "custom" row: a set advisor no row stands for.
    pub custom: Option<String>,
    /// The pairing warning under the rows, when the saved advisor is one
    /// the API refuses for the main model.
    pub warning: Option<String>,
}

/// The section for the picker's model list (`None` while it loads), the
/// session's model and its advisor.
pub fn advisor_section(
    models: Option<&[ModelInfo]>,
    current_model: Option<&str>,
    advisor_model: Option<&str>,
) -> AdvisorSection {
    let current = advisor_family(advisor_model);
    let custom = is_custom_advisor(advisor_model).then(|| advisor_model.unwrap_or("").to_owned());
    let include_fable = has_fable_model(models) || current == Some(ADVISOR_FABLE_VALUE);
    // `activeModel?.resolvedModel ?? currentModel`.
    let active = find_model_entry(models.unwrap_or(&[]), current_model);
    let executor = active
        .and_then(|a| a.resolved_model.as_deref())
        .or(current_model);
    let executor_label = pretty_model_name(executor);
    let rows = advisor_options(include_fable)
        .into_iter()
        .map(|opt| {
            let is_current = match opt.value {
                None => current.is_none() && custom.is_none(),
                v => v == current,
            };
            let rejected = opt.value.is_some() && advisor_pairing_rejected(executor, opt.value);
            AdvisorRow {
                value: opt.value,
                label: opt.label,
                current: is_current,
                title: rejected.then(|| {
                    format!(
                        "The API won't accept {} as an advisor for {executor_label}",
                        opt.label
                    )
                }),
                badge: if rejected {
                    Some(AdvisorBadge::Rejected(format!("not for {executor_label}")))
                } else if opt.recommended {
                    Some(AdvisorBadge::Recommended)
                } else {
                    None
                },
            }
        })
        .collect();
    let current_rejected = advisor_model.is_some_and(|a| !a.is_empty())
        && advisor_pairing_rejected(executor, advisor_model);
    AdvisorSection {
        rows,
        custom,
        warning: current_rejected.then(|| {
            format!(
                "The API won't accept {} as an advisor for {executor_label} \u{2014} the advisor must be at least as capable as the main model. Pick another advisor, or turn it off.",
                pretty_model_name(advisor_model)
            )
        }),
    }
}

/// The custom row's tooltip (ModelPicker.tsx:866).
pub const ADVISOR_CUSTOM_TITLE: &str = "Custom advisor in settings.json \u{2014} pick a row above to replace, or edit settings.json directly.";
