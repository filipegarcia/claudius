//! The spinner tips (U27): `lib/shared/tips.ts`'s client half, and the
//! three `localStorage` hooks the rotation reads (`useTipDismissals`,
//! `useTipLastShown`, `useStartupCount`).
//!
//! The server half (`selectTips`: `spinnerTipsEnabled`, the override's
//! custom tips, their ids, priorities and label) is
//! `claudius_core::events::select_tips`, which builds the `tips` event the
//! client keeps in `ChatState::tips`; `DEFAULT_TIPS` is
//! `claudius_core::events::DEFAULT_TIPS` (generated from the TS). What is
//! here is what `ChatSurface` and `SpinnerTip` do with that list:
//!
//! - [`rotation`]: `ChatSurface`'s `tips` prop (`ChatSurface.tsx:2725`):
//!   the session's list, or `DEFAULT_TIPS` while it's empty, through
//!   [`select_client_tips`]; then `SpinnerTip`'s own fallback to
//!   `DEFAULT_TIPS` when that left nothing (`SpinnerTip.tsx:58`).
//! - [`next_tip_index`] / [`next_tip_index_with_dismissals`]: the rotation.
//!   The random rolls are cosmetic and come from the caller (`Math.random`
//!   in the TS; never a crypto source, see the repo's CLAUDE.md).

use std::sync::LazyLock;

use claudius_agent::js;
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value};

/// `Tip`. `None` / `false` is the field absent.
#[derive(Clone, Debug, PartialEq)]
pub struct Tip {
    pub id: String,
    pub text: String,
    /// Without its slash (`"skills"` runs `/skills`).
    pub command: Option<String>,
    /// The open tabs it needs (`minSessions`).
    pub min_sessions: Option<f64>,
    pub requires_plan_mode_nudge: bool,
    pub requires_new_user: bool,
    /// The prefix instead of "Tip" (an override's `label`).
    pub label: Option<String>,
    pub priority: Option<f64>,
    pub cooldown_sessions: Option<f64>,
}

impl Tip {
    /// A tip as the `tips` event carries it: an object (anything else is
    /// no tip). A field of the wrong type is absent; the flags are truthy.
    pub fn from_json(v: &Value) -> Option<Tip> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        let n = |k: &str| o.get(k).and_then(Value::as_f64);
        let flag = |k: &str| o.get(k).is_some_and(js::truthy);
        Some(Tip {
            id: s("id").unwrap_or_default(),
            text: s("text").unwrap_or_default(),
            command: s("command"),
            min_sessions: n("minSessions"),
            requires_plan_mode_nudge: flag("requiresPlanModeNudge"),
            requires_new_user: flag("requiresNewUser"),
            label: s("label"),
            priority: n("priority"),
            cooldown_sessions: n("cooldownSessions"),
        })
    }

    /// A bare tip (tests, fixtures).
    pub fn new(id: &str, text: &str) -> Tip {
        Tip {
            id: id.to_owned(),
            text: text.to_owned(),
            command: None,
            min_sessions: None,
            requires_plan_mode_nudge: false,
            requires_new_user: false,
            label: None,
            priority: None,
            cooldown_sessions: None,
        }
    }

    /// `tip.label ?? "Tip"`: the prefix before the colon.
    pub fn prefix(&self) -> &str {
        self.label.as_deref().unwrap_or("Tip")
    }

    /// `tip.command && onRunCommand`: the clickable command, with its
    /// slash (`` onRunCommand(`/${tip.command}`) ``); none for an empty one.
    pub fn run_command(&self) -> Option<String> {
        self.command
            .as_deref()
            .filter(|c| !c.is_empty())
            .map(|c| format!("/{c}"))
    }

    /// `shown.cooldownSessions && shown.cooldownSessions > 0`: showing it
    /// records the launch (`SpinnerTip.tsx:84-88`).
    pub fn has_cooldown(&self) -> bool {
        self.cooldown_sessions.is_some_and(|c| c > 0.0)
    }
}

/// `session.tips` as the hook keeps it: the event's array (anything else,
/// or an entry that isn't an object, reads as nothing).
pub fn tips_from_json(v: Option<&Value>) -> Vec<Tip> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Tip::from_json).collect())
        .unwrap_or_default()
}

/// `DEFAULT_TIPS`.
pub fn default_tips() -> &'static [Tip] {
    static TIPS: LazyLock<Vec<Tip>> =
        LazyLock::new(|| tips_from_json(Some(&claudius_core::events::DEFAULT_TIPS)));
    &TIPS
}

/// `selectClientTips`' `opts`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientTipOptions {
    pub plan_mode_nudge_eligible: bool,
    pub new_user: bool,
    /// The launch counter (`useStartupCount`); `None` is undefined.
    pub startup_count: Option<f64>,
    /// `useTipLastShown`'s map; `None` is undefined.
    pub last_shown_at: Option<IndexMap<String, f64>>,
}

/// `selectClientTips`: drops a tip that needs more open tabs than
/// `active_session_count`, the plan-mode nudge unless eligible, the
/// new-user tip unless new, and a tip still inside its cooldown
/// (`startupCount < lastShownAt[id] + cooldownSessions`).
pub fn select_client_tips(
    tips: &[Tip],
    active_session_count: f64,
    opts: &ClientTipOptions,
) -> Vec<Tip> {
    tips.iter()
        .filter(|t| {
            if t.min_sessions.unwrap_or(0.0) > active_session_count {
                return false;
            }
            if t.requires_plan_mode_nudge && !opts.plan_mode_nudge_eligible {
                return false;
            }
            if t.requires_new_user && !opts.new_user {
                return false;
            }
            if let (Some(cool), Some(now), Some(last)) = (
                t.cooldown_sessions.filter(|c| *c > 0.0),
                opts.startup_count,
                opts.last_shown_at.as_ref().and_then(|m| m.get(&t.id)),
            ) && now < last + cool
            {
                return false;
            }
            true
        })
        .cloned()
        .collect()
}

/// `nextTipIndex`: the next index, wrapping; 0 for an empty list, and a
/// current that isn't finite counts as 0.
pub fn next_tip_index(current: f64, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as f64;
    let safe = if current.is_finite() {
        current.floor()
    } else {
        0.0
    };
    (((safe % n) + n + 1.0) % n) as usize
}

/// `DISMISSED_TIP_SHOW_PROBABILITY`: a dismissed tip the rotation lands on
/// shows with this chance (about one in five), else it's skipped.
pub const DISMISSED_TIP_SHOW_PROBABILITY: f64 = 0.2;

/// `nextTipIndexWithDismissals`: [`next_tip_index`], walking past the
/// dismissed tips (each shows anyway when `rng()` rolls under
/// [`DISMISSED_TIP_SHOW_PROBABILITY`]); at most one lap, so with every tip
/// dismissed it stops wherever the lap ended.
pub fn next_tip_index_with_dismissals(
    current: f64,
    tips: &[Tip],
    dismissed: &IndexSet<String>,
    rng: &mut dyn FnMut() -> f64,
) -> usize {
    let count = tips.len();
    if count == 0 {
        return 0;
    }
    let mut next = next_tip_index(current, count);
    if dismissed.is_empty() {
        return next;
    }
    for _ in 0..count {
        if !dismissed.contains(&tips[next].id) {
            return next;
        }
        if rng() < DISMISSED_TIP_SHOW_PROBABILITY {
            return next;
        }
        next = (next + 1) % count;
    }
    next
}

/// What `ChatSurface` knows besides the session that the rotation reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TipContext {
    /// `openTabs.length`: the workspace's open tabs.
    pub open_tabs: usize,
    /// `planModeUsed && !activeWorkspace?.defaults?.permissionMode`.
    pub plan_mode_nudge_eligible: bool,
    /// `useStartupCount()`.
    pub startup_count: f64,
    /// `useTipLastShown().lastShownAt`.
    pub last_shown_at: IndexMap<String, f64>,
    /// `useTipDismissals().dismissed`.
    pub dismissed: IndexSet<String>,
}

/// `newUser: startupCount < 10` (the TUI's `numStartups < 10`).
pub const NEW_USER_STARTUPS: f64 = 10.0;

/// The list the spinner rotates through: `ChatSurface`'s
/// `selectClientTips(session.tips.length > 0 ? session.tips :
/// DEFAULT_TIPS, openTabs.length, …)`, then `SpinnerTip`'s `tips &&
/// tips.length > 0 ? tips : DEFAULT_TIPS` (so a filter that leaves nothing
/// rotates the unfiltered defaults).
pub fn rotation(session_tips: &[Tip], ctx: &TipContext) -> Vec<Tip> {
    let base = if session_tips.is_empty() {
        default_tips()
    } else {
        session_tips
    };
    let opts = ClientTipOptions {
        plan_mode_nudge_eligible: ctx.plan_mode_nudge_eligible,
        new_user: ctx.startup_count < NEW_USER_STARTUPS,
        startup_count: Some(ctx.startup_count),
        last_shown_at: Some(ctx.last_shown_at.clone()),
    };
    let tips = select_client_tips(base, ctx.open_tabs as f64, &opts);
    if tips.is_empty() {
        default_tips().to_vec()
    } else {
        tips
    }
}

// ───────────────────────────── localStorage ─────────────────────────────

/// `useTipDismissals`' key.
pub const DISMISSALS_KEY: &str = "claudius.tipDismissals";
/// `useTipLastShown`'s key.
pub const LAST_SHOWN_KEY: &str = "claudius.tipLastShown";
/// `useStartupCount`'s key.
pub const STARTUP_COUNT_KEY: &str = "claudius.startupCount";
/// `MAX_COUNT`: the stored launch count stops here.
pub const MAX_STARTUP_COUNT: f64 = 100.0;

/// `useTipDismissals`' `readSnapshot`: a JSON array's strings (others
/// dropped); nothing, or anything else, is empty.
pub fn read_dismissals(raw: Option<&str>) -> IndexSet<String> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return IndexSet::new();
    };
    match js::json_parse(raw) {
        Ok(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        _ => IndexSet::new(),
    }
}

/// `dismiss(id)`'s `writeSnapshot`: the stored set with `id` added, as
/// `JSON.stringify([...set])` (an empty set removes the key: `None`).
pub fn dismissed_with(raw: Option<&str>, id: &str) -> Option<String> {
    let mut set = read_dismissals(raw);
    set.insert(id.to_owned());
    write_dismissals(&set)
}

/// `writeSnapshot`: `None` (`removeItem`) for an empty set.
pub fn write_dismissals(set: &IndexSet<String>) -> Option<String> {
    if set.is_empty() {
        return None;
    }
    let a = set.iter().map(|s| Value::String(s.clone())).collect();
    Some(js::stringify(&Value::Array(a)))
}

/// `useTipLastShown`'s `readSnapshot`: a JSON object's finite numbers;
/// nothing, or anything else, is empty.
pub fn read_last_shown(raw: Option<&str>) -> IndexMap<String, f64> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return IndexMap::new();
    };
    match js::json_parse(raw) {
        Ok(Value::Object(o)) => o
            .iter()
            .filter_map(|(k, v)| v.as_f64().filter(|n| n.is_finite()).map(|n| (k.clone(), n)))
            .collect(),
        _ => IndexMap::new(),
    }
}

/// `recordShown(id, startupCount)`: the new stored text, or `None` when
/// it's already recorded for this launch (`current[id] === startupCount`).
pub fn record_shown(raw: Option<&str>, id: &str, startup_count: f64) -> Option<String> {
    let mut map = read_last_shown(raw);
    if map.get(id) == Some(&startup_count) {
        return None;
    }
    // `{ ...current, [id]: startupCount }`: a known key keeps its place.
    map.insert(id.to_owned(), startup_count);
    let o: Map<String, Value> = map
        .into_iter()
        .map(|(k, v)| (k, claudius_core::js_num(v)))
        .collect();
    Some(js::stringify(&Value::Object(o)))
}

/// `useStartupCount`'s `read`: `parseInt(raw, 10)` when it's a finite
/// number at least 0, else 0.
pub fn read_startup_count(raw: Option<&str>) -> f64 {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return 0.0;
    };
    let n = js::parse_int(raw);
    if n.is_finite() && n >= 0.0 { n } else { 0.0 }
}

/// The module's once-per-load bump, `write(read() + 1)`: the text stored
/// (`String(Math.min(n, MAX_COUNT))`). The hook then reads the stored
/// value back, so past the cap the count stays at the cap.
pub fn bumped_startup_count(raw: Option<&str>) -> String {
    let n = (read_startup_count(raw) + 1.0).min(MAX_STARTUP_COUNT);
    js::number_to_string(n)
}

#[cfg(test)]
mod tests;
