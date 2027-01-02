//! Which chat a host acts on (GF35): the main pane, the split pane, or a
//! popped-out window, as each `ChatSurface` of the TS acts on its own
//! `session`.
//!
//! A [`PaneId`] names the pane, and is what an open overlay or a callback
//! keeps. [`Shell::pane`] gives what is in it now ([`Pane`]): asked for when
//! something happens, not kept, as the pane's session changes. A pop-out
//! asks the shell through `defer`, never from inside its own update: the
//! shell reads it back.

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_prompts::ChatPrompts;
use claudius_status::target::Act;
use futures::channel::oneshot;
use gpui_kit::{App, Context, Entity, WindowId};

use crate::chat::{LiveChat, PickNotice};
use crate::shell::Shell;
use crate::split_view::SplitPaneId;

/// The pane a chat is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PaneId {
    #[default]
    Main,
    Split,
    /// A popped-out chat's window.
    Window(WindowId),
}

impl PaneId {
    /// Whether it is drawn in the main window.
    pub fn in_main_window(self) -> bool {
        !matches!(self, PaneId::Window(_))
    }
}

impl From<SplitPaneId> for PaneId {
    fn from(p: SplitPaneId) -> PaneId {
        match p {
            SplitPaneId::Primary => PaneId::Main,
            SplitPaneId::Split => PaneId::Split,
        }
    }
}

/// What a pane shows now.
#[derive(Clone)]
pub struct Pane {
    pub id: PaneId,
    /// Its chat's workspace.
    pub workspace: Option<String>,
    /// Its session's tab.
    pub tab: Option<String>,
    pub chat: Option<LiveChat>,
    pub composer: Option<Entity<ComposerView>>,
    pub(crate) transcripts: Arc<dyn TranscriptSource>,
    pub(crate) target: Option<Arc<dyn ComposerTarget>>,
    pub(crate) view: Option<Entity<TranscriptView>>,
    pub prompts: Option<ChatPrompts>,
    /// Who hears of a pick in it that isn't made.
    pub(crate) picks: Option<PickNotice>,
}

impl Pane {
    /// Its tab's state, while its source has it.
    pub fn read<T>(&self, f: impl FnOnce(&ChatState) -> T) -> Option<T> {
        let mut f = Some(f);
        let mut out = None;
        self.transcripts.read(self.tab.as_deref()?, &mut |s| {
            if let Some(f) = f.take() {
                out = Some(f(s));
            }
        });
        out
    }

    /// The chat in it: the live one, else the composer's bound session over
    /// its target.
    pub(crate) fn read_chat<T>(&self, cx: &App, f: impl FnOnce(&ChatState) -> T) -> Option<T> {
        if let Some(chat) = &self.chat {
            return Some(f(&chat.page_state()));
        }
        let id = self.session(cx)?;
        let mut f = Some(f);
        let mut out = None;
        self.target.as_ref()?.read(&id, &mut |s| {
            if let Some(f) = f.take() {
                out = Some(f(s));
            }
        });
        out
    }

    /// `session.sessionId`.
    pub fn session(&self, cx: &App) -> Option<String> {
        match &self.chat {
            Some(chat) => chat.shown_session(),
            None => {
                let composer = self.composer.as_ref()?.read(cx);
                composer.model().session_id().map(str::to_owned)
            }
        }
    }

    /// The session the server may be asked about: the live chat's once it is
    /// awake (some routes would otherwise resume it server-side, outside the
    /// chat), else the pane's tab (fixture mode).
    pub(crate) fn awake_session(&self) -> Option<String> {
        match &self.chat {
            Some(c) => Some(c.state())
                .filter(|s| !s.resting())
                .and_then(|s| s.session_id.clone()),
            None => self.tab.clone(),
        }
    }

    /// Runs `f` on the pane's session, waking a restored tab for it.
    pub(crate) fn act(&self, f: Act) {
        if let (Some(chat), Some(tab)) = (&self.chat, &self.tab) {
            chat.tell_or(tab, move |s, env| f(s, env), self.picks.clone());
        }
    }

    /// A request over the pane's chat.
    pub(crate) fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        Some(self.target.as_ref()?.fetch(req))
    }

    /// The chat's `showToast(text)`, for `ms` if given.
    pub(crate) fn toast(&self, text: String, ms: Option<f64>, cx: &mut App) {
        if let Some(c) = &self.composer {
            c.update(cx, |c, cx| match ms {
                Some(ms) => c.show_toast_for(text, ms, cx),
                None => c.show_toast(text, cx),
            });
        }
    }
}

/// How long an automatic claim waits for its session to bind
/// (`CLAIM_WINDOW_MS`).
pub const CLAIM_WINDOW: Duration = Duration::from_secs(10);

/// `requestClaim(id)`: the user put this session in this pane, so the write
/// lock another pane or window of theirs is still letting go of comes with
/// it. Once, and only within [`CLAIM_WINDOW`]: a later holder keeps it.
#[derive(Clone, Debug)]
pub(crate) struct Claim {
    session: String,
    until: Instant,
    held: bool,
}

impl Claim {
    pub(crate) fn new(session: &str, cx: &App) -> Claim {
        Claim {
            session: session.to_owned(),
            until: cx.background_executor().now() + CLAIM_WINDOW,
            held: false,
        }
    }

    /// For a session another window hands over: the server holds it, though
    /// the chat's list may not name it yet.
    pub(crate) fn handed_over(session: &str, cx: &App) -> Claim {
        Claim {
            held: true,
            ..Claim::new(session, cx)
        }
    }

    pub(crate) fn holds(&self, session: &str, cx: &App) -> bool {
        self.held && self.session == session && cx.background_executor().now() <= self.until
    }

    /// Takes the session over if `chat` has it read-only. Never from another
    /// Claudius process (U23a): only the user's "Take over" does.
    pub(crate) fn check(claim: &mut Option<Claim>, chat: &LiveChat, cx: &App) {
        let Some(c) = claim else { return };
        let state = chat.state();
        if state.session_id.as_deref() != Some(c.session.as_str())
            || !state.read_only()
            || state.is_owned_elsewhere()
        {
            return;
        }
        if cx.background_executor().now() <= c.until {
            chat.tell(&c.session, |s, env| s.take_over(env));
        }
        *claim = None;
    }
}

/// The session a chat link opens (`/?session=<id>`).
pub(crate) fn session_of(href: &str) -> Option<String> {
    let query = href.strip_prefix("/?")?;
    let query = query.split('#').next().unwrap_or_default();
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == "session" && !v.is_empty()).then(|| crate::route::form_decode(v))
    })
}

impl Shell {
    /// What `id` shows now; `None` for a window that is gone.
    pub fn pane(&self, id: PaneId, cx: &App) -> Option<Pane> {
        let workspace = || self.state.chat_workspace().map(|w| w.id.clone());
        Some(match id {
            PaneId::Main => {
                let tab = self.chat_tab();
                Pane {
                    id,
                    workspace: workspace(),
                    chat: self.live_chat().cloned(),
                    composer: self.composer(),
                    transcripts: self.transcripts.clone(),
                    target: self.composer_target.clone(),
                    view: tab.as_ref().and_then(|t| self.chat_view(t)),
                    prompts: self.prompt_tab().and_then(|t| self.tab_prompts(&t)),
                    picks: self.live_composer.as_ref().and_then(|c| c.pick_notice()),
                    tab,
                }
            }
            PaneId::Split => {
                let tab = self.split_chat_tab();
                let live = self.split.live_transcripts.clone();
                Pane {
                    id,
                    workspace: workspace(),
                    chat: self.split_live_chat().cloned(),
                    composer: self.split_composer(),
                    transcripts: match live {
                        Some(l) => Arc::new(l),
                        None => self.transcripts.clone(),
                    },
                    target: match self.split.live_composer.clone() {
                        Some(c) => Some(c),
                        None => self.composer_target.clone(),
                    },
                    view: tab.as_ref().and_then(|t| self.split_chat_view(t)),
                    prompts: tab.as_ref().and_then(|t| self.split_chat_prompts(t)),
                    picks: (self.split.live_composer.as_ref()).and_then(|c| c.pick_notice()),
                    tab,
                }
            }
            PaneId::Window(window) => self.detached_view(window)?.read(cx).pane(window),
        })
    }

    /// The transcript `id` draws.
    pub fn pane_transcript(&self, id: PaneId, cx: &App) -> Option<Entity<TranscriptView>> {
        self.pane(id, cx)?.view
    }

    /// The popped-out chat in `window`.
    pub(crate) fn detached_view(
        &self,
        window: WindowId,
    ) -> Option<Entity<crate::chat_window::DetachedChatWindow>> {
        self.detached_chats
            .values()
            .find(|e| e.window.window_id() == window)
            .map(|e| e.view.clone())
    }

    /// Runs `f` on `pane`'s session: the main pane's through the status
    /// line's target.
    pub(crate) fn pane_act(&self, pane: PaneId, f: Act, cx: &App) {
        match pane {
            PaneId::Main => {
                if let Some(target) = self.active_status_target() {
                    target.act(f);
                }
            }
            _ => {
                if let Some(p) = self.pane(pane, cx) {
                    p.act(f);
                }
            }
        }
    }

    /// Opens a page from `pane`. One asked for in a pop-out opens in the main
    /// window, which comes to the front; the pop-out keeps its chat.
    pub(crate) fn open_page(&mut self, pane: PaneId, url: &str, cx: &mut Context<Self>) {
        self.open_url(url, cx);
        if !pane.in_main_window() {
            crate::main_window::show(self.main_window, cx);
        }
    }

    /// `openSessionHere(id)` off the main pane, which navigates instead: the
    /// split pane or the pop-out switches in place.
    pub(crate) fn open_session_in(&mut self, pane: PaneId, id: &str, cx: &mut Context<Self>) {
        match pane {
            PaneId::Main => self.update_state(cx, |s| s.select_tab(id)),
            PaneId::Split => {
                if self.chat_tab().as_deref() == Some(id) {
                    return self.focus_pane(SplitPaneId::Primary, cx);
                }
                if let Some(ws) = self.state.chat_workspace().map(|w| w.id.clone()) {
                    let effects = self.state.add_split_tab(&ws, id);
                    self.run(effects, cx);
                    self.open_in_split(id, cx);
                }
            }
            PaneId::Window(window) => {
                if let Some(view) = self.detached_view(window) {
                    view.update(cx, |v, cx| v.show_session(id, cx));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::session_of;

    #[test]
    fn a_chat_link_names_its_session() {
        assert_eq!(session_of("/?session=a%201").as_deref(), Some("a 1"));
        assert_eq!(session_of("/?x=1&session=b#c").as_deref(), Some("b"));
        for other in ["/", "/?new=1", "/?session=", "/settings?session=a"] {
            assert_eq!(session_of(other), None, "{other}");
        }
    }
}
