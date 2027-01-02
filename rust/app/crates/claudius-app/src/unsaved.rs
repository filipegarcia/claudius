//! Unsaved text in the pages' editors (GF294, GF369, GF375) when the app
//! goes: the last window closing, or Quit, asks first, with the shell's
//! `confirm()`, and names what Claude is running too (`at_work.rs`). Another page or workspace doesn't: the text is kept and is
//! back with its page (`FilesScreen::unsaved_files`,
//! `GitScreen::unsaved_files`, the other screens' `unsaved`), but for
//! Settings, which every visit reads again (GF146). The web page and Electron
//! drop it.

use gpui_kit::{AnyWindowHandle, App, Context, Entity, Global, WeakEntity};

use crate::shell::{Confirm, OnYes, Shell};

/// What waits for the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// ⌘Q, pressed twice.
    QuitKeys,
    /// Quit in the Dock.
    Quit,
    /// The main window, the last one on screen.
    CloseWindow,
}

#[derive(Default)]
struct Shells(Vec<WeakEntity<Shell>>);

impl Global for Shells {}

pub(crate) fn watch(cx: &mut Context<Shell>) {
    let shell = cx.weak_entity();
    let shells = &mut cx.default_global::<Shells>().0;
    shells.retain(|s| s.upgrade().is_some());
    shells.push(shell);
}

pub(crate) fn shells(cx: &mut App) -> Vec<Entity<Shell>> {
    let shells = &cx.default_global::<Shells>().0;
    shells.iter().filter_map(WeakEntity::upgrade).collect()
}

/// Whether the quit or the close has to wait: a main window's editor has
/// unsaved text, or Claude is at work, and the question is up now.
pub(crate) fn ask(leaving: Leaving, cx: &mut App) -> bool {
    let work = match leaving {
        Leaving::QuitKeys => None,
        Leaving::Quit | Leaving::CloseWindow => crate::at_work::question(cx),
    };
    let shells = shells(cx);
    let found = shells.iter().find_map(|s| {
        let files = s.read(cx).unsaved_files(cx);
        (!files.is_empty()).then(|| (s, claudius_dialog::discard_question(&files)))
    });
    let (shell, message) = match (found, work) {
        (Some((shell, files)), Some(work)) => (shell, format!("{files}\n\n{work}")),
        (Some((shell, files)), None) => (shell, files),
        (None, Some(work)) => match shells.first() {
            Some(shell) => (shell, work),
            None => return false,
        },
        (None, None) => return false,
    };
    shell.update(cx, |s, cx| {
        s.confirm = Some(Confirm {
            message,
            yes: OnYes::Leave(leaving),
        });
        cx.notify();
        let window = s.main_window;
        // It may be closed, behind a pop-out, or being updated right now.
        cx.defer(move |cx| crate::main_window::show(window, cx));
    });
    true
}

/// The answer was yes.
pub(crate) fn leave(leaving: Leaving, window: AnyWindowHandle, cx: &mut App) {
    crate::at_work::answered(cx);
    cx.defer(move |cx| match leaving {
        Leaving::Quit | Leaving::QuitKeys => crate::menu_bar::quit(cx),
        Leaving::CloseWindow => {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
}

impl Shell {
    /// What has unsaved text, on any page of this window and its Git file
    /// windows.
    pub fn unsaved_files(&self, cx: &App) -> Vec<String> {
        let mut files = Vec::new();
        if let Some(s) = self.files_screen() {
            files.extend(s.read(cx).unsaved_files());
        }
        for s in self
            .git_screen()
            .cloned()
            .into_iter()
            .chain(self.git_file_screen())
        {
            files.extend(s.read(cx).unsaved_files(cx));
        }
        files.extend(self.git_file.kept.values().map(|k| k.path().to_owned()));
        if let Some(s) = self.memory_screen() {
            files.extend(s.read(cx).unsaved());
        }
        if let Some(s) = self.skills_screen() {
            files.extend(s.read(cx).unsaved());
        }
        if let Some(s) = self.agents_screen() {
            files.extend(s.read(cx).unsaved());
        }
        if let Some(s) = self.keybindings_screen() {
            files.extend(s.read(cx).unsaved());
        }
        if let Some(s) = self.settings_screen() {
            files.extend(s.read(cx).unsaved());
        }
        files
    }
}
