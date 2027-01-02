//! Plan approval: `components/overlays/PlanOverlay.tsx`, the decisions and
//! toasts `ChatSurface.tsx` wires to it (ChatSurface.tsx:3091-3115), and
//! `components/chat/PlanModeBanner.tsx`.

use claudius_agent::js;
use serde_json::{Map, Value, json};

/// The pending plan (`PendingPlan`: `{ requestId, toolUseId, plan, raw? }`
/// as `on_plan_request` stored it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPlan {
    /// The request an answer goes to.
    pub request_id: String,
    pub tool_use_id: String,
    pub plan: String,
    /// `Subagent · {agentId}` for a subagent's plan (GF790).
    pub agent_badge: Option<String>,
}

impl PendingPlan {
    /// `session.pendingPlan`, when one is up (`null` / not an object: none).
    pub fn from_state(pending: &Value) -> Option<PendingPlan> {
        let o = pending.as_object()?;
        Some(PendingPlan {
            request_id: js::to_string(o.get("requestId").or(Some(&json!("")))),
            tool_use_id: js::to_string(o.get("toolUseId")),
            plan: o
                .get("plan")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            agent_badge: o
                .get("agentId")
                .filter(|a| js::truthy(a))
                .map(|a| format!("Subagent \u{00B7} {}", js::to_string(Some(a)))),
        })
    }
}

/// The toast for an answer to a plan that isn't waiting any more.
pub const PLAN_SETTLED: &str = "That plan was already settled \u{2014} nothing was sent";

/// The overlay's state (PlanOverlay.tsx:41-44), one plan's: the next plan
/// starts with its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanForm {
    /// `plan.plan` when the overlay mounted.
    pub original: String,
    pub editing: bool,
    pub draft: String,
    pub minimized: bool,
    /// Inline feedback (`Tell Claude what to change`, CC 2.1.341).
    pub feedback: String,
}

/// `PlanDecision` (events.ts), the toast ChatSurface shows for it, and
/// what [`PlanForm`] does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanResolution {
    pub decision: Value,
    pub toast: &'static str,
}

impl PlanForm {
    pub fn new(plan: &PendingPlan) -> Self {
        PlanForm {
            original: plan.plan.clone(),
            editing: false,
            draft: plan.plan.clone(),
            minimized: false,
            feedback: String::new(),
        }
    }

    /// `trimmedFeedback`: the feedback text when non-blank.
    pub fn trimmed_feedback(&self) -> Option<&str> {
        let t = js::trim(&self.feedback);
        (!t.is_empty()).then_some(t)
    }

    /// `isDirty`: editing, and the draft differs from the plan once both
    /// are trimmed (PlanOverlay.tsx:47). `plan` is the current
    /// `pendingPlan.plan`.
    pub fn is_dirty(&self, plan: &str) -> bool {
        self.editing && js::trim(&self.draft) != js::trim(plan)
    }

    /// The accept button: "Accept edited plan" when dirty, else "Accept &
    /// execute".
    pub fn accept_label(&self, plan: &str) -> &'static str {
        if self.is_dirty(plan) {
            "Accept edited plan"
        } else {
            "Accept & execute"
        }
    }

    /// The auto-mode accept button (CC 2.1.328): "Accept edited plan & use
    /// auto mode" when dirty, else "Accept & use auto mode".
    pub fn accept_auto_label(&self, plan: &str) -> &'static str {
        if self.is_dirty(plan) {
            "Accept edited plan & use auto mode"
        } else {
            "Accept & use auto mode"
        }
    }

    /// The reject button (CC 2.1.341): "Send feedback & keep planning" when
    /// feedback is typed, else "Reject & iterate".
    pub fn reject_label(&self) -> &'static str {
        if self.trimmed_feedback().is_some() {
            "Send feedback & keep planning"
        } else {
            "Reject & iterate"
        }
    }

    /// "Edit".
    pub fn edit(&mut self) {
        self.editing = true;
    }

    /// "Discard edits", and Escape in the editor: back to the plan.
    pub fn discard(&mut self, plan: &str) {
        self.draft = plan.to_owned();
        self.editing = false;
    }

    /// The accept button, and Cmd/Ctrl+Enter in the editor:
    /// `onAccept(isDirty ? draft : undefined)`.
    pub fn accept(&self, plan: &str) -> PlanResolution {
        self.accept_with_mode(plan, None)
    }

    /// "Accept & use auto mode" (CC 2.1.328):
    /// `onAccept(isDirty ? draft : undefined, "auto")`.
    pub fn accept_auto(&self, plan: &str) -> PlanResolution {
        self.accept_with_mode(plan, Some("auto"))
    }

    /// Accept with an optional execution mode (`Some("auto")` or `None`).
    pub fn accept_with_mode(&self, plan: &str, mode: Option<&str>) -> PlanResolution {
        let mut d = Map::new();
        d.insert("kind".into(), json!("accept"));
        let dirty = self.is_dirty(plan);
        if dirty {
            d.insert("editedPlan".into(), json!(self.draft));
        }
        if let Some(m) = mode {
            d.insert("mode".into(), json!(m));
        }
        let toast = match (dirty, mode == Some("auto")) {
            (true, true) => "Edited plan accepted \u{2014} auto mode requested",
            (false, true) => "Plan accepted \u{2014} auto mode requested",
            (true, false) => "Edited plan accepted \u{2014} switched to acceptEdits",
            (false, false) => "Plan accepted \u{2014} switched to acceptEdits",
        };
        PlanResolution {
            decision: Value::Object(d),
            toast,
        }
    }

    /// "Reject & iterate" (without feedback).
    pub fn reject() -> PlanResolution {
        PlanResolution {
            decision: json!({ "kind": "reject" }),
            toast: "Plan rejected \u{2014} keep iterating",
        }
    }

    /// Reject or send typed feedback (`onReject(trimmedFeedback || undefined)`,
    /// CC 2.1.341).
    pub fn reject_with_feedback(&self) -> PlanResolution {
        match self.trimmed_feedback() {
            Some(msg) => PlanResolution {
                decision: json!({ "kind": "reject", "message": msg }),
                toast: "Feedback sent \u{2014} Claude keeps planning",
            },
            None => Self::reject(),
        }
    }

    /// The close (X) without feedback: a soft reject, so the agent doesn't hang.
    pub fn dismiss() -> PlanResolution {
        PlanResolution {
            decision: json!({ "kind": "reject", "message": "User dismissed the plan." }),
            toast: "Plan dismissed \u{2014} still in plan mode",
        }
    }

    /// The close (X) with optional typed feedback (`onClose(trimmedFeedback ||
    /// undefined)`, CC 2.1.341): closing sends typed feedback instead of losing it.
    pub fn dismiss_with_feedback(&self) -> PlanResolution {
        match self.trimmed_feedback() {
            Some(msg) => PlanResolution {
                decision: json!({ "kind": "reject", "message": msg }),
                toast: "Plan closed \u{2014} feedback sent, still in plan mode",
            },
            None => Self::dismiss(),
        }
    }
}

/// `routeTypingToFeedback` (`PlanOverlay.tsx:58`, CC 2.1.341): a printable
/// non-space key pressed while a footer button has focus (and not editing)
/// routes into the feedback box instead of being lost.
pub fn route_typing_to_feedback(
    editing: bool,
    on_button: bool,
    key: &str,
    modified: bool,
) -> Option<&str> {
    if editing || !on_button || modified {
        return None;
    }
    if key.chars().count() == 1 && key != " " {
        Some(key)
    } else {
        None
    }
}

/// The plan-mode banner shows in `plan` mode only (PlanModeBanner.tsx:12);
/// its Exit switches to `default`.
pub fn plan_mode_banner(mode: Option<&str>) -> bool {
    mode == Some("plan")
}

/// The mode the banner's Exit sets.
pub const PLAN_EXIT_MODE: &str = "default";

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_core::js_string::stringify;

    fn plan(text: &str) -> PendingPlan {
        PendingPlan {
            request_id: "plan-1".into(),
            tool_use_id: "toolu_1".into(),
            plan: text.into(),
            agent_badge: None,
        }
    }

    #[test]
    fn pending_plan_reads_the_state() {
        assert_eq!(PendingPlan::from_state(&Value::Null), None);
        let p =
            PendingPlan::from_state(&json!({ "requestId": "r", "toolUseId": "t", "plan": "# P" }))
                .unwrap();
        assert_eq!(
            p,
            PendingPlan {
                request_id: "r".into(),
                tool_use_id: "t".into(),
                plan: "# P".into(),
                agent_badge: None,
            }
        );
        let p = PendingPlan::from_state(&json!({ "plan": "# P", "agentId": "a-7" })).unwrap();
        assert_eq!(p.agent_badge.as_deref(), Some("Subagent \u{00B7} a-7"));
        // A plan without its toolUseId prints `undefined`, as the footer's
        // template literal does.
        assert_eq!(
            PendingPlan::from_state(&json!({})).unwrap().tool_use_id,
            "undefined"
        );
    }

    #[test]
    fn accept_sends_the_edit_only_when_dirty() {
        let p = plan("Step 1\n");
        let mut f = PlanForm::new(&p);
        let r = f.accept(&p.plan);
        assert_eq!(stringify(&r.decision), r#"{"kind":"accept"}"#);
        assert_eq!(r.toast, "Plan accepted \u{2014} switched to acceptEdits");
        assert_eq!(f.accept_label(&p.plan), "Accept & execute");
        // Editing alone, or a whitespace-only change, isn't dirty.
        f.edit();
        f.draft = "  Step 1".into();
        assert!(!f.is_dirty(&p.plan));
        assert_eq!(
            stringify(&f.accept(&p.plan).decision),
            r#"{"kind":"accept"}"#
        );
        f.draft = "Step 1\nStep 2".into();
        assert!(f.is_dirty(&p.plan));
        assert_eq!(f.accept_label(&p.plan), "Accept edited plan");
        let r = f.accept(&p.plan);
        assert_eq!(
            stringify(&r.decision),
            r#"{"kind":"accept","editedPlan":"Step 1\nStep 2"}"#
        );
        assert_eq!(
            r.toast,
            "Edited plan accepted \u{2014} switched to acceptEdits"
        );
        // A draft left over from editing isn't sent once editing stops.
        f.editing = false;
        assert!(!f.is_dirty(&p.plan));
    }

    #[test]
    fn discard_restores_the_plan() {
        let p = plan("A");
        let mut f = PlanForm::new(&p);
        f.edit();
        f.draft = "B".into();
        f.discard(&p.plan);
        assert_eq!((f.editing, f.draft.as_str()), (false, "A"));
    }

    #[test]
    fn reject_and_dismiss_are_rejects() {
        assert_eq!(
            stringify(&PlanForm::reject().decision),
            r#"{"kind":"reject"}"#
        );
        assert_eq!(
            PlanForm::reject().toast,
            "Plan rejected \u{2014} keep iterating"
        );
        assert_eq!(
            stringify(&PlanForm::dismiss().decision),
            r#"{"kind":"reject","message":"User dismissed the plan."}"#
        );
        assert_eq!(
            PlanForm::dismiss().toast,
            "Plan dismissed \u{2014} still in plan mode"
        );
    }

    #[test]
    fn plan_mode_banner_is_plan_mode_only() {
        assert!(plan_mode_banner(Some("plan")));
        assert!(!plan_mode_banner(Some("default")));
        assert!(!plan_mode_banner(None));
        assert_eq!(PLAN_EXIT_MODE, "default");
    }

    #[test]
    fn accept_auto_mode_sends_mode_auto_and_updates_labels() {
        let p = plan("Step 1");
        let mut f = PlanForm::new(&p);
        assert_eq!(f.accept_auto_label(&p.plan), "Accept & use auto mode");
        let r = f.accept_auto(&p.plan);
        assert_eq!(stringify(&r.decision), r#"{"kind":"accept","mode":"auto"}"#);
        assert_eq!(r.toast, "Plan accepted \u{2014} auto mode requested");

        f.edit();
        f.draft = "Step 1\nStep 2".into();
        assert_eq!(
            f.accept_auto_label(&p.plan),
            "Accept edited plan & use auto mode"
        );
        let r = f.accept_auto(&p.plan);
        assert_eq!(
            stringify(&r.decision),
            r#"{"kind":"accept","editedPlan":"Step 1\nStep 2","mode":"auto"}"#
        );
        assert_eq!(r.toast, "Edited plan accepted \u{2014} auto mode requested");
    }

    #[test]
    fn inline_feedback_changes_reject_and_dismiss_and_routes_typing() {
        let p = plan("Step 1");
        let mut f = PlanForm::new(&p);
        assert_eq!(f.reject_label(), "Reject & iterate");
        assert_eq!(
            stringify(&f.reject_with_feedback().decision),
            r#"{"kind":"reject"}"#
        );
        assert_eq!(
            stringify(&f.dismiss_with_feedback().decision),
            r#"{"kind":"reject","message":"User dismissed the plan."}"#
        );

        f.feedback = "  Keep the old API  ".into();
        assert_eq!(f.reject_label(), "Send feedback & keep planning");
        let rej = f.reject_with_feedback();
        assert_eq!(
            stringify(&rej.decision),
            r#"{"kind":"reject","message":"Keep the old API"}"#
        );
        assert_eq!(rej.toast, "Feedback sent \u{2014} Claude keeps planning");

        let dis = f.dismiss_with_feedback();
        assert_eq!(
            stringify(&dis.decision),
            r#"{"kind":"reject","message":"Keep the old API"}"#
        );
        assert_eq!(
            dis.toast,
            "Plan closed \u{2014} feedback sent, still in plan mode"
        );

        assert_eq!(route_typing_to_feedback(false, true, "k", false), Some("k"));
        assert_eq!(route_typing_to_feedback(false, true, " ", false), None);
        assert_eq!(route_typing_to_feedback(false, true, "enter", false), None);
        assert_eq!(route_typing_to_feedback(false, true, "k", true), None);
        assert_eq!(route_typing_to_feedback(true, true, "k", false), None);
        assert_eq!(route_typing_to_feedback(false, false, "k", false), None);
    }
}
