//! [`WorkspaceMenu`]: `WorkspaceContextMenu.tsx` on screen, with the
//! switcher's handlers (rename, color, letter icon, delete) sent through a
//! [`WorkspacesData`]. Its host draws it in a full-window layer at the
//! right-click point and handles its [`MenuEvent`]s.

use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, deferred, div, px,
};

use super::{Colors, a, button, h, hex, hit, icon, step, tag};
use crate::data::WorkspacesData;
use crate::menu::{Dialog, EST_HEIGHT, EST_WIDTH, MenuModel, Out, clamp};
use crate::types::{PRESET_COLORS, WorkspaceInfo};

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
    prompt: Option<(Entity<InputState>, Subscription)>,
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
            prompt: None,
        }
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
        self.ensure_prompt(window, cx);
        if let Some((i, _)) = &self.prompt {
            let t = text.to_owned();
            i.update(cx, |s, cx| s.set_value(t, window, cx));
        }
    }

    /// The rename prompt's OK: its field's text.
    pub fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let text = self
            .prompt
            .as_ref()
            .map(|(i, _)| i.read(cx).value().to_string())
            .unwrap_or_default();
        self.prompt = None;
        self.act(|m| m.rename_answered(Some(&text)), cx);
    }

    fn ensure_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.dialog != Some(Dialog::Rename) {
            self.prompt = None;
            return;
        }
        if self.prompt.is_some() {
            return;
        }
        let name = self.model.workspace.name.clone();
        let i = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let sub = cx.subscribe(&i, |this: &mut Self, _, ev: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_rename(cx);
            }
        });
        i.update(cx, |s, cx| s.focus(window, cx));
        self.prompt = Some((i, sub));
    }
}

impl Render for WorkspaceMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_prompt(window, cx);
        let c = Colors::of(self.theme);
        let m = &self.model;
        let vp = window.viewport_size();
        let (left, top) = clamp(
            m.x,
            m.y,
            EST_WIDTH,
            EST_HEIGHT,
            f32::from(vp.width),
            f32::from(vp.height),
        );
        if m.dialog.is_none() && !self.focus.is_focused(window) {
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
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.act(|m| m.change_color(col), cx)),
                    ),
            );
        }
        let ws = &m.workspace;
        let panel = tag(div(), format!("workspace-context-menu-{}", ws.id))
            .id("ws-menu")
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |m| {
                            m.rename();
                            Vec::new()
                        },
                        cx,
                    )
                })),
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
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(MenuModel::switch_to_letter, cx)),
                    ),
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
                .on_click(cx.listener(|this, _, _, cx| {
                    let outs = this.model.open_settings();
                    this.run(outs, cx);
                })),
            )
            .when_some(m.clear_label(), |d, text| {
                d.child(sep()).child(
                    item(
                        "ws-menu-clear",
                        "BellOff",
                        text,
                        Some("Marks them read \u{2014} the tile badge clears".into()),
                        false,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(MenuModel::clear_notifications, cx)),
                    ),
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |m| {
                            m.delete();
                            Vec::new()
                        },
                        cx,
                    )
                })),
            );
        let dialog = self.dialog(&c, cx);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(panel)
            .children(dialog)
    }
}

impl WorkspaceMenu {
    /// `window.prompt` / `window.confirm` as a dialog over the window.
    fn dialog(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.model.dialog.as_ref()?;
        let buttons = div().flex().justify_end().gap(px(8.));
        let (selector, message, extra, buttons) = match d {
            Dialog::Rename => {
                let input = self.prompt.as_ref().map(|(i, _)| {
                    tag(div(), "ws-menu-rename-input")
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .child(Input::new(i).h(px(26.)).text_size(px(12.)))
                        .into_any_element()
                });
                (
                    "ws-menu-rename-prompt",
                    "Rename workspace".to_owned(),
                    input,
                    buttons
                        .child(
                            button("ws-menu-rename-cancel", "Cancel", false, false, c).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.prompt = None;
                                    this.act(|m| m.rename_answered(None), cx)
                                }),
                            ),
                        )
                        .child(
                            button("ws-menu-rename-ok", "OK", true, false, c)
                                .on_click(cx.listener(|this, _, _, cx| this.submit_rename(cx))),
                        ),
                )
            }
            Dialog::ConfirmDelete => (
                "ws-menu-confirm",
                self.model.delete_confirm_text(),
                None,
                buttons
                    .child(
                        button("ws-menu-confirm-cancel", "Cancel", false, false, c).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.act(|m| m.delete_answered(false), cx)
                            }),
                        ),
                    )
                    .child(button("ws-menu-confirm-ok", "OK", true, false, c).on_click(
                        cx.listener(|this, _, _, cx| this.act(|m| m.delete_answered(true), cx)),
                    )),
            ),
        };
        let card = tag(div(), selector)
            .w(px(420.))
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .shadow_2xl()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_size(px(13.)).child(message))
            .children(extra)
            .child(buttons);
        Some(
            deferred(
                div()
                    .id("ws-menu-dialog")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(a(step("black"), 40.))
                    .occlude()
                    .child(card),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }
}
