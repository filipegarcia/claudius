//! The chat route's session banners (U04j, U07j): `SkippedSessionNotice`
//! (`components/chat/SkippedSessionNotice.tsx`) and `ClearedFromBanner`
//! (`components/chat/ClearedFromBanner.tsx`), where `ChatSurface` mounts
//! them (:2660, :2669: under the session header and the notices, above the
//! message list), and the status line's Clear button (`onClear`, :2481).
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

use std::ops::Range;

use claudius_client::types::Role;
use claudius_gpui_theme::fonts;
use gpui_kit::assets::IconName;
use gpui_kit::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PromptLevel, StatefulInteractiveElement as _, Styled as _, StyledText,
    TextRun, Window, div, font, px,
};

use crate::chat::LiveChat;
use crate::shell::Shell;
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
struct Amber {
    border: Hsla,
    bg: Hsla,
    hover: Hsla,
    text: Hsla,
    x: Hsla,
}

impl Amber {
    fn new() -> Amber {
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
/// text-[11px]`.
fn row(name: &'static str, amber: &Amber) -> gpui_kit::Div {
    div()
        .debug_selector(move || name.into())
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
        .text_color(amber.text)
}

/// The text with its bold and mono runs (`<strong>`, `font-mono`).
fn runs(text: &str, bold: Range<usize>, mono: Option<Range<usize>>, color: Hsla) -> StyledText {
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
fn dismiss(name: &'static str, amber: &Amber) -> gpui_kit::Stateful<gpui_kit::Div> {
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
        .cursor_pointer()
        .child(icon(IconName::X, 14., amber.x))
        .tooltip(tooltip("Dismiss".into()))
}

/// A bordered amber button: `rounded-md border border-amber-500/30
/// bg-amber-500/10 px-2 py-0.5 text-[10px] hover:bg-amber-500/20`.
fn button(name: &'static str, amber: &Amber) -> gpui_kit::Stateful<gpui_kit::Div> {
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
        .cursor_pointer()
}

/// The bound session's state, through the transcripts' source.
fn read_bound<T>(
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
            .child(icon(IconName::ShieldAlert, 14., amber.text))
            .child(div().min_w_0().child(runs(
                &n.text,
                n.bold.clone(),
                Some(n.mono.clone()),
                amber.text,
            )))
            .child(
                button("skipped-session-open-anyway", &amber)
                    .ml_auto()
                    .child("Open anyway")
                    .tooltip(tooltip(OPEN_ANYWAY_TITLE.into()))
                    .on_click(cx.listener(|this, _, _, cx| this.open_skipped_boot_session(cx))),
            )
            .child(
                dismiss("skipped-session-dismiss", &amber)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_skipped_boot_session(cx))),
            )
            .into_any_element(),
    )
}

/// ClearedFromBanner over the composer's cleared-from for the tab's
/// session (none until the composer is bound to it).
pub(crate) fn cleared_banner_el(
    this: &Shell,
    tab: &str,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let composer = this.composer()?;
    let from = {
        let m = composer.read(cx).model();
        if m.session_id() != Some(tab) {
            return None;
        }
        m.cleared_from(tab)
    };
    let has_user = read_bound(this, tab, |s| {
        s.messages.iter().any(|m| m.role == Role::User)
    })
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
                    .ml_auto()
                    .gap(px(4.))
                    .child(icon(IconName::RotateCcw, 12., amber.text))
                    .child("Rewind")
                    .tooltip(tooltip(REWIND_TITLE.into()))
                    .on_click(cx.listener(|this, _, window, cx| this.rewind_cleared(window, cx))),
            )
            .child(
                dismiss("cleared-from-banner-dismiss", &amber)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_cleared(cx))),
            )
            .into_any_element(),
    )
}

impl Shell {
    /// The live chat, while it is bound to the chat route's tab.
    fn bound_chat(&self) -> Option<LiveChat> {
        let tab = self.chat_tab()?;
        self.chat_for_session(&tab)
    }

    /// The skipped-session notice's "Open anyway" (`openSkippedBootSession`):
    /// the chat flags the session and asks for a page load at it.
    pub fn open_skipped_boot_session(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.bound_chat() {
            chat.act(|s, env| s.open_skipped_boot_session(env));
        }
        cx.notify();
    }

    /// The notice's × (`dismissSkippedBootSession`).
    pub fn dismiss_skipped_boot_session(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.bound_chat() {
            chat.act(|s, _| {
                s.dismiss_skipped_boot_session();
                Vec::new()
            });
        }
        cx.notify();
    }

    /// The cleared-from banner's Rewind (the composer's).
    pub fn rewind_cleared(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.composer() {
            c.update(cx, |c, cx| c.rewind_cleared(window, cx));
        }
        cx.notify();
    }

    /// The cleared-from banner's ×.
    pub fn dismiss_cleared(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.composer() {
            c.update(cx, |c, cx| c.dismiss_cleared(cx));
        }
        cx.notify();
    }

    /// The status line's Clear (`onClear`, ChatSurface.tsx:2481): with
    /// messages in the session it asks first (`confirm()`, a native alert
    /// with OK and Cancel, as Electron shows one), then
    /// [`Self::clear_confirmed`].
    pub fn clear_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.chat_tab() else {
            return;
        };
        let count = read_bound(self, &tab, |s| s.messages.len()).unwrap_or(0);
        if !clear_asks_first(count) {
            self.clear_confirmed(window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            CLEAR_CONFIRM,
            None,
            &["OK", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                this.update_in(cx, |this, window, cx| this.clear_confirmed(window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Clear, confirmed: the composer's `createNewSession()` (its new
    /// session remembers this one), then this session's tab goes without
    /// binding a neighbour; the new session binds (and joins the strip)
    /// when the chat makes it. (`notifications.markSessionRead(oldId)` is
    /// U15's.)
    pub fn clear_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composer() else {
            return;
        };
        let old = composer.read(cx).model().session_id().map(str::to_owned);
        composer.update(cx, |c, cx| c.clear_session(window, cx));
        if let Some(old) = old {
            let effects = self.state.drop_tab(&old);
            self.run(effects, cx);
        }
        cx.notify();
    }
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

    #[test]
    fn clear_asks_first_only_with_messages() {
        // `session.messages.length === 0 || confirm(...)`.
        assert!(!clear_asks_first(0));
        assert!(clear_asks_first(1));
        assert!(clear_asks_first(40));
    }
}
