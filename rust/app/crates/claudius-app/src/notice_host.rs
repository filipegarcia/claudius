//! The notices of a chat pane, for whichever window draws it (GF43): the
//! main pane, the split pane and a popped-out chat each show their own
//! session's, as every `ChatSurface` of the TS does.
//!
//! A pop-out draws without the shell at hand (an update of the shell in its
//! frame would make the shell that window's), so the builders take a
//! [`Pane`] and a [`NoticeHost`]: what the shell knows, and how a click
//! reaches it.

use claudius_a11y::PaneExt as _;
use claudius_gpui_theme::{ThemeName, density};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement as _, Pixels, WeakEntity, Window,
};

use crate::pane::{Pane, PaneId};
use crate::shell::Shell;
use crate::{chat_banners, chat_notices, chat_surface_banners};

/// What the shell knows that a pane's notices show.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NoticeFacts {
    pub(crate) todos_expanded: bool,
    /// When `TokenExpiringPanel` came up, as an epoch in ms.
    pub(crate) token_expiring_at: Option<f64>,
    /// `MemoryIndexLimitNotice`'s workspace and text.
    pub(crate) memory: Option<(String, String)>,
    /// The session header.
    pub(crate) recap: chat_surface_banners::RecapFacts,
    /// `FeedbackBanner`.
    pub(crate) feedback: Option<chat_surface_banners::FeedbackFacts>,
    /// `ContextWarningBanner`.
    pub(crate) context: Option<chat_banners::ContextBanner>,
    /// `ResumeFromSummaryPanel`, and the offer's key.
    pub(crate) resume: Option<(chat_banners::ResumeSummaryOffer, String)>,
}

impl NoticeFacts {
    pub(crate) fn of(shell: &Shell, pane: &Pane, cx: &App) -> NoticeFacts {
        NoticeFacts {
            todos_expanded: chat_surface_banners::todos_expanded(shell),
            token_expiring_at: shell.surface_banners.token_expiring_at(pane.id),
            memory: chat_notices::memory_reason(shell, pane),
            recap: chat_surface_banners::recap_facts(shell, pane.id, cx),
            feedback: chat_surface_banners::feedback_facts(shell, pane.id),
            context: chat_banners::context_facts(shell, pane.id, cx),
            resume: chat_banners::resume_facts(shell, pane.id, cx),
        }
    }
}

/// Where a pane's notices are drawn.
pub(crate) struct NoticeHost {
    pub(crate) at: PaneId,
    pub(crate) shell: WeakEntity<Shell>,
    pub(crate) theme: ThemeName,
    pub(crate) chat_size: claudius_theme::chat::ChatSize,
    /// The window's.
    pub(crate) width: Pixels,
    pub(crate) facts: NoticeFacts,
}

impl NoticeHost {
    /// For a pane of the main window.
    pub(crate) fn of(shell: &Shell, pane: &Pane, cx: &Context<Shell>) -> NoticeHost {
        NoticeHost {
            at: pane.id,
            shell: cx.entity().downgrade(),
            theme: shell.theme(),
            chat_size: shell.chat_size(),
            width: shell.notices_width(),
            facts: NoticeFacts::of(shell, pane, cx),
        }
    }

    /// `max-w-[var(--chat-col)]`.
    pub(crate) fn col(&self) -> Pixels {
        density::chat_column(self.width, self.chat_size).0
    }

    /// A click that runs `f` on the shell, for this pane.
    pub(crate) fn on(
        &self,
        f: impl Fn(&mut Shell, PaneId, &mut Window, &mut Context<Shell>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (shell, at) = (self.shell.clone(), self.at);
        move |_, window, cx| {
            let _ = shell.update(cx, |s, cx| f(s, at, window, cx));
        }
    }
}

/// What the split pane and a pop-out show over their transcript
/// (`ChatSurface.tsx:2569-2689`).
pub(crate) fn above(p: &Pane, h: &NoticeHost, window: &Window, cx: &App) -> Vec<AnyElement> {
    let mut all = todos(p, h);
    all.extend(feedback(h, window, cx));
    all.extend(nudges(p, h));
    all.extend(chat_banners::notice_panels_el(p, h));
    all.extend(notices(p, h, cx));
    all
}

pub(crate) fn todos(p: &Pane, h: &NoticeHost) -> Vec<AnyElement> {
    let cleared = chat_surface_banners::todos_auto_cleared_el(p, h);
    let banner = chat_surface_banners::todos_banner_el(p, h);
    cleared.into_iter().chain(banner).collect()
}

/// FeedbackBanner.
pub(crate) fn feedback(h: &NoticeHost, window: &Window, cx: &App) -> Option<AnyElement> {
    let el = chat_surface_banners::feedback_banner_el(h, window, cx)?;
    Some(el.pane("feedback-banner").into_any_element())
}

pub(crate) fn nudges(p: &Pane, h: &NoticeHost) -> Vec<AnyElement> {
    use chat_surface_banners as b;
    [
        (b::opus_overload_el(p, h), "opus-overload-nudge"),
        (b::long_context_credits_el(p, h), "long-context-credits"),
        (b::auth_failed_el(p, h), "auth-failed"),
        (b::token_expiring_el(p, h), "token-expiring"),
    ]
    .into_iter()
    .filter_map(|(el, name)| Some(el?.pane(name).into_any_element()))
    .collect()
}

/// OpenElsewhereNotice and MemoryIndexLimitNotice
/// (CC 2.1.354) and ClearedFromBanner (U04j, U07j).
pub(crate) fn notices(p: &Pane, h: &NoticeHost, cx: &App) -> Vec<AnyElement> {
    let slow = chat_notices::slow_open_el(p, h);
    let elsewhere = chat_notices::open_elsewhere_notice_el(p, h);
    let memory = chat_notices::memory_notice_el(h);
    let cleared = chat_banners::cleared_banner_el(p, h, cx);
    slow.into_iter()
        .chain(elsewhere)
        .chain(memory)
        .chain(cleared)
        .collect()
}

/// SessionRecapBanner (ChatSurface.tsx:2903).
pub(crate) fn recap(p: &Pane, h: &NoticeHost) -> Option<AnyElement> {
    let el = chat_surface_banners::session_recap_el(p, h)?;
    Some(el.pane("session-recap").into_any_element())
}
