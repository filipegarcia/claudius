//! [`WorkspaceMenu`]: `WorkspaceContextMenu.tsx` on screen, with the
//! switcher's handlers (rename, color, letter icon, delete) sent through a
//! [`WorkspacesData`]. Its host draws it in a full-window layer at the
//! right-click point and handles its [`MenuEvent`]s. Rename's
//! `window.prompt` and Delete's `window.confirm` are `claudius-dialog`'s
//! dialog (the browser's keys: Escape cancels, Enter confirms, Tab cycles,
//! the name starts selected).
//!
//! The panel is placed by the estimated size on its first frame, measured
//! as it's laid out (`on_children_prepainted`), and drawn from the next
//! frame on at the spot clamped by that size, as the TS re-clamps in a
//! layout effect before the browser paints: the first frame draws it
//! transparent, so the estimated spot never shows.

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};

use claudius_dialog::{Answer, Ids, Look, PageDialog, Spec};

use super::{Colors, a, h, hex, hit, icon, step, tag};
use crate::data::WorkspacesData;
use crate::menu::{Dialog, MenuModel, Out};
use crate::types::{PRESET_COLORS, WorkspaceInfo};

/// "Clear N notifications"' sublabel (WorkspaceContextMenu.tsx:214).
const CLEAR_SUBLABEL: &str = "Marks them read \u{2014} the tile badge clears";

/// What the menu asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEvent {
    /// `onClose`.
    Close,
    /// A rename or icon change landed: refresh the list.
    Changed,
    /// The workspace is gone: refresh the list (the app leaves its pages).
    Deleted { id: String, was_active: bool },
    /// "Open settings…": `/<id>/workspace`.
    OpenSettings(String),
    /// "Clear N notifications": `markAllRead(id)`.
    ClearNotifications(String),
}

/// See the module docs.
pub struct WorkspaceMenu {
    data: Arc<dyn WorkspacesData>,
    model: MenuModel,
    theme: ThemeName,
    focus: FocusHandle,
    /// The open rename prompt or delete confirm.
    dialog: Option<PageDialog>,
    /// The last frame drew the panel (at its measured spot).
    shown: bool,
}

impl EventEmitter<MenuEvent> for WorkspaceMenu {}

impl WorkspaceMenu {
    /// The menu for `workspace` at the window point (`x`, `y`).
    pub fn new(
        data: Arc<dyn WorkspacesData>,
        workspace: WorkspaceInfo,
        (x, y): (f32, f32),
        is_active: bool,
        unread: u32,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        WorkspaceMenu {
            data,
            model: MenuModel::new(workspace, x, y, is_active, unread),
            theme,
            focus: cx.focus_handle(),
            dialog: None,
            shown: false,
        }
    }

    /// Whether the last frame drew the panel: from the frame after its
    /// measurement on, with no other event needed (tests).
    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn model(&self) -> &MenuModel {
        &self.model
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// The app's active workspace (`isActive`), which can change while the
    /// menu is open.
    pub fn set_active(&mut self, active: Option<&str>, cx: &mut Context<Self>) {
        let is_active = active == Some(self.model.workspace.id.as_str());
        if self.model.is_active != is_active {
            self.model.is_active = is_active;
            cx.notify();
        }
    }

    /// Runs `f` on the model and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut MenuModel) -> Vec<Out>, cx: &mut Context<Self>) {
        let outs = f(&mut self.model);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::Patch { id, body } => {
                    let fut = self.data.update(&id, body);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            if ok {
                                cx.emit(MenuEvent::Changed);
                            }
                            this.act(MenuModel::settled, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Delete { id, was_active } => {
                    let fut = self.data.remove(&id);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            if ok {
                                cx.emit(MenuEvent::Deleted { id, was_active });
                            }
                            this.act(MenuModel::settled, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::ClearNotifications(id) => {
                    cx.emit(MenuEvent::ClearNotifications(id));
                    let outs = self.model.settled();
                    self.run(outs, cx);
                }
                Out::OpenSettings(id) => cx.emit(MenuEvent::OpenSettings(id)),
                Out::Close => cx.emit(MenuEvent::Close),
            }
        }
    }

    /// Types into the rename prompt.
    pub fn type_rename(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_dialog(window, cx);
        if let Some(d) = &self.dialog {
            d.set_text(text, window, cx);
        }
    }

    /// The rename prompt's OK: its field's text.
    pub fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let text = self
            .dialog
            .as_ref()
            .and_then(|d| d.text(cx))
            .unwrap_or_default();
        self.act(|m| m.rename_answered(Some(&text)), cx);
    }

    /// Opens, replaces or closes the dialog to match the model's.
    fn sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let look = Look {
            priority: Some(3),
            form_buttons: true,
            tight_buttons: true,
            ..Look::default()
        };
        let spec = self.model.dialog.as_ref().map(|d| match d {
            Dialog::Rename => Spec::prompt(
                "Rename workspace",
                self.model.workspace.name.clone(),
                Ids {
                    backdrop: "ws-menu-dialog".into(),
                    card: "ws-menu-rename-prompt".into(),
                    message: "ws-menu-rename-prompt-message".into(),
                    input: "ws-menu-rename-input".into(),
                    cancel: "ws-menu-rename-cancel".into(),
                    ok: "ws-menu-rename-ok".into(),
                },
            )
            .look(Look {
                framed_input: true,
                ..look
            }),
            Dialog::ConfirmDelete => Spec::confirm(
                self.model.delete_confirm_text(),
                Ids::page("ws-menu", "confirm"),
            )
            .look(look),
        });
        claudius_dialog::sync(&mut self.dialog, spec, window, cx);
    }
}

impl Render for WorkspaceMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_dialog(window, cx);
        let c = Colors::of(self.theme);
        let vp = window.viewport_size();
        let (left, top) = self.model.place(f32::from(vp.width), f32::from(vp.height));
        self.shown = self.model.measured;
        let m = &self.model;
        // The panel takes the focus, and leaves it on an item Tab moved it
        // to.
        if m.dialog.is_none() && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let (muted, fg, panel_2) = (h(c.muted), h(c.foreground), h(c.panel_2));
        let item = |id: &'static str,
                    glyph: &'static str,
                    text: String,
                    sub: Option<String>,
                    danger: bool| {
            let rose = h(step("rose-300"));
            hit(id)
                .flex()
                .w_full()
                .items_start()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .cursor_pointer()
                .when(!danger, |d| d.hover(move |d| d.bg(panel_2)))
                .when(danger, |d| {
                    d.text_color(rose).hover(|d| d.bg(a(step("rose-500"), 10.)))
                })
                .child(div().mt(px(2.)).flex_none().child(icon(
                    glyph,
                    12.,
                    if danger { rose } else { muted },
                )))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().text_color(if danger { rose } else { fg }).child(text))
                        .when_some(sub, |d, s| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(px(10.))
                                    .text_color(muted)
                                    .child(s),
                            )
                        }),
                )
        };
        let sep = || div().my(px(4.)).h(px(1.)).bg(h(c.border));
        let mut swatches = div().flex().gap(px(6.)).px(px(12.)).pb(px(8.));
        for col in PRESET_COLORS {
            let chosen = m.current_color() == Some(col);
            let fill = hex(col).unwrap_or(h(c.accent));
            swatches = swatches.child(
                hit(format!("ws-menu-color-{}", &col[1..]))
                    .relative()
                    .size(px(20.))
                    .rounded_full()
                    .border_1()
                    .border_color(h(c.border))
                    .bg(fill)
                    .cursor_pointer()
                    .when(chosen, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(-5.))
                                .top(px(-5.))
                                .size(px(30.))
                                .rounded_full()
                                .border_2()
                                .border_color(fg),
                        )
                    })
                    .tooltip(super::tooltip(col.into()))
                    // WorkspaceContextMenu.tsx:168-173: `role="menuitem"
                    // aria-label="Use color #…"`, its `title` the color. The
                    // swatch fills its box: the ring goes around it.
                    .pressable(
                        Role::MenuItem,
                        format!("Use color {col}"),
                        Ring::from(c.accent).outer(),
                    )
                    .aria_description(col)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.act(|m| m.change_color(col), cx)),
                    )
                    .a11y(),
            );
        }
        let ws = &m.workspace;
        let panel = tag(div(), format!("workspace-context-menu-{}", ws.id))
            .id("ws-menu")
            // WorkspaceContextMenu.tsx:132-133.
            .role(Role::Menu)
            .aria_label(format!("{} options", ws.name))
            .track_focus(&self.focus)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(240.))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(fg)
            .py(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .shadow_lg()
            .when(!m.measured, |d| d.opacity(0.))
            .occlude()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && this.model.dialog.is_none() {
                    cx.stop_propagation();
                    cx.emit(MenuEvent::Close);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.model.dialog.is_none() && !this.model.busy {
                    cx.emit(MenuEvent::Close);
                }
            }))
            .child(
                div()
                    .border_b_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .pb(px(8.))
                    .pt(px(6.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(ws.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(ws.root_path.clone()),
                    ),
            )
            .child(
                item(
                    "ws-menu-rename",
                    "Pencil",
                    "Rename\u{2026}".into(),
                    None,
                    false,
                )
                // WorkspaceContextMenu.tsx:268-271: `MenuButton` is a
                // `role="menuitem"` named by its text (the label, then the
                // sublabel).
                .pressable(Role::MenuItem, "Rename\u{2026}", c.accent)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |m| {
                            m.rename();
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .a11y(),
            )
            .child(
                div()
                    .px(px(12.))
                    .pb(px(4.))
                    .pt(px(8.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child("COLOR"),
            )
            .child(swatches)
            .when(!m.is_letter(), |d| {
                d.child(
                    item(
                        "ws-menu-letter",
                        "Type",
                        "Use letter icon".into(),
                        None,
                        false,
                    )
                    .pressable(Role::MenuItem, "Use letter icon", c.accent)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(MenuModel::switch_to_letter, cx)),
                    )
                    .a11y(),
                )
            })
            .child(
                item(
                    "ws-menu-settings",
                    "Settings",
                    "Open settings\u{2026}".into(),
                    Some(m.settings_sublabel().into()),
                    false,
                )
                .pressable(
                    Role::MenuItem,
                    format!("Open settings\u{2026} {}", m.settings_sublabel()),
                    c.accent,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let outs = this.model.open_settings();
                    this.run(outs, cx);
                }))
                .a11y(),
            )
            .when_some(m.clear_label(), |d, text| {
                let name = format!("{text} {CLEAR_SUBLABEL}");
                d.child(sep()).child(
                    item(
                        "ws-menu-clear",
                        "BellOff",
                        text,
                        Some(CLEAR_SUBLABEL.into()),
                        false,
                    )
                    .pressable(Role::MenuItem, name, c.accent)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(MenuModel::clear_notifications, cx)),
                    )
                    .a11y(),
                )
            })
            .child(sep())
            .child(
                item(
                    "ws-menu-delete",
                    "Trash2",
                    "Delete workspace".into(),
                    Some(m.delete_sublabel().into()),
                    true,
                )
                .pressable(
                    Role::MenuItem,
                    format!("Delete workspace {}", m.delete_sublabel()),
                    c.accent,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |m| {
                            m.delete();
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .a11y(),
            );
        let dialog = self.dialog(cx);
        let entity = cx.entity().downgrade();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // The panel (the first child) as laid out: its measured size.
            .on_children_prepainted(move |bounds, window, cx| {
                let Some(b) = bounds.first() else {
                    return;
                };
                let vp = window.viewport_size();
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
                let first = entity
                    .update(cx, |this, _| this.model.measured(w, h, vw, vh))
                    .unwrap_or(false);
                if first {
                    // A `notify` while drawing is dropped: ask once this
                    // frame is done, so the next one draws the panel.
                    let entity = entity.clone();
                    cx.defer(move |cx| {
                        entity.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            })
            .child(panel.a11y())
            .children(dialog)
    }
}

impl WorkspaceMenu {
    /// `window.prompt` / `window.confirm` (`claudius-dialog`) over the
    /// window.
    fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(
            self.theme,
            cx,
            |this: &mut Self, answer, _, cx| match answer {
                Answer::Prompt(text) => this.act(|m| m.rename_answered(text.as_deref()), cx),
                other => this.act(|m| m.delete_answered(other.ok()), cx),
            },
        ))
    }
}
