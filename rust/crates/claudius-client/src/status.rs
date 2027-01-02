//! U01i: status, usage and mode. The `usage_snapshot`, `plan_usage`,
//! `plan_usage_unavailable`, `effort_applied`, `model_changed` and
//! `advisor_disabled_on_model_change` events, and the picker actions `setModel`,
//! `setEffort` (with `effortChangeWaits` through `effort_wait`),
//! `setUltracode`, `setFast`, `setAdvisorModel`, `reEnableAdvisor` and
//! `setAgent`, and the `dismiss*` notices (the nudges, fast mode, the model
//! switch, the chat-command model, the advisor and auto mode).
//!
//! `moveToActiveAccount` (its outcome is the promise's value rather than
//! state) and `effortChangeWouldWait` are U01n's (`account.rs`).
//! `fastModeState`'s other writers are `system` init (U01h) and the session
//! reset (U01k).

use claudius_core::js_string::spread_into;
use serde_json::{Map, Value, json};

use crate::apply::Cx;
use crate::effect::{Effect, FetchOutcome};
use crate::effort_wait::{EffortPick, EffortWaitState, effort_applied, effort_picked};
use crate::env::ClientEnv;
use crate::event::JsObject;
use crate::state::{ChatState, Then};
use crate::text::{as_str, prop, strict_eq, truthy, wire_str};

/// What a status action's fetch continues with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StatusThen {
    /// `setModel`'s POST: a rejected switch reverts and raises the notice;
    /// a `/model` command's accepted one may carry the unknown-model
    /// warning (CC 2.1.316). `id`: the session asked.
    Model {
        attempted: Option<String>,
        chat_command: bool,
        id: String,
    },
    /// `.catch(() => {})` with the response unused.
    Ignore,
}

const JSON_HEADERS: &[(&str, &str)] = &[("Content-Type", "application/json")];

impl ChatState {
    /// `sessionIdRef.current` where the action's `if (!id) return;` lets
    /// it through.
    pub(crate) fn bound_id(&self) -> Option<String> {
        self.session_ref().filter(|id| !id.is_empty())
    }

    /// A `POST /api/sessions/{id}/{route}` with a JSON body.
    fn post_status(
        &mut self,
        cx: &mut Cx<'_>,
        id: &str,
        route: &str,
        body: &Value,
        then: StatusThen,
    ) {
        self.fetch(
            cx,
            "POST",
            format!("/api/sessions/{id}/{route}"),
            JSON_HEADERS.to_vec(),
            Some(claudius_agent::js::stringify_lone(body)),
            Then::Status(then),
        );
    }

    // ------------------------------------------------------------ events

    /// `usage_snapshot`: `setUsage({ ...ev.usage })`, replacing the
    /// estimate wholesale.
    pub(crate) fn on_usage_snapshot(&mut self, ev: &JsObject) {
        let mut next = Map::new();
        if let Some(usage) = ev.get("usage") {
            spread_into(&mut next, usage);
        }
        self.usage = Value::Object(next);
    }

    /// `plan_usage`: the subscription type ref and the panel's data, fresh.
    pub(crate) fn on_plan_usage(&mut self, ev: &JsObject) {
        self.subscription_type = ev.get("subscriptionType").cloned().unwrap_or(Value::Null);
        let mut next = Map::new();
        // `undefined` fields stay out (the snapshot drops them anyway).
        let mut put = |key: &str, v: Option<&Value>| {
            if let Some(v) = v {
                next.insert(key.to_owned(), v.clone());
            }
        };
        put("subscriptionType", ev.get("subscriptionType"));
        put("rateLimitsAvailable", ev.get("rateLimitsAvailable"));
        put(
            "rateLimits",
            Some(ev.get("rateLimits").unwrap_or(&Value::Null)),
        );
        for key in ["modelScoped", "spendLimit", "extraUsage"] {
            let v = ev.get(key);
            if truthy(v) {
                put(key, v);
            }
        }
        put("fetchedAt", ev.get("fetchedAt"));
        put("stale", Some(&Value::Bool(false)));
        self.plan_usage = Value::Object(next);
    }

    /// `plan_usage_unavailable`: what the panel shows is last-known.
    pub(crate) fn on_plan_usage_unavailable(&mut self) {
        if let Value::Object(prev) = &mut self.plan_usage {
            prev.insert("stale".into(), Value::Bool(true));
        }
    }

    /// `effort_applied`: the level the SDK applied (`null`: the model
    /// takes no effort), which may settle a waiting pick.
    pub(crate) fn on_effort_applied(&mut self, ev: &JsObject) {
        let applied = ev.get("effort");
        self.applied_effort = applied.cloned();
        if self.effort_wait.in_force.is_some() {
            let next = effort_applied(&self.effort_wait, applied);
            self.effort_change_waits = next.waits;
            self.effort_wait = next;
        }
    }

    /// `model_changed`: the pill, plus the chat-command / auto-fallback,
    /// fast-mode capability and auto-mode-off notices.
    pub(crate) fn on_model_changed(&mut self, ev: &JsObject, cx: &mut Cx<'_>) {
        let model = ev.get("model");
        self.model = model.cloned().unwrap_or(Value::Null);
        let has_model = truthy(model);
        let source = as_str(ev.get("source"));
        let reason = match source {
            Some("chat_command") if has_model => Some("chat_command"),
            Some("auto") if has_model => Some("auto"),
            _ => None,
        };
        match reason {
            Some("chat_command") => {
                // CC 2.1.316 (use-session.ts:2602): each server-minted
                // warning id shows at most once, and a replayed switch
                // never brings the warning back. An id already handled
                // leaves the notice as it is.
                let warning_id = ev.get("unrecognizedModelWarningId");
                let handled = truthy(warning_id)
                    && warning_key(warning_id)
                        .is_some_and(|k| self.handled_unknown_model_warning_ids.contains(&k));
                if !handled {
                    if truthy(warning_id)
                        && let Some(k) = warning_key(warning_id)
                    {
                        self.handled_unknown_model_warning_ids.insert(k);
                    }
                    let warning = ev
                        .get("unrecognizedModelWarning")
                        .filter(|w| !self.replaying && truthy(Some(w)));
                    let mut notice = json!({
                        "uuid": cx.env.random_uuid(),
                        "model": model,
                        "reason": "chat_command",
                    });
                    if let Some(w) = warning {
                        notice["unrecognizedModelWarning"] = w.clone();
                    }
                    self.chat_command_model_notice = notice;
                }
            }
            Some(reason) => {
                self.chat_command_model_notice = json!({
                    "uuid": cx.env.random_uuid(),
                    "model": model,
                    "reason": reason,
                });
            }
            None => {
                // CC 2.1.316 (use-session.ts:2611): a switch from anywhere
                // else to another model makes the notice (and its warning)
                // stale; the same model leaves it up.
                let next = model.unwrap_or(&Value::Null);
                if truthy(Some(&self.chat_command_model_notice))
                    && !strict_eq(self.chat_command_model_notice.get("model"), Some(next))
                {
                    self.chat_command_model_notice = Value::Null;
                }
            }
        }
        // CC 2.1.341: the new model can't run fast mode, so it is off now,
        // not at the next result.
        if ev.get("fastModeNowSupported") == Some(&Value::Bool(false)) {
            self.fast_mode = false;
        }
        if let Some(now_supported) = ev.get("fastModeNowSupported")
            && has_model
        {
            self.fast_mode_notice = json!({
                "uuid": cx.env.random_uuid(),
                "kind": "model-switch",
                "model": model,
                "nowSupported": now_supported,
            });
        }
        let off_for = ev.get("autoModeOffFor");
        if truthy(off_for) && !self.replaying {
            self.auto_mode_off_notice = json!({
                "uuid": cx.env.random_uuid(),
                "model": off_for,
            });
        }
    }

    /// `advisor_disabled_on_model_change`: the advisor is cleared, with a
    /// toast to turn it back on.
    pub(crate) fn on_advisor_disabled(&mut self, ev: &JsObject, cx: &mut Cx<'_>) {
        self.advisor_model = None;
        let mut notice = Map::new();
        notice.insert("uuid".into(), json!(cx.env.random_uuid()));
        for key in ["previousAdvisor", "newModel"] {
            if let Some(v) = ev.get(key) {
                notice.insert(key.into(), v.clone());
            }
        }
        self.advisor_disabled_notice = Value::Object(notice);
    }

    /// A status action's fetch settled.
    pub(crate) fn status_settled(
        &mut self,
        then: StatusThen,
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        let StatusThen::Model {
            attempted,
            chat_command,
            id,
        } = then
        else {
            return;
        };
        let FetchOutcome::Response { status, .. } = outcome else {
            // A network blip leaves the optimistic pick.
            return;
        };
        if outcome.ok() {
            if chat_command && let Some(m) = attempted.filter(|m| !m.is_empty()) {
                self.chat_command_warning(&m, &id, outcome, cx);
            }
            return;
        }
        // `await r.json().catch(() => ({}))`; a `null` body throws on
        // `body.model`, which the `try` swallows.
        let body = outcome.json().unwrap_or_else(|| json!({}));
        if body.is_null() {
            return;
        }
        let model = as_str(prop(Some(&body), "model"));
        self.model = model.map_or(Value::Null, |m| json!(m));
        let error = match prop(Some(&body), "error") {
            None | Some(Value::Null) => json!(format!("HTTP {status}")),
            Some(e) => e.clone(),
        };
        self.model_switch_notice = json!({
            "uuid": cx.env.random_uuid(),
            "attempted": attempted,
            "error": error,
        });
    }

    /// The accepted `/model` switch's unknown-model warning (CC 2.1.316,
    /// use-session.ts:6664): merged into the switch notice the broadcast
    /// raised, or raised here, unless the tab moved on or the broadcast
    /// handled the warning id.
    fn chat_command_warning(&mut self, m: &str, id: &str, outcome: &FetchOutcome, cx: &mut Cx<'_>) {
        // `await r.json().catch(() => ({}))`; a `null` body throws on the
        // read, which the `try` swallows.
        let body = outcome.json().unwrap_or_else(|| json!({}));
        if body.is_null() || self.session_ref().as_deref() != Some(id) {
            return;
        }
        let Some(warning) = as_str(prop(Some(&body), "unrecognizedModelWarning"))
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
        else {
            return;
        };
        let warning_id = prop(Some(&body), "unrecognizedModelWarningId");
        let key = truthy(warning_id)
            .then(|| warning_key(warning_id))
            .flatten();
        if truthy(warning_id)
            && key
                .as_ref()
                .is_some_and(|k| self.handled_unknown_model_warning_ids.contains(k))
        {
            return;
        }
        if let Some(k) = key {
            self.handled_unknown_model_warning_ids.insert(k);
        }
        let prev = &self.chat_command_model_notice;
        if truthy(Some(prev))
            && prev.get("reason") == Some(&json!("chat_command"))
            && prev.get("model") == Some(&json!(m))
        {
            self.chat_command_model_notice["unrecognizedModelWarning"] = json!(warning);
        } else {
            self.chat_command_model_notice = json!({
                "uuid": cx.env.random_uuid(),
                "model": m,
                "reason": "chat_command",
                "unrecognizedModelWarning": warning,
            });
        }
    }

    /// `fastDeprecationShownRef.current`: the fast-mode panel shows the
    /// client's own Opus 4.8 deprecation notice (CC 2.1.316).
    pub(crate) fn fast_deprecation_shown(&self) -> bool {
        self.fast_mode_notice.get("kind") == Some(&json!("deprecation"))
    }

    // ----------------------------------------------------------- actions

    /// `setModel(m, source = "picker")`: mirror the pick, then ask the
    /// server; a rejection (409 + the current model) reverts it.
    pub fn set_model(
        &mut self,
        m: Option<&str>,
        source: Option<&str>,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            // U23b: so is a model pick.
            if self.resting_id.is_some() {
                let then = crate::lifecycle::WakeThen::Model {
                    m: m.map(str::to_owned),
                    source: source.map(str::to_owned),
                };
                self.wake(then, &mut cx);
            }
            return cx.out;
        };
        self.set_model_to(id, m, source, &mut cx);
        cx.out
    }

    /// `setModel`'s body once it has its session `id`.
    pub(crate) fn set_model_to(
        &mut self,
        id: String,
        m: Option<&str>,
        source: Option<&str>,
        cx: &mut Cx<'_>,
    ) {
        self.model = m.map_or(Value::Null, |m| json!(m));
        let source = source.unwrap_or("picker");
        let body = json!({ "model": m, "source": source });
        let then = StatusThen::Model {
            attempted: m.map(str::to_owned),
            chat_command: source == "chat_command",
            id: id.clone(),
        };
        self.post_status(cx, &id, "model", &body, then);
    }

    /// `nextEffortWait(level)`: what picking `level` now would do to the
    /// "may wait" note (`setEffort`, and U01n's `effortChangeWouldWait`).
    pub(crate) fn next_effort_wait(&self, level: &str) -> EffortWaitState {
        // `appliedEffortRef.current ?? effortRef.current`.
        let shown = match &self.applied_effort {
            Some(v) if !v.is_null() => v,
            _ => &self.effort,
        };
        let shown_before = wire_str(Some(shown));
        effort_picked(
            &self.effort_wait,
            EffortPick {
                pending: self.pending,
                picked: level,
                shown_before: &shown_before,
                no_effort_param: matches!(self.applied_effort, Some(Value::Null)),
            },
        )
    }

    /// `setEffort(level, opts)`: note a mid-turn pick on the pill
    /// (`effortChangeWaits`), mirror it, drop the applied level and POST it
    /// with the current ultracode state.
    pub fn set_effort(
        &mut self,
        level: &str,
        session_only: bool,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            // U23b: and an effort change.
            if self.resting_id.is_some() {
                let then = crate::lifecycle::WakeThen::Effort {
                    level: level.to_owned(),
                    session_only,
                };
                self.wake(then, &mut cx);
            }
            return cx.out;
        };
        self.set_effort_to(id, level, session_only, &mut cx);
        cx.out
    }

    /// `setEffort`'s body once it has its session `id`.
    pub(crate) fn set_effort_to(
        &mut self,
        id: String,
        level: &str,
        session_only: bool,
        cx: &mut Cx<'_>,
    ) {
        let next = self.next_effort_wait(level);
        self.effort_change_waits = next.waits;
        self.effort_wait = next;
        self.effort = json!(level);
        self.applied_effort = None;
        let mut body = json!({ "level": level, "ultracode": self.ultracode });
        if session_only {
            body["sessionOnly"] = json!(true);
        }
        self.post_status(cx, &id, "effort", &body, StatusThen::Ignore);
    }

    /// `setUltracode(enabled)`; the effort mirror is left alone.
    pub fn set_ultracode(&mut self, enabled: bool, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            return cx.out;
        };
        self.ultracode = enabled;
        let body = json!({ "enabled": enabled });
        self.post_status(&mut cx, &id, "ultracode", &body, StatusThen::Ignore);
        cx.out
    }

    /// `setFast(enabled)`: [`ChatState::set_fast_with_model`] with the live
    /// model.
    pub fn set_fast(&mut self, enabled: bool, env: &mut dyn ClientEnv) -> Vec<Effect> {
        self.set_fast_with_model(enabled, None, env)
    }

    /// `setFast(enabled, model?)`. Turning fast mode on with Opus 4.8
    /// (`model`, the picker's resolved id, else the live model) raises the
    /// engine's deprecation notice in the fast-mode panel (CC 2.1.316,
    /// use-session.ts:6797).
    pub fn set_fast_with_model(
        &mut self,
        enabled: bool,
        model: Option<&str>,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            return cx.out;
        };
        self.fast_mode = enabled;
        self.fast_awaiting_engine = true;
        if enabled {
            let model = model.or_else(|| self.model.as_str());
            let now = cx.env.now_ms();
            if let Some(text) = crate::shared::opus48_fast_deprecation_text(model, now) {
                self.fast_mode_notice = json!({
                    "uuid": cx.env.random_uuid(),
                    "kind": "deprecation",
                    "text": text,
                });
            }
        }
        let body = json!({ "enabled": enabled });
        self.post_status(&mut cx, &id, "fast", &body, StatusThen::Ignore);
        cx.out
    }

    /// Whether to offer the advisor: the session's server says, else the
    /// date does.
    pub fn advisor_offered(&self) -> bool {
        self.advisor_available
            .unwrap_or_else(claudius_core::advisor::offered_here)
    }

    /// `setAdvisorModel(model)`: `null` clears the per-session override.
    pub fn set_advisor_model(
        &mut self,
        model: Option<&str>,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            return cx.out;
        };
        self.advisor_model = model.map(str::to_owned);
        let body = json!({ "model": model });
        self.post_status(&mut cx, &id, "advisor", &body, StatusThen::Ignore);
        cx.out
    }

    /// `reEnableAdvisor(advisorModel)`: the advisor route again, with the
    /// auto-disabled toast cleared.
    pub fn re_enable_advisor(&mut self, model: &str, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            return cx.out;
        };
        self.advisor_model = Some(model.to_owned());
        self.advisor_disabled_notice = Value::Null;
        let body = json!({ "model": model });
        self.post_status(&mut cx, &id, "advisor", &body, StatusThen::Ignore);
        cx.out
    }

    /// `setAgent(name)`: mirror the badge; the server's `agent_changed`
    /// syncs the other tabs. `null` resets to the default agent.
    pub fn set_agent(&mut self, name: Option<&str>, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_id() else {
            return cx.out;
        };
        self.main_agent = Some(name.map_or(Value::Null, |n| json!(n)));
        let body = json!({ "agent": name });
        self.post_status(&mut cx, &id, "agent", &body, StatusThen::Ignore);
        cx.out
    }

    // ---------------------------------------------------------- dismiss*

    /// `dismissFeedback()`.
    pub fn dismiss_feedback(&mut self) {
        self.feedback_survey = None;
    }

    /// `dismissOpusOverloadNudge()`.
    pub fn dismiss_opus_overload_nudge(&mut self) {
        self.opus_overload_nudge = None;
    }

    /// `dismissLongContextCreditsNudge()`.
    pub fn dismiss_long_context_credits_nudge(&mut self) {
        self.long_context_credits_nudge = None;
    }

    /// `dismissAuthFailedNudge()`.
    pub fn dismiss_auth_failed_nudge(&mut self) {
        self.auth_failed_nudge = None;
    }

    /// `dismissTokenExpiringNudge()`.
    pub fn dismiss_token_expiring_nudge(&mut self) {
        self.token_expiring_nudge = None;
    }

    /// `dismissFastModeNotice()`.
    pub fn dismiss_fast_mode_notice(&mut self) {
        self.fast_mode_notice = Value::Null;
    }

    /// `dismissChatCommandModelNotice()`.
    pub fn dismiss_chat_command_model_notice(&mut self) {
        self.chat_command_model_notice = Value::Null;
    }

    /// `dismissModelSwitchNotice()`.
    pub fn dismiss_model_switch_notice(&mut self) {
        self.model_switch_notice = Value::Null;
    }

    /// `dismissAdvisorDisabledNotice()`.
    pub fn dismiss_advisor_disabled_notice(&mut self) {
        self.advisor_disabled_notice = Value::Null;
    }

    /// `dismissAutoModeOffNotice()`.
    pub fn dismiss_auto_mode_off_notice(&mut self) {
        self.auto_mode_off_notice = Value::Null;
    }

    /// `dismissModeChangeRefusedNotice()` (CC 2.1.314).
    pub fn dismiss_mode_change_refused_notice(&mut self) {
        self.mode_change_refused_notice = Value::Null;
    }
}

/// A server-minted warning id as a `Set` key: a primitive by its JSON text
/// (so `5` and `"5"` stay apart); an object or array is a fresh reference
/// that no `has` ever finds, so none.
pub(crate) fn warning_key(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Object(_) | Value::Array(_) => None,
        v => Some(claudius_core::js_string::stringify(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedEnv;
    use crate::effort_wait::NO_EFFORT_WAIT;

    fn bound() -> ChatState {
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("sess-1".into());
        s
    }

    #[test]
    fn actions_need_a_bound_session() {
        let mut env = FixedEnv::new(1.0);
        for id in [None, Some(String::new())] {
            let mut s = ChatState::new("tab-1");
            s.session_id = id;
            let before = s.clone();
            assert!(s.set_model(Some("m"), None, &mut env).is_empty());
            assert!(s.set_effort("low", true, &mut env).is_empty());
            assert!(s.set_ultracode(true, &mut env).is_empty());
            assert!(s.set_fast(true, &mut env).is_empty());
            assert!(
                s.set_fast_with_model(true, Some("claude-opus-4-8"), &mut env)
                    .is_empty()
            );
            assert!(s.set_advisor_model(Some("m"), &mut env).is_empty());
            assert!(s.re_enable_advisor("m", &mut env).is_empty());
            assert_eq!(s, before);
        }
    }

    #[test]
    fn a_pick_on_a_model_without_effort_never_waits() {
        // `appliedEffort === null` (no effort parameter), mid-turn.
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        s.pending = true;
        s.applied_effort = Some(Value::Null);
        s.set_effort("low", false, &mut env);
        assert_eq!(s.effort_wait, NO_EFFORT_WAIT);
        assert!(!s.effort_change_waits);
        assert_eq!(s.applied_effort, None);
    }

    #[test]
    fn a_mid_turn_pick_waits_on_the_applied_level() {
        // The pill showed the applied level, not the pick.
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        s.pending = true;
        s.effort = json!("low");
        s.applied_effort = Some(json!("high"));
        s.set_effort("high", false, &mut env);
        assert_eq!(s.effort_wait.in_force.as_deref(), Some("high"));
        assert!(!s.effort_change_waits);
        s.set_effort("low", false, &mut env);
        assert_eq!(s.effort_wait.in_force.as_deref(), Some("high"));
        assert!(s.effort_change_waits);
        assert_eq!(s.effort, json!("low"));
    }

    #[test]
    fn a_chat_command_warning_needs_the_same_session_and_a_new_id() {
        let mut env = FixedEnv::new(1.0);
        let ok = |body: &str| FetchOutcome::Response {
            status: 200,
            body: body.into(),
        };
        let fetch_id = |fx: &[Effect]| match fx {
            [Effect::Fetch(r)] => r.id,
            other => panic!("{other:?}"),
        };
        let warned = r#"{"unrecognizedModelWarning":"w","unrecognizedModelWarningId":"i"}"#;
        // The tab moved to another session before the reply.
        let mut s = bound();
        let id = fetch_id(&s.set_model(Some("m"), Some("chat_command"), &mut env));
        s.session_id = Some("sess-2".into());
        s.fetch_settled(id, ok(warned), &mut env);
        assert_eq!(s.chat_command_model_notice, Value::Null);
        assert!(s.handled_unknown_model_warning_ids.is_empty());
        // The same session: raised once, then the id is handled.
        let mut s = bound();
        let id = fetch_id(&s.set_model(Some("m"), Some("chat_command"), &mut env));
        s.fetch_settled(id, ok(warned), &mut env);
        assert_eq!(
            s.chat_command_model_notice["unrecognizedModelWarning"],
            json!("w")
        );
        s.dismiss_chat_command_model_notice();
        let id = fetch_id(&s.set_model(Some("m"), Some("chat_command"), &mut env));
        s.fetch_settled(id, ok(warned), &mut env);
        assert_eq!(s.chat_command_model_notice, Value::Null);
    }

    #[test]
    fn warning_ids_key_primitives_apart_and_never_objects() {
        assert_eq!(warning_key(Some(&json!(5))), Some("5".into()));
        assert_eq!(warning_key(Some(&json!("5"))), Some("\"5\"".into()));
        assert_eq!(warning_key(Some(&json!({ "id": 1 }))), None);
        assert_eq!(warning_key(Some(&json!([1]))), None);
        assert_eq!(warning_key(None), None);
    }

    #[test]
    fn re_enabling_the_advisor_clears_its_notice() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        s.advisor_disabled_notice = json!({ "uuid": "u" });
        let fx = s.re_enable_advisor("claude-opus-4-5", &mut env);
        assert_eq!(s.advisor_disabled_notice, Value::Null);
        assert_eq!(s.advisor_model.as_deref(), Some("claude-opus-4-5"));
        assert_eq!(fx.len(), 1);
    }
}
