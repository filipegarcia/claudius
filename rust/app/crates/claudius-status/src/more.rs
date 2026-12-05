//! The model picker's "More models" section (U09d, ModelPicker.tsx:329 and
//! :515): pinned, versioned model ids live-probed through
//! `GET /api/models/probe` the first time the section expands, the answer
//! kept while the picker stays open. Rows the main list already has are
//! left out, and the section hides once the probe found nothing new.
//! A row that answered picks the model (`onPickModel`, the picker stays
//! open); one that didn't is disabled, its error in its tooltip.

use claudius_agent::js;
use claudius_client::effect::FetchOutcome;
use serde_json::Value;

use crate::picker::ModelInfo;

/// The probe's request (ModelPicker.tsx:342).
pub const PROBE_URL: &str = "/api/models/probe";

/// The section's footnote.
pub const MORE_NOTE: &str =
    "Pinned versions bypass alias resolution. Availability depends on your plan.";

/// What shows while the probe runs.
pub const PROBING_TEXT: &str = "Testing availability\u{2026} this takes a few seconds.";

/// A probe answer (`ProbeResult`).
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeResult {
    pub value: String,
    pub display_name: String,
    pub description: String,
    pub ok: bool,
    pub error: Option<String>,
}

impl ProbeResult {
    /// A result off the wire; one without a string `value` is skipped.
    pub fn parse(v: &Value) -> Option<ProbeResult> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(ProbeResult {
            value: s("value")?,
            display_name: s("displayName").unwrap_or_default(),
            description: s("description").unwrap_or_default(),
            ok: o.get("ok").is_some_and(js::truthy),
            error: s("error"),
        })
    }
}

/// The probe's `.then` / `.catch` (ModelPicker.tsx:343): a failed status
/// is the body's `error` or `HTTP <status>`; a 2xx lists `results` (none
/// when it isn't an array); a body that isn't JSON or a failed fetch is
/// the error's message.
pub fn probe_from(outcome: &FetchOutcome) -> Result<Vec<ProbeResult>, String> {
    let (status, body) = match outcome {
        FetchOutcome::Failed(e) => return Err(e.clone()),
        FetchOutcome::Response { status, body } => (*status, body),
    };
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let parsed = claudius_core::js_string::parse(text);
    let null_read = |key: &str| format!("Cannot read properties of null (reading '{key}')");
    if !outcome.ok() {
        // `await r.json().catch(() => ({}))`.
        let body = parsed.unwrap_or_else(|_| Value::Object(Default::default()));
        if body.is_null() {
            return Err(null_read("error"));
        }
        return Err(match js::prop(Some(&body), "error") {
            None | Some(Value::Null) => format!("HTTP {status}"),
            Some(e) => js::to_string(Some(e)),
        });
    }
    let data = parsed?;
    if data.is_null() {
        return Err(null_read("results"));
    }
    Ok(js::prop(Some(&data), "results")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(ProbeResult::parse).collect())
        .unwrap_or_default())
}

/// The probe's state while the picker is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    /// `moreExpanded`.
    pub expanded: bool,
    /// `probeResults`.
    pub results: Option<Vec<ProbeResult>>,
    /// `probeError`.
    pub error: Option<String>,
}

impl Probe {
    /// `probing`: expanded with no answer yet.
    pub fn probing(&self) -> bool {
        self.expanded && self.results.is_none() && self.error.is_none()
    }

    /// The fetch effect's guard: expanded, and nothing answered yet.
    pub fn wants_fetch(&self) -> bool {
        self.probing()
    }
}

/// A probed row (ModelPicker.tsx:569).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoreRow {
    pub value: String,
    pub label: String,
    /// Answered: the row picks it.
    pub ok: bool,
    /// The session's model, exactly (`r.value === currentModel`).
    pub current: bool,
    /// The disabled row's tooltip (`r.error ?? "Not available"`).
    pub title: Option<String>,
    /// The red line under a failed row (`!r.ok && r.error`).
    pub error: Option<String>,
}

/// The section as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoreSection {
    pub expanded: bool,
    /// The spinner in the header and the "Testing availability" line.
    pub probing: bool,
    pub error: Option<String>,
    /// The rows once the probe answered (the main list's left out).
    pub rows: Option<Vec<MoreRow>>,
}

/// The section for the main list (`None` while it loads), the probe and
/// the session's model; `None` when it hides (the probe answered with
/// nothing the main list lacks, and no error).
pub fn more_section(
    models: Option<&[ModelInfo]>,
    probe: &Probe,
    current_model: Option<&str>,
) -> Option<MoreSection> {
    let main: Vec<&str> = models
        .unwrap_or(&[])
        .iter()
        .map(|m| m.value.as_str())
        .collect();
    let extra: Vec<&ProbeResult> = probe
        .results
        .iter()
        .flatten()
        .filter(|r| !main.contains(&r.value.as_str()))
        .collect();
    // `!probeError`: an empty message counts as none.
    let error = probe.error.clone().filter(|e| !e.is_empty());
    if probe.results.is_some() && extra.is_empty() && error.is_none() {
        return None;
    }
    let rows = probe.results.as_ref().map(|_| {
        extra
            .iter()
            .map(|r| MoreRow {
                value: r.value.clone(),
                label: r.display_name.clone(),
                ok: r.ok,
                current: current_model == Some(r.value.as_str()),
                title: (!r.ok).then(|| {
                    r.error
                        .clone()
                        .unwrap_or_else(|| "Not available".to_owned())
                }),
                error: r.error.clone().filter(|e| !r.ok && !e.is_empty()),
            })
            .collect()
    });
    Some(MoreSection {
        expanded: probe.expanded,
        probing: probe.probing(),
        error,
        rows,
    })
}
