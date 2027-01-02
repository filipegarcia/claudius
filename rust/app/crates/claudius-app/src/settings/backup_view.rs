//! "Backup & restore" (`components/settings/BackupSection.tsx`) and the
//! import's dialog (`ImportHealDialog.tsx`, U29). Export saves the bundle
//! under `~/Downloads`; import takes a file from the platform's open dialog
//! ("Choose file…") or pasted JSON, and the dialog walks the user through
//! each pause (a missing or non-folder root, an id or path collision), then
//! shows the audit trail. A new root comes from the app's directory picker,
//! which lists the server's folders (GF453).

use std::rc::Rc;

use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_settings::import::{
    ImportDecision, ImportPause, ImportProgress, ImportWorkspace, counts_line, log_line,
};
use gpui_kit::component::input::{InputState, Textarea};
use gpui_kit::{
    AnchoredPositionMode, AnyElement, AppContext as _, Context, Div, Entity, FocusHandle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakFocusHandle, Window, anchored, deferred, div, point, px,
};
use serde_json::Value;

use claudius_a11y::{A11yExt as _, A11yExtra, Pressable as _, Ring, Role, scroll};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::view::frame::Handler;
use claudius_workspaces_ui::{DirectoryPicker, PickerEvent};

use super::catalog_view::tint;
use super::{SettingsEvent, SettingsScreen, TextBox, card_plain, section_title};
use crate::ui::{Colors, tooltip};

/// The paste box's placeholder (`PASTE_HINT`).
pub(super) const PASTE_HINT: &str =
    "Paste the contents of a previously-exported claudius-backup-*.json here.";

/// What `settings_export` puts in the file (GF698).
pub(super) const BACKUP_HAS: &str = "In the backup: your user settings.json and keybindings.json, the Customize prompt if you changed it, the update preferences, each workspace (name, folder, icon, defaults and its settings.json and settings.local.json), and the last published files of each customization.";
/// What it doesn't.
pub(super) const BACKUP_LACKS: &str = "Not in the backup: accounts and sign-ins, chats, drafts, memories and CLAUDE.md files, rules, skills, agents, MCP servers and plugins kept outside settings.json, scheduled jobs, and customizations never published. Settings may hold secrets, such as tokens in env: keep the file private.";

/// Next to "Cancel import", over a server that asks before it writes.
const CANCEL_UNDOES: &str =
    "Nothing has been changed yet: Cancel leaves everything on this machine as it is.";

/// The same over one that writes up to each question, as the TS does: the
/// first step merges the install-wide parts.
pub(super) const CANCEL_KEEPS: &str = "Cancel stops here and undoes nothing: the backup’s user settings, keybindings, Customize prompt, update preferences and customizations are already merged in, and so are the workspaces listed above.";

/// The Backup section's import state (BackupSection.tsx's `useState`s).
#[derive(Default)]
pub(crate) struct ImportState {
    /// "Paste JSON instead" is open.
    pub paste_open: bool,
    /// A request is in flight (the buttons are disabled).
    pub busy: bool,
    /// The last request's failure (the red box).
    pub error: Option<String>,
    /// The dialog's progress, while it's open.
    pub progress: Option<ImportProgress>,
    /// The collision panel's "Rename incoming…" box.
    pub rename: Option<Entity<InputState>>,
    /// The dialog's own focus (the frame's Tab trap and Escape).
    pub focus: Option<FocusHandle>,
    /// The dialog was drawn: its next frame without progress is the one
    /// after it closed.
    pub shown: bool,
    /// The focus when the dialog opened, given back when it closes
    /// (U22j1a): the control that opened it ("Choose file…", which a press
    /// or a key focused and which keeps its place while it is disabled).
    pub opener: Option<WeakFocusHandle>,
    /// "Pick new folder…"'s picker, over the dialog.
    picker: Option<FolderPicker>,
}

struct FolderPicker {
    view: Entity<DirectoryPicker>,
    /// The import and the workspace it is for: another question closes it.
    asked: Option<(String, i64)>,
    _events: Subscription,
}

impl ImportState {
    /// The import and the workspace its dialog asks about.
    fn asked(&self) -> Option<(String, i64)> {
        match self.progress.as_ref()? {
            ImportProgress::Paused {
                import_id, pause, ..
            } => Some((import_id.clone(), pause.ws_index())),
            _ => None,
        }
    }
}

/// The import dialog's id: the frame's selectors start with it
/// (`import-dialog`, `import-dialog-title`, `import-dialog-subtitle`,
/// `import-dialog-close`, `import-dialog-backdrop`).
const IMPORT_DIALOG: &str = "import-dialog";

/// A filled button (`bg-[var(--accent)] … text-white`), dimmed while
/// disabled.
fn primary(id: &'static str, label: &str, disabled: bool, c: &Colors) -> Stateful<Div> {
    let b = div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(c.accent)
        .text_size(px(12.))
        .text_color(gpui_kit::white())
        .child(SharedString::from(label.to_owned()));
    if disabled {
        b.opacity(0.4)
    } else {
        b.hover(|d| d.opacity(0.9))
    }
}

/// A bordered button (`border … bg-[var(--panel-2)]`).
fn secondary(id: &'static str, label: &str, disabled: bool, c: &Colors) -> Stateful<Div> {
    let b = div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .text_size(px(12.))
        .child(SharedString::from(label.to_owned()));
    if disabled {
        b.opacity(0.4)
    } else {
        b.hover(|d| d.bg(c.panel))
    }
}

/// A button of the Backup card or of the import dialog, as a `<button
/// disabled={…}>`: a pressable Button named `name`; while `disabled`, the
/// named Button marked disabled, out of the Tab order and with no press,
/// a focus it held kept in its place (`clickable_or_disabled`, T07b2d6d).
fn button(
    b: Stateful<Div>,
    name: &'static str,
    ring: impl Into<Ring>,
    disabled: bool,
    cx: &mut Context<SettingsScreen>,
    press: impl Fn(&mut SettingsScreen, &mut Window, &mut Context<SettingsScreen>) + 'static,
) -> A11yExtra<Stateful<Div>> {
    b.clickable_or_disabled(
        disabled,
        Role::Button,
        name,
        ring,
        cx.listener(move |this, _, window, cx| press(this, window, cx)),
    )
}

/// The red box (`border-red-500/30 bg-red-500/10 text-red-300`).
fn red_box(id: &'static str, text: String) -> Div {
    div()
        .debug_selector(move || id.into())
        .rounded(px(6.))
        .border_1()
        .border_color(tint("red-500", 0.3))
        .bg(tint("red-500", 0.1))
        .px(px(12.))
        .py(px(8.))
        .text_size(px(11.))
        .text_color(Colors::step("red-300"))
        .child(SharedString::from(text))
}

/// The section's line after a cancelled import.
fn cancelled_notice(nothing_written: bool, workspaces: usize) -> String {
    if nothing_written {
        return "Import cancelled. Nothing was changed.".to_owned();
    }
    let left = match workspaces {
        0 => "No workspace was changed".to_owned(),
        1 => "1 workspace was already done".to_owned(),
        n => format!("{n} workspaces were already done"),
    };
    format!(
        "Import cancelled. {left}; the backup’s user settings, keybindings, Customize prompt, update preferences and customizations stay merged in."
    )
}

impl SettingsScreen {
    /// "Choose file…": the platform's open dialog, then the file's text
    /// posted as the bundle (the route reads a file field and a JSON body
    /// the same way).
    pub(crate) fn choose_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.busy {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        // The dialog doesn't block the window: a page that was left, or that
        // imports something else by now, doesn't take the file (GF202).
        let visit = self.visit;
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let ours = this.update(cx, |this, cx| {
                let free = !this.import.busy && this.import.progress.is_none();
                let ours = this.visit == visit && free;
                if ours {
                    this.import.busy = true;
                    this.import.error = None;
                    cx.notify();
                }
                ours
            });
            if !matches!(ours, Ok(true)) {
                return;
            }
            // `file.text()`: the bytes as UTF-8, bad sequences replaced.
            let read = cx.background_spawn(async move {
                std::fs::read(&path)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .map_err(|e| e.to_string())
            });
            let read = read.await;
            this.update(cx, |this, cx| {
                if this.visit != visit {
                    return;
                }
                this.import.busy = false;
                match read {
                    Ok(text) => this.post_bundle(text, cx),
                    Err(message) => {
                        this.import.error = Some(message);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The collision panel's "Rename incoming…" box, while it shows.
    pub fn import_rename_input(&self) -> Option<Entity<InputState>> {
        self.import.rename.clone()
    }

    /// "Paste JSON instead": opens the paste box.
    pub fn open_paste(&mut self, cx: &mut Context<Self>) {
        self.import.paste_open = true;
        cx.notify();
    }

    /// "Import pasted JSON": posts the trimmed text, then closes the paste
    /// box (`handlePaste`).
    pub(crate) fn import_pasted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.import_editor.clone() else {
            return;
        };
        let text = claudius_agent::js::trim(&input.read(cx).value()).to_owned();
        if text.is_empty() || self.import.busy {
            return;
        }
        self.post_bundle(text, cx);
        self.import.paste_open = false;
        input.update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }

    /// `postBundle`: `POST /api/settings/import` with the bundle's text,
    /// then the dialog (or the red box).
    pub fn post_bundle(&mut self, text: String, cx: &mut Context<Self>) {
        self.import.busy = true;
        self.import.error = None;
        let fut = self.data.import_bundle(text);
        let visit = self.visit;
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                if this.visit != visit {
                    return;
                }
                this.import.busy = false;
                this.take_progress(reply);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A route's answer: the dialog's next progress, or the red box.
    fn take_progress(&mut self, reply: Result<Value, String>) {
        match reply {
            Ok(body) => match ImportProgress::read(&body) {
                Some(progress) => {
                    if !matches!(progress, ImportProgress::Paused { .. }) {
                        self.import.rename = None;
                    }
                    self.import.progress = Some(progress);
                }
                None => self.import.error = Some("the import answered an unknown state".into()),
            },
            Err(message) => self.import.error = Some(message),
        }
    }

    /// `handleResolve`: the decision for the paused workspace.
    pub(crate) fn resolve_import(&mut self, decision: ImportDecision, cx: &mut Context<Self>) {
        let Some(ImportProgress::Paused {
            import_id, pause, ..
        }) = self.import.progress.clone()
        else {
            return;
        };
        if self.import.busy {
            return;
        }
        self.import.busy = true;
        self.import.error = None;
        let fut = self
            .data
            .resolve_import(&import_id, pause.ws_index(), decision.to_json());
        let visit = self.visit;
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                if this.visit != visit {
                    return;
                }
                this.import.busy = false;
                this.take_progress(reply);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// "Pick new folder…": the picker over the server's folders, from the
    /// place the backup names, then a heal.
    fn pick_heal_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.folders.clone().filter(|_| !self.import.busy) else {
            return;
        };
        let Some(ImportProgress::Paused { pause, .. }) = &self.import.progress else {
            return;
        };
        let initial = match pause {
            ImportPause::MissingRoot { workspace, .. } => &workspace.root_path,
            ImportPause::NotADirectory { root_path, .. } => root_path,
            _ => return,
        };
        let initial = Some(initial.clone()).filter(|p| !p.is_empty());
        let (acked, theme) = (self.acked.clone(), self.theme);
        let view = cx.new(|cx| DirectoryPicker::new(data, initial, acked, theme, cx));
        let events = cx.subscribe(&view, |this: &mut Self, _, ev: &PickerEvent, cx| {
            match ev {
                PickerEvent::Pick(path) => {
                    let asked = this.import.picker.take().and_then(|p| p.asked);
                    if this.import.asked() == asked {
                        this.resolve_import(
                            ImportDecision::Heal {
                                new_root_path: path.clone(),
                            },
                            cx,
                        );
                    }
                }
                PickerEvent::Cancel => this.import.picker = None,
                PickerEvent::Acked(v) => {
                    this.acked = v.clone();
                    cx.emit(SettingsEvent::Acked(v.clone()));
                }
            }
            cx.notify();
        });
        let focus = view.read(cx).focus_handle().clone();
        window.focus(&focus, cx);
        self.import.picker = Some(FolderPicker {
            view,
            asked: self.import.asked(),
            _events: events,
        });
        cx.notify();
    }

    /// The open folder picker.
    pub fn import_folder_picker(&self) -> Option<Entity<DirectoryPicker>> {
        self.import.picker.as_ref().map(|p| p.view.clone())
    }

    /// "Cancel import": `DELETE`, then the dialog closes. The section says
    /// from then on whether any step taken stays.
    pub(crate) fn cancel_import(&mut self, cx: &mut Context<Self>) {
        let Some(progress) = self.import.progress.take() else {
            return;
        };
        self.import.rename = None;
        if let ImportProgress::Paused {
            log,
            nothing_written,
            ..
        } = &progress
        {
            let done = (log.iter())
                .filter(|e| !matches!(e.action.as_str(), "settings" | "skipped"))
                .count();
            self.backup_notice = Some(cancelled_notice(*nothing_written, done));
        }
        let fut = self.data.cancel_import(progress.import_id());
        cx.spawn(async move |_, _| {
            let _ = fut.await;
        })
        .detach();
        cx.notify();
    }

    /// The dialog's × and Close.
    pub(crate) fn close_import(&mut self, cx: &mut Context<Self>) {
        self.import.progress = None;
        self.import.rename = None;
        cx.notify();
    }

    /// "Backup & restore" (BackupSection.tsx).
    pub(super) fn backup_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let busy = self.import.busy;
        let mut section = card_plain(c)
            .debug_selector(|| "backup-section".into())
            .child(section_title(
                "Backup & restore",
                Some("One JSON file with your settings, to restore here or on another machine."),
                c,
            ))
            .child(
                div()
                    .debug_selector(|| "backup-contents".into())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(BACKUP_HAS)
                    .child(BACKUP_LACKS),
            )
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(tint("amber-500", 0.3))
                    .bg(tint("amber-500", 0.05))
                    .text_size(px(11.))
                    .text_color(Hsla { a: 0.9, ..Colors::step("amber-200") })
                    .child("settings.local.json often contains machine-specific absolute paths. Review per-workspace after import. The file also holds every key and token in those settings: keep it private."),
            );
        let half = |c: &Colors| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(6.))
                .border_1()
                .border_color(c.border)
                .bg(c.panel_2)
                .flex_1()
                .min_w(px(240.))
        };
        let export = half(c)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Export"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child("Downloads claudius-backup-YYYY-MM-DD.json."),
            )
            .child(button(
                primary("backup-export", "Download bundle", self.exporting, c).self_start(),
                "Download bundle",
                c.foreground,
                self.exporting,
                cx,
                |this, _, cx| this.export_backup(cx),
            ));
        let mut import = half(c)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Import"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child("Picks up where the export left off. Missing workspace paths and collisions pause for your input."),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(button(
                        primary("backup-import-pick", "Choose file…", busy, c),
                        "Choose file…",
                        c.foreground,
                        busy,
                        cx,
                        |this, window, cx| this.choose_import_file(window, cx),
                    ))
                    .child({
                        let label = if self.import.paste_open {
                            "Hide paste"
                        } else {
                            "Paste JSON instead"
                        };
                        button(
                            secondary("backup-import-paste-toggle", label, busy, c)
                                .when_bg(self.import.paste_open, c.panel),
                            label,
                            c.accent,
                            busy,
                            cx,
                            |this, _, cx| {
                                if !this.import.busy {
                                    this.import.paste_open = !this.import.paste_open;
                                    cx.notify();
                                }
                            },
                        )
                    }),
            );
        if self.import.paste_open
            && let Some(input) = &self.import_editor
        {
            let empty = claudius_agent::js::trim(&input.read(cx).value()).is_empty();
            import = import
                .child(scroll::field(
                    // Tab and Shift-Tab leave the box, as the `<textarea>`
                    // (BackupSection.tsx:200), with no `tab_leaves`: an
                    // auto-grow editor does not take the two keys (U22i1).
                    div()
                        .debug_selector(|| "backup-import-paste-textarea".into())
                        .child(Textarea::new(input).text_size(px(11.))),
                ))
                .child(button(
                    primary(
                        "backup-import-paste-submit",
                        "Import pasted JSON",
                        busy || empty,
                        c,
                    )
                    .self_start(),
                    "Import pasted JSON",
                    c.foreground,
                    busy || empty,
                    cx,
                    |this, window, cx| this.import_pasted(window, cx),
                ));
        }
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(12.))
                .child(export)
                .child(import),
        );
        if let Some(error) = &self.import.error {
            section = section.child(red_box("backup-import-error", error.clone()));
        }
        if let Some(notice) = &self.backup_notice {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(SharedString::from(notice.clone())),
            );
        }
        section
    }

    /// The import's dialog, over the window, while it's open: the shared
    /// overlay frame, as the React dialog (`<Overlay title subtitle
    /// width>`, ImportHealDialog.tsx:69-74, :329-334, :370). The frame
    /// makes it a modal `Dialog` named by its title, with the header's
    /// "Close", Escape, a click on the dimmed layer, and Tab kept inside
    /// (U22j1).
    pub(super) fn import_dialog(
        &mut self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(progress) = self.import.progress.clone() else {
            self.import.picker = None;
            self.return_focus(window, cx);
            return None;
        };
        let (title, subtitle) = progress.title();
        let width = match progress {
            ImportProgress::Paused { .. } => 680.,
            ImportProgress::Done { .. } => 620.,
            ImportProgress::Error { .. } => 560.,
        };
        let body = match &progress {
            ImportProgress::Paused { pause, .. } => self.paused_body(pause, c, window, cx),
            ImportProgress::Done { log, .. } => done_body(log, c, cx),
            ImportProgress::Error { error, log, .. } => error_body(error, log, c, cx),
        };
        // The dialog holds the focus while it is open: when it opens, and
        // again when a step removes the button that had it (the next pause
        // draws other buttons). Without it neither Escape nor the frame's
        // Tab trap would have a focus inside the dialog to act on.
        let focus = self
            .import
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if !std::mem::replace(&mut self.import.shown, true) {
            self.import.opener = window
                .focused(cx)
                .filter(|f| *f != focus)
                .map(|f| f.downgrade());
        }
        let asked = self.import.asked();
        self.import.picker.take_if(|p| p.asked != asked);
        let picker = self.import.picker.as_ref().map(|p| p.view.clone());
        if let Some(picker) = &picker {
            picker.update(cx, |p, cx| p.set_theme(self.theme, cx));
        } else if !focus.contains_focused(window, cx) {
            window.focus(&focus, cx);
        }
        let this = cx.entity().downgrade();
        let on_close: Handler = Rc::new(move |_, cx| {
            this.update(cx, |this, cx| this.close_import(cx)).ok();
        });
        let mut frame = Overlay::new(
            IMPORT_DIALOG,
            FrameProps::with_width(width),
            claudius_overlays::view::style::Colors::of(self.theme),
            on_close,
        )
        .title(title)
        .track_focus(&focus);
        if let Some(sub) = subtitle {
            frame = frame.subtitle(sub);
        }
        // `px-5 py-5` around the body (ImportHealDialog.tsx:75, :335, :371).
        let frame = frame.child(body.px(px(20.)).py(px(20.))).render(window, cx);
        // The frame's layer fills its parent: a window-sized box at the
        // window's origin, drawn over the page.
        let vp = window.viewport_size();
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .relative()
                            .w(vp.width)
                            .h(vp.height)
                            .child(frame)
                            .children(picker),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The first frame after the dialog closed (its Close, ×, Escape, the
    /// dimmed layer or "Cancel import"): the focus goes back to the control
    /// that opened it, the standard dialog pattern (U22j1a; the TS does the
    /// same in BackupSection.tsx). Only while that control is still drawn
    /// (its handle is alive: the DOM's `isConnected`), and only from inside
    /// the dialog or from nowhere: never from a control the focus went to
    /// meanwhile.
    fn return_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.import.shown) {
            return;
        }
        let Some(opener) = self.import.opener.take().and_then(|o| o.upgrade()) else {
            return;
        };
        let in_dialog = self
            .import
            .focus
            .as_ref()
            .is_some_and(|f| f.contains_focused(window, cx));
        if in_dialog || window.focused(cx).is_none() {
            window.focus(&opener, cx);
        }
    }

    /// `PausedView`: the pause's panel, the audit trail, "Cancel import".
    fn paused_body(
        &mut self,
        pause: &ImportPause,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.import.busy;
        let panel = match pause {
            ImportPause::MissingRoot { workspace, .. } => {
                let note = format!(
                    "The bundle expected this workspace at {}, but that directory doesn’t exist on this machine. Point it at the right folder or skip it.",
                    workspace.root_path
                );
                missing_root_panel(&workspace.name, note, busy, c, cx)
            }
            ImportPause::NotADirectory {
                workspace,
                root_path,
                ..
            } => {
                let note = format!(
                    "The path {root_path} exists but isn’t a directory. Pick a different folder."
                );
                missing_root_panel(&workspace.name, note, busy, c, cx)
            }
            ImportPause::IdCollision {
                incoming, existing, ..
            } => self.collision_panel(true, incoming, existing, c, window, cx),
            ImportPause::PathCollision {
                incoming, existing, ..
            } => self.collision_panel(false, incoming, existing, c, window, cx),
        };
        let mut body = div().flex().flex_col().gap(px(16.)).child(panel);
        let cancel_says = match &self.import.progress {
            Some(ImportProgress::Paused {
                nothing_written: true,
                ..
            }) => CANCEL_UNDOES,
            _ => CANCEL_KEEPS,
        };
        if let Some(ImportProgress::Paused { log, .. }) = &self.import.progress
            && !log.is_empty()
        {
            body = body.child(log_list(log, c));
        }
        if let Some(error) = &self.import.error {
            body = body.child(red_box("import-dialog-error", error.clone()));
        }
        body.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .pt(px(16.))
                .border_t_1()
                .border_color(c.border)
                .child(
                    div()
                        .debug_selector(|| "import-cancel-keeps".into())
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.))
                        .text_color(c.muted)
                        .child(cancel_says),
                )
                .child({
                    let b = div()
                        .id("import-cancel")
                        .debug_selector(|| "import-cancel".into())
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(tint("red-500", 0.4))
                        .bg(tint("red-500", 0.1))
                        .text_size(px(12.))
                        .text_color(Colors::step("red-300"))
                        .child("Cancel import");
                    // ImportHealDialog.tsx:129-137: `disabled` while a step runs;
                    // the `title` describes it.
                    let b = b
                        .aria_description(cancel_says)
                        .tooltip(tooltip(cancel_says.into()));
                    let b = if busy {
                        b.opacity(0.4)
                    } else {
                        b.hover(|d| d.bg(tint("red-500", 0.2)))
                    };
                    b.clickable_or_disabled(
                        busy,
                        Role::Button,
                        "Cancel import",
                        c.accent,
                        cx.listener(|this, _, _, cx| this.cancel_import(cx)),
                    )
                }),
        )
    }

    /// `CollisionPanel`: both rows, then Overwrite, Skip and Rename.
    fn collision_panel(
        &mut self,
        by_id: bool,
        incoming: &ImportWorkspace,
        existing: &ImportWorkspace,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.import.busy;
        let rename = self
            .import
            .rename
            .get_or_insert_with(|| {
                cx.new(|cx| InputState::new(window, cx).placeholder("Rename incoming…"))
            })
            .clone();
        let new_name = claudius_agent::js::trim(&rename.read(cx).value()).to_owned();
        let (title, text) = if by_id {
            (
                "A workspace with the same id already exists",
                "Overwrite local puts the backup’s settings into the workspace here, which keeps its folder.",
            )
        } else {
            (
                "A workspace already points at this folder",
                "Two workspaces can't share the same rootPath. Pick how to resolve.",
            )
        };
        amber_panel(title, text.to_owned(), c)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(summary("Incoming (from bundle)", incoming, c))
                    .child(summary("Existing (this machine)", existing, c)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(button(
                        primary("import-collision-overwrite", "Overwrite local", busy, c),
                        "Overwrite local",
                        c.foreground,
                        busy,
                        cx,
                        |this, _, cx| this.resolve_import(ImportDecision::Overwrite, cx),
                    ))
                    .child(button(
                        secondary("import-collision-skip", "Skip", busy, c),
                        "Skip",
                        c.accent,
                        busy,
                        cx,
                        |this, _, cx| this.resolve_import(ImportDecision::Skip, cx),
                    ))
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(scroll::field(
                                div()
                                    .w(px(176.))
                                    .debug_selector(|| "import-collision-rename-input".into())
                                    // ImportHealDialog.tsx:278-283: `disabled={busy}`,
                                    // `disabled:opacity-40` (T07b2d6h).
                                    .child(
                                        TextBox::SANS_XS_TIGHT
                                            .input_or_disabled(&rename, c, busy, 0.4),
                                    ),
                            ))
                            .child(button(
                                secondary(
                                    "import-collision-rename",
                                    "Rename",
                                    busy || new_name.is_empty(),
                                    c,
                                ),
                                "Rename",
                                c.accent,
                                busy || new_name.is_empty(),
                                cx,
                                |this, _, cx| {
                                    // The box as it reads now, not as it
                                    // read when the button was drawn.
                                    let new_name = this
                                        .import
                                        .rename
                                        .as_ref()
                                        .map(|r| {
                                            claudius_agent::js::trim(&r.read(cx).value()).to_owned()
                                        })
                                        .unwrap_or_default();
                                    if !new_name.is_empty() {
                                        this.resolve_import(
                                            ImportDecision::Rename { new_name },
                                            cx,
                                        );
                                    }
                                },
                            )),
                    ),
            )
    }
}

/// A background when `on`.
trait WhenBg {
    fn when_bg(self, on: bool, color: Hsla) -> Self;
}

impl WhenBg for Stateful<Div> {
    fn when_bg(self, on: bool, color: Hsla) -> Self {
        if on { self.bg(color) } else { self }
    }
}

/// The amber panel a pause sits in, with its ⚠ title and text.
fn amber_panel(title: &str, text: String, c: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .p(px(16.))
        .rounded(px(8.))
        .border_1()
        .border_color(tint("amber-500", 0.4))
        .bg(tint("amber-500", 0.05))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(Colors::step("amber-400"))
                        .child("⚠"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .debug_selector(|| "import-pause-title".into())
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(title.to_owned())),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c.muted)
                                .child(SharedString::from(text)),
                        ),
                ),
        )
}

/// `MissingRootPanel`: "Pick new folder…" and "Skip this workspace".
fn missing_root_panel(
    name: &str,
    note: String,
    busy: bool,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Div {
    amber_panel(&format!("Workspace “{name}” needs a new path"), note, c).child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(button(
                primary("import-heal-pick", "Pick new folder…", busy, c),
                "Pick new folder…",
                c.foreground,
                busy,
                cx,
                |this, window, cx| this.pick_heal_folder(window, cx),
            ))
            .child(button(
                secondary("import-heal-skip", "Skip this workspace", busy, c),
                "Skip this workspace",
                c.accent,
                busy,
                cx,
                |this, _, cx| this.resolve_import(ImportDecision::Skip, cx),
            )),
    )
}

/// `WorkspaceSummary`: one side of a collision.
fn summary(label: &str, w: &ImportWorkspace, c: &Colors) -> Div {
    div()
        .flex_1()
        .min_w(px(220.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .text_size(px(11.))
        .child(
            div()
                .text_color(c.muted)
                .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
        )
        .child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(w.name.clone())),
        )
        .child(
            div()
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(10.))
                .text_color(c.muted)
                .child(SharedString::from(format!("id: {}", w.id))),
        )
        .child(
            div()
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(10.))
                .text_color(c.muted)
                .child(SharedString::from(w.root_path.clone())),
        )
}

/// `LogList`: "Audit trail", one line per workspace.
fn log_list(log: &[claudius_settings::import::ImportLogEntry], c: &Colors) -> Div {
    let mut list = div().flex().flex_col().gap(px(4.));
    for e in log {
        let skipped = e.action == "skipped";
        list = list.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(4.))
                .border_1()
                .border_color(c.border)
                .bg(c.panel_2)
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(11.))
                .child(
                    div()
                        .flex_none()
                        .rounded(px(3.))
                        .px(px(6.))
                        .py(px(2.))
                        .text_size(px(9.))
                        .bg(if skipped {
                            c.panel
                        } else {
                            tint("emerald-500", 0.15)
                        })
                        .text_color(if skipped {
                            c.muted
                        } else {
                            Colors::step("emerald-300")
                        })
                        .child(tracked(e.action.to_uppercase(), TRACKING_WIDE)),
                )
                .child(div().flex_1().child(SharedString::from(log_line(e)))),
        );
    }
    div()
        .debug_selector(|| "import-log".into())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(10.))
                .text_color(c.muted)
                .child(tracked("AUDIT TRAIL", TRACKING_WIDE)),
        )
        .child(list)
}

/// The done box's "Settings restored." and the error box's message:
/// `text-emerald-200` / `text-red-200` with their `light-theme:` 800 steps
/// (ImportHealDialog.tsx:339, :375; U22j1b).
pub(crate) fn result_text(ok: bool, theme: ThemeName) -> Hsla {
    Colors::step(if ok {
        theme.light_theme("emerald-200", "emerald-800")
    } else {
        theme.light_theme("red-200", "red-800")
    })
}

/// `DoneView`: the counts, the audit trail, Close.
fn done_body(
    log: &[claudius_settings::import::ImportLogEntry],
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Div {
    let mut body = div().flex().flex_col().gap(px(16.)).child(
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(tint("emerald-500", 0.4))
            .bg(tint("emerald-500", 0.1))
            .child(div().text_color(Colors::step("emerald-400")).child("✓"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(result_text(true, c.theme))
                            .child("Settings restored."),
                    )
                    .child(
                        div()
                            .debug_selector(|| "import-counts".into())
                            .text_color(c.muted)
                            .child(SharedString::from(counts_line(log))),
                    ),
            ),
    );
    if !log.is_empty() {
        body = body.child(log_list(log, c));
    }
    body.child(
        div()
            .flex()
            .justify_end()
            .pt(px(16.))
            .border_t_1()
            .border_color(c.border)
            .child(
                primary("import-close", "Close", false, c)
                    .pressable(Role::Button, "Close", c.foreground)
                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
                    .a11y(),
            ),
    )
}

/// `ErrorView`: the error, the audit trail, Close.
fn error_body(
    error: &str,
    log: &[claudius_settings::import::ImportLogEntry],
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Div {
    let mut body = div().flex().flex_col().gap(px(16.)).child(
        div()
            .flex()
            .items_start()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(tint("red-500", 0.4))
            .bg(tint("red-500", 0.1))
            .child(div().text_color(Colors::step("red-400")).child("×"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .debug_selector(|| "import-error-text".into())
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(result_text(false, c.theme))
                            .child(SharedString::from(error.to_owned())),
                    )
                    .child(
                        div()
                            .text_color(c.muted)
                            .child("Any successful steps before the failure are still applied."),
                    ),
            ),
    );
    if !log.is_empty() {
        body = body.child(log_list(log, c));
    }
    body.child(
        div()
            .flex()
            .justify_end()
            .pt(px(16.))
            .border_t_1()
            .border_color(c.border)
            .child(
                secondary("import-close", "Close", false, c)
                    .pressable(Role::Button, "Close", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
                    .a11y(),
            ),
    )
}

#[cfg(test)]
mod result_text_tests {
    use super::*;
    use claudius_theme::color::{contrast, over, with_opacity};
    use claudius_theme::{Theme as Tokens, tailwind};

    /// U22j1b: "Settings restored." and the error take their hue's 800 step
    /// on the light themes, as the TSX's `light-theme:` classes, 5.7:1 or
    /// more on the box's `/10` tint over the dialog's `--panel`; the dark
    /// themes keep the 200 steps.
    #[test]
    fn the_result_text_takes_its_light_theme_step() {
        let path = format!(
            "{}/../../../../components/settings/ImportHealDialog.tsx",
            env!("CARGO_MANIFEST_DIR")
        );
        let tsx = std::fs::read_to_string(&path).expect("ImportHealDialog.tsx");
        for line in [
            "<div className=\"font-medium text-emerald-200 light-theme:text-emerald-800\">Settings restored.</div>",
            "<div className=\"font-medium text-red-200 light-theme:text-red-800\">{progress.error}</div>",
        ] {
            assert!(tsx.contains(line), "{line}");
        }
        let rgba = |n: &str| tailwind::color(n).expect("a ported step");
        for theme in ThemeName::ALL {
            let panel = Tokens::of(theme).palette.panel;
            for (ok, hue, base, light) in [
                (true, "emerald-500", "emerald-200", "emerald-800"),
                (false, "red-500", "red-200", "red-800"),
            ] {
                let want = theme.light_theme(base, light);
                assert_eq!(result_text(ok, theme), Colors::step(want), "{theme:?}");
                let ratio = contrast(rgba(want), over(with_opacity(rgba(hue), 10.), panel));
                let bar = if theme.is_light() { 5.7 } else { 7.0 };
                assert!(ratio >= bar, "{theme:?} {want}: {ratio:.2}");
            }
        }
    }
}
