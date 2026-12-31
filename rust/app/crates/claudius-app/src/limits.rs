//! The session cost cap (U07g): `useLimits(session.cwd)`
//! (`lib/client/useLimits.ts`), ChatSurface's `capBreached` (:468–479),
//! its one-shot breach audit (:481–493) and `onOverride` (:495–507),
//! `CapBreachBanner` (`components/chat/CapBreachBanner.tsx`, mounted over
//! the composer, :2873) and PromptInput's
//! `sendDisabled={capBreached || session.readOnly}` (:2923).
//!
//! The requests, each to `/api/limits?cwd=<encodeURIComponent(cwd)>` over
//! the composer target's `fetch` (the page's own transport):
//! - `GET` when the bound session's cwd changes (the hook's effect on
//!   `[cwd, refetchTrigger]`; a `null` cwd asks nothing). A 2xx's JSON body
//!   is the state, `null` included; a non-2xx (`HTTP <status>`), a body
//!   that isn't JSON or a failed fetch is the hook's `error`, and the last
//!   state stays. A later cwd's answer wins (the effect's abort).
//! - `POST {"action":"audit","event":{…}}` (`limits.audit`), once per
//!   session while breached and after an override: a 2xx's JSON body is
//!   the state; anything else is dropped (`void`).
//! - `POST {"action":"override","sessionId":…,"on":true}`
//!   (`limits.setOverride`): a 2xx's JSON body is the state. The override's
//!   audit follows unless that fetch failed or its body isn't JSON (the
//!   `await` rejects); a non-2xx still audits (the result isn't checked).
//!
//! The override lives on the server, in `~/.claude/.claudius/limits/
//! <project>.json`'s `overrides["session:<id>:<YYYY-MM-DD>"]`, keyed by the
//! server's local date (`sessionOverrideKey`); the client looks it up under
//! its own `todayKey()`, the same function in the same process here.
//! Nothing is kept client-side (no `localStorage` / `sessionStorage` key).
//! `PUT` (`limits.save`) and `refresh()` are the Settings page's, not the
//! chat's.
//!
//! Leaving the chat route unmounts ChatSurface: the hook's state, its cwd
//! and `auditedSessionRef` go, and the chat asks again when it comes back.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_client::effect::{FetchId, FetchOutcome, FetchRequest};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, StyledText, Task,
    TextRun, Window, div, font, px,
};
use serde_json::{Value, json};

use crate::pane::{Pane, PaneId};
use crate::shell::Shell;
use crate::ui::{Colors, icon, tooltip};

/// CapBreachBanner's lead, before the spend.
pub const CAP_LEAD: &str = "Session spending cap reached: ";
/// The override button's label.
pub const OVERRIDE_LABEL: &str = "Continue (override)";
/// The override button's `title`.
pub const OVERRIDE_TITLE: &str = "Lift the cap for the rest of today only";

/// `todayKey()`, swappable for tests.
pub type TodayFn = Arc<dyn Fn() -> String + Send + Sync>;

/// `/api/limits?cwd=${encodeURIComponent(cwd)}` (useLimits.ts:28, :73,
/// :88), none where `encodeURIComponent` throws (a lone surrogate).
pub fn limits_url(cwd: &str) -> Option<String> {
    let enc = claudius_core::js_string::encode_uri_component(cwd)?;
    Some(format!("/api/limits?cwd={enc}"))
}

/// The cap as ChatSurface computes it each render (:468–479).
#[derive(Clone, Debug, PartialEq)]
pub struct CapFacts {
    /// `limits.state?.limits.sessionUsd ?? 0`, as the value it is.
    pub cap: Value,
    /// `session.usage?.totalCostUsd ?? 0`.
    pub spent: Value,
    /// `!!(overrideKey && limits.state?.overrides[overrideKey])`.
    pub overridden: bool,
    /// `capBreached`.
    pub breached: bool,
}

impl CapFacts {
    /// `capUsd` as the banner's `toFixed` reads it.
    pub fn cap_usd(&self) -> f64 {
        to_number(&self.cap)
    }

    /// `spentUsd` as the banner's `toFixed` reads it.
    pub fn spent_usd(&self) -> f64 {
        to_number(&self.spent)
    }
}

/// `Number(v)` (an object that can't be made a primitive is `NaN`; the TS
/// would throw).
fn to_number(v: &Value) -> f64 {
    claudius_core::js_string::to_js_number(Some(v)).unwrap_or(f64::NAN)
}

/// `v ?? 0`.
fn or_zero(v: Option<&Value>) -> Value {
    match v {
        None | Some(Value::Null) => json!(0),
        Some(v) => v.clone(),
    }
}

/// `ToPrimitive(v)` for a JSON value: an array or object as its string
/// (`[0.5]` is `"0.5"`, `{}` is `"[object Object]"`), anything else as it
/// is; `None` where the TS would throw (a shadowed `toString`).
fn to_primitive(v: &Value) -> Option<Value> {
    match v {
        Value::Array(_) | Value::Object(_) => claudius_core::js_string::to_js_string(v)
            .ok()
            .map(Value::String),
        v => Some(v.clone()),
    }
}

/// `a >= b` (the abstract relational comparison over JSON values: both
/// made primitive, then two strings compare by UTF-16 units and anything
/// else as numbers, `NaN` never).
fn js_ge(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (to_primitive(a), to_primitive(b)) else {
        return false;
    };
    if let (Value::String(x), Value::String(y)) = (&a, &b) {
        return x.encode_utf16().cmp(y.encode_utf16()) != std::cmp::Ordering::Less;
    }
    to_number(&a) >= to_number(&b)
}

/// The session's cap over the hook's `state` (`null` before an answer),
/// the session's `usage`, its id and `todayKey()` (:468–479):
/// `sessionCapUsd > 0 && sessionSpentUsd >= sessionCapUsd &&
/// !sessionOverridden`, the override keyed `session:<id>:<today>` so it
/// lifts the cap for that calendar day only. A state the TS would throw
/// on (an object without `limits`, an `overrides` that isn't one) reads
/// as no cap and no override.
pub fn cap_facts(state: &Value, usage: &Value, session_id: Option<&str>, today: &str) -> CapFacts {
    let p = claudius_agent::js::prop;
    let cap = or_zero(p(p(Some(state), "limits"), "sessionUsd"));
    let spent = or_zero(p(Some(usage), "totalCostUsd"));
    let overridden = session_id.filter(|id| !id.is_empty()).is_some_and(|id| {
        let key = format!("session:{id}:{today}");
        p(p(Some(state), "overrides"), &key).is_some_and(claudius_agent::js::truthy)
    });
    let breached = to_number(&cap) > 0.0 && js_ge(&spent, &cap) && !overridden;
    CapFacts {
        cap,
        spent,
        overridden,
        breached,
    }
}

/// A number as `JSON.stringify` writes it (`1`, not `1.0`); anything else
/// as it is.
fn js_value(v: &Value) -> Value {
    match v {
        Value::Number(n) => claudius_core::js_num(n.as_f64().unwrap_or(f64::NAN)),
        v => v.clone(),
    }
}

/// An audit event (`LimitsAuditEvent`, :484 and :497): `ts`, `kind`,
/// `scope`, `target`, `capUsd`, `spentUsd`, then `overrideDay` for an
/// override.
pub fn audit_event(
    ts: &str,
    kind: &str,
    session_id: &str,
    facts: &CapFacts,
    override_day: Option<&str>,
) -> Value {
    let mut ev = json!({
        "ts": ts,
        "kind": kind,
        "scope": "session",
        "target": session_id,
        "capUsd": js_value(&facts.cap),
        "spentUsd": js_value(&facts.spent),
    });
    if let Some(day) = override_day {
        ev["overrideDay"] = json!(day);
    }
    ev
}

/// A `POST` with a JSON body (`headers: { "Content-Type":
/// "application/json" }, body: JSON.stringify(...)`).
fn post(url: String, body: &Value) -> FetchRequest {
    FetchRequest {
        id: FetchId(0),
        method: "POST",
        url,
        headers: vec![("Content-Type", "application/json")],
        body: Some(claudius_core::js_string::stringify(body)),
    }
}

/// `await res.json()`: the body parsed (a BOM skipped), `None` where it
/// rejects.
fn json_body(outcome: &FetchOutcome) -> Option<Value> {
    let FetchOutcome::Response { body, .. } = outcome else {
        return None;
    };
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    claudius_core::js_string::parse(text).ok()
}

/// The `GET`'s `.then`/`.catch` (useLimits.ts:30–41): the new state, or
/// the hook's error with the state kept.
pub fn get_answer(outcome: &FetchOutcome) -> Result<Value, String> {
    match outcome {
        FetchOutcome::Failed(e) => Err(e.clone()),
        FetchOutcome::Response { status, .. } if !outcome.ok() => Err(format!("HTTP {status}")),
        FetchOutcome::Response { body, .. } => {
            let text = body.strip_prefix('\u{feff}').unwrap_or(body);
            claudius_core::js_string::parse(text)
        }
    }
}

/// `setOverride`'s and `audit`'s state: a 2xx's JSON body.
fn post_answer(outcome: &FetchOutcome) -> Option<Value> {
    if !outcome.ok() {
        return None;
    }
    json_body(outcome)
}

/// Whether `onOverride` goes on to the audit after `setOverride`'s
/// `await`: it does unless the fetch failed or a 2xx's body isn't JSON
/// (`res.json()` rejects).
pub fn override_audits(outcome: &FetchOutcome) -> bool {
    match outcome {
        FetchOutcome::Failed(_) => false,
        _ if outcome.ok() => json_body(outcome).is_some(),
        _ => true,
    }
}

/// The hook's state of each pane on screen, on the shell: `useLimits` runs
/// in every `ChatSurface`, the split pane's and a pop-out's too (GF42).
#[derive(Default)]
pub(crate) struct Limits {
    panes: HashMap<PaneId, PaneLimits>,
    today: Option<TodayFn>,
}

/// One pane's.
#[derive(Default)]
struct PaneLimits {
    /// The cwd last asked about (the effect's key).
    cwd: Option<String>,
    /// The `GET` whose answer counts: an older one's is dropped.
    generation: u64,
    /// `state` (`null` until an answer).
    state: Value,
    /// `error`.
    error: Option<String>,
    /// `auditedSessionRef`.
    audited: Option<String>,
    /// The pane's session and its cap, at the last look.
    session: Option<String>,
    facts: Option<CapFacts>,
    get: Option<Task<()>>,
}

impl Limits {
    fn today(&self) -> String {
        match &self.today {
            Some(f) => f(),
            None => claudius_core::limits_store::today_key(),
        }
    }

    /// The pane is gone: its `ChatSurface` unmounted.
    pub(crate) fn drop_pane(&mut self, pane: PaneId) {
        self.panes.remove(&pane);
    }
}

/// `new Date().toISOString()`.
fn now_iso() -> String {
    claudius_core::js_date::to_iso_string(claudius_core::now_ms() as f64).unwrap_or_default()
}

/// Before each render (after the composers bind): [`follow`]s the caps of the
/// main window's panes and pauses their sends while breached.
pub(crate) fn sync_limits(this: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    for at in [PaneId::Main, PaneId::Split] {
        let breached = follow(this, at, cx);
        let composer = match at {
            PaneId::Main => this.composer(),
            _ => this.split_composer(),
        };
        if let Some(c) = composer {
            c.update(cx, |c, cx| c.set_send_paused(breached, window, cx));
        }
    }
}

/// Asks for the limits when the cwd of `at`'s session changes, works out the
/// cap and sends the one-shot breach audit; whether the cap is breached.
/// Also when a chat or the limits change, as a covered window has no
/// render (GF149).
pub(crate) fn follow(this: &mut Shell, at: PaneId, cx: &mut Context<Shell>) -> bool {
    let on_screen = match at {
        PaneId::Main => this.state.on_chat(),
        PaneId::Split => this.split_open(),
        PaneId::Window(_) => true,
    };
    let Some(pane) = this.pane(at, cx).filter(|_| on_screen) else {
        this.limits.drop_pane(at);
        return false;
    };
    let bound = pane.read(|s| {
        (
            s.session_id.clone(),
            s.cwd.as_str().map(str::to_owned),
            s.usage.clone(),
        )
    });
    let (session, cwd, usage) = bound.unwrap_or((None, None, Value::Null));
    let limits = this.limits.panes.entry(at).or_default();
    // With no target to ask over yet, the cwd stays unasked until one is
    // set.
    if cwd != limits.cwd && (cwd.is_none() || pane.target.is_some()) {
        limits.cwd = cwd.clone();
        limits.generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        limits.get = None;
        if let Some(cwd) = cwd {
            get_limits(this, &pane, &cwd, cx);
        }
    }
    let today = this.limits.today();
    let limits = this.limits.panes.entry(at).or_default();
    let facts = cap_facts(&limits.state, &usage, session.as_deref(), &today);
    let breached = facts.breached;
    let news = session
        .clone()
        .filter(|id| breached && limits.audited.as_deref() != Some(id));
    limits.session = session;
    limits.facts = Some(facts.clone());
    if let Some(id) = news {
        limits.audited = Some(id.clone());
        let ev = audit_event(&now_iso(), "breach", &id, &facts, None);
        send_audit(this, &pane, ev, cx);
    }
    // A pop-out draws its own banner and pauses its own box.
    if let PaneId::Window(id) = at
        && let Some(view) = this.detached_view(id)
    {
        view.update(cx, |v, cx| v.set_cap(facts, cx));
    }
    breached
}

/// Tells the `GET`s apart, of a pane that left and came back too.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The hook's effect: `GET` the state for `cwd`.
fn get_limits(this: &mut Shell, pane: &Pane, cwd: &str, cx: &mut Context<Shell>) {
    let (Some(target), Some(url)) = (&pane.target, limits_url(cwd)) else {
        return;
    };
    let at = pane.id;
    let limits = this.limits.panes.entry(at).or_default();
    let generation = limits.generation;
    let rx = target.fetch(claudius_status::target::get(url));
    limits.get = Some(cx.spawn(async move |this, cx| {
        let outcome = rx
            .await
            .unwrap_or_else(|_| FetchOutcome::Failed("TypeError: Failed to fetch".into()));
        this.update(cx, |this, cx| {
            let Some(limits) = this
                .limits
                .panes
                .get_mut(&at)
                .filter(|l| l.generation == generation)
            else {
                return;
            };
            match get_answer(&outcome) {
                Ok(state) => {
                    limits.state = state;
                    limits.error = None;
                }
                Err(e) => limits.error = Some(e),
            }
            follow(this, at, cx);
            cx.notify();
        })
        .ok();
    }));
}

/// A `POST`'s state for `cwd`: every pane there has it, so that a session
/// keeps its override when it moves to another pane.
fn landed(this: &mut Shell, cwd: &str, state: &Value, cx: &mut Context<Shell>) {
    let panes: Vec<PaneId> = this
        .limits
        .panes
        .iter_mut()
        .filter(|(_, l)| l.cwd.as_deref() == Some(cwd))
        .map(|(at, l)| {
            l.state = state.clone();
            *at
        })
        .collect();
    for at in panes {
        follow(this, at, cx);
    }
    cx.notify();
}

/// `void limits.audit(event)`.
fn send_audit(this: &mut Shell, pane: &Pane, event: Value, cx: &mut Context<Shell>) {
    let cwd = this.limits.panes.get(&pane.id).and_then(|l| l.cwd.clone());
    let (Some(target), Some(cwd)) = (&pane.target, cwd) else {
        return;
    };
    let Some(url) = limits_url(&cwd) else {
        return;
    };
    let rx = target.fetch(post(url, &json!({"action": "audit", "event": event})));
    // `void`: nothing waits on it, and nothing cancels it.
    cx.spawn(async move |this, cx| {
        let Ok(outcome) = rx.await else {
            return;
        };
        if let Some(state) = post_answer(&outcome) {
            this.update(cx, |this, cx| landed(this, &cwd, &state, cx))
                .ok();
        }
    })
    .detach();
}

impl Shell {
    /// The main pane's session's cap at the last look (`capBreached` and its
    /// numbers), on the chat route.
    pub fn cap_facts(&self) -> Option<&CapFacts> {
        self.pane_cap(PaneId::Main)
    }

    /// `pane`'s.
    pub fn pane_cap(&self, pane: PaneId) -> Option<&CapFacts> {
        self.limits.panes.get(&pane)?.facts.as_ref()
    }

    /// `useLimits`'s `state` and `error`, in the main pane.
    pub fn limits_state(&self) -> (&Value, Option<&str>) {
        match self.limits.panes.get(&PaneId::Main) {
            Some(l) => (&l.state, l.error.as_deref()),
            None => (&Value::Null, None),
        }
    }

    /// Sets the cap's `todayKey()` (tests: a day boundary).
    pub fn set_limits_today(&mut self, today: TodayFn) {
        self.limits.today = Some(today);
    }

    /// CapBreachBanner's "Continue (override)" (`onOverride`, :495) in the
    /// main pane.
    pub fn override_cap(&mut self, cx: &mut Context<Self>) {
        self.override_cap_in(PaneId::Main, cx);
    }

    /// `setOverride(sessionId, true)` for `at`'s session, then the
    /// override's audit with the click's cap and spend.
    pub fn override_cap_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        let Some(limits) = self.limits.panes.get(&at) else {
            return;
        };
        let (Some(id), Some(facts), Some(cwd), Some(target)) = (
            limits.session.clone(),
            limits.facts.clone(),
            limits.cwd.clone(),
            pane.target.clone(),
        ) else {
            return;
        };
        let Some(url) = limits_url(&cwd) else {
            return;
        };
        let body = json!({"action": "override", "sessionId": id, "on": true});
        let rx = target.fetch(post(url, &body));
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = rx.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if let Some(state) = post_answer(&outcome) {
                    landed(this, &cwd, &state, cx);
                }
                if override_audits(&outcome) {
                    let day = this.limits.today();
                    let ev = audit_event(&now_iso(), "override", &id, &facts, Some(&day));
                    send_audit(this, &pane, ev, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The banner's text: the lead, `$<spent.toFixed(3)>` and
/// `$<cap.toFixed(2)>` in mono, then ". Send is paused.".
pub fn cap_banner_text(facts: &CapFacts) -> (String, [Range<usize>; 2]) {
    let mut text = CAP_LEAD.to_owned();
    let a = text.len();
    text.push('$');
    text.push_str(&claudius_status::line::to_fixed(facts.spent_usd(), 3));
    let spent = a..text.len();
    text.push_str(" of ");
    let b = text.len();
    text.push('$');
    text.push_str(&claudius_status::line::to_fixed(facts.cap_usd(), 2));
    let cap = b..text.len();
    text.push_str(". Send is paused.");
    (text, [spent, cap])
}

/// `c-500/{pct}`.
fn red(pct: f32) -> Hsla {
    Hsla {
        a: pct,
        ..Colors::step("red-500")
    }
}

/// CapBreachBanner over the composer, while the bound session's cap is
/// breached: `border-y border-red-500/30 bg-red-500/10 px-4 py-2 text-xs
/// text-red-200`, its row in the chat column.
pub(crate) fn cap_banner_el(
    this: &Shell,
    pane: PaneId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let facts = this.pane_cap(pane).filter(|f| f.breached)?;
    let (col, _) = claudius_gpui_theme::density::chat_column(
        this.notices_width(),
        // `max-w-[var(--chat-col)]` (CapBreachBanner.tsx:14).
        this.chat_size(),
    );
    Some(cap_banner(
        facts,
        this.theme(),
        col,
        cx.listener(move |this, _, _, cx| this.override_cap_in(pane, cx)),
    ))
}

/// The banner itself, for any window.
pub(crate) fn cap_banner(
    facts: &CapFacts,
    theme: ThemeName,
    col: Pixels,
    on_override: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (text, mono) = cap_banner_text(facts);
    let color = Colors::step("red-200");
    let sans = font(fonts::SANS);
    let run = |len: usize, f: gpui_kit::Font| TextRun {
        len,
        font: f,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let mut at = 0;
    for r in mono {
        runs.push(run(r.start - at, sans.clone()));
        runs.push(run(r.end - r.start, font(fonts::MONO)));
        at = r.end;
    }
    runs.push(run(text.len() - at, sans));
    div()
        .debug_selector(|| "cap-breach-banner".into())
        .flex_none()
        .border_t_1()
        .border_b_1()
        .border_color(red(0.3))
        .bg(red(0.1))
        .px(px(16.))
        .py(px(8.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(color)
        .child(
            div()
                .debug_selector(|| "cap-breach-row".into())
                .w_full()
                .max_w(col)
                .mx_auto()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_none()
                        .child(icon(IconName::TriangleAlert, 14., color)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(StyledText::new(text).with_runs(runs)),
                )
                .child(
                    div()
                        .id("cap-breach-override")
                        .pressable(Role::Button, OVERRIDE_LABEL, theme)
                        .debug_selector(|| "cap-breach-override".into())
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(red(0.4))
                        .bg(red(0.2))
                        .hover(|d| d.bg(red(0.3)))
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .child(OVERRIDE_LABEL)
                        .tooltip(tooltip(OVERRIDE_TITLE.into()))
                        .on_click(on_override)
                        .a11y(),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_breaks_at_spent_reaching_it() {
        // `sessionCapUsd > 0 && sessionSpentUsd >= sessionCapUsd`
        // (ChatSurface.tsx:476).
        let s = json!({"limits": {"sessionUsd": 2}, "overrides": {}, "audit": []});
        let at = |spent: Value| {
            cap_facts(
                &s,
                &json!({"totalCostUsd": spent}),
                Some("s1"),
                "2026-12-04",
            )
        };
        assert!(!at(json!(1.999)).breached);
        assert!(at(json!(2)).breached);
        assert!(at(json!(2.5)).breached);
        // No usage yet: `?? 0`.
        assert!(!cap_facts(&s, &Value::Null, Some("s1"), "2026-12-04").breached);
        // 0 / missing / null disables the cap.
        for limits in [
            json!({"sessionUsd": 0}),
            json!({}),
            json!({"sessionUsd": null}),
        ] {
            let s = json!({"limits": limits, "overrides": {}});
            let f = cap_facts(&s, &json!({"totalCostUsd": 5}), Some("s1"), "2026-12-04");
            assert!(!f.breached, "{s}");
        }
        // No state yet (`limits.state?.`).
        assert!(!cap_facts(&Value::Null, &json!({"totalCostUsd": 5}), Some("s1"), "d").breached);
    }

    #[test]
    fn the_override_lifts_the_cap_for_its_day_only() {
        // `session:${sessionId}:${todayKey()}` (:472–475).
        let s = json!({"limits": {"sessionUsd": 1},
                       "overrides": {"session:s1:2026-12-04": true}});
        let usage = json!({"totalCostUsd": 3});
        let f = cap_facts(&s, &usage, Some("s1"), "2026-12-04");
        assert!(f.overridden && !f.breached);
        // The next day the key is another: breached again.
        let f = cap_facts(&s, &usage, Some("s1"), "2026-12-05");
        assert!(!f.overridden && f.breached);
        // Another session's override is not this one's.
        assert!(cap_facts(&s, &usage, Some("s2"), "2026-12-04").breached);
        // No session id: no key, no override.
        let f = cap_facts(&s, &usage, None, "2026-12-04");
        assert!(!f.overridden && f.breached);
        // The flag's truthiness.
        let s = json!({"limits": {"sessionUsd": 1},
                       "overrides": {"session:s1:2026-12-04": 0}});
        assert!(cap_facts(&s, &usage, Some("s1"), "2026-12-04").breached);
    }

    #[test]
    fn values_compare_as_js_does() {
        // A string cap compares as a number against 0 and a number spend.
        let s = json!({"limits": {"sessionUsd": "2"}});
        assert!(cap_facts(&s, &json!({"totalCostUsd": 3}), None, "d").breached);
        // Two strings compare by code units: "10" < "9".
        let f = cap_facts(&s, &json!({"totalCostUsd": "10"}), None, "d");
        assert!(!f.breached);
        assert!(!js_ge(&json!("10"), &json!("9")));
        assert!(js_ge(&json!("9"), &json!("10")));
        // NaN never compares.
        assert!(!js_ge(&json!("x"), &json!(1)));
    }

    #[test]
    fn the_banner_prints_to_fixed() {
        let f = cap_facts(
            &json!({"limits": {"sessionUsd": 0.5}}),
            &json!({"totalCostUsd": 0.6125}),
            None,
            "d",
        );
        let (text, [spent, cap]) = cap_banner_text(&f);
        assert_eq!(
            text,
            "Session spending cap reached: $0.613 of $0.50. Send is paused."
        );
        assert_eq!(&text[spent], "$0.613");
        assert_eq!(&text[cap], "$0.50");
    }

    #[test]
    fn audit_events_keep_the_ts_key_order() {
        let f = cap_facts(
            &json!({"limits": {"sessionUsd": 1.0}}),
            &json!({"totalCostUsd": 2.0}),
            Some("s1"),
            "d",
        );
        let ev = audit_event("2026-12-04T10:00:00.000Z", "breach", "s1", &f, None);
        assert_eq!(
            claudius_core::js_string::stringify(&ev),
            r#"{"ts":"2026-12-04T10:00:00.000Z","kind":"breach","scope":"session","target":"s1","capUsd":1,"spentUsd":2}"#
        );
        let ev = audit_event("t", "override", "s1", &f, Some("2026-12-04"));
        assert_eq!(
            claudius_core::js_string::stringify(&ev),
            r#"{"ts":"t","kind":"override","scope":"session","target":"s1","capUsd":1,"spentUsd":2,"overrideDay":"2026-12-04"}"#
        );
    }

    #[test]
    fn the_get_s_answer_is_the_state_or_the_hook_s_error() {
        let ok = |b: &str| FetchOutcome::Response {
            status: 200,
            body: b.into(),
        };
        assert_eq!(
            get_answer(&ok(r#"{"limits":{}}"#)),
            Ok(json!({"limits": {}}))
        );
        assert_eq!(get_answer(&ok("\u{feff}null")), Ok(Value::Null));
        assert!(get_answer(&ok("nope")).is_err());
        assert_eq!(
            get_answer(&FetchOutcome::Response {
                status: 400,
                body: r#"{"error":"unknown cwd"}"#.into()
            }),
            Err("HTTP 400".into())
        );
        assert_eq!(
            get_answer(&FetchOutcome::Failed("offline".into())),
            Err("offline".into())
        );
    }

    #[test]
    fn the_override_audits_unless_its_await_rejects() {
        let r = |status, body: &str| FetchOutcome::Response {
            status,
            body: body.into(),
        };
        assert!(override_audits(&r(200, "{}")));
        // `if (!res.ok) return false`: onOverride doesn't look.
        assert!(override_audits(&r(500, "boom")));
        assert!(!override_audits(&r(200, "not json")));
        assert!(!override_audits(&FetchOutcome::Failed("offline".into())));
        assert_eq!(post_answer(&r(200, r#"{"a":1}"#)), Some(json!({"a": 1})));
        assert_eq!(post_answer(&r(500, r#"{"a":1}"#)), None);
        // `res.json()` decodes UTF-8, a leading BOM dropped.
        assert_eq!(
            post_answer(&r(200, "\u{feff}{\"a\":1}")),
            Some(json!({"a": 1}))
        );
        assert!(override_audits(&r(200, "\u{feff}{}")));
    }

    #[test]
    fn the_url_encodes_the_cwd() {
        assert_eq!(
            limits_url("/Users/me/My Project").as_deref(),
            Some("/api/limits?cwd=%2FUsers%2Fme%2FMy%20Project")
        );
    }
}
