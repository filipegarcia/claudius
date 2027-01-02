//! CC 2.1.335 parity — `lib/shared/slash-args.ts`: Tab completion and
//! argument menu for `/model`, `/effort`, `/advisor`, and `/color`.
//!
//! In these menus, Enter runs what you typed unless you arrow to a row
//! (`hi: Option<usize>` starts `None`).

use std::collections::HashSet;

use claudius_agent::js::trim;
use claudius_client::shared::{
    ADVISOR_FABLE_VALUE, ADVISOR_OPUS_55_VALUE, ADVISOR_OPUS_VALUE, ADVISOR_SONNET_VALUE,
};
use claudius_core::model_id::{find_model_entry, is_repick_of_current_model};
use claudius_theme::prompt::{PromptColor, RESET_WORDS};
use serde_json::{Value, json};

use crate::dispatch::helpers::find_slash_command;
use crate::rules::is_js_space;

/// Commands whose arguments have completion menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlashArgCommand {
    Model,
    Effort,
    Advisor,
    Color,
}

impl SlashArgCommand {
    pub fn name(self) -> &'static str {
        match self {
            SlashArgCommand::Model => "model",
            SlashArgCommand::Effort => "effort",
            SlashArgCommand::Advisor => "advisor",
            SlashArgCommand::Color => "color",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "model" => Some(Self::Model),
            "effort" => Some(Self::Effort),
            "advisor" => Some(Self::Advisor),
            "color" => Some(Self::Color),
            _ => None,
        }
    }
}

/// Active argument token under the caret (`SlashArgToken`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashArgToken {
    pub command: SlashArgCommand,
    pub partial: String,
    /// Byte offset in `text` where the argument starts.
    pub start: usize,
}

/// One row of the argument menu (`SlashArgOption`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashArgOption {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub current: bool,
}

/// Shape of a `GET /api/sessions/:id/model` row (`SlashArgModel`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashArgModel {
    pub value: String,
    pub resolved_model: Option<String>,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub supported_effort_levels: Vec<String>,
    pub supports_effort: bool,
    pub supports_adaptive_thinking: Option<bool>,
}

/// Context feeding [`slash_arg_options`] (`SlashArgContext`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlashArgContext {
    pub models: Option<Vec<SlashArgModel>>,
    pub current_model: Option<String>,
    pub max_effort_level: Option<String>,
    pub current_effort: Option<String>,
    pub current_advisor: Option<Option<String>>,
    /// The advisor has turned off: only `off` is left to pick.
    pub advisor_off: bool,
    pub current_color: Option<Option<String>>,
}

/// Effort tiers offered when the current model's levels aren't known.
pub const FALLBACK_EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `slashArgTokenBeforeCaret(text, caret)` (slash-args.ts:79):
/// `caret` is a UTF-8 byte offset into `text`.
pub fn slash_arg_token_before_caret(text: &str, caret: usize) -> Option<SlashArgToken> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    if !trim(&text[caret..]).is_empty() {
        return None;
    }
    let before = &text[..caret];
    // `/^\/([a-zA-Z0-9][a-zA-Z0-9:_-]*)([ \t]+)([^\n]*)$/`
    let rest = before.strip_prefix('/')?;
    let mut head_end = 0;
    for (i, c) in rest.char_indices() {
        let ok = if i == 0 {
            c.is_ascii_alphanumeric()
        } else {
            c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')
        };
        if ok {
            head_end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if head_end == 0 {
        return None;
    }
    let head = &rest[..head_end];
    let after_head = &rest[head_end..];
    let space_end = after_head
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    if space_end == 0 {
        return None;
    }
    let partial = &after_head[space_end..];
    if partial.contains('\n') {
        return None;
    }
    let cmd = find_slash_command(&head.to_lowercase())?;
    let arg_cmd = SlashArgCommand::from_name(cmd.name)?;
    Some(SlashArgToken {
        command: arg_cmd,
        partial: partial.to_owned(),
        start: 1 + head_end + space_end,
    })
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| is_js_space(c) || matches!(c, '-' | '_' | '.' | '/' | ':'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn match_rank(opt: &SlashArgOption, q: &str) -> Option<u8> {
    if q.is_empty() {
        return Some(0);
    }
    let v = opt.value.to_lowercase();
    let l = opt.label.to_lowercase();
    if v == q || l == q {
        return Some(0);
    }
    if v.starts_with(q) {
        return Some(1);
    }
    if l.starts_with(q) {
        return Some(2);
    }
    if words(&v).iter().any(|w| w.starts_with(q)) || words(&l).iter().any(|w| w.starts_with(q)) {
        return Some(3);
    }
    None
}

fn filter_options(options: Vec<SlashArgOption>, partial: &str) -> Vec<SlashArgOption> {
    let q = trim(partial).to_lowercase();
    let mut seen = HashSet::new();
    let mut ranked: Vec<(SlashArgOption, u8, usize)> = Vec::new();
    for (i, opt) in options.into_iter().enumerate() {
        if !seen.insert(opt.value.clone()) {
            continue;
        }
        if let Some(rank) = match_rank(&opt, &q) {
            ranked.push((opt, rank, i));
        }
    }
    ranked.sort_by_key(|(_, rank, i)| (*rank, *i));
    ranked.into_iter().map(|(opt, _, _)| opt).collect()
}

fn cap_effort_levels<'a>(levels: Vec<&'a str>, max_effort_level: Option<&str>) -> Vec<&'a str> {
    let Some(cap) = max_effort_level.filter(|c| !c.is_empty() && *c != "max") else {
        return levels;
    };
    let Some(cap_idx) = FALLBACK_EFFORT_LEVELS.iter().position(|&l| l == cap) else {
        return levels;
    };
    levels
        .into_iter()
        .filter(|l| {
            FALLBACK_EFFORT_LEVELS
                .iter()
                .position(|&x| x == *l)
                .is_some_and(|idx| idx <= cap_idx)
        })
        .collect()
}

fn find_model<'a>(models: &'a [SlashArgModel], current: Option<&str>) -> Option<&'a SlashArgModel> {
    let current = current?;
    let vals: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut o = serde_json::Map::new();
            o.insert("value".into(), json!(m.value));
            if let Some(r) = &m.resolved_model {
                o.insert("resolvedModel".into(), json!(r));
            }
            Value::Object(o)
        })
        .collect();
    let found = find_model_entry(&vals, current)?;
    let found_val = found.get("value").and_then(Value::as_str)?;
    let found_res = found.get("resolvedModel").and_then(Value::as_str);
    models
        .iter()
        .find(|m| m.value == found_val && m.resolved_model.as_deref() == found_res)
}

fn has_fable_model(models: Option<&[SlashArgModel]>) -> bool {
    let Some(models) = models else {
        return false;
    };
    // `isFable`: the alias or a Fable id, not any text with the word.
    let fable = |raw: &str| {
        let id = raw.to_lowercase();
        id == "fable" || id.starts_with("claude-fable") || id.starts_with("fable-")
    };
    models
        .iter()
        .any(|m| fable(&m.value) || m.resolved_model.as_deref().is_some_and(fable))
}

fn effort_options(ctx: &SlashArgContext) -> Vec<SlashArgOption> {
    let entry = ctx
        .models
        .as_deref()
        .and_then(|ms| find_model(ms, ctx.current_model.as_deref()));
    let (levels, auto): (Vec<&str>, bool) = if let Some(entry) = entry {
        let lvls: Vec<&str> = entry
            .supported_effort_levels
            .iter()
            .filter_map(|l| FALLBACK_EFFORT_LEVELS.iter().copied().find(|&f| f == l))
            .collect();
        if !entry.supports_effort || lvls.is_empty() {
            return Vec::new();
        }
        (lvls, entry.supports_adaptive_thinking != Some(false))
    } else {
        (FALLBACK_EFFORT_LEVELS.to_vec(), true)
    };
    let ultracode = levels.contains(&"xhigh");
    let mut rows: Vec<SlashArgOption> = cap_effort_levels(levels, ctx.max_effort_level.as_deref())
        .into_iter()
        .map(|l| SlashArgOption {
            value: l.into(),
            label: l.into(),
            description: None,
            current: false,
        })
        .collect();
    if auto {
        rows.push(SlashArgOption {
            value: "auto".into(),
            label: "auto".into(),
            description: Some("Let the model pick (clears the override)".into()),
            current: false,
        });
    }
    if ultracode {
        rows.push(SlashArgOption {
            value: "ultracode on".into(),
            label: "ultracode on".into(),
            description: Some("Turn ultracode on".into()),
            current: false,
        });
        rows.push(SlashArgOption {
            value: "ultracode off".into(),
            label: "ultracode off".into(),
            description: Some("Turn ultracode off".into()),
            current: false,
        });
    }
    if let Some(current) = ctx.current_effort.as_deref().filter(|c| !c.is_empty()) {
        for r in &mut rows {
            if r.value == current {
                r.current = true;
            }
        }
    }
    rows
}

fn advisor_arg_options(ctx: &SlashArgContext) -> Vec<SlashArgOption> {
    let mut rows = vec![
        SlashArgOption {
            value: ADVISOR_OPUS_55_VALUE.into(),
            label: "Opus 5.5".into(),
            description: Some("Recommended".into()),
            current: false,
        },
        SlashArgOption {
            value: ADVISOR_OPUS_VALUE.into(),
            label: "Opus 4.8".into(),
            description: None,
            current: false,
        },
        SlashArgOption {
            value: ADVISOR_SONNET_VALUE.into(),
            label: "Sonnet 5".into(),
            description: None,
            current: false,
        },
    ];
    if has_fable_model(ctx.models.as_deref()) {
        rows.push(SlashArgOption {
            value: ADVISOR_FABLE_VALUE.into(),
            label: "Fable 5".into(),
            description: None,
            current: false,
        });
    }
    rows.push(SlashArgOption {
        value: "off".into(),
        label: "off".into(),
        description: Some("No advisor".into()),
        current: false,
    });
    if ctx.advisor_off {
        rows.retain(|r| r.value == "off");
    }
    if let Some(current_opt) = &ctx.current_advisor {
        let current = current_opt.as_deref().unwrap_or("off");
        for r in &mut rows {
            if r.value == current {
                r.current = true;
            }
        }
    }
    rows
}

fn color_options(ctx: &SlashArgContext, partial: &str) -> Vec<SlashArgOption> {
    let q = trim(partial).to_lowercase();
    let reset = if !q.is_empty() {
        RESET_WORDS
            .iter()
            .copied()
            .find(|w| w.starts_with(&q))
            .unwrap_or("default")
    } else {
        "default"
    };
    let mut rows: Vec<SlashArgOption> = PromptColor::ALL
        .iter()
        .map(|c| SlashArgOption {
            value: c.name().into(),
            label: c.name().into(),
            description: None,
            current: false,
        })
        .collect();
    rows.push(SlashArgOption {
        value: reset.into(),
        label: reset.into(),
        description: Some("Reset to the theme default".into()),
        current: false,
    });
    if let Some(current_opt) = &ctx.current_color {
        let current = current_opt.as_deref().unwrap_or(reset);
        for r in &mut rows {
            if r.value == current {
                r.current = true;
            }
        }
    }
    rows
}

fn model_options(ctx: &SlashArgContext) -> Vec<SlashArgOption> {
    let Some(models) = ctx.models.as_deref() else {
        return Vec::new();
    };
    let active = find_model(models, ctx.current_model.as_deref());
    models
        .iter()
        .filter(|m| !m.value.is_empty())
        .map(|m| {
            let current = active.is_some_and(|a| std::ptr::eq(a, m));
            // CC 2.1.354: an `opus[1m]` session checks the `opus` row, and
            // Enter on it re-submits the saved spelling instead of the plain
            // alias (the ModelPicker's re-pick rule).
            let value = match ctx.current_model.as_deref() {
                Some(cur) if current && is_repick_of_current_model(&m.value, Some(cur)) => {
                    cur.to_owned()
                }
                _ => m.value.clone(),
            };
            SlashArgOption {
                value,
                label: m
                    .display_name
                    .as_deref()
                    .filter(|d| !d.is_empty())
                    .unwrap_or(&m.value)
                    .to_owned(),
                description: m
                    .description
                    .as_deref()
                    .filter(|d| !d.is_empty())
                    .map(str::to_owned),
                current,
            }
        })
        .collect()
}

/// `slashArgOptions(command, partial, ctx)` (slash-args.ts:221).
pub fn slash_arg_options(
    command: SlashArgCommand,
    partial: &str,
    ctx: &SlashArgContext,
) -> Vec<SlashArgOption> {
    match command {
        SlashArgCommand::Color => filter_options(color_options(ctx, partial), partial),
        SlashArgCommand::Effort => filter_options(effort_options(ctx), partial),
        SlashArgCommand::Advisor => filter_options(advisor_arg_options(ctx), partial),
        SlashArgCommand::Model => filter_options(model_options(ctx), partial),
    }
}

/// `slashArgNeedsModels(command)` (slash-args.ts:239).
pub fn slash_arg_needs_models(command: SlashArgCommand) -> bool {
    matches!(
        command,
        SlashArgCommand::Model | SlashArgCommand::Effort | SlashArgCommand::Advisor
    )
}

/// `applySlashArg(text, token, value)` (slash-args.ts:244).
pub fn apply_slash_arg(text: &str, token: &SlashArgToken, value: &str) -> String {
    let start = token.start.min(text.len());
    format!("{}{value}", &text[..start])
}

/// Parse `GET /api/sessions/:id/model` response JSON into [`SlashArgModel`]s.
pub fn models_of(body: Option<&Value>) -> Option<Vec<SlashArgModel>> {
    let list = body?.get("models")?.as_array()?;
    Some(
        list.iter()
            .filter_map(|m| {
                let value = m.get("value")?.as_str()?.to_owned();
                let str_opt = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
                let supported_effort_levels = m
                    .get("supportedEffortLevels")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                Some(SlashArgModel {
                    value,
                    resolved_model: str_opt("resolvedModel"),
                    display_name: str_opt("displayName"),
                    description: str_opt("description"),
                    supported_effort_levels,
                    supports_effort: m
                        .get("supportsEffort")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    supports_adaptive_thinking: m
                        .get("supportsAdaptiveThinking")
                        .and_then(Value::as_bool),
                })
            })
            .collect(),
    )
}
