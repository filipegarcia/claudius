//! "Backup & restore" (`components/settings/BackupSection.tsx`) and the
//! import's dialog (`ImportHealDialog.tsx`, U29). Export saves the bundle
//! under `~/Downloads`; import takes a file from the platform's open dialog
//! ("Choose file…") or pasted JSON, and the dialog walks the user through
//! each pause (a missing or non-folder root, an id or path collision), then
//! shows the audit trail. A new root comes from the platform's folder
//! dialog, where the web page has its own directory picker.

use claudius_settings::import::{
    ImportDecision, ImportPause, ImportProgress, ImportWorkspace, counts_line, log_line,
};
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::{
    AnchoredPositionMode, AnyElement, AppContext as _, Context, Div, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, point,
    px,
};
use serde_json::Value;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};

use super::catalog_view::tint;
use super::{SettingsScreen, card_plain, section_title};
use crate::ui::Colors;

/// The paste box's placeholder (`PASTE_HINT`).
pub(super) const PASTE_HINT: &str =
    "Paste the contents of a previously-exported claudius-backup-*.json here.";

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
}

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
        b.cursor_pointer()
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
        b.cursor_pointer()
    }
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
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            // `file.text()`: the bytes as UTF-8, bad sequences replaced.
            let read = std::fs::read(&path)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .map_err(|e| e.to_string());
            this.update(cx, |this, cx| match read {
                Ok(text) => this.post_bundle(text, cx),
                Err(message) => {
                    this.import.error = Some(message);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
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
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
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
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                this.import.busy = false;
                this.take_progress(reply);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// "Pick new folder…": the platform's folder dialog, then a heal.
    fn pick_heal_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.import.busy {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.resolve_import(
                    ImportDecision::Heal {
                        new_root_path: path.to_string_lossy().into_owned(),
                    },
                    cx,
                );
            })
            .ok();
        })
        .detach();
    }

    /// "Cancel import": `DELETE`, then the dialog closes (the steps taken
    /// stay).
    pub(crate) fn cancel_import(&mut self, cx: &mut Context<Self>) {
        let Some(progress) = self.import.progress.take() else {
            return;
        };
        self.import.rename = None;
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
                Some("Export every Claudius setting — install-wide stores under ~/.claude plus each workspace’s .claude/ dir — as a single JSON file. Import on another machine to restore."),
                c,
            ))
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
                    .child("settings.local.json often contains machine-specific absolute paths. Review per-workspace after import."),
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
            .child(
                primary("backup-export", "Download bundle", false, c)
                    .self_start()
                    .pressable(Role::Button, "Download bundle", c.foreground)
                    .on_click(cx.listener(|this, _, _, cx| this.export_backup(cx)))
                    .a11y(),
            );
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
                    .child(
                        primary("backup-import-pick", "Choose file…", busy, c)
                            .pressable(Role::Button, "Choose file…", c.foreground)
                            .tab_stop(!busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose_import_file(window, cx)
                            }))
                            .a11y_disabled(busy),
                    )
                    .child(
                        secondary(
                            "backup-import-paste-toggle",
                            if self.import.paste_open {
                                "Hide paste"
                            } else {
                                "Paste JSON instead"
                            },
                            busy,
                            c,
                        )
                        .when_bg(self.import.paste_open, c.panel)
                        .pressable(
                            Role::Button,
                            if self.import.paste_open {
                                "Hide paste"
                            } else {
                                "Paste JSON instead"
                            },
                            c.accent,
                        )
                        .tab_stop(!busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.import.busy {
                                this.import.paste_open = !this.import.paste_open;
                                cx.notify();
                            }
                        }))
                        .a11y_disabled(busy),
                    ),
            );
        if self.import.paste_open
            && let Some(input) = &self.import_editor
        {
            let empty = claudius_agent::js::trim(&input.read(cx).value()).is_empty();
            import = import
                .child(
                    div()
                        .debug_selector(|| "backup-import-paste-textarea".into())
                        .child(Textarea::new(input).text_size(px(11.))),
                )
                .child(
                    primary(
                        "backup-import-paste-submit",
                        "Import pasted JSON",
                        busy || empty,
                        c,
                    )
                    .self_start()
                    .pressable(Role::Button, "Import pasted JSON", c.foreground)
                    .tab_stop(!(busy || empty))
                    .on_click(cx.listener(|this, _, window, cx| this.import_pasted(window, cx)))
                    .a11y_disabled(busy || empty),
                );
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

    /// The import's dialog, over the window, while it's open.
    pub(super) fn import_dialog(
        &mut self,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let progress = self.import.progress.clone()?;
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
        let mut titles = div().flex_1().flex().flex_col().gap(px(2.)).child(
            div()
                .debug_selector(|| "import-dialog-title".into())
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        );
        if let Some(sub) = subtitle {
            titles = titles.child(
                div()
                    .debug_selector(|| "import-dialog-subtitle".into())
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(SharedString::from(sub)),
            );
        }
        let head = div()
            .flex()
            .items_start()
            .gap(px(8.))
            .px(px(20.))
            .py(px(14.))
            .border_b_1()
            .border_color(c.border)
            .child(titles)
            .child(
                div()
                    .id("import-dialog-close")
                    .debug_selector(|| "import-dialog-close".into())
                    .px(px(4.))
                    .text_size(px(14.))
                    .text_color(c.muted)
                    .cursor_pointer()
                    .child("×")
                    .pressable(Role::Button, "Close", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
                    .a11y(),
            );
        let vp = window.viewport_size();
        let card = div()
            .id("import-dialog")
            .debug_selector(|| "import-dialog".into())
            .w(px(width))
            .max_w(vp.width - px(32.))
            .max_h(vp.height - px(64.))
            .overflow_y_scroll()
            .rounded(px(8.))
            .border_1()
            .border_color(c.border)
            .bg(c.panel)
            .text_color(c.foreground)
            .shadow_2xl()
            .flex()
            .flex_col()
            .child(head)
            .child(body.px(px(20.)).py(px(20.)));
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .id("import-dialog-backdrop")
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(Hsla {
                                a: 0.4,
                                ..gpui_kit::black()
                            })
                            .child(card),
                    ),
            )
            .with_priority(2)
            .into_any_element(),
        )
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
                .justify_end()
                .pt(px(16.))
                .border_t_1()
                .border_color(c.border)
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
                    let b = b.aria_description(
                        "Cancels the remaining steps. Workspaces already imported stay.",
                    );
                    if busy {
                        b.role(Role::Button)
                            .aria_label("Cancel import")
                            .opacity(0.4)
                    } else {
                        b.cursor_pointer()
                            .pressable(Role::Button, "Cancel import", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_import(cx)))
                    }
                    .a11y_disabled(busy)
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
                "Pick how to merge the incoming row with the local one.",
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
                    .child(
                        primary("import-collision-overwrite", "Overwrite local", busy, c)
                            .pressable(Role::Button, "Overwrite local", c.foreground)
                            .tab_stop(!busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resolve_import(ImportDecision::Overwrite, cx)
                            }))
                            .a11y_disabled(busy),
                    )
                    .child(
                        secondary("import-collision-skip", "Skip", busy, c)
                            .pressable(Role::Button, "Skip", c.accent)
                            .tab_stop(!busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resolve_import(ImportDecision::Skip, cx)
                            }))
                            .a11y_disabled(busy),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(176.))
                                    .debug_selector(|| "import-collision-rename-input".into())
                                    .child(Input::new(&rename).text_size(px(12.))),
                            )
                            .child(
                                secondary(
                                    "import-collision-rename",
                                    "Rename",
                                    busy || new_name.is_empty(),
                                    c,
                                )
                                .pressable(Role::Button, "Rename", c.accent)
                                .tab_stop(!(busy || new_name.is_empty()))
                                .on_click(cx.listener(|this, _, _, cx| {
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
                                }))
                                .a11y_disabled(busy || new_name.is_empty()),
                            ),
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
            .child(
                primary("import-heal-pick", "Pick new folder…", busy, c)
                    .pressable(Role::Button, "Pick new folder…", c.foreground)
                    .tab_stop(!busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_heal_folder(window, cx)))
                    .a11y_disabled(busy),
            )
            .child(
                secondary("import-heal-skip", "Skip this workspace", busy, c)
                    .pressable(Role::Button, "Skip this workspace", c.accent)
                    .tab_stop(!busy)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.resolve_import(ImportDecision::Skip, cx)),
                    )
                    .a11y_disabled(busy),
            ),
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
                .child(SharedString::from(label.to_uppercase())),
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
                        .child(SharedString::from(e.action.to_uppercase())),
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
                .child("AUDIT TRAIL"),
        )
        .child(list)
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
                            .text_color(Colors::step("emerald-200"))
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
                            .text_color(Colors::step("red-200"))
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
