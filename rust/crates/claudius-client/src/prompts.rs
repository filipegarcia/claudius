//! U01f: the interactive prompts the agent blocks on, and the user's
//! answers (`use-session.ts`'s prompt handlers and actions).
//!
//! Events: `permission_request`, `ask_user_question` and
//! `mcp_elicitation_request` each queue the whole event in its FIFO (the UI
//! shows the head), unless this tab already saw that request leave;
//! `prompt_settled` drops one and remembers it left; `plan_approval_request`
//! replaces the single pending plan. The `/pending-prompts` merge after a
//! replay is `apply.rs`'s (`replay_done`).
//!
//! Actions: `resolvePermission`, `resolveElicitation`, `submitAskAnswer`,
//! `resolvePlan` and `setPermissionMode`. Each changes the state first
//! (drop the prompt and remember it left, close the plan, show the new
//! mode), then POSTs. An answer that doesn't get through brings its prompt
//! back with [`ANSWER_FAILED`] (GF188; the TS reads no reply), unless the
//! prompt was settled meanwhile. Only `resolvePermission` has no `.catch`, so
//! its fetch failing is an [`Effect::UnhandledRejection`] too.
//!
//! The queues key on `requestId` through U01b's [`prompt_queue`]
//! ([`Keyed`]): one that isn't a string reads as `""`, as the crate reads
//! the other SDK ids the TS types as strings. The TS compares them with
//! `===` and its `Set`, so two odd ids of different types, or two object
//! ids, collide here and not there. The server always sends a UUID string.
//!
//! [`prompt_queue`]: crate::prompt_queue

use serde_json::{Map, Value, json};

use crate::ClientEnv;
use crate::apply::Cx;
use crate::effect::{Action, Effect, FetchOutcome};
use crate::event::{Field, JsObject, PlanApprovalRequestEvent, PromptSettledEvent};
use crate::prompt_queue::{Keyed, drop_prompt, enqueue_prompt};
use crate::state::{ChatState, Prompt, Then};
use crate::text::{prop, truthy};

/// Which FIFO a prompt lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    /// `pendingPermissions` (`permission_request`).
    Permission,
    /// `pendingAsks` (`ask_user_question`).
    Ask,
    /// `pendingElicitations` (`mcp_elicitation_request`).
    Elicitation,
}

/// The key a prompt gets when it comes back: why its answer isn't there.
pub const ANSWER_FAILED: &str = "answerFailed";

/// An answer on its way.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Answer {
    session: String,
    request_id: String,
    /// The prompt it is for (`None`: the plan) as it was shown, until
    /// something else settles it.
    back: Option<(Option<PromptKind>, Value)>,
}

/// Why an answer didn't get through. `None` when it did, or when nothing
/// waits for it any more: the server says so with a 404, or a 200 that
/// calls it stale.
fn answer_error(outcome: &FetchOutcome) -> Option<String> {
    let why = match outcome {
        _ if outcome.ok() => return None,
        FetchOutcome::Failed(_) => "Claudius couldn't be reached".to_owned(),
        FetchOutcome::Response { status, .. } => {
            let body = outcome.json();
            let error = prop(body.as_ref(), "error").and_then(Value::as_str);
            let error = error.filter(|e| !e.is_empty());
            // Another 404 is for the session, not for the prompt.
            if *status == 404 && error.is_some_and(|e| e.starts_with("no pending ")) {
                return None;
            }
            error.map_or_else(|| format!("HTTP {status}"), str::to_owned)
        }
    };
    Some(format!(
        "Your answer may not have reached Claude ({why}). Please answer again."
    ))
}

/// The queue key of a `requestId` as sent: the string, or `""`.
fn key(id: Option<&Value>) -> &str {
    id.and_then(Value::as_str).unwrap_or_default()
}

/// A queued prompt as the server sent it (U01m's [`Prompt`], keyed the
/// same way as [`key`]).
fn queued(ev: Value) -> Prompt {
    Prompt(ev)
}

fn entered_plan(error: Option<String>) -> Effect {
    Effect::ActionResolved {
        action: Action::EnterPlan,
        outcome: match error {
            None => json!({ "ok": true }),
            Some(e) => json!({ "ok": false, "error": e }),
        },
    }
}

/// `{ requestId, <key>: value }` as `JSON.stringify` writes it.
fn body(request_id: Field, key: &str, value: &Value) -> String {
    let mut m = Map::new();
    if let Some(id) = request_id {
        m.insert("requestId".into(), id);
    }
    m.insert(key.into(), value.clone());
    claudius_core::js_string::stringify(&Value::Object(m))
}

impl ChatState {
    fn prompt_queue(&mut self, kind: PromptKind) -> &mut Vec<Prompt> {
        match kind {
            PromptKind::Permission => &mut self.pending_permissions,
            PromptKind::Ask => &mut self.pending_asks,
            PromptKind::Elicitation => &mut self.pending_elicitations,
        }
    }

    /// `promptGoneRef.current.has(id)`.
    fn prompt_is_gone(&self, id: &str) -> bool {
        self.prompt_gone.contains(id)
    }

    /// `promptGoneRef.current.add(id)`.
    fn mark_prompt_gone(&mut self, id: &str) {
        self.prompt_gone.insert(id.to_owned());
    }

    /// `sessionIdRef.current`, when truthy (`if (!id) return`).
    fn bound_session(&self) -> Option<String> {
        self.bound_id()
    }

    // ---------------------------------------------------------- events

    /// `permission_request` / `ask_user_question` /
    /// `mcp_elicitation_request`: queue the prompt (a re-emit of one already
    /// queued replaces it in place), unless it already left this tab: a
    /// subscribe re-emit can race the answer's POST.
    pub(crate) fn on_prompt(&mut self, kind: PromptKind, ev: JsObject) {
        let item = queued(Value::Object(ev));
        if self.prompt_is_gone(item.request_id()) {
            return;
        }
        enqueue_prompt(self.prompt_queue(kind), item);
    }

    /// `prompt_settled`: answered in another tab, aborted, or drained.
    /// `"plan"` closes the plan with that id; any other `kind` than
    /// `"permission"` or `"ask"` is an elicitation.
    pub(crate) fn on_prompt_settled(&mut self, e: PromptSettledEvent) {
        let id = key(e.request_id.as_ref());
        self.mark_prompt_gone(id);
        self.forget_answered(Some(id));
        if e.kind.as_ref().and_then(Value::as_str) == Some("plan") {
            if self.pending_plan_id() == Some(id) {
                self.pending_plan = Value::Null;
            }
            return;
        }
        let kind = match e.kind.as_ref().and_then(Value::as_str) {
            Some("permission") => PromptKind::Permission,
            Some("ask") => PromptKind::Ask,
            _ => PromptKind::Elicitation,
        };
        drop_prompt(self.prompt_queue(kind), id);
    }

    /// `plan_approval_request`: `{ requestId, toolUseId, plan }` as sent
    /// (a missing one left out), plus `raw` when truthy, replacing any plan
    /// shown. One that was settled already isn't brought back.
    pub(crate) fn on_plan_request(&mut self, e: PlanApprovalRequestEvent) {
        let id = key(e.request_id.as_ref());
        if !id.is_empty() && self.prompt_is_gone(id) {
            return;
        }
        let mut next = Map::new();
        for (k, v) in [
            ("requestId", e.request_id),
            ("toolUseId", e.tool_use_id),
            ("plan", e.plan),
        ] {
            if let Some(v) = v {
                next.insert(k.into(), v);
            }
        }
        if let Some(raw) = e.raw.filter(|r| truthy(Some(r))) {
            next.insert("raw".into(), raw);
        }
        if let Some(agent) = e.agent_id.filter(|a| truthy(Some(a))) {
            next.insert("agentId".into(), agent);
        }
        self.pending_plan = Value::Object(next);
    }

    /// The `requestId` of the plan shown.
    pub fn pending_plan_id(&self) -> Option<&str> {
        self.pending_plan
            .as_object()
            .map(|p| key(p.get("requestId")))
    }

    /// `/pending-prompts`' `plans`: the plan shown when it was asked for
    /// (`asked`) closes when the server no longer waits for it.
    pub(crate) fn merge_pending_plans(&mut self, plans: &[Value], asked: Option<&str>) {
        let waits = |id: &str| plans.iter().any(|p| key(p.get("requestId")) == id);
        if let Some(asked) = asked
            && self.pending_plan_id() == Some(asked)
            && !waits(asked)
        {
            self.mark_prompt_gone(asked);
            self.pending_plan = Value::Null;
        }
    }

    // ---------------------------------------------------------- actions

    /// `resolvePermission(requestId, decision)`: drop the prompt (the next
    /// queued one shows) and POST `/permission`. No `.catch`.
    pub fn resolve_permission(
        &mut self,
        request_id: &str,
        decision: &Value,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        self.answer_prompt(
            PromptKind::Permission,
            request_id,
            ("permission", "decision", decision),
            true,
            env,
        )
    }

    /// `resolveElicitation(requestId, decision)`: POST `/elicitation`.
    pub fn resolve_elicitation(
        &mut self,
        request_id: &str,
        decision: &Value,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        self.answer_prompt(
            PromptKind::Elicitation,
            request_id,
            ("elicitation", "decision", decision),
            false,
            env,
        )
    }

    /// `submitAskAnswer(requestId, answers)`: POST `/ask-answer`.
    pub fn submit_ask_answer(
        &mut self,
        request_id: &str,
        answers: &Value,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        self.answer_prompt(
            PromptKind::Ask,
            request_id,
            ("ask-answer", "answers", answers),
            false,
            env,
        )
    }

    fn answer_prompt(
        &mut self,
        kind: PromptKind,
        request_id: &str,
        (path, field, value): (&str, &str, &Value),
        uncaught: bool,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_session() else {
            return cx.out;
        };
        let answer = self.take_prompt(id, kind, request_id);
        let body = body(Some(Value::String(request_id.to_owned())), field, value);
        self.post_answer(&mut cx, path, answer, body, uncaught);
        cx.out
    }

    /// Closes the card of `request_id`, whose answer goes to `session`.
    fn take_prompt(&mut self, session: String, kind: PromptKind, request_id: &str) -> Answer {
        self.mark_prompt_gone(request_id);
        let queue = self.prompt_queue(kind);
        let shown = queue.iter().find(|p| p.request_id() == request_id);
        let back = shown.map(|p| (Some(kind), p.0.clone()));
        drop_prompt(queue, request_id);
        Answer {
            session,
            request_id: request_id.to_owned(),
            back,
        }
    }

    /// The prompt `request_id` (`None`: every one) is settled, or not this
    /// chat's any more: an answer to it that fails doesn't bring it back.
    pub(crate) fn forget_answered(&mut self, request_id: Option<&str>) {
        for then in self.in_flight.values_mut() {
            if let Then::Answer {
                answer: Some(answer),
                ..
            }
            | Then::Mode {
                allow: Some(answer),
                ..
            } = then
                && request_id.is_none_or(|id| id == answer.request_id)
            {
                answer.back = None;
            }
        }
    }

    /// Shows the prompt of `answer` again, with `why`. It comes behind the
    /// card of its kind that is up, which may have been filled in by now.
    fn bring_back(&mut self, answer: Answer, why: String) {
        let Some((kind, mut prompt)) = answer.back else {
            return;
        };
        if self.session_ref().as_deref() != Some(answer.session.as_str()) {
            return;
        }
        if let Some(prompt) = prompt.as_object_mut() {
            prompt.insert(ANSWER_FAILED.into(), why.into());
        }
        let Some(kind) = kind else {
            if self.pending_plan.is_null() {
                self.prompt_gone.shift_remove(&answer.request_id);
                self.pending_plan = prompt;
            }
            return;
        };
        self.prompt_gone.shift_remove(&answer.request_id);
        let prompt = Prompt(prompt);
        let docked = prompt.non_blocking();
        let queue = self.prompt_queue(kind);
        if queue.iter().any(|p| p.request_id() == answer.request_id) {
            enqueue_prompt(queue, prompt);
            return;
        }
        let up = queue.iter().position(|p| p.non_blocking() == docked);
        queue.insert(up.map_or(queue.len(), |at| at + 1), prompt);
    }

    /// `resolvePlan(decision)`: close the plan now and POST `/plan` with
    /// its `requestId`; nothing pending means it was already resolved.
    pub fn resolve_plan(&mut self, decision: &Value, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_session() else {
            return cx.out;
        };
        let pending = std::mem::take(&mut self.pending_plan);
        if pending.is_null() {
            return cx.out;
        }
        let request_id = pending.get("requestId").cloned();
        let answer = Answer {
            session: id,
            request_id: key(request_id.as_ref()).to_owned(),
            back: Some((None, pending)),
        };
        let body = body(request_id, "decision", decision);
        self.post_answer(&mut cx, "plan", answer, body, false);
        cx.out
    }

    /// [`Self::resolve_plan`] for the plan whose card was answered. Nothing
    /// when another plan, or none, is up by now.
    pub fn resolve_plan_request(
        &mut self,
        request_id: &str,
        decision: &Value,
        env: &mut dyn ClientEnv,
    ) -> Vec<Effect> {
        if self.pending_plan_id() != Some(request_id) {
            return Vec::new();
        }
        self.resolve_plan(decision, env)
    }

    /// A permission card's "switch to auto mode": the mode, then, once that
    /// has settled either way, the request allowed once. The card closes at
    /// once. The mode changes only while the request still waits, here and
    /// on the server (`ifPending`).
    pub fn allow_in_auto_mode(&mut self, request_id: &str, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let waits = |p: &Prompt| p.request_id() == request_id;
        let Some(id) = self.bound_session() else {
            return Vec::new();
        };
        if !self.pending_permissions.iter().any(waits) {
            return Vec::new();
        }
        let answer = self.take_prompt(id.clone(), PromptKind::Permission, request_id);
        let mut cx = Cx::new(env);
        self.post_mode(id, "auto", Some(answer), false, &mut cx);
        cx.out
    }

    /// Allows the request of `answer` once, whichever session is bound now.
    pub(crate) fn allow_once(&mut self, answer: Answer, cx: &mut Cx<'_>) {
        let decision = json!({ "kind": "allow_once" });
        let request_id = Value::String(answer.request_id.clone());
        let body = body(Some(request_id), "decision", &decision);
        self.post_answer(cx, "permission", answer, body, true);
    }

    /// Whether a card's answer still waits for its mode: an unmounted
    /// machine is kept until it is sent.
    pub fn owes_answer(&self) -> bool {
        self.in_flight
            .values()
            .any(|t| matches!(t, Then::Mode { allow: Some(_), .. }))
    }

    /// `setPermissionMode(mode)`: show the mode now, drop a refusal notice
    /// and POST `/mode`. A POST that fails brings the mode before it back,
    /// with a notice, unless the server said the mode since. A refused switch (409, CC
    /// 2.1.314) shows the mode the session stayed in, with a notice.
    pub fn set_permission_mode(&mut self, mode: &str, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        let Some(id) = self.bound_session() else {
            // U23b: a mode change is an act: wake a resting tab first.
            if self.resting_id.is_some() {
                let then = crate::lifecycle::WakeThen::PermissionMode(mode.to_owned());
                self.wake(then, &mut cx);
            }
            return cx.out;
        };
        self.set_permission_mode_to(id, mode, &mut cx);
        cx.out
    }

    /// Turns plan mode on for a message that must run in it. Resolves as
    /// [`Action::EnterPlan`]: `{ ok: true }` once the session is in plan
    /// mode, else `{ ok: false, error }`.
    pub fn enter_plan_mode(&mut self, env: &mut dyn ClientEnv) -> Vec<Effect> {
        let mut cx = Cx::new(env);
        if let Some(id) = self.bound_session() {
            self.enter_plan_mode_on(id, &mut cx);
        } else if !self.wake(crate::lifecycle::WakeThen::EnterPlan, &mut cx) {
            cx.out.push(entered_plan(Some("no session".into())));
        }
        cx.out
    }

    pub(crate) fn enter_plan_mode_on(&mut self, id: String, cx: &mut Cx<'_>) {
        self.post_mode(id, "plan", None, true, cx);
    }

    /// `setPermissionMode`'s body once it has its session `id`.
    pub(crate) fn set_permission_mode_to(&mut self, id: String, mode: &str, cx: &mut Cx<'_>) {
        self.post_mode(id, mode, None, false, cx);
    }

    fn post_mode(
        &mut self,
        id: String,
        mode: &str,
        allow: Option<Answer>,
        for_plan: bool,
        cx: &mut Cx<'_>,
    ) {
        self.permission_mode_req += 1;
        let req = self.permission_mode_req;
        let mode_v = Value::String(mode.to_owned());
        // The last mode known to be the session's.
        let before = match self.permission_mode_before.take() {
            Some((_, before)) => before,
            None => self.permission_mode.clone(),
        };
        self.permission_mode_before = Some((req, before));
        self.permission_mode = Some(mode_v.clone());
        self.mode_change_refused_notice = Value::Null;
        let body = match &allow {
            None => body(None, "mode", &mode_v),
            Some(answer) => {
                let b = json!({ "mode": mode, "ifPending": answer.request_id });
                claudius_core::js_string::stringify(&b)
            }
        };
        self.fetch(
            cx,
            "POST",
            format!("/api/sessions/{id}/mode"),
            vec![("Content-Type", "application/json")],
            Some(body),
            Then::Mode {
                req,
                id: id.clone(),
                mode: mode.to_owned(),
                for_plan,
                allow,
            },
        );
    }

    /// The server said the session's mode: a pick that fails later doesn't
    /// bring an earlier one back.
    pub(crate) fn mode_is(&mut self, mode: Field) {
        self.permission_mode = mode;
        self.permission_mode_before = None;
    }

    /// [`Self::mode_settled`], then the answer [`Self::enter_plan_mode`]'s
    /// caller waits for.
    pub(crate) fn mode_answered(
        &mut self,
        (req, id, mode, for_plan): (u64, String, String, bool),
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        let here = self.session_ref().as_deref() == Some(id.as_str());
        let error = match outcome {
            FetchOutcome::Failed(e) => Some(format!("couldn't reach Claudius ({e})")),
            FetchOutcome::Response { status, .. } if outcome.ok() => {
                let body = outcome.json();
                let now = prop(body.as_ref(), "mode").and_then(Value::as_str);
                let other = now.filter(|now| *now != mode);
                other.map(|now| format!("the session is in {now} mode (HTTP {status})"))
            }
            FetchOutcome::Response { status, .. } => {
                let body = outcome.json();
                let reason = prop(prop(body.as_ref(), "refused"), "reason");
                let reason = reason.and_then(Value::as_str).filter(|r| !r.is_empty());
                Some(reason.map_or_else(|| format!("HTTP {status}"), str::to_owned))
            }
        };
        let latest = self.permission_mode_before.as_ref().map(|(r, _)| *r) == Some(req);
        let refused = matches!(outcome, FetchOutcome::Response { status: 409, .. });
        if here
            && latest
            && let Some((_, before)) = self.permission_mode_before.take()
            && !outcome.ok()
            && !refused
        {
            self.mode_change_refused_notice = json!({
                "uuid": cx.env.random_uuid(),
                "requested": mode,
                "mode": before.clone().unwrap_or(Value::Null),
                "reason": error.clone().unwrap_or_default(),
            });
            self.permission_mode = before;
        }
        if here
            && !latest
            && outcome.ok()
            && let Some((_, before)) = self.permission_mode_before.as_mut()
        {
            *before = Some(json!(mode));
        }
        self.mode_settled((req, id, mode), outcome, cx);
        if for_plan {
            let error = match here {
                true => error,
                false => Some("no session".into()),
            };
            cx.out.push(entered_plan(error));
        }
    }

    /// `setPermissionMode`'s POST settled (use-session.ts:6706-6727): a
    /// 409 whose body names the mode in use, or (SDK 0.3.332) an ok reply
    /// whose body says the engine `substituted` another mode, reverts the
    /// pill and raises the notice (`kind: "substituted"` for the latter),
    /// unless a newer pick superseded this one or the tab moved to another
    /// session.
    pub(crate) fn mode_settled(
        &mut self,
        (req, id, mode): (u64, String, String),
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        // `if (!res || (res.status !== 409 && !res.ok)) return;`
        let FetchOutcome::Response { status, .. } = outcome else {
            return;
        };
        let refused_status = *status == 409;
        if !refused_status && !(200..=299).contains(status) {
            return;
        }
        // `await res.json().catch(() => null)`, then `body?.mode`.
        let body = outcome.json();
        let body = body.as_ref();
        let current = prop(body, "mode");
        if !truthy(current)
            || req != self.permission_mode_req
            || self.session_ref().as_deref() != Some(id.as_str())
        {
            return;
        }
        let substituted = prop(body, "substituted");
        if !refused_status && !truthy(substituted) {
            return;
        }
        let current = current.cloned().unwrap_or(Value::Null);
        self.permission_mode = Some(current.clone());
        let refused = prop(body, "refused");
        // `a ?? b ?? mode`.
        let requested = [prop(refused, "requested"), prop(substituted, "requested")]
            .into_iter()
            .flatten()
            .find(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!(mode));
        let reason = match prop(refused, "reason") {
            None | Some(Value::Null) => json!(""),
            Some(v) => v.clone(),
        };
        let mut notice = Map::new();
        notice.insert("uuid".into(), json!(cx.env.random_uuid()));
        notice.insert("requested".into(), requested);
        notice.insert("mode".into(), current);
        notice.insert("reason".into(), reason);
        if !refused_status {
            notice.insert("kind".into(), json!("substituted"));
        }
        self.mode_change_refused_notice = Value::Object(notice);
    }

    fn post_answer(
        &mut self,
        cx: &mut Cx<'_>,
        path: &str,
        answer: Answer,
        body: String,
        uncaught: bool,
    ) {
        let url = format!("/api/sessions/{}/{path}", answer.session);
        self.fetch(
            cx,
            "POST",
            url,
            vec![("Content-Type", "application/json")],
            Some(body),
            Then::Answer {
                answer: Some(answer),
                uncaught,
            },
        );
    }

    /// An answer's POST settled: one that failed brings its prompt back.
    pub(crate) fn answer_settled(
        &mut self,
        answer: Option<Answer>,
        uncaught: bool,
        outcome: &FetchOutcome,
        cx: &mut Cx<'_>,
    ) {
        if let (true, FetchOutcome::Failed(error)) = (uncaught, outcome) {
            cx.out.push(Effect::UnhandledRejection {
                error: error.clone(),
            });
        }
        if let Some(answer) = answer
            && let Some(why) = answer_error(outcome)
        {
            self.bring_back(answer, why);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixedEnv;
    use crate::effect::FetchRequest;
    use serde_json::json;

    fn bound() -> ChatState {
        let mut s = ChatState::new("tab-1");
        s.session_id = Some("s1".into());
        s
    }

    fn obj(v: Value) -> JsObject {
        v.as_object().unwrap().clone()
    }

    fn ids<T: Keyed>(q: &[T]) -> Vec<&str> {
        q.iter().map(Keyed::request_id).collect()
    }

    fn only_fetch(fx: &[Effect]) -> &FetchRequest {
        let [Effect::Fetch(req)] = fx else {
            panic!("{fx:?}");
        };
        req
    }

    #[test]
    fn actions_need_a_truthy_session() {
        let mut env = FixedEnv::new(1.0);
        for session in [None, Some(String::new())] {
            let mut s = ChatState::new("tab-1");
            s.session_id = session;
            s.on_prompt(PromptKind::Ask, obj(json!({ "requestId": "a" })));
            s.pending_plan = json!({ "requestId": "p" });
            assert!(s.resolve_permission("a", &json!({}), &mut env).is_empty());
            assert!(s.resolve_elicitation("a", &json!({}), &mut env).is_empty());
            assert!(s.submit_ask_answer("a", &json!([]), &mut env).is_empty());
            assert!(s.resolve_plan(&json!({}), &mut env).is_empty());
            assert!(s.set_permission_mode("plan", &mut env).is_empty());
            assert_eq!(s.pending_asks.len(), 1);
            assert!(!s.prompt_is_gone("a"));
            assert_eq!(s.pending_plan, json!({ "requestId": "p" }));
            assert_eq!(s.permission_mode, Some(json!("default")));
        }
    }

    #[test]
    fn only_the_newest_mode_pick_on_the_same_session_shows_a_refusal() {
        let mut env = FixedEnv::new(1.0);
        let refused = || FetchOutcome::Response {
            status: 409,
            body: r#"{"mode":"default","refused":{"reason":"no"}}"#.into(),
        };
        // A newer pick superseded the first one before its 409 came back.
        let mut s = bound();
        let first = only_fetch(&s.set_permission_mode("plan", &mut env)).id;
        let second = only_fetch(&s.set_permission_mode("auto", &mut env)).id;
        assert!(s.fetch_settled(first, refused(), &mut env).is_empty());
        assert_eq!(s.permission_mode, Some(json!("auto")));
        assert_eq!(s.mode_change_refused_notice, Value::Null);
        s.fetch_settled(second, refused(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("default")));
        assert_eq!(
            s.mode_change_refused_notice["requested"],
            json!("auto"),
            "the pick that was refused"
        );
        assert_eq!(s.mode_change_refused_notice["reason"], json!("no"));
        // The tab moved to another session meanwhile.
        let mut s = bound();
        let id = only_fetch(&s.set_permission_mode("plan", &mut env)).id;
        s.session_id = Some("s2".into());
        s.fetch_settled(id, refused(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("plan")));
        assert_eq!(s.mode_change_refused_notice, Value::Null);
        // A failed POST is caught: no unhandled rejection.
        let mut s = bound();
        let id = only_fetch(&s.set_permission_mode("plan", &mut env)).id;
        let fx = s.fetch_settled(id, FetchOutcome::Failed("TypeError: x".into()), &mut env);
        assert!(fx.is_empty());
    }

    fn mode_ok(mode: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status: 200,
            body: format!(r#"{{"ok":true,"mode":"{mode}"}}"#),
        }
    }

    #[test]
    fn a_mode_that_didnt_get_through_isnt_shown() {
        let lost = || FetchOutcome::Failed("offline".into());
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        let first = only_fetch(&s.set_permission_mode("plan", &mut env)).id;
        let second = only_fetch(&s.set_permission_mode("auto", &mut env)).id;
        s.fetch_settled(first, lost(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("auto")));
        s.fetch_settled(second, lost(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("default")));
        assert_eq!(s.mode_change_refused_notice["requested"], json!("auto"));
        // The first one got through.
        let first = only_fetch(&s.set_permission_mode("plan", &mut env)).id;
        let second = only_fetch(&s.set_permission_mode("auto", &mut env)).id;
        s.fetch_settled(first, mode_ok("plan"), &mut env);
        s.fetch_settled(second, lost(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("plan")));
        // The answer was lost, but the server said the mode.
        let id = only_fetch(&s.set_permission_mode("auto", &mut env)).id;
        s.on_message(r#"{"type":"mode_changed","mode":"auto"}"#, &mut env);
        s.fetch_settled(id, lost(), &mut env);
        assert_eq!(s.permission_mode, Some(json!("auto")));
    }

    #[test]
    fn plan_mode_for_a_message_says_whether_it_is_on() {
        let mut env = FixedEnv::new(1.0);
        let refused = FetchOutcome::Response {
            status: 409,
            body: r#"{"ok":false,"mode":"default","refused":{"reason":"no"}}"#.into(),
        };
        for (outcome, ok) in [
            (mode_ok("plan"), true),
            (mode_ok("default"), false),
            (refused, false),
            (FetchOutcome::Failed("offline".into()), false),
        ] {
            let mut s = bound();
            let id = only_fetch(&s.enter_plan_mode(&mut env)).id;
            let fx = s.fetch_settled(id, outcome, &mut env);
            let [Effect::ActionResolved { action, outcome }] = fx.as_slice() else {
                panic!("{fx:?}");
            };
            assert_eq!(action, &Action::EnterPlan);
            assert_eq!(outcome["ok"], json!(ok), "{outcome}");
        }
        // No session to turn it on in.
        let fx = ChatState::new("tab-1").enter_plan_mode(&mut env);
        assert!(matches!(fx.as_slice(), [Effect::ActionResolved { .. }]));
    }

    #[test]
    fn an_answer_drops_only_its_prompt_and_keeps_it_gone() {
        let mut s = bound();
        let mut env = FixedEnv::new(1.0);
        for id in ["a", "b"] {
            s.on_prompt(PromptKind::Ask, obj(json!({ "requestId": id })));
        }
        let fx = s.submit_ask_answer("a", &json!([{ "label": "Yes" }]), &mut env);
        let req = only_fetch(&fx);
        assert_eq!(req.url, "/api/sessions/s1/ask-answer");
        assert_eq!(req.headers, vec![("Content-Type", "application/json")]);
        assert_eq!(
            req.body.as_deref(),
            Some(r#"{"requestId":"a","answers":[{"label":"Yes"}]}"#)
        );
        assert_eq!(ids(&s.pending_asks), ["b"]);
        // A subscribe re-emit doesn't bring it back.
        s.on_prompt(PromptKind::Ask, obj(json!({ "requestId": "a" })));
        assert_eq!(ids(&s.pending_asks), ["b"]);
        let id = req.id;
        assert!(
            s.fetch_settled(id, reply(200, json!({})), &mut env)
                .is_empty()
        );
        assert_eq!(ids(&s.pending_asks), ["b"]);
    }

    fn reply(status: u16, body: Value) -> FetchOutcome {
        FetchOutcome::Response {
            status,
            body: body.to_string(),
        }
    }

    /// GF188: each kind of prompt whose answer didn't get through is back,
    /// with the reason, and takes an answer again.
    #[test]
    fn a_failed_answer_brings_its_prompt_back() {
        type Ask = fn(&mut ChatState, &str, &mut FixedEnv) -> Vec<Effect>;
        type Shown = fn(&ChatState) -> Vec<Value>;
        fn queue(q: &[Prompt]) -> Vec<Value> {
            q.iter().map(|p| p.0.clone()).collect()
        }
        let kinds: [(&str, Ask, Shown); 5] = [
            (
                "permission_request",
                |s, id, env| s.resolve_permission(id, &json!({"kind": "allow_once"}), env),
                |s| queue(&s.pending_permissions),
            ),
            // The mode goes out first, and its reply brings the answer.
            (
                "permission_request",
                |s, id, env| {
                    let mode = only_fetch(&s.allow_in_auto_mode(id, env)).id;
                    assert!(s.pending_permissions.is_empty());
                    s.fetch_settled(mode, reply(200, json!({"ok": true, "mode": "auto"})), env)
                },
                |s| queue(&s.pending_permissions),
            ),
            (
                "ask_user_question",
                |s, id, env| s.submit_ask_answer(id, &json!([]), env),
                |s| queue(&s.pending_asks),
            ),
            (
                "mcp_elicitation_request",
                |s, id, env| s.resolve_elicitation(id, &json!({"action": "cancel"}), env),
                |s| queue(&s.pending_elicitations),
            ),
            (
                "plan_approval_request",
                |s, _, env| s.resolve_plan(&json!({"kind": "accept"}), env),
                |s| match &s.pending_plan {
                    Value::Null => vec![],
                    plan => vec![plan.clone()],
                },
            ),
        ];
        let failures = [
            (FetchOutcome::Failed("TypeError: x".into()), "be reached"),
            (reply(500, json!("x")), "HTTP 500"),
            (reply(403, json!({"error": "read only"})), "read only"),
            (
                reply(404, json!({"error": "session not found"})),
                "session not found",
            ),
        ];
        let settled = [
            reply(200, json!({"ok": true})),
            reply(200, json!({"ok": false, "reason": "stale"})),
            reply(404, json!({"error": "no pending permission with that id"})),
        ];
        for (kind, answer, shown) in kinds {
            let mut env = FixedEnv::new(1.0);
            let mut s = bound();
            let ask = json!({"type": kind, "requestId": "r1", "plan": "p", "toolUseId": "t"});
            let _ = s.on_message(&ask.to_string(), &mut env);
            for (failure, why) in &failures {
                let post = only_fetch(&answer(&mut s, "r1", &mut env)).id;
                assert!(shown(&s).is_empty(), "{kind}");
                let _ = s.fetch_settled(post, failure.clone(), &mut env);
                let back = shown(&s);
                assert_eq!(back.len(), 1, "{kind}: {why}");
                assert_eq!(back[0]["requestId"], "r1");
                let said = back[0][ANSWER_FAILED].as_str().unwrap();
                assert!(
                    said.contains(why) && said.contains("answer again"),
                    "{said}"
                );
            }
            for done in &settled {
                let mut s = bound();
                let _ = s.on_message(&ask.to_string(), &mut env);
                let post = only_fetch(&answer(&mut s, "r1", &mut env)).id;
                let _ = s.fetch_settled(post, done.clone(), &mut env);
                assert!(shown(&s).is_empty(), "{kind}");
            }
            // Settled elsewhere, or another chat, before the failure shows.
            for change in [0, 1, 2] {
                let mut s = bound();
                let _ = s.on_message(&ask.to_string(), &mut env);
                let post = only_fetch(&answer(&mut s, "r1", &mut env)).id;
                match change {
                    0 => s.on_prompt_settled(PromptSettledEvent {
                        kind: Some(json!("plan")),
                        request_id: Some(json!("r1")),
                    }),
                    1 => s.session_id = Some("s2".into()),
                    _ => s.forget_answered(None),
                }
                let _ = s.fetch_settled(post, failures[0].0.clone(), &mut env);
                assert!(shown(&s).is_empty(), "{kind}: {change}");
            }
        }
    }

    #[test]
    fn a_prompt_comes_back_behind_the_card_that_is_up() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        for id in ["a", "b", "c"] {
            s.on_prompt(PromptKind::Ask, obj(json!({ "requestId": id })));
        }
        let post = only_fetch(&s.submit_ask_answer("a", &json!([]), &mut env)).id;
        let _ = s.fetch_settled(post, reply(500, json!({})), &mut env);
        assert_eq!(ids(&s.pending_asks), ["b", "a", "c"]);
        // The server settles it after all.
        s.on_prompt_settled(PromptSettledEvent {
            kind: Some(json!("ask")),
            request_id: Some(json!("a")),
        });
        assert_eq!(ids(&s.pending_asks), ["b", "c"]);
        // A plan that came since stays up.
        s.on_plan_request(plan("p1"));
        let fx = s.resolve_plan(&json!({"kind": "accept"}), &mut env);
        s.on_plan_request(plan("p2"));
        let _ = s.fetch_settled(only_fetch(&fx).id, reply(500, json!({})), &mut env);
        assert_eq!(s.pending_plan_id(), Some("p2"));
    }

    #[test]
    fn only_a_failed_permission_post_is_uncaught() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        let fx = s.resolve_permission("p", &json!({ "kind": "allow_once" }), &mut env);
        let id = only_fetch(&fx).id;
        let failed = FetchOutcome::Failed("TypeError: Failed to fetch".into());
        assert_eq!(
            s.fetch_settled(id, failed.clone(), &mut env),
            vec![Effect::UnhandledRejection {
                error: "TypeError: Failed to fetch".into()
            }]
        );
        // Settled once.
        assert!(s.fetch_settled(id, failed.clone(), &mut env).is_empty());
        let fx = s.resolve_permission("p", &json!({}), &mut env);
        let id = only_fetch(&fx).id;
        let bad = FetchOutcome::Response {
            status: 500,
            body: "nope".into(),
        };
        assert!(s.fetch_settled(id, bad, &mut env).is_empty());
        let fx = s.resolve_elicitation("e", &json!({ "action": "cancel" }), &mut env);
        let id = only_fetch(&fx).id;
        assert!(s.fetch_settled(id, failed, &mut env).is_empty());
    }

    #[test]
    fn settled_kinds_pick_the_queue() {
        let mut s = bound();
        for kind in [
            PromptKind::Permission,
            PromptKind::Ask,
            PromptKind::Elicitation,
        ] {
            s.on_prompt(kind, obj(json!({ "requestId": "x" })));
        }
        let settle = |kind: Value| PromptSettledEvent {
            kind: Some(kind),
            request_id: Some(json!("x")),
        };
        s.on_prompt_settled(settle(json!("ask")));
        assert!(s.pending_asks.is_empty());
        assert_eq!(s.pending_permissions.len(), 1);
        assert_eq!(s.pending_elicitations.len(), 1);
        s.on_prompt_settled(settle(json!("PERMISSION")));
        assert!(s.pending_elicitations.is_empty());
        assert_eq!(s.pending_permissions.len(), 1);
        s.on_prompt_settled(settle(json!("permission")));
        assert!(s.pending_permissions.is_empty());
        assert!(s.prompt_is_gone("x"));
        s.mark_prompt_gone("x");
        assert_eq!(s.prompt_gone.len(), 1, "a set");
    }

    #[test]
    fn odd_ids_key_as_empty_strings() {
        // The deliberate difference: the TS keeps `5` and `{}` apart.
        let mut s = bound();
        for id in [json!(5), json!({}), json!("")] {
            s.on_prompt(
                PromptKind::Permission,
                obj(json!({ "requestId": id, "n": 1 })),
            );
        }
        assert_eq!(ids(&s.pending_permissions), [""]);
        s.on_prompt_settled(PromptSettledEvent {
            kind: Some(json!("permission")),
            request_id: None,
        });
        assert!(s.pending_permissions.is_empty());
        assert!(s.prompt_is_gone(""));
        assert!(!s.prompt_is_gone("5"));
    }

    #[test]
    fn a_plan_without_a_request_id_posts_without_one() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        s.on_plan_request(PlanApprovalRequestEvent {
            plan: Some(json!("p")),
            raw: Some(json!(0)),
            ..Default::default()
        });
        assert_eq!(s.pending_plan, json!({ "plan": "p" }));
        let fx = s.resolve_plan(&json!({ "kind": "accept" }), &mut env);
        assert_eq!(
            only_fetch(&fx).body.as_deref(),
            Some(r#"{"decision":{"kind":"accept"}}"#)
        );
        assert_eq!(s.pending_plan, Value::Null);
        assert!(s.resolve_plan(&json!({}), &mut env).is_empty());
    }

    fn plan(id: &str) -> PlanApprovalRequestEvent {
        PlanApprovalRequestEvent {
            request_id: Some(json!(id)),
            plan: Some(json!(format!("text of {id}"))),
            ..Default::default()
        }
    }

    fn plan_settled(id: &str) -> PromptSettledEvent {
        PromptSettledEvent {
            kind: Some(json!("plan")),
            request_id: Some(json!(id)),
        }
    }

    #[test]
    fn a_plan_settled_elsewhere_closes_and_stays_closed() {
        let mut s = bound();
        s.on_plan_request(plan("p1"));
        s.on_prompt_settled(plan_settled("p0"));
        assert_eq!(s.pending_plan_id(), Some("p1"));
        s.on_prompt_settled(plan_settled("p1"));
        assert_eq!(s.pending_plan, Value::Null);
        s.on_plan_request(plan("p1"));
        assert_eq!(s.pending_plan, Value::Null);
        s.on_plan_request(plan("p2"));
        assert_eq!(s.pending_plan_id(), Some("p2"));
        // Asked while `p2` was up: it still waits, then it doesn't.
        s.merge_pending_plans(&[json!({"requestId": "p2"})], Some("p2"));
        assert_eq!(s.pending_plan_id(), Some("p2"));
        // `p3` came after the question.
        s.on_plan_request(plan("p3"));
        s.merge_pending_plans(&[json!({"requestId": "p2"})], Some("p2"));
        assert_eq!(s.pending_plan_id(), Some("p3"));
        s.merge_pending_plans(&[], Some("p3"));
        assert_eq!(s.pending_plan, Value::Null);
    }

    #[test]
    fn an_answer_goes_to_the_plan_it_was_given_for() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        s.on_plan_request(plan("p2"));
        let accept = json!({ "kind": "accept" });
        assert!(s.resolve_plan_request("p1", &accept, &mut env).is_empty());
        assert_eq!(s.pending_plan_id(), Some("p2"));
        let fx = s.resolve_plan_request("p2", &accept, &mut env);
        assert_eq!(
            only_fetch(&fx).body.as_deref(),
            Some(r#"{"requestId":"p2","decision":{"kind":"accept"}}"#)
        );
        assert_eq!(s.pending_plan, Value::Null);
    }

    #[test]
    fn auto_mode_from_a_card_needs_its_request() {
        let mut env = FixedEnv::new(1.0);
        let mut s = bound();
        assert!(s.allow_in_auto_mode("r1", &mut env).is_empty());
        assert_eq!(s.permission_mode, Some(json!("default")));
        s.on_prompt(
            PromptKind::Permission,
            obj(json!({ "requestId": "r1", "toolName": "Bash" })),
        );
        let fx = s.allow_in_auto_mode("r1", &mut env);
        let mode = only_fetch(&fx);
        assert_eq!(mode.url, "/api/sessions/s1/mode");
        assert_eq!(
            mode.body.as_deref(),
            Some(r#"{"mode":"auto","ifPending":"r1"}"#)
        );
        // The card is closed already.
        assert!(s.pending_permissions.is_empty());
    }

    /// The answer goes out once the mode has settled, whatever came of it,
    /// to the session it was given for.
    #[test]
    fn an_answer_waits_for_its_mode() {
        let refused = json!({"ok": false, "mode": "default", "refused": {"reason": "no"}});
        for (outcome, mode) in [
            (reply(200, json!({"ok": true, "mode": "auto"})), "auto"),
            (reply(409, refused), "default"),
            (reply(500, json!({})), "default"),
            (FetchOutcome::Failed("TypeError: x".into()), "default"),
        ] {
            for now in [Some("s1"), Some("s2"), None] {
                let mut env = FixedEnv::new(1.0);
                let mut s = bound();
                s.on_prompt(
                    PromptKind::Permission,
                    obj(json!({ "requestId": "r1", "toolName": "Bash" })),
                );
                let id = only_fetch(&s.allow_in_auto_mode("r1", &mut env)).id;
                assert!(s.owes_answer());
                s.session_id = now.map(str::to_owned);
                let fx = s.fetch_settled(id, outcome.clone(), &mut env);
                let answer = only_fetch(&fx);
                assert_eq!(answer.url, "/api/sessions/s1/permission");
                assert_eq!(
                    answer.body.as_deref(),
                    Some(r#"{"requestId":"r1","decision":{"kind":"allow_once"}}"#)
                );
                assert!(!s.owes_answer());
                if now == Some("s1") {
                    assert_eq!(s.permission_mode, Some(json!(mode)));
                }
            }
        }
    }
}
