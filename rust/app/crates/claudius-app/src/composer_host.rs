//! What a slash command typed in the composer asks of the shell (U07d,
//! U10c): the composer's [`ComposerEvent::Host`]s, run as ChatSurface runs
//! them. The help overlay opens on the command's usage
//! ([`Shell::open_help`]); a page is the shell's router ([`Shell::open_url`]);
//! a link opens in the platform's browser; a bare `/model` / `/effort` /
//! `/fast` opens the model picker when the rail's SessionCard claims it
//! (U09b: the card's picker is the status line's popover), and so does a
//! bare `/advisor` while the card is mounted (U09d: the picker holds the
//! advisor section); a bare `/goal`
//! opens the goal banner's editor; `/focus` and `/zen` set focus mode;
//! `/theme` fixes the appearance; `/copy` writes the clipboard.
//!
//! `/export`'s page is a download, saved natively (U07i, `download.rs`).
//!
//! The composer's focus (U07f) asks the shell whether the shown chat has a
//! permission card up and whether a window overlay holds the keys
//! ([`focus_probe`]). The prompt cards ask it what the focused text field
//! holds (U08e, [`field_probe`]): the mid-draft guard on their own focus
//! and the resurrected ask's in-field check.
//!
//! The composer is PromptInput on ChatSurface's page: the shell tells it
//! which chat page it is on ([`Shell::chat_page`]), and leaving that page
//! (another route, another workspace) remounts it (U07n). A push through
//! `RootPage` (`/rewind`, `/resume`, the cleared-from banner's Rewind)
//! comes straight back to the same page here, so the composer stays (a
//! session switch) and keeps ChatSurface's "Resuming previous session…"
//! toast, which the TS's remount loses once its navigation commits.
//!
//! Named seams (nothing visible yet, the request is kept for tests):
//! the overlays U10b hasn't built (`skills`, `cost`, `status`, `rename`,
//! `context`, `worktrees`, `diff`, `output-style`, `mobile`) and a page
//! that isn't a download (none today; `/export` with nothing to fetch it
//! over).

use std::cell::RefCell;
use std::rc::Rc;

use claudius_composer::dispatch::{Host, PickerClaim};
use claudius_composer::focus::{FocusAt, HostFocus};
use claudius_composer::view::focus_where;
use claudius_composer::{ComposerEvent, ComposerView, FocusProbe, HostFacts};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::arm::UNREAD_FIELD;
use claudius_prompts::view::FieldProbe;
use claudius_status::view::Popup;
use gpui_kit::{
    App, ClipboardItem, Context, Entity, Focusable as _, Subscription, WeakEntity, Window,
};

use crate::nav::FocusLevel;
use crate::route::{Route, WorkspacePage};
use crate::shell::{Appearance, Shell};

/// A host request a seam took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seam {
    /// `setOverlay(name)` for an overlay not built yet (U10b).
    Overlay(&'static str),
    /// `window.open(url)` on a page that isn't a download, or with no
    /// live chat or page fetch to download it over.
    Page(String),
}

/// The shell's half of the composer's slash commands.
#[derive(Default)]
pub(crate) struct SlashHost {
    pub(crate) sub: Option<Subscription>,
    seams: Vec<Seam>,
    /// The composer, for the cards' [`field_probe`].
    composer: Rc<RefCell<Option<WeakEntity<ComposerView>>>>,
}

/// The composer's focus frame asks the page (U07f): is a permission card
/// up (PromptInput's become-ready focus looks for `[data-permission-modal]`
/// in the document, PromptInput.tsx:504; ChatSurface mounts the bound
/// session's card, ChatSurface.tsx:3091: here the shown tab's prompt
/// overlays), and does a window overlay (U10a) hold the keys.
pub(crate) fn focus_probe(cx: &mut Context<Shell>) -> FocusProbe {
    let shell = cx.entity().downgrade();
    Rc::new(move |_, cx| {
        shell.upgrade().map_or_else(HostFocus::default, |s| {
            let s = s.read(cx);
            HostFocus {
                permission_up: s.permission_up(cx),
                overlay_open: s.overlay_kind().is_some(),
            }
        })
    })
}

/// What the prompt cards ask the page (U08e) about a field that isn't
/// theirs: the focused text field's text, as `document.activeElement.value`
/// (typing-focus.ts:30; the ask modal's `inField`,
/// AskUserQuestionPrompt.tsx:268), `None` when the focus isn't in a field
/// ([`focus_where`]). The composer's box answers its text; its sudo field
/// the password masked, so only its blankness shows; any other field (the
/// goal editor, the find bar, a rename, ...) [`UNREAD_FIELD`]: a focus
/// handle can't read another view's text, and counting it as typed in
/// keeps a card from taking the focus an Enter meant for that field would
/// then answer (CC 2.1.299). The cards' own fields are theirs to read
/// ([`claudius_prompts::view::PromptOverlays::focused_field`]).
///
/// It reads the composer through the host's slot ([`SlashHost::track`]),
/// never the shell: the cards ask while the shell is leased (its key
/// listener runs the cards' keys).
pub(crate) fn field_probe(host: &SlashHost) -> FieldProbe {
    let slot = host.composer.clone();
    Rc::new(move |window, cx| {
        let composer = slot.borrow().as_ref().and_then(|w| w.upgrade());
        let editor = composer.as_ref().map(|c| c.focus_handle(cx));
        match focus_where(window, cx, editor.as_ref()) {
            FocusAt::Elsewhere => None,
            FocusAt::Box => composer.map(|c| c.read(cx).model().value().to_owned()),
            FocusAt::Field => Some(
                composer
                    .and_then(|c| sudo_text(&c, window, cx))
                    .unwrap_or_else(|| UNREAD_FIELD.to_owned()),
            ),
        }
    })
}

/// The composer's sudo field's text when it has the focus, every
/// character but whitespace masked.
fn sudo_text(composer: &Entity<ComposerView>, window: &Window, cx: &App) -> Option<String> {
    let sudo = composer.read(cx).sudo_input();
    sudo.focus_handle(cx).is_focused(window).then(|| {
        sudo.read(cx)
            .value()
            .chars()
            .map(|ch| {
                if claudius_agent::js::is_whitespace(ch) {
                    ch
                } else {
                    '\u{2022}'
                }
            })
            .collect()
    })
}

impl SlashHost {
    /// The composer the cards' [`field_probe`] reads.
    pub(crate) fn track(&self, composer: &Entity<ComposerView>) {
        *self.composer.borrow_mut() = Some(composer.downgrade());
    }
}

impl Shell {
    /// The chat page on screen (U07n): its workspace while the route is
    /// the workspace chat, `None` on any other route
    /// ([`claudius_composer::ComposerView::set_page`]).
    pub(crate) fn chat_page(&self) -> Option<String> {
        match self.state().route() {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } => Some(id.clone()),
            _ => None,
        }
    }

    /// Whether the shown chat has a permission card up.
    pub fn permission_up(&self, cx: &gpui_kit::App) -> bool {
        self.chat_tab()
            .and_then(|t| self.chat_prompts(&t))
            .is_some_and(|p| p.overlays.read(cx).permission().is_some())
    }

    /// The seams the composer's slash commands reached, oldest first.
    pub fn slash_seams(&self) -> &[Seam] {
        &self.slash.seams
    }

    /// What `handleSend` reads from the page: whether SessionCard would
    /// claim `requestOpenModelPicker` (a bare `/model` / `/effort`, and
    /// `{ focus: "fast" }` for a bare `/fast`), the workspace, and zen.
    ///
    /// The card is mounted with the right rail (`!isFocus &&
    /// <BackgroundTasksPanel>`, ChatSurface.tsx:2940; here `screens.rs`'s
    /// `with_rail`), and its picker is the status line's popover (U09b).
    pub(crate) fn composer_host_facts(&self, cx: &gpui_kit::App) -> HostFacts {
        let card = self.card_mounted(cx);
        let picker = match self.status_view().filter(|_| card) {
            Some(v) => PickerClaim {
                open: true,
                fast: claims_fast(v.read(cx)),
            },
            None => PickerClaim::default(),
        };
        HostFacts {
            picker,
            workspace_id: self.state.route().workspace().map(str::to_owned),
            is_zen: self.state.focus() == FocusLevel::Zen,
        }
    }

    /// Whether the rail's SessionCard is mounted, its picker wired
    /// (`pickerEnabled`): its window listeners for `requestOpenModelPicker`
    /// and `OPEN_ADVISOR_PICKER_EVENT` are.
    fn card_mounted(&self, cx: &gpui_kit::App) -> bool {
        let ws = self.state.active_workspace().map(|w| w.id.as_str());
        self.live_chat()
            .is_some_and(|l| Some(l.workspace_id()) == ws)
            && self.chat_tab().is_some()
            && self.state.effective_focus() == FocusLevel::Off
            && self
                .rail_view()
                .is_some_and(|r| r.read(cx).model().is_some())
    }

    /// The composer asked for something.
    pub(crate) fn on_composer_event(
        &mut self,
        e: &ComposerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ComposerEvent::Host(h) = e;
        match h.clone() {
            Host::Help { topic } => self.open_help(topic, window, cx),
            Host::Navigate(url) => {
                // `router.push("/?…")` (`/rewind`, `/resume`, the
                // cleared-from banner's Rewind) leaves the chat page for
                // `RootPage`, which sends the browser back to the workspace
                // (R1): the chat mounts anew and boots from the URL's
                // `?session=`. The same page load (a client navigation).
                if leaves_for_the_root(&url) {
                    self.chat = None;
                }
                self.open_url(&url, cx)
            }
            Host::External(url) => cx.open_url(&url),
            // `requestOpenModelPicker()`: opens the model picker, or keeps
            // it open.
            Host::ModelPicker { .. } => {
                if let Some(v) = self.status_view()
                    && v.read(cx).open() != Some(Popup::Model)
                {
                    v.update(cx, |v, cx| v.toggle(Popup::Model, cx));
                }
            }
            Host::Focus(level) => {
                match level {
                    Some(l) => self.state.set_focus(match l {
                        "focus" => FocusLevel::Focus,
                        "zen" => FocusLevel::Zen,
                        _ => FocusLevel::Off,
                    }),
                    None => self.state.cycle_focus(),
                }
                self.persist_ui();
                cx.notify();
            }
            Host::Theme(name) => {
                if let Some(t) = ThemeName::from_id(&name) {
                    self.store.set("claudius.theme", &name);
                    self.set_appearance(Appearance::Fixed(t), window, cx);
                }
            }
            Host::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Host::Overlay(name) => self.slash.seams.push(Seam::Overlay(name)),
            // `/export`'s download (U07i); any other page stays a seam.
            Host::OpenPage(url) => {
                if !(crate::download::is_download(&url) && self.download(&url, window, cx)) {
                    self.slash.seams.push(Seam::Page(url));
                }
            }
            // `OPEN_ADVISOR_PICKER_EVENT` (SessionCard.tsx:176): the
            // mounted card opens its picker (`setPickerOpen(true)`), whose
            // advisor section is the `/advisor` dialog; no card, no one
            // listens.
            Host::AdvisorPicker => {
                if self.card_mounted(cx)
                    && let Some(v) = self.status_view()
                    && v.read(cx).open() != Some(Popup::Model)
                {
                    v.update(cx, |v, cx| v.toggle(Popup::Model, cx));
                }
            }
            // `setGoalEditNonce(n + 1)`: the goal banner opens its editor
            // while it is mounted (`session.sessionId && !isZen`,
            // ChatSurface.tsx:2527); a later mount ignores an old nonce.
            Host::EditGoal => {
                if self.state.focus() != FocusLevel::Zen
                    && let Some(g) = self.goal_view()
                {
                    g.update(cx, |g, cx| g.open_editor(window, cx));
                }
            }
        }
    }
}

/// Whether a pushed URL is the chat root (`/`, with any query): another
/// page than the workspace chat's.
fn leaves_for_the_root(url: &str) -> bool {
    url.split(['?', '#']).next() == Some("/")
}

/// SessionCard's claim of a bare `/fast` (SessionCard.tsx:216): the
/// status line remembers the last model list that loaded and its session
/// (`fastModelsRef`, U09g). `onChangeFast` is always wired
/// (`session.setFast`).
fn claims_fast(v: &claudius_status::StatusLineView) -> bool {
    v.claims_fast()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_push_to_the_root_leaves_the_chat_page() {
        // `router.push("/?session=…")` (ChatSurface.tsx:1900, :2680) goes
        // through `RootPage`; a workspace page or another route doesn't.
        assert!(super::leaves_for_the_root("/?session=s1"));
        assert!(super::leaves_for_the_root("/"));
        assert!(super::leaves_for_the_root("/#x"));
        assert!(!super::leaves_for_the_root("/settings"));
        assert!(!super::leaves_for_the_root("/wks_1?session=s1"));
        assert!(!super::leaves_for_the_root(""));
    }
}
