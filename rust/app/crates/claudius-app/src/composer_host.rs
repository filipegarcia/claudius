//! What a slash command typed in the composer asks of the shell (U07d,
//! U10c): the composer's [`ComposerEvent::Host`]s, run as ChatSurface runs
//! them. The help overlay opens on the command's usage
//! ([`Shell::open_help`]); a page is the shell's router ([`Shell::open_url`]);
//! a link opens in the platform's browser; a bare `/model` / `/effort` /
//! `/fast` opens the model picker when the rail's SessionCard claims it
//! (U09b: the card's picker is the status line's popover); a bare `/goal`
//! opens the goal banner's editor; `/focus` and `/zen` set focus mode;
//! `/theme` fixes the appearance; `/copy` writes the clipboard.
//!
//! Named seams (nothing visible yet, the request is kept for tests):
//! the overlays U10b hasn't built (`skills`, `cost`, `status`, `rename`,
//! `context`, `worktrees`, `diff`, `output-style`, `mobile`), `/export`'s
//! page download and the advisor picker (U09d).

use claudius_composer::dispatch::{Host, PickerClaim};
use claudius_composer::{ComposerEvent, HostFacts};
use claudius_gpui_theme::ThemeName;
use claudius_status::picker::{self, ModelList};
use claudius_status::view::Popup;
use gpui_kit::{ClipboardItem, Context, Subscription, Window};

use crate::nav::FocusLevel;
use crate::shell::{Appearance, Shell};

/// A host request a seam took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seam {
    /// `setOverlay(name)` for an overlay not built yet (U10b).
    Overlay(&'static str),
    /// `/export`'s `window.open("/api/sessions/export/<id>")`.
    Page(String),
    /// `OPEN_ADVISOR_PICKER_EVENT` (U09d).
    AdvisorPicker,
}

/// The shell's half of the composer's slash commands.
#[derive(Default)]
pub(crate) struct SlashHost {
    pub(crate) sub: Option<Subscription>,
    seams: Vec<Seam>,
}

impl Shell {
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
        let ws = self.state.active_workspace().map(|w| w.id.as_str());
        let card = self
            .live_chat()
            .is_some_and(|l| Some(l.workspace_id()) == ws)
            && self.chat_tab().is_some()
            && self.state.effective_focus() == FocusLevel::Off
            && self
                .rail_view()
                .is_some_and(|r| r.read(cx).model().is_some());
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
            Host::Navigate(url) => self.open_url(&url, cx),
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
            Host::OpenPage(url) => self.slash.seams.push(Seam::Page(url)),
            Host::AdvisorPicker => self.slash.seams.push(Seam::AdvisorPicker),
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

/// SessionCard's claim of a bare `/fast` (SessionCard.tsx:216): before
/// the picker has loaded a list, support is unknown and the card claims
/// it; after, only when the session's model (`findModelEntry`) supports
/// fast mode. `onChangeFast` is always wired (`session.setFast`).
fn claims_fast(v: &claudius_status::StatusLineView) -> bool {
    match v.models() {
        ModelList::Loaded(models) => {
            picker::find_model_entry(models, v.picker_inputs().current_model.as_deref())
                .is_some_and(|m| m.supports_fast_mode)
        }
        ModelList::Loading | ModelList::Failed(_) => true,
    }
}
