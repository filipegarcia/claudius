//! The chat route's session banners (U04j, U07j): `SkippedSessionNotice`
//! (`components/chat/SkippedSessionNotice.tsx`) and `ClearedFromBanner`
//! (`components/chat/ClearedFromBanner.tsx`), where `ChatSurface` mounts
//! them (:2660, :2669: under the session header and the notices, above the
//! message list), and the status line's Clear button (`onClear`, :2481).
//!
//! Above them, the notice panels (U04m, :2635–2659, in that order):
//! `FastModeNoticePanel`, `ModelSwitchNoticePanel`,
//! `ModelChatCommandNoticePanel`, `AdvisorDisabledNoticePanel`,
//! `AutoModeOffNoticePanel` and `ModeChangeRefusedNoticePanel`. Each shows
//! its notice in the bound session's state ([`notice_panel`], pure), fades
//! after its `AUTO_DISMISS_MS` ([`NoticeKind::fade_ms`]: a timer armed per
//! notice, as each panel's effect on `[notice, onDismiss]`), and its × is
//! the hook's `dismiss…Notice()`; the advisor's Re-enable is
//! `reEnableAdvisor(previousAdvisor)` ([`NoticeAct`]).
//!
//! What shows is pure ([`skipped_notice`], [`cleared_banner`],
//! [`clear_asks_first`]). The actions are the TS's:
//! - "Open anyway" is the bound chat's `openSkippedBootSession` (the force
//!   flag in the window's `sessionStorage`, then a page load at the
//!   skipped session, which the shell runs as `Effect::AssignUrl`); the ×
//!   is `dismissSkippedBootSession`.
//! - The banner's Rewind and × are the composer's (it holds ChatSurface's
//!   `clearedFromSessionId`, U07d): Rewind forgets it, goes to
//!   `/?session=<from>` and toasts; × forgets it.
//! - Clear asks first when the session has messages (`confirm()`: a native
//!   alert, as Electron's), then the composer's `createNewSession()`, whose
//!   new session remembers this one, and this session's tab closes without
//!   binding a neighbour (`setOpenTabs(prev.filter(...))`).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::{
    A11yExt as _, Live, Message, Messages as _, PaneExt as _, Pressable as _, Role as A11yRole,
};
use claudius_agent::js::{parse_int, prop, truthy};
use claudius_client::ClientEnv;
use claudius_client::effect::Effect;
use claudius_client::state::ChatState;
use claudius_client::types::Role;
use claudius_gpui_theme::motion::spinning;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, StyledText, Task, TextRun, UnderlineStyle,
    Window, div, font, px, relative,
};
use serde_json::Value;

use crate::chat::LiveChat;
use crate::notice_host::NoticeHost;
use crate::pane::{Pane, PaneId};
use crate::shell::{Confirm, OnYes, Shell};
use crate::tabs::short_id;
use crate::ui::{Colors, icon, tooltip};

/// SkippedSessionNotice's bold lead (`<strong>`).
pub const SKIPPED_LEAD: &str = "Started a new session.";
/// "Open anyway"'s `title`.
pub const OPEN_ANYWAY_TITLE: &str = "Try to open that session again";
/// The notice's × `aria-label` (its `title` is "Dismiss").
pub const SKIPPED_DISMISS_LABEL: &str = "Dismiss notice";

/// ClearedFromBanner's bold lead (`<strong>`).
pub const CLEARED_LEAD: &str = "Session cleared.";
/// The text after it.
pub const CLEARED_REST: &str = " The previous conversation is preserved \u{2014} rewind to return.";
/// Rewind's `title`.
pub const REWIND_TITLE: &str = "Return to the session before /clear";
/// The banner's × `aria-label`.
pub const CLEARED_DISMISS_LABEL: &str = "Dismiss cleared-from banner";

/// The header Clear's `confirm()` (ChatSurface.tsx:2484).
pub const CLEAR_CONFIRM: &str =
    "Start a new session? The current conversation is preserved on disk.";

/// What SkippedSessionNotice says about a skipped session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedNotice {
    /// The session the boot declined to reopen.
    pub id: String,
    /// The text, one run: the bold lead, then the sentence with the id's
    /// first 8 UTF-16 units (`sessionId.slice(0, 8)`) in mono.
    pub text: String,
    pub bold: Range<usize>,
    pub mono: Range<usize>,
}

/// `SkippedSessionNotice({ sessionId })`: nothing for a missing or empty
/// id (`if (!sessionId) return null`), else its text.
pub fn skipped_notice(session_id: Option<&str>) -> Option<SkippedNotice> {
    let id = session_id.filter(|s| !s.is_empty())?;
    let short = short_id(id);
    let mut text = format!("{SKIPPED_LEAD} Session ");
    let at = text.len();
    text.push_str(&short);
    let mono = at..text.len();
    text.push_str(
        " didn't finish opening last time (the page crashed or froze), so it wasn't reopened automatically.",
    );
    Some(SkippedNotice {
        id: id.to_owned(),
        text,
        bold: 0..SKIPPED_LEAD.len(),
        mono,
    })
}

/// ClearedFromBanner's session (ChatSurface.tsx:2670): none once the
/// session has a user message (`session.messages.some((m) => m.role ===
/// "user") ? null : clearedFromSessionId`), nor for an empty id (`if
/// (!clearedFromSessionId) return null`).
pub fn cleared_banner(cleared_from: Option<&str>, has_user_messages: bool) -> Option<&str> {
    if has_user_messages {
        return None;
    }
    cleared_from.filter(|s| !s.is_empty())
}

/// The header Clear asks first unless the session has no messages
/// (`session.messages.length === 0 || confirm(...)`).
pub fn clear_asks_first(message_count: usize) -> bool {
    message_count != 0
}

/// The amber of both banners (`border-amber-500/30 bg-amber-500/10
/// text-amber-200`, the × `text-amber-400`, a hovered button
/// `bg-amber-500/20`).
pub(crate) struct Amber {
    border: Hsla,
    bg: Hsla,
    hover: Hsla,
    pub(crate) text: Hsla,
    x: Hsla,
}

impl Amber {
    pub(crate) fn new() -> Amber {
        let a = |pct: f32| Hsla {
            a: pct,
            ..Colors::step("amber-500")
        };
        Amber {
            border: a(0.3),
            bg: a(0.1),
            hover: a(0.2),
            text: Colors::step("amber-200"),
            x: Colors::step("amber-400"),
        }
    }
}

/// The banner row: `flex items-center gap-2 border-b px-4 py-1.5
/// text-[11px]` (CC 2.1.354's notices too, [`crate::chat_notices`]), on
/// the page's unitless 1.5 line (preflight's `html { line-height: 1.5 }`):
/// 16.5 px for the 11 px text, 15 for a 10 px button's, kept fractional
/// as Chromium lays them (`rust/scripts/chat-notices-chromium.test.mjs`).
pub(crate) fn row(name: &'static str, amber: &Amber) -> gpui_kit::Div {
    let mut row = div();
    row.text_style().fractional_line_height = Some(true);
    row.debug_selector(move || name.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(amber.border)
        .bg(amber.bg)
        .px(px(16.))
        .py(px(6.))
        .text_size(px(11.))
        .line_height(relative(1.5))
        .text_color(amber.text)
}

/// The text with its bold and mono runs (`<strong>`, `font-mono`).
pub(crate) fn runs(
    text: &str,
    bold: Range<usize>,
    mono: Option<Range<usize>>,
    color: Hsla,
) -> StyledText {
    let sans = font(fonts::SANS);
    let run = |len: usize, f: gpui_kit::Font| TextRun {
        len,
        font: f,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut out = Vec::new();
    let mut at = 0;
    let mut cuts = vec![(bold, true)];
    cuts.extend(mono.map(|m| (m, false)));
    for (r, is_bold) in cuts {
        if r.start > at {
            out.push(run(r.start - at, sans.clone()));
        }
        let f = if is_bold {
            gpui_kit::Font {
                weight: FontWeight::BOLD,
                ..sans.clone()
            }
        } else {
            font(fonts::MONO)
        };
        out.push(run(r.end - r.start, f));
        at = r.end;
    }
    if text.len() > at {
        out.push(run(text.len() - at, sans));
    }
    StyledText::new(text.to_owned()).with_runs(out)
}

/// The × of both banners: `flex items-center rounded-md p-0.5
/// text-amber-400 hover:bg-amber-500/20`, an X `h-3.5 w-3.5`.
pub(crate) fn dismiss(name: &'static str, amber: &Amber) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(name)
        .debug_selector(move || name.into())
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(6.))
        .p(px(2.))
        .hover({
            let bg = amber.hover;
            move |d| d.bg(bg)
        })
        .child(icon(IconName::X, 14., amber.x))
        .tooltip(tooltip("Dismiss".into()))
}

/// A bordered amber button: `rounded-md border border-amber-500/30
/// bg-amber-500/10 px-2 py-0.5 text-[10px] hover:bg-amber-500/20`.
pub(crate) fn button(name: &'static str, amber: &Amber) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(name)
        .debug_selector(move || name.into())
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(amber.border)
        .bg(amber.bg)
        .hover({
            let bg = amber.hover;
            move |d| d.bg(bg)
        })
        .px(px(8.))
        .py(px(2.))
        .text_size(px(10.))
}

/// The bound session's state, through the transcripts' source.
pub(crate) fn read_bound<T>(
    this: &Shell,
    tab: &str,
    f: impl FnOnce(&claudius_client::state::ChatState) -> T,
) -> Option<T> {
    let mut f = Some(f);
    let mut out = None;
    this.transcripts.read(tab, &mut |s| {
        if let Some(f) = f.take() {
            out = Some(f(s));
        }
    });
    out
}

/// SkippedSessionNotice over the tab's session (`session.skippedBootSession`).
pub(crate) fn skipped_notice_el(
    this: &Shell,
    tab: &str,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let skipped = read_bound(this, tab, |s| s.skipped_boot_session()).flatten();
    let n = skipped_notice(skipped.as_deref())?;
    let amber = Amber::new();
    Some(
        row("skipped-session-notice", &amber)
            .id("skipped-session-notice")
            .a11y_message(Message::Status, Live::Polite, n.text.clone())
            .child(icon(IconName::ShieldAlert, 14., amber.text))
            .child(div().min_w_0().child(runs(
                &n.text,
                n.bold.clone(),
                Some(n.mono.clone()),
                amber.text,
            )))
            .child(
                button("skipped-session-open-anyway", &amber)
                    .pressable(A11yRole::Button, "Open anyway", this.theme())
                    .ml_auto()
                    .child("Open anyway")
                    .tooltip(tooltip(OPEN_ANYWAY_TITLE.into()))
                    .on_click(cx.listener(|this, _, _, cx| this.open_skipped_boot_session(cx)))
                    .a11y(),
            )
            .child(
                dismiss("skipped-session-dismiss", &amber)
                    .pressable(A11yRole::Button, SKIPPED_DISMISS_LABEL, this.theme())
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_skipped_boot_session(cx)))
                    .a11y(),
            )
            .into_any_element(),
    )
}

/// ClearedFromBanner over the composer's cleared-from for the tab's
/// session (none until the composer is bound to it).
pub(crate) fn cleared_banner_el(p: &Pane, h: &NoticeHost, cx: &App) -> Option<AnyElement> {
    let composer = p.composer.as_ref()?;
    let tab = p.tab.as_deref()?;
    let from = {
        let m = composer.read(cx).model();
        if m.session_id() != Some(tab) {
            return None;
        }
        m.cleared_from(tab)
    };
    let has_user = p
        .read(|s| s.messages.iter().any(|m| m.role == Role::User))
        .unwrap_or(false);
    cleared_banner(from.as_deref(), has_user)?;
    let amber = Amber::new();
    let text = format!("{CLEARED_LEAD}{CLEARED_REST}");
    Some(
        row("cleared-from-banner", &amber)
            .child(icon(IconName::RotateCcw, 14., amber.text))
            .child(
                div()
                    .min_w_0()
                    .child(runs(&text, 0..CLEARED_LEAD.len(), None, amber.text)),
            )
            .child(
                button("cleared-from-banner-rewind", &amber)
                    .pressable(A11yRole::Button, "Rewind", h.theme)
                    .ml_auto()
                    .gap(px(4.))
                    .child(icon(IconName::RotateCcw, 12., amber.text))
                    .child("Rewind")
                    .tooltip(tooltip(REWIND_TITLE.into()))
                    .on_click(h.on(|this, at, window, cx| this.rewind_cleared_in(at, window, cx)))
                    .a11y(),
            )
            .child(
                dismiss("cleared-from-banner-dismiss", &amber)
                    .pressable(A11yRole::Button, CLEARED_DISMISS_LABEL, h.theme)
                    .on_click(h.on(|this, at, _, cx| this.dismiss_cleared_in(at, cx)))
                    .a11y(),
            )
            .into_any_element(),
    )
}

impl Shell {
    /// The live chat, while it shows the chat route's tab.
    fn bound_chat(&self) -> Option<LiveChat> {
        let tab = self.chat_tab()?;
        self.chat_for_session(&tab)
    }

    /// The skipped-session notice's "Open anyway" (`openSkippedBootSession`):
    /// the chat flags the session and asks for a page load at it.
    pub fn open_skipped_boot_session(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.bound_chat() {
            chat.observe(|s, env| s.open_skipped_boot_session(env));
        }
        cx.notify();
    }

    /// The notice's × (`dismissSkippedBootSession`).
    pub fn dismiss_skipped_boot_session(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.bound_chat() {
            chat.observe(|s, _| {
                s.dismiss_skipped_boot_session();
                Vec::new()
            });
        }
        cx.notify();
    }

    /// The cleared-from banner's Rewind (the composer's).
    fn rewind_cleared_in(&mut self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.pane(at, cx).and_then(|p| p.composer) {
            c.update(cx, |c, cx| c.rewind_cleared(window, cx));
        }
        cx.notify();
    }

    /// The cleared-from banner's ×.
    fn dismiss_cleared_in(&mut self, at: PaneId, cx: &mut Context<Self>) {
        if let Some(c) = self.pane(at, cx).and_then(|p| p.composer) {
            c.update(cx, |c, cx| c.dismiss_cleared(cx));
        }
        cx.notify();
    }

    /// The status line's Clear (`onClear`, ChatSurface.tsx:2481): with
    /// messages in the session it asks first ([`Confirm`]), then
    /// [`Self::clear_confirmed`].
    pub fn clear_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_session_in(PaneId::Main, window, cx);
    }

    /// [`Self::clear_session`] of `at`'s. The question is the main window's.
    pub(crate) fn clear_session_in(
        &mut self,
        at: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        let Some(tab) = pane.tab.clone() else {
            return;
        };
        let count = pane.read(|s| s.messages.len()).unwrap_or(0);
        if !clear_asks_first(count) {
            self.clear_confirmed_in(at, window, cx);
            return;
        }
        // An answer to another question isn't one to this.
        if self.confirm.is_none() {
            self.confirm = Some(Confirm {
                message: CLEAR_CONFIRM.into(),
                yes: OnYes::Clear(at, tab),
            });
            cx.notify();
            if !at.in_main_window() {
                crate::main_window::show(self.main_window, cx);
            }
        }
    }

    /// Clear, confirmed: the composer's `createNewSession()` (its new
    /// session remembers this one), then marks the previous session read
    /// (`notifications.markSessionRead(oldId)`, ChatSurface.tsx:2509, U15a2)
    /// and drops its tab without binding a neighbour; the new session binds
    /// (and joins the strip) when the chat makes it.
    pub fn clear_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_confirmed_in(PaneId::Main, window, cx);
    }

    /// [`Self::clear_confirmed`] in `at`, whose window is `window`. The split
    /// pane's tab goes once its new session is here; a pop-out has no tabs,
    /// and the main window's stay.
    pub(crate) fn clear_confirmed_in(
        &mut self,
        at: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(composer) = self.pane(at, cx).and_then(|p| p.composer) else {
            return;
        };
        let old = composer.read(cx).model().session_id().map(str::to_owned);
        composer.update(cx, |c, cx| c.clear_session(window, cx));
        if let Some(old) = old {
            self.mark_session_read(&old, cx);
            match at {
                PaneId::Main => {
                    let effects = self.state.drop_tab(&old);
                    self.run(effects, cx);
                }
                PaneId::Split => self.split.cleared = Some(old),
                PaneId::Window(_) => {}
            }
        }
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// The notice panels (U04m)

/// One of ChatSurface's notice panels (:2635–2659), in its mount order
/// ([`NoticeKind::ALL`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoticeKind {
    /// `FastModeNoticePanel` (`session.fastModeNotice`).
    FastMode,
    /// `ModelSwitchNoticePanel` (`session.modelSwitchNotice`).
    ModelSwitch,
    /// `ModelChatCommandNoticePanel` (`session.chatCommandModelNotice`).
    ModelChatCommand,
    /// `AdvisorDisabledNoticePanel` (`session.advisorDisabledNotice`).
    AdvisorDisabled,
    /// `AutoModeOffNoticePanel` (`session.autoModeOffNotice`).
    AutoModeOff,
    /// `ModeChangeRefusedNoticePanel` (`session.modeChangeRefusedNotice`).
    ModeChangeRefused,
}

impl NoticeKind {
    /// ChatSurface's order (:2635, :2639, :2643, :2647, :2652, :2656).
    pub const ALL: [NoticeKind; 6] = [
        NoticeKind::FastMode,
        NoticeKind::ModelSwitch,
        NoticeKind::ModelChatCommand,
        NoticeKind::AdvisorDisabled,
        NoticeKind::AutoModeOff,
        NoticeKind::ModeChangeRefused,
    ];

    /// The notice in the session's state (`null` when none).
    pub fn of(self, s: &ChatState) -> &Value {
        match self {
            NoticeKind::FastMode => &s.fast_mode_notice,
            NoticeKind::ModelSwitch => &s.model_switch_notice,
            NoticeKind::ModelChatCommand => &s.chat_command_model_notice,
            NoticeKind::AdvisorDisabled => &s.advisor_disabled_notice,
            NoticeKind::AutoModeOff => &s.auto_mode_off_notice,
            NoticeKind::ModeChangeRefused => &s.mode_change_refused_notice,
        }
    }

    /// The hook's `dismiss…Notice()`.
    pub fn dismiss(self, s: &mut ChatState) {
        match self {
            NoticeKind::FastMode => s.dismiss_fast_mode_notice(),
            NoticeKind::ModelSwitch => s.dismiss_model_switch_notice(),
            NoticeKind::ModelChatCommand => s.dismiss_chat_command_model_notice(),
            NoticeKind::AdvisorDisabled => s.dismiss_advisor_disabled_notice(),
            NoticeKind::AutoModeOff => s.dismiss_auto_mode_off_notice(),
            NoticeKind::ModeChangeRefused => s.dismiss_mode_change_refused_notice(),
        }
    }

    /// The panel's `data-pane-name` (its element's selector).
    pub fn pane(self) -> &'static str {
        match self {
            NoticeKind::FastMode => "fast-mode-notice",
            NoticeKind::ModelSwitch => "model-switch-notice",
            NoticeKind::ModelChatCommand => "model-chat-command-notice",
            NoticeKind::AdvisorDisabled => "advisor-disabled-notice",
            NoticeKind::AutoModeOff => "auto-mode-off-notice",
            NoticeKind::ModeChangeRefused => "mode-change-refused-notice",
        }
    }

    /// The panel's × (its selector).
    pub fn dismiss_selector(self) -> &'static str {
        match self {
            NoticeKind::FastMode => "fast-mode-notice-dismiss",
            NoticeKind::ModelSwitch => "model-switch-notice-dismiss",
            NoticeKind::ModelChatCommand => "model-chat-command-notice-dismiss",
            NoticeKind::AdvisorDisabled => "advisor-disabled-notice-dismiss",
            NoticeKind::AutoModeOff => "auto-mode-off-notice-dismiss",
            NoticeKind::ModeChangeRefused => "mode-change-refused-notice-dismiss",
        }
    }

    /// The panel's × `aria-label` (each panel's button: `"Dismiss"`, except
    /// `ModelChatCommandNoticePanel.tsx:84`'s `"Dismiss model switch notice"`).
    pub fn dismiss_label(self) -> &'static str {
        match self {
            NoticeKind::ModelChatCommand => "Dismiss model switch notice",
            _ => "Dismiss",
        }
    }

    /// The panel's muted detail (its selector).
    pub fn detail_selector(self) -> &'static str {
        match self {
            NoticeKind::FastMode => "fast-mode-notice-detail",
            NoticeKind::ModelSwitch => "model-switch-notice-detail",
            NoticeKind::ModelChatCommand => "model-chat-command-notice-detail",
            NoticeKind::AdvisorDisabled => "advisor-disabled-notice-detail",
            NoticeKind::AutoModeOff => "auto-mode-off-notice-detail",
            NoticeKind::ModeChangeRefused => "mode-change-refused-notice-detail",
        }
    }

    /// How long the panel shows `notice` before it dismisses it (each
    /// panel's `useEffect(() => { if (!notice) return; setTimeout(onDismiss,
    /// …) }, [notice, onDismiss])`), none when it stays: no notice, or a
    /// chat-command switch with its unrecognized-model warning (CC 2.1.316,
    /// ModelChatCommandNoticePanel.tsx:57).
    pub fn fade_ms(self, notice: &Value) -> Option<u64> {
        if !truthy(notice) {
            return None;
        }
        Some(match self {
            // `AUTO_DISMISS_MS = 8_000` (FastModeNoticePanel.tsx:60,
            // ModelSwitchNoticePanel.tsx:36, AutoModeOffNoticePanel.tsx:25).
            NoticeKind::FastMode | NoticeKind::ModelSwitch | NoticeKind::AutoModeOff => 8_000,
            NoticeKind::ModelChatCommand => {
                if prop(Some(notice), "unrecognizedModelWarning").is_some_and(truthy) {
                    return None;
                }
                8_000
            }
            // "a longer window than info-only toasts" (:39).
            NoticeKind::AdvisorDisabled => 20_000,
            // ModeChangeRefusedNoticePanel.tsx:27.
            NoticeKind::ModeChangeRefused => 10_000,
        })
    }
}

/// What a panel's click does on the bound session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeAct {
    /// The × (and the fade): `dismiss…Notice()`.
    Dismiss(NoticeKind),
    /// AdvisorDisabledNoticePanel's Re-enable:
    /// `reEnableAdvisor(notice.previousAdvisor)`.
    ReEnableAdvisor(String),
}

impl NoticeAct {
    /// Runs it on the session's state machine.
    pub fn apply(&self, s: &mut ChatState, env: &mut dyn ClientEnv) -> Vec<Effect> {
        match self {
            NoticeAct::Dismiss(kind) => {
                kind.dismiss(s);
                Vec::new()
            }
            NoticeAct::ReEnableAdvisor(model) => s.re_enable_advisor(model, env),
        }
    }
}

/// A panel's colors: `border-{c}-500/40 bg-{c}-500/10 text-{c}-100` with
/// the icon `text-{c}-400`; the chat-command switch's accent
/// (`border-[var(--accent)]/30 bg-[var(--accent)]/8
/// text-[var(--foreground)]`, the icon `text-[var(--accent)]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Emerald,
    Amber,
    Accent,
}

/// The unrecognized-model warning under a chat-command switch
/// (`UnrecognizedModelWarningText`): its text with the docs link's range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarningLine {
    pub text: String,
    pub link: Range<usize>,
}

/// What a notice panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticePanel {
    pub kind: NoticeKind,
    pub tone: NoticeTone,
    pub icon: IconName,
    /// The `font-medium` lead.
    pub headline: String,
    /// The muted span after it (`hidden … sm:inline`: shown from 640 px).
    pub detail: Option<String>,
    /// The detail is one truncated line (`truncate`).
    pub detail_truncates: bool,
    /// The detail's `title` (ModeChangeRefused's reason).
    pub detail_title: Option<String>,
    /// The ×'s `aria-label`.
    pub dismiss_label: &'static str,
    /// AdvisorDisabled's Re-enable: the advisor it turns back on.
    pub re_enable: Option<String>,
    pub warning: Option<WarningLine>,
}

impl NoticePanel {
    /// The panel, without the advisor to bring back once it isn't `offered`.
    fn without_advisor(mut self, offered: bool) -> NoticePanel {
        if !offered && self.re_enable.take().is_some() {
            self.detail = None;
        }
        self
    }
}

/// `OPUS48_FAST_MIGRATE_HINT` (fast-mode.ts:122).
pub use claudius_status::picker::OPUS48_FAST_MIGRATE_HINT;
/// `UNKNOWN_MODEL_WINDOW_DOCS_URL` (model-recognition.ts:36).
pub const UNKNOWN_MODEL_WINDOW_DOCS_URL: &str = "https://code.claude.com/docs/en/model-config#correct-the-window-for-a-gateway-or-custom-model-id";
/// `UNKNOWN_MODEL_WINDOW_LINK_TEXT` (model-recognition.ts:40).
pub const UNKNOWN_MODEL_WINDOW_LINK_TEXT: &str = "set the window";
/// Tailwind's `sm` breakpoint (`--breakpoint-sm: 40rem`): narrower windows
/// hide the panels' muted detail (`hidden … sm:inline`).
pub const SM_BREAKPOINT_PX: f32 = 640.;

/// `` `${v}` `` (`undefined` for a missing key; an object that can't be
/// made a primitive throws in the TS and shows nothing here).
fn template(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(v) => claudius_core::js_string::to_js_string(v).unwrap_or_default(),
    }
}

/// `{v}` as a React child: a string or a number shows, `null`,
/// `undefined` and booleans render nothing (an object would throw).
fn child_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(claudius_agent::js::number_to_string(
            n.as_f64().unwrap_or(f64::NAN),
        )),
        _ => None,
    }
}

/// `shortModel(m)` (ModelChatCommandNoticePanel.tsx:46):
/// `m.replace(/^claude-/, "").replace(/-\d{8}$/, "")`.
pub fn short_model(m: &str) -> String {
    let s = m.strip_prefix("claude-").unwrap_or(m);
    let b = s.as_bytes();
    if b.len() >= 9 && b[b.len() - 9] == b'-' && b[b.len() - 8..].iter().all(u8::is_ascii_digit) {
        return s[..s.len() - 9].to_owned();
    }
    s.to_owned()
}

/// `UnrecognizedModelWarningText({ text })` (:111): the last "set the
/// window" is the link; text without it gets " Set the window" appended
/// as the link.
pub fn warning_line(text: &str) -> WarningLine {
    match text.rfind(UNKNOWN_MODEL_WINDOW_LINK_TEXT) {
        Some(at) => WarningLine {
            text: text.to_owned(),
            link: at..at + UNKNOWN_MODEL_WINDOW_LINK_TEXT.len(),
        },
        None => {
            let at = text.len() + 1;
            WarningLine {
                text: format!("{text} Set the window"),
                link: at..at + "Set the window".len(),
            }
        }
    }
}

/// `modeChangeRefusedText(requested, mode)`
/// (ModeChangeRefusedNoticePanel.tsx:29): each mode's
/// `PERMISSION_MODE_META` label, else the mode itself.
pub fn mode_change_refused_text(
    requested: Option<&Value>,
    mode: Option<&Value>,
    kind: Option<&Value>,
) -> String {
    let label = |v: Option<&Value>| {
        let m = template(v);
        claudius_status::modes::mode_meta(&m)
            .map(|meta| meta.label.to_owned())
            .unwrap_or(m)
    };
    let (requested, mode) = (label(requested), label(mode));
    if kind.and_then(Value::as_str) == Some("substituted") {
        return format!("Asked for {requested}: the session switched to {mode} instead.");
    }
    format!("Couldn't switch to {requested}: the session refused. Still in {mode}.")
}

/// What `kind`'s panel shows for `notice`, or nothing (`if (!notice)
/// return null`).
pub fn notice_panel(kind: NoticeKind, notice: &Value) -> Option<NoticePanel> {
    if !truthy(notice) {
        return None;
    }
    let n = Some(notice);
    let field = |k: &str| prop(n, k);
    let is = |k: &str, v: &str| field(k).and_then(Value::as_str) == Some(v);
    let base = |tone, icon, headline: String| NoticePanel {
        kind,
        tone,
        icon,
        headline,
        detail: None,
        detail_truncates: false,
        detail_title: None,
        dismiss_label: "Dismiss",
        re_enable: None,
        warning: None,
    };
    Some(match kind {
        // FastModeNoticePanel.tsx:78–107.
        NoticeKind::FastMode => {
            let model_switch = is("kind", "model-switch");
            let now_supported = field("nowSupported").is_some_and(truthy);
            let positive = if model_switch {
                now_supported
            } else {
                is("kind", "recovered")
            };
            let tone = if positive {
                NoticeTone::Emerald
            } else {
                NoticeTone::Amber
            };
            let model = template(field("model"));
            let (headline, detail) = if is("kind", "deprecation") {
                (
                    child_text(field("text")).unwrap_or_default(),
                    OPUS48_FAST_MIGRATE_HINT.to_owned(),
                )
            } else if model_switch {
                if now_supported {
                    (
                        format!("Fast mode is now available on {model}"),
                        "You can turn it on for this session.".to_owned(),
                    )
                } else {
                    (
                        format!("Fast mode is no longer available on {model}"),
                        "Running in normal mode on this model.".to_owned(),
                    )
                }
            } else if is("kind", "cooldown") {
                (
                    "Fast mode temporarily unavailable".to_owned(),
                    claudius_status::line::fast_mode_disabled_reason_label(
                        field("reason").and_then(Value::as_str),
                    )
                    .to_owned(),
                )
            } else {
                (
                    "Fast mode reset \u{2014} back to fast".to_owned(),
                    "Now using fast mode again.".to_owned(),
                )
            };
            NoticePanel {
                detail: Some(detail),
                ..base(tone, IconName::Zap, headline)
            }
        }
        // ModelSwitchNoticePanel.tsx:57–75.
        NoticeKind::ModelSwitch => {
            let target = field("attempted")
                .and_then(Value::as_str)
                .filter(|a| !a.is_empty())
                .unwrap_or("default");
            NoticePanel {
                detail: child_text(field("error")).filter(|e| !e.is_empty()),
                detail_truncates: true,
                ..base(
                    NoticeTone::Amber,
                    IconName::Cpu,
                    format!("Couldn't switch to {target}"),
                )
            }
        }
        // ModelChatCommandNoticePanel.tsx:63–101.
        NoticeKind::ModelChatCommand => {
            let model = match field("model") {
                Some(Value::String(m)) => short_model(m),
                other => template(other),
            };
            let detail = if is("reason", "auto") {
                "\u{b7} Automatic fallback (rate limit)"
            } else {
                "\u{b7} Your pick becomes the default for new sessions"
            };
            NoticePanel {
                detail: Some(detail.to_owned()),
                detail_truncates: true,
                dismiss_label: "Dismiss model switch notice",
                warning: field("unrecognizedModelWarning")
                    .filter(|w| truthy(w))
                    .and_then(Value::as_str)
                    .map(warning_line),
                ..base(
                    NoticeTone::Accent,
                    IconName::Cpu,
                    format!("Switched to {model}"),
                )
            }
        }
        // AdvisorDisabledNoticePanel.tsx:46–84.
        NoticeKind::AdvisorDisabled => {
            let previous = field("previousAdvisor");
            let raw = previous.and_then(Value::as_str).unwrap_or_default();
            let label = claudius_composer::dispatch::helpers::badge_advisor_label(raw)
                .or_else(|| child_text(previous))
                .unwrap_or_default();
            NoticePanel {
                detail: Some("Re-enable if needed.".to_owned()),
                re_enable: Some(raw.to_owned()),
                ..base(
                    NoticeTone::Amber,
                    IconName::BrainCircuit,
                    format!("Advisor ({label}) cleared on model change"),
                )
            }
        }
        // AutoModeOffNoticePanel.tsx:43–60; `autoModeOffNoticeText`
        // (permission-modes.ts:86).
        NoticeKind::AutoModeOff => NoticePanel {
            detail: Some("Switched to default permissions.".to_owned()),
            ..base(
                NoticeTone::Amber,
                IconName::ShieldAlert,
                format!(
                    "Auto mode is off: {} doesn't support auto mode.",
                    template(field("model"))
                ),
            )
        },
        // ModeChangeRefusedNoticePanel.tsx:50–79.
        NoticeKind::ModeChangeRefused => {
            let reason = child_text(field("reason")).filter(|r| !r.is_empty());
            NoticePanel {
                detail_title: reason.clone(),
                detail: reason,
                detail_truncates: true,
                ..base(
                    NoticeTone::Amber,
                    IconName::ShieldAlert,
                    mode_change_refused_text(field("requested"), field("mode"), field("kind")),
                )
            }
        }
    })
}

/// Where a panel's click goes with no live chat bound: `(session id,
/// act)` (tests over the fixture).
pub type NoticeSink = Arc<dyn Fn(&str, &NoticeAct) + Send + Sync>;

/// The panels' state on the shell: the armed fades and the window width.
#[derive(Default)]
pub(crate) struct Notices {
    /// Each pane's panels' fades, with the notice each was armed for.
    fades: Vec<(PaneId, NoticeKind, Value, Task<()>)>,
    /// The viewport's width at the last render.
    width: Pixels,
    sink: Option<NoticeSink>,
    /// Each pane's ContextWarningBanner clock while compacting (U09n): when
    /// its status line's `compacting` turned on, and the 150 ms tick.
    compact_clock: HashMap<PaneId, (Instant, Task<()>)>,
    /// The "Resume from summary" offer the user last answered in each pane
    /// (`resumeOfferAnswered`, U09r), with the chat route's pathname it was
    /// answered on: ChatSurface's state, so it goes when the page leaves
    /// that route (a remount). A pop-out's has none.
    resume_answered: HashMap<PaneId, (String, String)>,
    /// `MemoryIndexLimitNotice`'s check and dismissals (CC 2.1.354).
    pub(crate) memory: crate::chat_notices::MemoryNotice,
}

impl Notices {
    /// The window `at` was in is gone.
    pub(crate) fn drop_pane(&mut self, at: PaneId) {
        self.fades.retain(|(p, ..)| *p != at);
        self.memory.drop_pane(at);
        self.compact_clock.remove(&at);
        self.resume_answered.remove(&at);
    }
}

/// Before each render: the window width, and the fades of the bound
/// session's notices. A notice gets its timer when it shows; one that
/// changed or went loses its own (the effect's cleanup); off the chat
/// route none runs, and a panel shown again starts anew, as a remount.
pub(crate) fn sync_notices(this: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    this.notices.width = window.viewport_size().width;
    let here = this.state.route().pathname();
    let on_chat = this.chat_tab().is_some();
    (this.notices.resume_answered)
        .retain(|at, (path, _)| !at.in_main_window() || (on_chat && *path == here));
    for at in [PaneId::Main, PaneId::Split] {
        sync_pane_notices(this, at, cx);
    }
}

/// [`sync_notices`] for what `at` shows of its own session.
pub(crate) fn sync_pane_notices(this: &mut Shell, at: PaneId, cx: &mut Context<Shell>) {
    sync_compact_clock(this, at, cx);
    crate::chat_notices::sync_memory_notice(this, at, cx);
    crate::chat_surface_banners::sync_pane_banners(this, at, cx);
    let current: Vec<(NoticeKind, Value)> = this
        .pane(at, cx)
        .and_then(|p| {
            p.read(|s| {
                NoticeKind::ALL
                    .iter()
                    .filter(|k| k.fade_ms(k.of(s)).is_some())
                    .map(|k| (*k, k.of(s).clone()))
                    .collect()
            })
        })
        .unwrap_or_default();
    this.notices
        .fades
        .retain(|(p, k, v, _)| *p != at || current.iter().any(|(ck, cv)| ck == k && cv == v));
    for (kind, notice) in current {
        if this
            .notices
            .fades
            .iter()
            .any(|(p, k, ..)| *p == at && *k == kind)
        {
            continue;
        }
        let Some(ms) = kind.fade_ms(&notice) else {
            continue;
        };
        let key = notice.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            this.update(cx, |this, cx| this.fade_notice(at, kind, &key, cx))
                .ok();
        });
        this.notices.fades.push((at, kind, notice, task));
    }
}

/// The notice panels over the tab's session, in ChatSurface's order.
pub(crate) fn notice_panels_el(p: &Pane, h: &NoticeHost) -> Vec<AnyElement> {
    let panels: Vec<NoticePanel> = p
        .read(|s| {
            NoticeKind::ALL
                .iter()
                .filter_map(|k| notice_panel(*k, k.of(s)))
                .map(|p| p.without_advisor(s.advisor_offered()))
                .collect()
        })
        .unwrap_or_default();
    if panels.is_empty() {
        return Vec::new();
    }
    let c = Colors::of(h.theme);
    let wide = h.width >= px(SM_BREAKPOINT_PX);
    panels.iter().map(|p| panel_el(p, wide, h, &c)).collect()
}

/// `c-500/{pct}`.
fn step_alpha(name: &str, pct: f32) -> Hsla {
    Hsla {
        a: pct,
        ..Colors::step(name)
    }
}

/// A panel's `(border, background, text, icon)` colours in `theme`: its
/// `tone` and `iconTone`. FastModeNoticePanel's text takes its hue's 800
/// step on the light themes (`text-emerald-100 light-theme:text-emerald-800`,
/// the same in amber; U12j1); the other amber panels write `text-amber-100`
/// alone, so theirs stays.
pub(crate) fn tone_colors(
    kind: NoticeKind,
    tone: NoticeTone,
    theme: ThemeName,
    c: &Colors,
) -> (Hsla, Hsla, Hsla, Hsla) {
    let text = |base: &'static str, light: &'static str| match kind {
        NoticeKind::FastMode => Colors::step(theme.light_theme(base, light)),
        _ => Colors::step(base),
    };
    match tone {
        NoticeTone::Emerald => (
            step_alpha("emerald-500", 0.4),
            step_alpha("emerald-500", 0.1),
            text("emerald-100", "emerald-800"),
            Colors::step("emerald-400"),
        ),
        NoticeTone::Amber => (
            step_alpha("amber-500", 0.4),
            step_alpha("amber-500", 0.1),
            text("amber-100", "amber-800"),
            Colors::step("amber-400"),
        ),
        NoticeTone::Accent => (
            c.alpha(c.accent, 30.),
            c.alpha(c.accent, 8.),
            c.foreground,
            c.accent,
        ),
    }
}

/// One panel: `border-y {tone} px-4 py-1.5 text-xs`, its row in the chat
/// column (`mx-auto flex max-w-[var(--chat-col)] items-center gap-2`).
fn panel_el(p: &NoticePanel, wide: bool, h: &NoticeHost, c: &Colors) -> AnyElement {
    let (theme, col) = (h.theme, h.col());
    let (border, bg, text, icon_color) = tone_colors(p.kind, p.tone, theme, c);
    let kind = p.kind;
    let detail_name = kind.detail_selector();
    let detail = p.detail.clone().filter(|_| wide).map(|d| {
        let el = div()
            .debug_selector(move || detail_name.into())
            .text_color(c.muted)
            .child(d);
        let el = if p.detail_truncates {
            el.min_w_0().truncate()
        } else {
            el.min_w_0()
        };
        match &p.detail_title {
            Some(title) => el
                .id("notice-detail")
                .tooltip(tooltip(title.clone()))
                .into_any_element(),
            None => el.into_any_element(),
        }
    });
    let re_enable = p.re_enable.clone().map(|model| {
        div()
            .id("advisor-disabled-notice-re-enable")
            .pressable(A11yRole::Button, "Re-enable", c.accent)
            .debug_selector(|| "advisor-disabled-notice-re-enable".into())
            .ml_auto()
            .flex_none()
            .rounded(px(4.))
            .border_1()
            .border_color(step_alpha("amber-500", 0.4))
            .px(px(8.))
            .py(px(2.))
            .text_color(Colors::step("amber-200"))
            .hover(|d| d.bg(step_alpha("amber-500", 0.2)))
            .child("Re-enable")
            .on_click(h.on(move |this, at, _, cx| {
                this.notice_act_in(at, NoticeAct::ReEnableAdvisor(model.clone()), cx)
            }))
            .a11y()
    });
    let has_button = re_enable.is_some();
    let dismiss_name = kind.dismiss_selector();
    let x = div()
        .id(dismiss_name)
        .pressable(A11yRole::Button, kind.dismiss_label(), c.accent)
        .debug_selector(move || dismiss_name.into())
        .when(!has_button, |d| d.ml_auto())
        .flex_none()
        .rounded(px(4.))
        .p(px(2.))
        .hover({
            let bg = c.panel;
            move |d| d.bg(bg)
        })
        .child(icon(IconName::X, 14., c.muted))
        .on_click(h.on(move |this, at, _, cx| this.notice_act_in(at, NoticeAct::Dismiss(kind), cx)))
        .a11y();
    let warning = p.warning.clone().map(|w| {
        let amber = Colors::step("amber-200");
        let link = w.link.clone();
        let link_label = w.text[link.clone()].to_owned();
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(amber),
                wavy: false,
            }),
            ..Default::default()
        };
        div()
            .debug_selector(|| "model-unrecognized-warning".into())
            .w_full()
            .max_w(col)
            .mx_auto()
            .mt(px(4.))
            .flex()
            .items_start()
            .gap(px(8.))
            .rounded(px(4.))
            .border_1()
            .border_color(step_alpha("amber-500", 0.3))
            .bg(step_alpha("amber-500", 0.1))
            .px(px(8.))
            .py(px(4.))
            .text_color(amber)
            .child(div().mt(px(1.)).flex_none().child(icon(
                IconName::TriangleAlert,
                14.,
                Colors::step("amber-400"),
            )))
            .child(
                div()
                    .id("model-unrecognized-warning-link")
                    .pressable(A11yRole::Link, link_label, c.accent)
                    .debug_selector(|| "model-unrecognized-warning-text".into())
                    .on_click(|ev: &ClickEvent, _, cx| {
                        if matches!(ev, ClickEvent::Keyboard(_)) {
                            crate::link_target::open(UNKNOWN_MODEL_WINDOW_DOCS_URL, cx);
                        }
                    })
                    .min_w_0()
                    .child(
                        InteractiveText::new(
                            "model-unrecognized-warning-text",
                            StyledText::new(w.text).with_highlights([(link.clone(), underline)]),
                        )
                        .on_click(vec![link], |_, _, cx| {
                            crate::link_target::open(UNKNOWN_MODEL_WINDOW_DOCS_URL, cx);
                        }),
                    )
                    .a11y(),
            )
    });
    let pane = kind.pane();
    let live_text = match &p.detail {
        Some(d) => format!("{} — {d}", p.headline),
        None => p.headline.clone(),
    };
    div()
        .id(pane)
        .a11y_message(Message::Status, Live::Polite, live_text)
        .debug_selector(move || pane.into())
        .flex_none()
        .border_t_1()
        .border_b_1()
        .border_color(border)
        .bg(bg)
        .px(px(16.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(text)
        .child(
            div()
                .debug_selector(move || format!("{pane}-row"))
                .w_full()
                .max_w(col)
                .mx_auto()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_none().child(icon(p.icon, 14., icon_color)))
                .child(
                    div()
                        .debug_selector(|| "notice-headline".into())
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .child(p.headline.clone()),
                )
                .children(detail)
                .children(re_enable)
                .child(x),
        )
        .children(warning)
        .pane(pane)
        .into_any_element()
}

impl Shell {
    /// A notice panel's click, on the bound session: its live chat, else
    /// the sink a test set over the fixture.
    pub fn notice_act(&mut self, act: NoticeAct, cx: &mut Context<Self>) {
        self.notice_act_in(PaneId::Main, act, cx);
    }

    /// [`Self::notice_act`] on `at`'s session.
    fn notice_act_in(&mut self, at: PaneId, act: NoticeAct, cx: &mut Context<Self>) {
        let Some(pane) = self.pane(at, cx) else {
            return;
        };
        let Some(tab) = pane.tab else { return };
        let chat = match at {
            PaneId::Main => self.chat_for_session(&tab),
            _ => pane.chat,
        };
        if let Some(chat) = chat {
            match act {
                NoticeAct::Dismiss(_) => chat.on_shown(&tab, move |s, env| act.apply(s, env)),
                NoticeAct::ReEnableAdvisor(_) => chat.tell(&tab, move |s, env| act.apply(s, env)),
            };
        } else if let Some(sink) = self.notices.sink.clone() {
            sink(&tab, &act);
        }
        cx.notify();
    }

    /// The viewport's width at the last render (the chat column's).
    pub(crate) fn notices_width(&self) -> Pixels {
        self.notices.width
    }

    /// Where the panels' clicks go with no live chat bound (tests over the
    /// fixture).
    pub fn set_notice_sink(&mut self, sink: NoticeSink) {
        self.notices.sink = Some(sink);
    }

    /// The panels whose fade is armed, in arming order (tests).
    pub fn notice_fades(&self) -> Vec<NoticeKind> {
        self.notices.fades.iter().map(|(_, k, ..)| *k).collect()
    }

    /// A fade's timer fired: the panel dismisses the notice it was armed
    /// for, if it still shows it.
    fn fade_notice(
        &mut self,
        at: PaneId,
        kind: NoticeKind,
        notice: &Value,
        cx: &mut Context<Self>,
    ) {
        let shown = self.pane(at, cx);
        if shown.and_then(|p| p.read(|s| kind.of(s) == notice)) == Some(true) {
            self.notice_act_in(at, NoticeAct::Dismiss(kind), cx);
        }
    }
}

// ---------------------------------------------------------------------------
// ContextWarningBanner (U09n)

/// The threshold's `localStorage` key (useContextWarning.ts:26).
pub const CONTEXT_WARNING_KEY: &str = "claudius.contextWarningPct";
/// `DEFAULT_PCT` (useContextWarning.ts:30).
pub const CONTEXT_WARNING_DEFAULT_PCT: f64 = 90.0;
/// The marquee's cells and its filled window (ContextWarningBanner.tsx:20).
pub const MARQUEE_SEGMENTS: u64 = 30;
pub const MARQUEE_WINDOW: u64 = 6;
/// The elapsed clock's interval (`setInterval(…, 150)`, :78).
pub const COMPACT_TICK_MS: u64 = 150;
/// `COMPACTION_STALL_HINT_SEC` (compaction-stall.ts:11).
pub const COMPACTION_STALL_HINT_SEC: u64 = 20;
/// `compactionStallHint`'s line.
pub const COMPACTION_STALL_HINT: &str =
    "Still compacting \u{2014} larger conversations take longer to summarize.";
/// The button's `title` mid-turn, and otherwise (:131).
pub const COMPACT_BLOCKED_TITLE: &str = "Wait for the current turn to finish";
pub const COMPACT_TITLE: &str = "Summarize earlier turns to free up context";

/// `readSnapshot()` (useContextWarning.ts:55): `parseInt(raw, 10)`; no key
/// or not a finite number is the default; else clamped to 0..=100 and
/// rounded.
pub fn context_warning_pct(raw: Option<&str>) -> f64 {
    let Some(raw) = raw else {
        return CONTEXT_WARNING_DEFAULT_PCT;
    };
    let n = parse_int(raw);
    if !n.is_finite() {
        return CONTEXT_WARNING_DEFAULT_PCT;
    }
    claudius_core::image_size::js_round(n.clamp(0.0, 100.0))
}

/// `shouldShowContextWarning(percentage, thresholdPct)`
/// (useContextWarning.ts:109): over the window always; a threshold of 100
/// ("Never") silences the soft nudge; else at or past the threshold.
pub fn should_show_context_warning(percentage: Option<f64>, threshold: f64) -> bool {
    let Some(p) = percentage.filter(|p| p.is_finite()) else {
        return false;
    };
    if p > 100.0 {
        return true;
    }
    if threshold >= 100.0 {
        return false;
    }
    p >= threshold
}

/// `isContextWindowExceeded` (context-overflow.ts:23): strictly over 100%,
/// on the raw percentage.
pub fn context_window_exceeded(percentage: f64) -> bool {
    percentage.is_finite() && percentage > 100.0
}

/// `compactionStallHint(elapsedSec)` (compaction-stall.ts:13).
pub fn compaction_stall_hint(elapsed_sec: u64) -> Option<&'static str> {
    (elapsed_sec >= COMPACTION_STALL_HINT_SEC).then_some(COMPACTION_STALL_HINT)
}

/// `formatElapsed(totalSec)` (ContextWarningBanner.tsx:23): `m:ss`.
pub fn format_compact_elapsed(total_sec: u64) -> String {
    format!("{}:{:02}", total_sec / 60, total_sec % 60)
}

/// The indeterminate bar (:89): 30 cells, a 6-cell filled window whose
/// head moves one cell per 150 ms.
pub fn compact_marquee(elapsed_ms: u64) -> String {
    let head = (elapsed_ms / COMPACT_TICK_MS) % MARQUEE_SEGMENTS;
    (0..MARQUEE_SEGMENTS)
        .map(|i| {
            if (i + MARQUEE_SEGMENTS - head) % MARQUEE_SEGMENTS < MARQUEE_WINDOW {
                '\u{25b0}'
            } else {
                '\u{25b1}'
            }
        })
        .collect()
}

/// What ChatSurface reads to mount the banner (:2895) and what the banner
/// reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BannerInputs {
    /// `ctxSummary?.percentage` (`None`: no reading for this session).
    pub percentage: Option<f64>,
    /// CC 2.1.334 — the banner's reading (`contextWarningReading`): measures
    /// toward `autoCompactThreshold` when auto-compact is on, else the window.
    pub reading: Option<claudius_status::picker::ContextWarningReading>,
    /// `useContextWarningPct().value`.
    pub threshold: f64,
    /// The status line's `compacting` (U09h's latch).
    pub compacting: bool,
    /// `ctxSettling`.
    pub settling: bool,
    /// `session.pending`.
    pub pending: bool,
    /// The "Resume from summary" offer shows (it carries its own Compact).
    pub resume_offer: bool,
    /// Milliseconds since `compacting` turned on.
    pub elapsed_ms: u64,
}

/// The banner's tone: amber, red from 95% (`pct >= 95`, :62).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Amber,
    Red,
}

/// The banner as it draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextBanner {
    /// `Math.round(percentage)`.
    pub pct: i64,
    pub tone: BannerTone,
    pub compacting: bool,
    /// The bold line and the lighter text after it.
    pub headline: String,
    pub note: Option<String>,
    /// The exceeded state's note (`context-exceeded-note`).
    pub exceeded: bool,
    /// The button: disabled (`compacting || blocked`), its label and title.
    pub disabled: bool,
    pub button: &'static str,
    pub title: &'static str,
    /// While compacting: the elapsed `m:ss`, the bar and the stall hint.
    pub elapsed: Option<String>,
    pub marquee: Option<String>,
    pub stall: Option<&'static str>,
}

/// `(showContextWarning || compacting) && <ContextWarningBanner …/>`
/// (ChatSurface.tsx:2232, :2895), and what it shows (ContextWarningBanner.tsx).
pub fn context_banner(i: &BannerInputs) -> Option<ContextBanner> {
    let warns = match i.reading.as_ref() {
        Some(r) => {
            claudius_status::picker::should_show_context_warning_reading(Some(r), i.threshold)
        }
        None => should_show_context_warning(i.percentage, i.threshold),
    };
    let show = !i.settling && !i.resume_offer && warns;
    if !show && !i.compacting {
        return None;
    }
    // `percentage={ctxSummary?.percentage ?? 0}`.
    let percentage = i.percentage.unwrap_or(0.0);
    let pct = claudius_core::image_size::js_round(percentage) as i64;
    let toward_compact = i
        .reading
        .is_some_and(|r| r.basis == claudius_status::picker::ContextWarningBasis::AutoCompact);
    let raw_nudge = i.reading.map_or(percentage, |r| r.nudge_pct);
    let nudge_pct = claudius_core::image_size::js_round(raw_nudge) as i64;
    let left_until_compact = claudius_status::picker::percent_left_until_auto_compact(raw_nudge);
    let exceeded = context_window_exceeded(percentage);
    let tone = if pct >= 95 || nudge_pct >= 95 {
        BannerTone::Red
    } else {
        BannerTone::Amber
    };
    let blocked = i.pending && !i.compacting;
    let (headline, note) = if i.compacting {
        ("Compacting conversation\u{2026}".to_owned(), None)
    } else if exceeded {
        (
            format!("Context window exceeded \u{2014} {pct}% full"),
            Some("\u{2014} over the model's context limit; compact now to continue.".to_owned()),
        )
    } else if toward_compact {
        (
            format!("Context left until auto-compact: {left_until_compact}%"),
            Some("\u{2014} compact now to choose when it happens.".to_owned()),
        )
    } else {
        (
            format!("Context window is {pct}% full"),
            Some(
                if i.reading.and_then(|r| r.auto_compact_enabled) == Some(false) {
                    "\u{2014} auto-compact is off; compact to free up space before the window fills."
                } else {
                    "\u{2014} compact to free up space before auto-compaction kicks in."
                }
                .to_owned(),
            ),
        )
    };
    let elapsed_sec = i.elapsed_ms / 1000;
    Some(ContextBanner {
        pct,
        tone,
        compacting: i.compacting,
        headline,
        note,
        exceeded: exceeded && !i.compacting,
        disabled: i.compacting || blocked,
        button: if i.compacting {
            "Compacting\u{2026}"
        } else {
            "Compact"
        },
        title: if blocked {
            COMPACT_BLOCKED_TITLE
        } else {
            COMPACT_TITLE
        },
        elapsed: i.compacting.then(|| format_compact_elapsed(elapsed_sec)),
        marquee: i.compacting.then(|| compact_marquee(i.elapsed_ms)),
        stall: i
            .compacting
            .then(|| compaction_stall_hint(elapsed_sec))
            .flatten(),
    })
}

/// The banner's inputs over the chat route's status line (none off the
/// chat route or without a status line).
pub fn banner_inputs(this: &Shell, cx: &gpui_kit::App) -> Option<BannerInputs> {
    banner_inputs_in(this, PaneId::Main, cx)
}

/// What `at`'s context warning shows.
pub(crate) fn context_facts(this: &Shell, at: PaneId, cx: &App) -> Option<ContextBanner> {
    context_banner(&banner_inputs_in(this, at, cx)?)
}

/// What `at`'s resume-from-summary offer shows, and its key.
pub(crate) fn resume_facts(
    this: &Shell,
    at: PaneId,
    cx: &App,
) -> Option<(ResumeSummaryOffer, String)> {
    resume_offer(&resume_inputs_in(this, at, cx)?)
}

fn banner_inputs_in(this: &Shell, at: PaneId, cx: &App) -> Option<BannerInputs> {
    let v = this.pane_status(at, cx)?;
    let v = v.read(cx);
    let props = v.props()?;
    let elapsed_ms = match this.notices.compact_clock.get(&at) {
        Some((since, _)) if v.compacting() => {
            let now = cx.background_executor().now();
            now.saturating_duration_since(*since).as_millis() as u64
        }
        _ => 0,
    };
    Some(BannerInputs {
        percentage: v.context_percent(),
        reading: claudius_status::picker::context_warning_reading(v.context_summary().as_ref()),
        threshold: context_warning_pct(this.store().get(CONTEXT_WARNING_KEY)),
        compacting: v.compacting(),
        settling: v.settling(),
        pending: props.pending,
        resume_offer: resume_facts(this, at, cx).is_some(),
        elapsed_ms,
    })
}

impl Shell {
    /// Whether the compaction banner's clock ticks.
    pub fn compact_clock_ticks(&self) -> bool {
        !self.notices.compact_clock.is_empty()
    }
}

fn is_compacting(this: &Shell, at: PaneId, cx: &App) -> bool {
    this.pane_status(at, cx)
        .is_some_and(|v| v.read(cx).compacting())
}

/// The elapsed clock (the banner's `useEffect` on `[compacting]`): it
/// starts when `compacting` turns on and ticks every 150 ms; off, it
/// stops, so the next compaction opens at 0:00.
fn sync_compact_clock(this: &mut Shell, at: PaneId, cx: &mut Context<Shell>) {
    if !is_compacting(this, at, cx) {
        this.notices.compact_clock.remove(&at);
        return;
    }
    if this.notices.compact_clock.contains_key(&at) {
        return;
    }
    let since = cx.background_executor().now();
    let tick = cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(COMPACT_TICK_MS))
                .await;
            let on = this.update(cx, |this, cx| {
                this.notices_changed(at, cx);
                // Here too: a covered window draws nothing that would stop
                // it (GP07).
                let on = is_compacting(this, at, cx);
                if !on {
                    this.notices.compact_clock.remove(&at);
                }
                on
            });
            if !on.unwrap_or(false) {
                break;
            }
        }
    });
    this.notices.compact_clock.insert(at, (since, tick));
}

/// ContextWarningBanner (ChatSurface.tsx:2895) over the pane's status
/// line: `mx-auto w-full max-w-[var(--chat-col)] px-4 pb-2`, the
/// box `rounded-md border px-3 py-2 text-[11px] leading-5`.
pub(crate) fn context_banner_el(h: &NoticeHost) -> Option<AnyElement> {
    let b = h.facts.context.as_ref()?;
    let (border, bg, text) = match b.tone {
        BannerTone::Amber => (
            step_alpha("amber-500", 0.3),
            step_alpha("amber-500", 0.1),
            Colors::step("amber-200"),
        ),
        BannerTone::Red => (
            step_alpha("red-500", 0.3),
            step_alpha("red-500", 0.1),
            Colors::step("red-200"),
        ),
    };
    let current = |a: f32| Hsla {
        a: text.a * a,
        ..text
    };
    let col = h.col();
    let sans = font(fonts::SANS);
    let medium = gpui_kit::Font {
        weight: FontWeight::MEDIUM,
        ..sans.clone()
    };
    let run = |len: usize, f: gpui_kit::Font, color: Hsla| TextRun {
        len,
        font: f,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    // The bold line, then (`ml-1 font-normal opacity-80`) the note, or
    // (`ml-1.5 font-mono font-normal tabular-nums opacity-80`) the clock.
    let mut line = b.headline.clone();
    let mut runs = vec![run(line.len(), medium.clone(), text)];
    if let Some(rest) = b.note.as_ref().or(b.elapsed.as_ref()) {
        let f = if b.compacting {
            font(fonts::MONO)
        } else {
            sans.clone()
        };
        let tail = format!(" {rest}");
        runs.push(run(tail.len(), f, current(0.8)));
        line.push_str(&tail);
    }
    let disabled = b.disabled;
    let button = div()
        .id("context-warning-compact")
        .debug_selector(move || {
            if disabled {
                "context-warning-compact-disabled".into()
            } else {
                "context-warning-compact".into()
            }
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(current(0.4))
        .bg(current(0.1))
        .px(px(8.))
        .py(px(2.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(if b.compacting {
            spinning(
                icon(IconName::LoaderCircle, 12., text),
                "context-warning-spin",
            )
            .into_any_element()
        } else {
            icon(IconName::Shrink, 12., text).into_any_element()
        })
        .child(b.button)
        .tooltip(tooltip(b.title.to_owned()))
        .map(|d| {
            if disabled {
                d.opacity(0.5)
            } else {
                let hover = current(0.2);
                d.hover(move |d| d.bg(hover))
            }
        })
        // `disabled={compacting || blocked}` (ContextWarningBanner.tsx:156):
        // out of the Tab order while disabled. `onCompact={startCompaction}`:
        // the status line's latch and the page's `/compact`, as the header's
        // button.
        .clickable_or_disabled(
            disabled,
            A11yRole::Button,
            b.button,
            h.theme,
            h.on(|this, at, window, cx| this.start_compaction_in(at, window, cx)),
        );
    let bar = b.marquee.clone().map(|m| {
        div()
            .debug_selector(|| "context-warning-progress".into())
            .mt(px(8.))
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .line_height(px(11.))
            .child(
                div()
                    .whitespace_nowrap()
                    .debug_selector(|| "context-warning-marquee".into())
                    .child(m),
            )
            .children(b.stall.map(|hint| {
                div()
                    .debug_selector(|| "compaction-stall-hint".into())
                    .mt(px(4.))
                    .font_family(fonts::SANS)
                    .line_height(px(16.))
                    .text_color(current(0.7))
                    .child(hint)
            }))
    });
    let name = if b.compacting {
        "context-warning-banner-compacting"
    } else if b.exceeded {
        "context-warning-banner-exceeded"
    } else {
        "context-warning-banner"
    };
    Some(
        div()
            .debug_selector(move || name.into())
            .flex_none()
            .w_full()
            .max_w(col)
            .mx_auto()
            .px(px(16.))
            .pb(px(8.))
            .child(
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .line_height(px(20.))
                    .text_color(text)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_none().child(icon(
                                IconName::TriangleAlert,
                                14.,
                                text,
                            )))
                            .child(
                                div()
                                    .debug_selector(|| "context-warning-text".into())
                                    .min_w_0()
                                    .flex_1()
                                    .child(StyledText::new(line).with_runs(runs)),
                            )
                            .child(button),
                    )
                    .children(bar),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// ResumeFromSummaryPanel (U09r)

/// The offer's on/off pref (useResumeFromSummary.ts:14), which "Don't ask
/// me again" turns off and Settings turns back on.
pub const RESUME_SUMMARY_KEY: &str = "claudius.resumeFromSummaryEnabled";
/// `RESUME_SUMMARY_MIN_IDLE_MINUTES` (resume-from-summary.ts:25).
pub const RESUME_SUMMARY_MIN_IDLE_MINUTES: f64 = 70.0;
/// `RESUME_SUMMARY_MIN_TOKENS` (resume-from-summary.ts:27).
pub const RESUME_SUMMARY_MIN_TOKENS: f64 = 100_000.0;
/// The panel's second line (ResumeFromSummaryPanel.tsx:49).
pub const RESUME_BODY: &str = "Resuming the full session will use a substantial portion of your usage limits. We recommend resuming from a summary.";
/// The buttons' labels and `title`s (:56–79).
pub const RESUME_SUMMARIZE_LABEL: &str = "Resume from summary (recommended)";
pub const RESUME_SUMMARIZE_TITLE: &str =
    "Run /compact: summarize the conversation so the next turn sends far fewer tokens";
pub const RESUME_CONTINUE_LABEL: &str = "Resume full session as-is";
pub const RESUME_CONTINUE_TITLE: &str = "Keep the full history; the next turn re-sends all of it";
pub const RESUME_NEVER_LABEL: &str = "Don't ask me again";
pub const RESUME_NEVER_TITLE: &str = "Turn this off in this browser. Turn it back on in Settings.";
/// "Don't ask me again"'s toast (ChatSurface.tsx:2891).
pub const RESUME_NEVER_TOAST: &str =
    "Won't ask again. Turn it back on in Settings \u{2192} Resume from summary.";

/// `readSnapshot()` (useResumeFromSummary.ts:19): on unless the store
/// holds `"false"`.
pub fn resume_summary_enabled(raw: Option<&str>) -> bool {
    raw != Some("false")
}

/// `ResumeSummaryOffer` (resume-from-summary.ts:29).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResumeSummaryOffer {
    /// Minutes since the last message, at the reading.
    pub idle_minutes: f64,
    /// The context tokens the next turn would re-send.
    pub tokens: f64,
    /// The activity time it was computed from, the dismissal key's half.
    pub last_activity_at: f64,
}

/// `lastActivityAt(messages)` (resume-from-summary.ts:49): the newest
/// `createdAt` of a message that isn't an optimistic (`pending`) bubble,
/// skipping messages without a finite one; none when nothing has one.
pub fn last_activity_at<'a>(
    messages: impl IntoIterator<Item = &'a claudius_client::types::DisplayMessage>,
) -> Option<f64> {
    let mut latest: Option<f64> = None;
    for m in messages {
        if m.pending == Some(true) {
            continue;
        }
        let Some(at) = m.created_at.filter(|at| at.is_finite()) else {
            continue;
        };
        if latest.is_none_or(|l| at > l) {
            latest = Some(at);
        }
    }
    latest
}

/// `staleResumeOffer({ lastActivityAt, totalTokens, now })`
/// (resume-from-summary.ts:67) at its default thresholds (ChatSurface
/// passes none): idle at least 70 minutes at `now` and at least 100k
/// tokens; `total_tokens` is `None` when it isn't a number.
pub fn stale_resume_offer(
    last_activity_at: Option<f64>,
    total_tokens: Option<f64>,
    now: f64,
) -> Option<ResumeSummaryOffer> {
    let at = last_activity_at?;
    if !now.is_finite() {
        return None;
    }
    let tokens = total_tokens.filter(|t| t.is_finite())?;
    if tokens < RESUME_SUMMARY_MIN_TOKENS {
        return None;
    }
    let idle_minutes = (now - at) / 60_000.0;
    if idle_minutes < RESUME_SUMMARY_MIN_IDLE_MINUTES {
        return None;
    }
    Some(ResumeSummaryOffer {
        idle_minutes,
        tokens,
        last_activity_at: at,
    })
}

/// The panel's bold line (ResumeFromSummaryPanel.tsx:46), with the
/// settings page's `formatSessionAge` / `formatTokenCount` ports.
pub fn resume_offer_title(offer: &ResumeSummaryOffer) -> String {
    format!(
        "This session is {} old and {} tokens.",
        crate::settings::format_session_age(offer.idle_minutes),
        crate::settings::format_token_count(offer.tokens)
    )
}

/// What ChatSurface reads for the offer (ChatSurface.tsx:2203–2229).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResumeInputs {
    /// `useResumeFromSummaryEnabled().enabled`.
    pub enabled: bool,
    /// `session.sessionId`, `.replaying`, `.pending`, `.readOnly`.
    pub session_id: Option<String>,
    pub replaying: bool,
    pub pending: bool,
    pub read_only: bool,
    /// The status line's `compacting` and `ctxSettling`.
    pub compacting: bool,
    pub settling: bool,
    /// `ctxSummary` (`None`: no reading for this session).
    pub reading: Option<claudius_status::picker::ContextSummary>,
    /// `lastActivityAt(session.messages)`.
    pub last_activity_at: Option<f64>,
    /// `resumeOfferAnswered`.
    pub answered: Option<String>,
}

impl ResumeInputs {
    /// Everything but the chat's last activity allows an offer.
    fn may_offer(&self) -> bool {
        let tokens = self.reading.and_then(|r| r.total_tokens);
        self.enabled
            && self.session_id.as_deref().is_some_and(|s| !s.is_empty())
            && !(self.replaying || self.pending || self.read_only)
            && !(self.compacting || self.settling)
            && tokens.is_some_and(|t| t.is_finite() && t >= RESUME_SUMMARY_MIN_TOKENS)
    }

    /// `activity` reads every message, at each draw: only where it can make an
    /// offer (GP06).
    pub fn read_activity(&mut self, activity: impl FnOnce() -> Option<f64>) {
        if self.may_offer() {
            self.last_activity_at = activity();
        }
    }
}

/// `resumeOffer` and its `resumeOfferKey` (ChatSurface.tsx:2210–2229): a
/// bound session, the pref on, not replaying, idle, writable, not
/// compacting or settling, a reading, and the reading stale; hidden once
/// answered for the same `${sessionId}:${lastActivityAt}`.
pub fn resume_offer(i: &ResumeInputs) -> Option<(ResumeSummaryOffer, String)> {
    let sid = i.session_id.as_deref().filter(|_| i.may_offer())?;
    let reading = i.reading?;
    let offer = stale_resume_offer(i.last_activity_at, reading.total_tokens, reading.read_at)?;
    let key = format!(
        "{sid}:{}",
        claudius_agent::js::number_to_string(offer.last_activity_at)
    );
    (i.answered.as_deref() != Some(key.as_str())).then_some((offer, key))
}

/// The answered key, while the page is still on the route it was
/// answered on.
fn answered_key(this: &Shell, at: PaneId) -> Option<String> {
    let (path, key) = this.notices.resume_answered.get(&at)?;
    (!at.in_main_window() || *path == this.state.route().pathname()).then(|| key.clone())
}

/// The offer's inputs over the chat route's status line and its chat
/// (none off the chat route or without a status line; no session without
/// a chat).
pub fn resume_inputs(this: &Shell, cx: &gpui_kit::App) -> Option<ResumeInputs> {
    resume_inputs_in(this, PaneId::Main, cx)
}

fn resume_inputs_in(this: &Shell, at: PaneId, cx: &App) -> Option<ResumeInputs> {
    let v = this.pane_status(at, cx)?;
    let v = v.read(cx);
    let mut i = ResumeInputs {
        enabled: resume_summary_enabled(this.store().get(RESUME_SUMMARY_KEY)),
        compacting: v.compacting(),
        settling: v.settling(),
        reading: v.context_summary(),
        answered: answered_key(this, at),
        ..ResumeInputs::default()
    };
    v.read_chat(&mut |s: &ChatState| {
        i.session_id = s.session_id.clone();
        i.replaying = s.replaying;
        i.pending = s.pending;
        i.read_only = s.read_only();
        i.read_activity(|| last_activity_at(s.messages.iter().map(|m| &**m)));
    });
    Some(i)
}

impl Shell {
    /// `setResumeOfferAnswered(resumeOfferKey)`: the offer `key` stays
    /// hidden on this route. "Resume full session as-is" (`onContinue`)
    /// is just this; "Resume from summary" (`onSummarize`) is this, then
    /// `startCompaction()` (see [`resume_offer_el`]).
    pub fn answer_resume_offer(&mut self, key: &str, cx: &mut Context<Self>) {
        self.answer_resume_in(PaneId::Main, key, cx);
    }

    fn answer_resume_in(&mut self, at: PaneId, key: &str, cx: &mut Context<Self>) {
        let path = self.state.route().pathname();
        (self.notices.resume_answered).insert(at, (path, key.to_owned()));
        self.notices_changed(at, cx);
    }

    /// `startCompaction()`: the latch of `at`'s status line and the page's
    /// `/compact`, which comes back through the shell, so after this.
    fn start_compaction_in(&self, at: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.pane_status(at, cx) {
            window.defer(cx, move |window, cx| {
                v.update(cx, |v, cx| v.start_compaction(window, cx));
            });
        }
    }

    /// "Don't ask me again" (`onNever`): answered, the pref off
    /// (`setResumeSummaryEnabled(false)`; the Settings page reads it as the
    /// route opens it) and ChatSurface's toast (the composer's).
    fn never_resume_in(&mut self, at: PaneId, key: &str, cx: &mut Context<Self>) {
        self.answer_resume_in(at, key, cx);
        self.store.set(RESUME_SUMMARY_KEY, "false");
        if let Some(p) = self.pane(at, cx) {
            p.toast(RESUME_NEVER_TOAST.to_owned(), None, cx);
        }
    }
}

/// ResumeFromSummaryPanel (ChatSurface.tsx:2880, ResumeFromSummaryPanel.tsx)
/// over the pane's status line: `mx-auto w-full
/// max-w-[var(--chat-col)] px-4 pb-2`, the box `rounded-md border
/// border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[11px] leading-5
/// text-amber-200`; a `History` icon, the bold line, the body at 80%, and
/// the three buttons (`mt-1.5 flex flex-wrap items-center gap-2`).
pub(crate) fn resume_offer_el(h: &NoticeHost) -> Option<AnyElement> {
    let (offer, key) = h.facts.resume.as_ref()?;
    let amber = Amber::new();
    let text = amber.text;
    let current = |a: f32| Hsla {
        a: text.a * a,
        ..text
    };
    let col = h.col();
    let key: Arc<str> = key.as_str().into();
    // `flex items-center gap-1 rounded-md border border-current/40
    // bg-current/15 px-2 py-0.5 font-medium hover:bg-current/25`.
    let summarize = {
        let key = key.clone();
        let hover = current(0.25);
        div()
            .id("resume-summary-compact")
            .pressable(A11yRole::Button, RESUME_SUMMARIZE_LABEL, h.theme)
            .debug_selector(|| "resume-summary-compact".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(current(0.4))
            .bg(current(0.15))
            .px(px(8.))
            .py(px(2.))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |d| d.bg(hover))
            .child(icon(IconName::Shrink, 12., text))
            .child(RESUME_SUMMARIZE_LABEL)
            .tooltip(tooltip(RESUME_SUMMARIZE_TITLE.into()))
            // Answered, then `startCompaction()` as the context banner's
            // Compact runs it.
            .on_click(h.on(move |this, at, window, cx| {
                this.answer_resume_in(at, &key, cx);
                this.start_compaction_in(at, window, cx);
            }))
            .a11y()
    };
    // `rounded-md border border-current/25 px-2 py-0.5 hover:bg-current/10`.
    let full = {
        let key = key.clone();
        let hover = current(0.1);
        div()
            .id("resume-summary-continue")
            .pressable(A11yRole::Button, RESUME_CONTINUE_LABEL, h.theme)
            .debug_selector(|| "resume-summary-continue".into())
            .flex_none()
            .rounded(px(6.))
            .border_1()
            .border_color(current(0.25))
            .px(px(8.))
            .py(px(2.))
            .hover(move |d| d.bg(hover))
            .child(RESUME_CONTINUE_LABEL)
            .tooltip(tooltip(RESUME_CONTINUE_TITLE.into()))
            .on_click(h.on(move |this, at, _, cx| this.answer_resume_in(at, &key, cx)))
            .a11y()
    };
    // `ml-auto rounded px-1 py-0.5 opacity-70 hover:underline
    // hover:opacity-100`.
    let never = div()
        .id("resume-summary-never")
        .pressable(A11yRole::Button, RESUME_NEVER_LABEL, h.theme)
        .debug_selector(|| "resume-summary-never".into())
        .flex_none()
        .ml_auto()
        .rounded(px(4.))
        .px(px(4.))
        .py(px(2.))
        .opacity(0.7)
        .hover(|d| d.opacity(1.).underline())
        .child(RESUME_NEVER_LABEL)
        .tooltip(tooltip(RESUME_NEVER_TITLE.into()))
        .on_click(h.on(move |this, at, _, cx| this.never_resume_in(at, &key, cx)))
        .a11y();
    Some(
        div()
            .debug_selector(|| "resume-summary-offer".into())
            .flex_none()
            .w_full()
            .max_w(col)
            .mx_auto()
            .px(px(16.))
            .pb(px(8.))
            .child(
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(amber.border)
                    .bg(amber.bg)
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .line_height(px(20.))
                    .text_color(text)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            // `mt-[3px] h-3.5 w-3.5 shrink-0`.
                            .child(div().flex_none().mt(px(3.)).child(icon(
                                IconName::RotateCcwClock,
                                14.,
                                text,
                            )))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .debug_selector(|| "resume-summary-title".into())
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(resume_offer_title(offer)),
                                    )
                                    .child(div().text_color(current(0.8)).child(RESUME_BODY))
                                    .child(
                                        div()
                                            .mt(px(6.))
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(summarize)
                                            .child(full)
                                            .child(never),
                                    ),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_skipped_session_no_notice() {
        // `if (!sessionId) return null;`
        assert_eq!(skipped_notice(None), None);
        assert_eq!(skipped_notice(Some("")), None);
    }

    #[test]
    fn the_notice_names_the_session_s_first_8_units_in_mono() {
        let n = skipped_notice(Some("0123456789abcdef")).expect("a notice");
        assert_eq!(n.id, "0123456789abcdef");
        assert_eq!(
            n.text,
            "Started a new session. Session 01234567 didn't finish opening last time (the page crashed or froze), so it wasn't reopened automatically."
        );
        assert_eq!(&n.text[n.bold.clone()], "Started a new session.");
        assert_eq!(&n.text[n.mono.clone()], "01234567");
        // A short id whole; `slice(0, 8)` counts UTF-16 units.
        let n = skipped_notice(Some("abc")).unwrap();
        assert_eq!(&n.text[n.mono.clone()], "abc");
        let n = skipped_notice(Some("\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}")).unwrap();
        assert_eq!(&n.text[n.mono], "\u{1F600}\u{1F600}\u{1F600}\u{1F600}");
    }

    #[test]
    fn the_banner_shows_the_cleared_from_session_until_a_user_message() {
        // ChatSurface.tsx:2670 and `if (!clearedFromSessionId) return null`.
        assert_eq!(cleared_banner(Some("s1"), false), Some("s1"));
        assert_eq!(cleared_banner(Some("s1"), true), None);
        assert_eq!(cleared_banner(None, false), None);
        assert_eq!(cleared_banner(Some(""), false), None);
    }

    fn panel(kind: NoticeKind, v: Value) -> NoticePanel {
        notice_panel(kind, &v).expect("a panel")
    }

    #[test]
    fn no_notice_no_panel_and_no_fade() {
        // `if (!notice) return null` / `if (!notice) return;`.
        for k in NoticeKind::ALL {
            for v in [Value::Null, serde_json::json!(false), serde_json::json!("")] {
                assert_eq!(notice_panel(k, &v), None, "{k:?} {v}");
                assert_eq!(k.fade_ms(&v), None, "{k:?} {v}");
            }
        }
    }

    #[test]
    fn each_panel_fades_after_its_own_delay() {
        use serde_json::json;
        let n = json!({"uuid": "u"});
        assert_eq!(NoticeKind::FastMode.fade_ms(&n), Some(8_000));
        assert_eq!(NoticeKind::ModelSwitch.fade_ms(&n), Some(8_000));
        assert_eq!(NoticeKind::ModelChatCommand.fade_ms(&n), Some(8_000));
        assert_eq!(NoticeKind::AdvisorDisabled.fade_ms(&n), Some(20_000));
        assert_eq!(NoticeKind::AutoModeOff.fade_ms(&n), Some(8_000));
        assert_eq!(NoticeKind::ModeChangeRefused.fade_ms(&n), Some(10_000));
        // The chat-command switch with its warning stays (:57).
        let warned = json!({"uuid": "u", "unrecognizedModelWarning": "w"});
        assert_eq!(NoticeKind::ModelChatCommand.fade_ms(&warned), None);
        let empty = json!({"uuid": "u", "unrecognizedModelWarning": ""});
        assert_eq!(NoticeKind::ModelChatCommand.fade_ms(&empty), Some(8_000));
        // Only that panel looks at the warning.
        assert_eq!(NoticeKind::FastMode.fade_ms(&warned), Some(8_000));
    }

    #[test]
    fn the_fast_mode_panel_by_kind() {
        use serde_json::json;
        // FastModeNoticePanel.tsx:78–107.
        let p = panel(
            NoticeKind::FastMode,
            json!({"uuid": "u", "kind": "cooldown"}),
        );
        assert_eq!(p.tone, NoticeTone::Amber);
        assert_eq!(p.icon, IconName::Zap);
        assert_eq!(p.headline, "Fast mode temporarily unavailable");
        assert_eq!(
            p.detail.as_deref(),
            Some("Fast mode is temporarily unavailable.")
        );
        let p = panel(
            NoticeKind::FastMode,
            json!({"kind": "cooldown", "reason": "disabled_by_env"}),
        );
        assert_eq!(
            p.detail.as_deref(),
            Some("Fast mode is disabled by your environment configuration.")
        );
        let p = panel(NoticeKind::FastMode, json!({"kind": "recovered"}));
        assert_eq!(p.tone, NoticeTone::Emerald);
        assert_eq!(p.headline, "Fast mode reset \u{2014} back to fast");
        assert_eq!(p.detail.as_deref(), Some("Now using fast mode again."));
        let p = panel(
            NoticeKind::FastMode,
            json!({"kind": "model-switch", "model": "claude-opus-5-5", "nowSupported": true}),
        );
        assert_eq!(p.tone, NoticeTone::Emerald);
        assert_eq!(p.headline, "Fast mode is now available on claude-opus-5-5");
        assert_eq!(
            p.detail.as_deref(),
            Some("You can turn it on for this session.")
        );
        let p = panel(
            NoticeKind::FastMode,
            json!({"kind": "model-switch", "model": null, "nowSupported": false}),
        );
        assert_eq!(p.tone, NoticeTone::Amber);
        assert_eq!(p.headline, "Fast mode is no longer available on null");
        assert_eq!(
            p.detail.as_deref(),
            Some("Running in normal mode on this model.")
        );
        let p = panel(
            NoticeKind::FastMode,
            json!({"kind": "deprecation", "text": "Deprecated fast mode for Opus 4.8"}),
        );
        assert_eq!(p.tone, NoticeTone::Amber);
        assert_eq!(p.headline, "Deprecated fast mode for Opus 4.8");
        assert_eq!(p.detail.as_deref(), Some(OPUS48_FAST_MIGRATE_HINT));
        // An unknown kind reads as "recovered"'s words in amber.
        let p = panel(NoticeKind::FastMode, json!({"kind": "other"}));
        assert_eq!(p.tone, NoticeTone::Amber);
        assert_eq!(p.headline, "Fast mode reset \u{2014} back to fast");
        assert!(!p.detail_truncates && p.re_enable.is_none() && p.warning.is_none());
        assert_eq!(p.dismiss_label, "Dismiss");
    }

    #[test]
    fn the_model_switch_panel_names_the_attempt() {
        use serde_json::json;
        // ModelSwitchNoticePanel.tsx:57–75.
        let p = panel(
            NoticeKind::ModelSwitch,
            json!({"attempted": "claude-x", "error": "rejected by the SDK"}),
        );
        assert_eq!(p.headline, "Couldn't switch to claude-x");
        assert_eq!(p.detail.as_deref(), Some("rejected by the SDK"));
        assert!(p.detail_truncates);
        assert_eq!((p.tone, p.icon), (NoticeTone::Amber, IconName::Cpu));
        // `attempted && attempted.length > 0`, else "default"; no error
        // span for an empty one.
        for a in [json!(null), json!("")] {
            let p = panel(
                NoticeKind::ModelSwitch,
                json!({"attempted": a, "error": ""}),
            );
            assert_eq!(p.headline, "Couldn't switch to default");
            assert_eq!(p.detail, None);
        }
        let p = panel(
            NoticeKind::ModelSwitch,
            json!({"attempted": "m", "error": 409}),
        );
        assert_eq!(p.detail.as_deref(), Some("409"));
    }

    #[test]
    fn the_chat_command_panel_shortens_the_model() {
        use serde_json::json;
        assert_eq!(short_model("claude-opus-4-8-20260101"), "opus-4-8");
        assert_eq!(short_model("claude-fable-5"), "fable-5");
        assert_eq!(short_model("my-claude-x-2026010"), "my-claude-x-2026010");
        assert_eq!(short_model("x-1234567a"), "x-1234567a");
        // Nothing left of a bare date suffix.
        assert_eq!(short_model("claude--20260101"), "");
        assert_eq!(short_model("-20260101"), "");
        let p = panel(
            NoticeKind::ModelChatCommand,
            json!({"model": "claude-fable-5", "reason": "chat_command"}),
        );
        assert_eq!(p.headline, "Switched to fable-5");
        assert_eq!(
            p.detail.as_deref(),
            Some("\u{b7} Your pick becomes the default for new sessions")
        );
        assert_eq!(p.tone, NoticeTone::Accent);
        assert_eq!(p.dismiss_label, "Dismiss model switch notice");
        assert_eq!(p.warning, None);
        let p = panel(
            NoticeKind::ModelChatCommand,
            json!({"model": "claude-sonnet-5", "reason": "auto"}),
        );
        assert_eq!(
            p.detail.as_deref(),
            Some("\u{b7} Automatic fallback (rate limit)")
        );
    }

    #[test]
    fn the_warning_links_its_last_set_the_window() {
        // UnrecognizedModelWarningText (:111).
        let text = "Claude Code doesn't recognize the model \"x\", so it assumes a context window of 200K tokens. Update Claudius, or set the window.";
        let w = warning_line(text);
        assert_eq!(w.text, text);
        assert_eq!(&w.text[w.link.clone()], "set the window");
        assert_eq!(&w.text[w.link.end..], ".");
        let w = warning_line("set the window, or set the window");
        assert_eq!(w.link, 19..33);
        // Without the phrase: the link appended.
        let w = warning_line("Unknown model.");
        assert_eq!(w.text, "Unknown model. Set the window");
        assert_eq!(&w.text[w.link], "Set the window");
        let p = panel(
            NoticeKind::ModelChatCommand,
            serde_json::json!({"model": "m", "reason": "chat_command",
                               "unrecognizedModelWarning": "Unknown model."}),
        );
        assert_eq!(p.warning, Some(warning_line("Unknown model.")));
    }

    #[test]
    fn the_advisor_panel_offers_its_advisor_back() {
        use serde_json::json;
        // AdvisorDisabledNoticePanel.tsx:46–84.
        let p = panel(
            NoticeKind::AdvisorDisabled,
            json!({"previousAdvisor": "claude-opus-4-8", "newModel": "claude-fable-5"}),
        );
        assert_eq!(p.headline, "Advisor (opus 4.8) cleared on model change");
        assert_eq!(p.detail.as_deref(), Some("Re-enable if needed."));
        assert_eq!(p.re_enable.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(
            (p.tone, p.icon),
            (NoticeTone::Amber, IconName::BrainCircuit)
        );
        assert_eq!(p.clone().without_advisor(true), p);
        let off = p.without_advisor(false);
        assert_eq!((off.detail, off.re_enable), (None, None));
        // `badgeAdvisorLabel(x) ?? x`.
        let p = panel(
            NoticeKind::AdvisorDisabled,
            json!({"previousAdvisor": "claude-custom-thing-20260101"}),
        );
        assert_eq!(p.headline, "Advisor (custom-thing) cleared on model change");
    }

    #[test]
    fn the_mode_panels_name_the_modes() {
        use serde_json::json;
        // `autoModeOffNoticeText` (permission-modes.ts:86).
        let p = panel(NoticeKind::AutoModeOff, json!({"model": "Haiku 4.5"}));
        assert_eq!(
            p.headline,
            "Auto mode is off: Haiku 4.5 doesn't support auto mode."
        );
        assert_eq!(
            p.detail.as_deref(),
            Some("Switched to default permissions.")
        );
        assert_eq!(p.icon, IconName::ShieldAlert);
        // `modeChangeRefusedText` (:29): labels, else the mode itself.
        let p = panel(
            NoticeKind::ModeChangeRefused,
            json!({"requested": "bypassPermissions", "mode": "default", "reason": "disabled by settings"}),
        );
        assert_eq!(
            p.headline,
            "Couldn't switch to Bypass: the session refused. Still in Default."
        );
        assert_eq!(p.detail.as_deref(), Some("disabled by settings"));
        assert_eq!(p.detail_title.as_deref(), Some("disabled by settings"));
        assert!(p.detail_truncates);
        let p = panel(
            NoticeKind::ModeChangeRefused,
            json!({"requested": "weird", "mode": "acceptEdits", "reason": ""}),
        );
        assert_eq!(
            p.headline,
            "Couldn't switch to weird: the session refused. Still in Accept edits."
        );
        assert_eq!((p.detail, p.detail_title), (None, None));
        // The engine took the switch, to another mode (GF68).
        let p = panel(
            NoticeKind::ModeChangeRefused,
            json!({"kind": "substituted", "requested": "plan", "mode": "acceptEdits", "reason": ""}),
        );
        assert_eq!(
            p.headline,
            "Asked for Plan: the session switched to Accept edits instead."
        );
    }

    #[test]
    fn the_acts_run_the_hook_s_actions() {
        use serde_json::json;
        let mut s = ChatState::new("t");
        let mut env = claudius_client::FixedEnv::new(0.0);
        for k in NoticeKind::ALL {
            match k {
                NoticeKind::FastMode => s.fast_mode_notice = json!({"uuid": "1"}),
                NoticeKind::ModelSwitch => s.model_switch_notice = json!({"uuid": "2"}),
                NoticeKind::ModelChatCommand => s.chat_command_model_notice = json!({"uuid": "3"}),
                NoticeKind::AdvisorDisabled => s.advisor_disabled_notice = json!({"uuid": "4"}),
                NoticeKind::AutoModeOff => s.auto_mode_off_notice = json!({"uuid": "5"}),
                NoticeKind::ModeChangeRefused => {
                    s.mode_change_refused_notice = json!({"uuid": "6"})
                }
            }
        }
        for (i, k) in NoticeKind::ALL.into_iter().enumerate() {
            assert!(!k.of(&s).is_null());
            assert!(NoticeAct::Dismiss(k).apply(&mut s, &mut env).is_empty());
            assert!(k.of(&s).is_null(), "{k:?}");
            // The others stay.
            for later in &NoticeKind::ALL[i + 1..] {
                assert!(!later.of(&s).is_null(), "{later:?} after {k:?}");
            }
        }
    }

    #[test]
    fn clear_asks_first_only_with_messages() {
        // `session.messages.length === 0 || confirm(...)`.
        assert!(!clear_asks_first(0));
        assert!(clear_asks_first(1));
        assert!(clear_asks_first(40));
    }

    fn tsx(rel: &str) -> String {
        let path = format!("{}/../../../../{rel}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// U12j1: FastModeNoticePanel's text is its hue's 800 step on the light
    /// themes (FastModeNoticePanel.tsx:87-88), 5.4:1 or more on its tint
    /// over the page; the dark themes keep the pale step. The other amber
    /// panels share the tone but their TSX has no variant, so their text
    /// stays `text-amber-100`.
    #[test]
    fn the_fast_mode_text_takes_its_light_theme_step() {
        use claudius_theme::color::{contrast, over, with_opacity};
        use claudius_theme::{Theme as Tokens, tailwind};
        let fast = tsx("components/chat/FastModeNoticePanel.tsx");
        for class in [
            "\"border-emerald-500/40 bg-emerald-500/10 text-emerald-100 light-theme:text-emerald-800\"",
            "\"border-amber-500/40 bg-amber-500/10 text-amber-100 light-theme:text-amber-800\"",
        ] {
            assert!(fast.contains(class), "{class}");
        }
        for f in [
            "ModelSwitchNoticePanel",
            "AdvisorDisabledNoticePanel",
            "AutoModeOffNoticePanel",
            "ModeChangeRefusedNoticePanel",
        ] {
            let src = tsx(&format!("components/chat/{f}.tsx"));
            assert!(
                src.contains("bg-amber-500/10 px-4 py-1.5 text-xs text-amber-100\""),
                "{f}"
            );
            assert!(!src.contains("light-theme:"), "{f}");
        }
        let rgba = |n: &str| tailwind::color(n).expect("a ported step");
        for theme in ThemeName::ALL {
            let c = Colors::of(theme);
            let page = Tokens::of(theme).palette.background;
            for (tone, hue, base, light) in [
                (
                    NoticeTone::Emerald,
                    "emerald-500",
                    "emerald-100",
                    "emerald-800",
                ),
                (NoticeTone::Amber, "amber-500", "amber-100", "amber-800"),
            ] {
                let want = theme.light_theme(base, light);
                let (_, _, text, _) = tone_colors(NoticeKind::FastMode, tone, theme, &c);
                assert_eq!(text, Colors::step(want), "{theme:?} {tone:?}");
                let ratio = contrast(rgba(want), over(with_opacity(rgba(hue), 10.), page));
                let bar = if theme.is_light() { 5.4 } else { 7.0 };
                assert!(ratio >= bar, "{theme:?} {tone:?}: {ratio:.2}");
            }
            for kind in [
                NoticeKind::ModelSwitch,
                NoticeKind::AdvisorDisabled,
                NoticeKind::AutoModeOff,
                NoticeKind::ModeChangeRefused,
            ] {
                let (_, _, text, _) = tone_colors(kind, NoticeTone::Amber, theme, &c);
                assert_eq!(text, Colors::step("amber-100"), "{theme:?} {kind:?}");
            }
        }
    }
}
