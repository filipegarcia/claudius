//! CC 2.1.354's two chat notices, where `ChatSurface` mounts them
//! (ChatSurface.tsx:3615-3616: after `SkippedSessionNotice`, before
//! `ClearedFromBanner`), in the same amber strip:
//!
//! - `OpenElsewhereNotice` (`components/chat/OpenElsewhereNotice.tsx`): the
//!   resumed conversation is still open in another process (the resume
//!   POST's `openElsewhere`, `lib/shared/open-elsewhere.ts`). Its text and
//!   tooltip are claudius-core's ([`open_elsewhere_notice`],
//!   [`open_elsewhere_title`]).
//! - `MemoryIndexLimitNotice` (`components/chat/MemoryIndexLimitNotice.tsx`):
//!   auto memory's MEMORY.md is over its load limit. Once per
//!   workspace / session bind it asks `GET /api/doctor/files?workspaceId=
//!   &kind=memory` for the workspace's `memory` problem
//!   ([`memory_problem_url`], [`memory_problem_reason`]) and shows its text,
//!   with "Open Memory" (`/<workspace>/memory`) and a × that hides it for
//!   that workspace and wording until the app restarts (the TS's
//!   `dismissedThisLoad`, a page load).
//!
//! The open-elsewhere notice reads the bound session's
//! `openElsewhereNotice` and its × is `dismissOpenElsewhere()`: the client
//! state's ([`ChatState::open_elsewhere_notice`],
//! [`ChatState::dismiss_open_elsewhere`]).

use std::collections::{HashMap, HashSet};

use claudius_a11y::{A11yExt as _, Live, Message, Messages as _, Pressable as _, Role as A11yRole};
use claudius_client::effect::FetchOutcome;
use claudius_core::peer_source::{OpenElsewhereInfo, open_elsewhere_notice, open_elsewhere_title};
use claudius_gpui_theme::ThemeName;
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use serde_json::Value;

use crate::chat_banners::{
    Amber, button as banner_button, dismiss as banner_dismiss, row as banner_row, runs,
};
use crate::notice_host::NoticeHost;
use crate::pane::{Pane, PaneId};
use crate::shell::Shell;
use crate::ui::{icon, tooltip};

// ---------------------------------------------------------------------------
// OpenElsewhereNotice

/// The notice's × `aria-label` (its `title` is "Dismiss").
pub const OPEN_ELSEWHERE_DISMISS_LABEL: &str = "Dismiss notice";

/// `<OpenElsewhereNotice info onDismiss>`: nothing without `info`, else the
/// amber strip, `MonitorSmartphone`, the sentence, and the × (`ml-auto`).
pub fn open_elsewhere_el(
    info: Option<&OpenElsewhereInfo>,
    theme: ThemeName,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let info = info?;
    let amber = Amber::new();
    let text = open_elsewhere_notice(info);
    Some(
        banner_row("open-elsewhere-notice", &amber)
            .id("open-elsewhere-notice")
            .a11y_message(Message::Status, Live::Polite, text.clone())
            .tooltip(tooltip(open_elsewhere_title(info)))
            .child(icon(IconName::MonitorSmartphone, 14., amber.text))
            .child(
                div()
                    .debug_selector(|| "open-elsewhere-text".into())
                    .min_w_0()
                    .child(text),
            )
            .child(
                banner_dismiss("open-elsewhere-dismiss", &amber)
                    .ml_auto()
                    .pressable(A11yRole::Button, OPEN_ELSEWHERE_DISMISS_LABEL, theme)
                    .on_click(on_dismiss)
                    .a11y(),
            )
            .into_any_element(),
    )
}

/// The notice over the tab's session.
pub(crate) fn open_elsewhere_notice_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    // `openElsewhereNotice`: shown only above the session it was reported
    // for (use-session.ts:5979).
    let info = p.read(|s| s.open_elsewhere_notice().cloned()).flatten();
    open_elsewhere_el(
        info.as_ref(),
        h.theme,
        h.on(|this, at, _, cx| this.dismiss_open_elsewhere_in(at, cx)),
    )
}

// ---------------------------------------------------------------------------
// A session that doesn't open (GF1106; the TS shows nothing)

/// The TS's line while a restored tab wakes (GF912).
pub const WAKING_TEXT: &str = "Catching up\u{2026}";

pub const SLOW_OPEN_TEXT: &str = "This chat is taking a long time to open.";

/// Over a pane whose session doesn't open: what happens, and "Try again"
/// for a session that exists (a new one could be made twice).
pub(crate) fn slow_open_el(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let snap = p.chat.as_ref()?.snapshot();
    let amber = Amber::new();
    if snap.slow_open.is_none() && snap.sent_while_waking() {
        return Some(
            banner_row("waking", &amber)
                .id("waking")
                .a11y_message(Message::Status, Live::Polite, WAKING_TEXT)
                .child(icon(IconName::Clock, 14., amber.text))
                .child(div().min_w_0().child(WAKING_TEXT))
                .into_any_element(),
        );
    }
    let slow = snap.slow_open?;
    let again = p.tab.clone().filter(|_| slow.again).map(|tab| {
        banner_button("slow-open-again", &amber)
            .ml_auto()
            .pressable(A11yRole::Button, "Try again", h.theme)
            .child("Try again")
            .on_click(h.on(move |this, at, _, cx| {
                if let Some(chat) = this.pane(at, cx).and_then(|p| p.chat) {
                    chat.open_again(&tab);
                }
            }))
            .a11y()
    });
    Some(
        banner_row("slow-open", &amber)
            .id("slow-open")
            .a11y_message(Message::Status, Live::Polite, SLOW_OPEN_TEXT)
            .child(icon(IconName::Clock, 14., amber.text))
            .child(div().min_w_0().child(SLOW_OPEN_TEXT))
            .children(again)
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// MemoryIndexLimitNotice

/// The bold lead (`<strong>Auto memory:</strong>`).
pub const MEMORY_LEAD: &str = "Auto memory:";
/// "Open Memory"'s `title`.
pub const OPEN_MEMORY_TITLE: &str = "Open this workspace's memory";
/// The × `aria-label` (its `title` is "Dismiss").
pub const MEMORY_DISMISS_LABEL: &str = "Dismiss notice";

/// The check's request: `/api/doctor/files?` + `new URLSearchParams({
/// workspaceId, kind: "memory" })`.
pub fn memory_problem_url(workspace_id: &str) -> String {
    format!(
        "/api/doctor/files?workspaceId={}&kind=memory",
        crate::route::form_encode(workspace_id)
    )
}

/// What the check reads off the reply: the first `memory` problem's
/// `reason` (`problems.find((p) => p && p.kind === "memory" && typeof
/// p.reason === "string")`), `Some(None)` for none. `None` where the TS's
/// `.then` throws (not ok, not JSON): the notice keeps what it had.
pub fn memory_problem_reason(outcome: &FetchOutcome) -> Option<Option<String>> {
    let FetchOutcome::Response { status, body } = outcome else {
        return None;
    };
    if !(200..300).contains(status) {
        return None;
    }
    let text = body.strip_prefix('\u{feff}').unwrap_or(body);
    let data = claudius_core::js_string::parse(text).ok()?;
    let problems = data
        .get("problems")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    Some(problems.iter().find_map(|p| {
        let reason = p.get("reason")?.as_str()?;
        (p.get("kind").and_then(Value::as_str) == Some("memory")).then(|| reason.to_owned())
    }))
}

/// The notice's state on the shell.
#[derive(Default)]
pub(crate) struct MemoryNotice {
    panes: HashMap<PaneId, MemoryCheck>,
    /// `dismissedThisLoad`: `workspaceId:reason` keys, for every pane.
    dismissed: HashSet<String>,
}

/// One pane's check.
#[derive(Default)]
struct MemoryCheck {
    /// `fetched`: the `workspaceId:sessionId` key the last answer was for,
    /// and its problem's text.
    fetched: Option<(String, Option<String>)>,
    /// The key the effect last ran for, and its request (dropped to
    /// abort).
    asked: Option<(String, Task<()>)>,
}

impl MemoryNotice {
    /// A new page load: a warning dismissed on the last one shows again.
    pub(crate) fn loaded(&mut self) {
        self.dismissed.clear();
    }

    pub(crate) fn drop_pane(&mut self, at: PaneId) {
        self.panes.remove(&at);
    }
}

/// `workspaceId && sessionId ? `${workspaceId}:${sessionId}` : null`, over
/// the pane's workspace (`activeWorkspaceId`) and bound session.
fn memory_key(p: &Pane) -> Option<(String, String)> {
    let ws = p.workspace.clone()?;
    let sid = p
        .read(|s| s.session_id.clone())
        .flatten()
        .filter(|s| !s.is_empty())?;
    Some((format!("{ws}:{sid}"), ws))
}

/// The effect on `[key, workspaceId]`, for `at`. A new key drops (aborts)
/// the request in flight and asks again; without a session on screen the
/// notice is unmounted, so its answer goes with it.
pub(crate) fn sync_memory_notice(this: &mut Shell, at: PaneId, cx: &mut Context<Shell>) {
    let pane = this.pane(at, cx).filter(|p| p.tab.is_some());
    let Some(pane) = pane else {
        this.notices.memory.panes.remove(&at);
        return;
    };
    let key = memory_key(&pane);
    let check = this.notices.memory.panes.entry(at).or_default();
    let asked = check.asked.as_ref().map(|(k, _)| k.as_str());
    if asked == key.as_ref().map(|(k, _)| k.as_str()) {
        return;
    }
    let Some((key, ws)) = key else {
        check.asked = None;
        return;
    };
    let Some(rx) = pane.fetch(claudius_status::target::get(memory_problem_url(&ws))) else {
        return;
    };
    let k = key.clone();
    let task = cx.spawn(async move |this, cx| {
        // Best-effort: a failed check leaves the notice as it was.
        let Ok(outcome) = rx.await else { return };
        let Some(reason) = memory_problem_reason(&outcome) else {
            return;
        };
        this.update(cx, |this, cx| {
            if let Some(check) = this.notices.memory.panes.get_mut(&at) {
                check.fetched = Some((k, reason));
            }
            this.notices_changed(at, cx);
        })
        .ok();
    });
    check.asked = Some((key, task));
}

/// The notice's workspace and text when it shows: the key's answer has a
/// problem that wasn't dismissed for this workspace.
pub(crate) fn memory_reason(this: &Shell, p: &Pane) -> Option<(String, String)> {
    let (key, ws) = memory_key(p)?;
    let memory = &this.notices.memory;
    let (fetched_key, reason) = memory.panes.get(&p.id)?.fetched.as_ref()?;
    let reason = reason.as_ref().filter(|_| *fetched_key == key)?;
    (!memory.dismissed.contains(&format!("{ws}:{reason}"))).then(|| (ws, reason.clone()))
}

/// `<MemoryIndexLimitNotice workspaceId sessionId>` once it has `reason`:
/// the amber strip, `BookOpen`, "**Auto memory:** <reason>", "Open Memory"
/// (`ml-auto`, `/<workspace>/memory`) and the ×.
pub fn memory_el(
    reason: &str,
    theme: ThemeName,
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let amber = Amber::new();
    let text = format!("{MEMORY_LEAD} {reason}");
    banner_row("memory-index-limit-notice", &amber)
        .id("memory-index-limit-notice")
        .a11y_message(Message::Status, Live::Polite, text.clone())
        .child(icon(IconName::BookOpen, 14., amber.text))
        .child(
            div()
                .debug_selector(|| "memory-index-limit-text".into())
                .min_w_0()
                .child(runs(&text, 0..MEMORY_LEAD.len(), None, amber.text)),
        )
        .child(
            banner_button("memory-index-limit-open", &amber)
                .pressable(A11yRole::Link, "Open Memory", theme)
                .ml_auto()
                .child("Open Memory")
                .tooltip(tooltip(OPEN_MEMORY_TITLE.into()))
                .on_click(on_open)
                .a11y(),
        )
        .child(
            banner_dismiss("memory-index-limit-dismiss", &amber)
                .pressable(A11yRole::Button, MEMORY_DISMISS_LABEL, theme)
                .on_click(on_dismiss)
                .a11y(),
        )
        .into_any_element()
}

/// The notice over the pane's workspace and bound session.
pub(crate) fn memory_notice_el(h: &NoticeHost) -> Option<AnyElement> {
    let (ws, reason) = h.facts.memory.as_ref()?;
    let href = format!("/{ws}/memory");
    let dismiss_key = format!("{ws}:{reason}");
    Some(memory_el(
        reason,
        h.theme,
        h.on(move |this, at, _, cx| this.open_page(at, &href, cx)),
        h.on(move |this, at, _, cx| {
            this.notices.memory.dismissed.insert(dismiss_key.clone());
            this.notices_changed(at, cx);
        }),
    ))
}

impl Shell {
    /// The open-elsewhere notice's × (`dismissOpenElsewhere`) in `at`.
    fn dismiss_open_elsewhere_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane(at, cx)
            && let (Some(tab), Some(chat)) = (pane.tab, pane.chat)
        {
            chat.on_shown(&tab, |s, _| {
                s.dismiss_open_elsewhere();
                Vec::new()
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_check_asks_for_the_workspace_s_memory_problem() {
        assert_eq!(
            memory_problem_url("ws 1/\u{e9}"),
            "/api/doctor/files?workspaceId=ws+1%2F%C3%A9&kind=memory"
        );
        let reply = |status: u16, body: &str| FetchOutcome::Response {
            status,
            body: body.into(),
        };
        let reason = "MEMORY.md is 240 lines \u{2014} only the first 200 load.";
        let body = serde_json::json!({ "problems": [
            { "kind": "telemetry", "reason": "x" },
            { "kind": "memory", "reason": 7 },
            { "kind": "memory", "reason": reason },
            { "kind": "memory", "reason": "later" },
        ]})
        .to_string();
        assert_eq!(
            memory_problem_reason(&reply(200, &body)),
            Some(Some(reason.into()))
        );
        assert_eq!(
            memory_problem_reason(&reply(200, r#"{"problems":[]}"#)),
            Some(None)
        );
        assert_eq!(
            memory_problem_reason(&reply(200, r#"{"problems":7}"#)),
            Some(None)
        );
        assert_eq!(memory_problem_reason(&reply(200, "{}")), Some(None));
        assert_eq!(memory_problem_reason(&reply(500, &body)), None);
        assert_eq!(memory_problem_reason(&reply(200, "<html>")), None);
        assert_eq!(
            memory_problem_reason(&FetchOutcome::Failed("x".into())),
            None
        );
    }
}
