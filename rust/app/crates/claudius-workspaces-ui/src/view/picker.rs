//! [`DirectoryPicker`]: `DirectoryPicker.tsx` on screen over a
//! [`WorkspacesData`]. Its host draws it over the window (it is a full
//! overlay) and handles its [`PickerEvent`]s: the picked folder, Cancel,
//! and the acknowledged TCC categories to persist (`localStorage`'s
//! `claudius.tcc.ack.v1`). Reused by the Workspace settings page (U25).

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll};
use claudius_dialog::FocusLoan;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};

use super::{Colors, a, button, error_box, h, hit, icon, step, tag, tooltip};
use crate::data::WorkspacesData;
use crate::picker::{Out, PickerModel};
use crate::types::{TCC_REVOKE_PATH, TCC_REVOKE_PREFIX, tcc_heads_up_copy};

/// A protected entry's `title` (DirectoryPicker.tsx:462-466).
const PROTECTED_TITLE: &str =
    "macOS-protected \u{2014} Claudius will ask before reading this folder";

/// What the picker asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerEvent {
    /// `onPick(path)`.
    Pick(String),
    /// `onCancel` (the ✕, Escape, the backdrop, Cancel).
    Cancel,
    /// `persistAcked`: store these categories.
    Acked(Vec<String>),
}

/// See the module docs.
pub struct DirectoryPicker {
    data: Arc<dyn WorkspacesData>,
    model: PickerModel,
    theme: ThemeName,
    focus: FocusHandle,
    tcc_focus: FocusHandle,
    /// What had the focus before the first frame took it (GF319).
    loan: Option<FocusLoan>,
    drawn: bool,
    name_input: Option<(Entity<InputState>, Subscription)>,
    /// The row a click last opened: a double-click's second press picks it
    /// (`onDoubleClick`), whatever the opened listing put under the pointer.
    opened_by_click: Option<String>,
}

impl EventEmitter<PickerEvent> for DirectoryPicker {}

impl DirectoryPicker {
    /// Opens at `initial_path` (`None`: the server's root, the home) with
    /// the stored acknowledgments.
    pub fn new(
        data: Arc<dyn WorkspacesData>,
        initial_path: Option<String>,
        acked: Vec<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let (model, outs) = PickerModel::new(initial_path, acked);
        let mut p = DirectoryPicker {
            data,
            model,
            theme,
            focus: cx.focus_handle(),
            tcc_focus: cx.focus_handle(),
            loan: None,
            drawn: false,
            name_input: None,
            opened_by_click: None,
        };
        p.run(outs, cx);
        p
    }

    pub fn model(&self) -> &PickerModel {
        &self.model
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// The focus the frame tracks (Escape reaches it).
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Runs `f` on the model and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut PickerModel) -> Vec<Out>, cx: &mut Context<Self>) {
        let outs = f(&mut self.model);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::Fetch {
                    generation,
                    path,
                    ack,
                } => {
                    let fut = self.data.list_dirs(path.as_deref(), ack);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            this.act(|m| m.fetch_settled(generation, reply), cx)
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::CreateDir { parent, name } => {
                    let fut = self.data.create_dir(&parent, &name);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| this.act(|m| m.create_settled(reply), cx))
                            .ok();
                    })
                    .detach();
                }
                Out::PersistAcked(v) => cx.emit(PickerEvent::Acked(v)),
            }
        }
    }

    /// Types into the New-folder field (as the user would).
    pub fn type_new_name(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_input(window, cx);
        if let Some((i, _)) = &self.name_input {
            let t = text.to_owned();
            i.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        let t = text.to_owned();
        self.act(
            |m| {
                m.set_new_name(&t);
                Vec::new()
            },
            cx,
        );
    }

    /// Enter in the New-folder field, or Create.
    pub fn submit_create(&mut self, cx: &mut Context<Self>) {
        self.act(PickerModel::submit_create, cx);
    }

    /// "Pick this folder".
    pub fn pick_current(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.model.pick() {
            self.done(PickerEvent::Pick(p), cx);
        }
    }

    /// The picker closes: its host drops it.
    fn done(&mut self, ev: PickerEvent, cx: &mut Context<Self>) {
        if let Some(loan) = self.loan.take() {
            loan.give_back_later(cx);
        }
        cx.emit(ev);
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.done(PickerEvent::Cancel, cx);
    }

    /// The New-folder field, made when the row opens.
    fn ensure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.creating {
            if let Some((i, _)) = self.name_input.take()
                && i.focus_handle(cx).is_focused(window)
            {
                window.focus(&self.focus, cx);
            }
            return;
        }
        if self.name_input.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        let sub = cx.subscribe(&input, |this: &mut Self, i, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                let t = i.read(cx).value().to_string();
                this.act(
                    |m| {
                        m.set_new_name(&t);
                        Vec::new()
                    },
                    cx,
                );
            }
            InputEvent::PressEnter { .. } => this.submit_create(cx),
            _ => {}
        });
        // Focused as the row opens (DirectoryPicker.tsx:275).
        input.update(cx, |s, cx| s.focus(window, cx));
        self.name_input = Some((input, sub));
    }
}

impl Render for DirectoryPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.drawn {
            self.drawn = true;
            self.loan = Some(FocusLoan::take(&self.focus, window, cx));
        }
        self.ensure_input(window, cx);
        // The heads-up closed with the focus: it goes back to the picker.
        if self.model.pending_tcc.is_none() && self.tcc_focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let c = Colors::of(self.theme);
        let this = cx.entity().downgrade();
        let on_close: claudius_overlays::view::frame::Handler = Rc::new(move |_, cx| {
            this.update(cx, |p, cx| p.cancel(cx)).ok();
        });
        let m = &self.model;
        let body = div()
            .flex()
            .flex_col()
            .child(self.toolbar(&c, cx))
            .child(self.listing(&c, window, cx))
            .child(self.footer(&c, cx));
        let frame = Overlay::new(
            "dir-picker",
            FrameProps::with_width(620.),
            c.frame(),
            on_close,
        )
        .title("Pick a folder")
        .subtitle(m.subtitle())
        .track_focus(&self.focus)
        .child(body)
        .render(window, cx);
        let heads_up = m
            .pending_tcc
            .as_ref()
            .map(|p| self.heads_up(&p.category, &c, window, cx));
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(frame)
            .child(
                // Over the frame without blocking it (no `occlude`): it sees a
                // press anywhere, even where the opened listing shrank away.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    // `onDoubleClick` picks the row the first click opened, wherever
                    // the opened listing has put things under the pointer since; only
                    // while that folder is still the one shown (or loading).
                    .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if ev.button == MouseButton::Left
                            && ev.click_count >= 2
                            && let Some(p) = this.opened_by_click.take()
                            && this.model.target.as_deref() == Some(p.as_str())
                        {
                            cx.stop_propagation();
                            this.done(PickerEvent::Pick(p), cx);
                        }
                    })),
            )
            .children(heads_up)
    }
}

impl DirectoryPicker {
    /// Home, Up, Refresh, New folder, then the breadcrumbs.
    fn toolbar(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let (muted, fg, panel) = (h(c.muted), h(c.foreground), h(c.panel));
        let tool = |id: &'static str, glyph: &'static str, title: &'static str, enabled: bool| {
            hit(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(6.))
                .when(enabled, |d| d.cursor_pointer().hover(move |d| d.bg(panel)))
                .when(!enabled, |d| d.opacity(0.4))
                .child(icon(glyph, 14., muted))
                .tooltip(tooltip(title.into()))
        };
        let has_data = m.data.is_some();
        let mut crumbs = div()
            .ml(px(8.))
            .flex()
            .flex_1()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .min_w_0()
            .text_size(px(12.));
        let list = m.crumbs();
        let n = list.len();
        for (i, cr) in list.into_iter().enumerate() {
            let path = cr.path.clone();
            crumbs = crumbs.child(
                div()
                    .id(SharedString::from(format!("dir-picker-crumb-{}", cr.path)))
                    .debug_selector(move || format!("dir-picker-crumb-{i}"))
                    .rounded(px(4.))
                    .px(px(4.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel).text_color(fg))
                    .child(cr.label.clone())
                    // DirectoryPicker.tsx:382-388: named by its text.
                    .pressable(Role::Button, cr.label, c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let p = path.clone();
                        this.act(|m| m.load(Some(p)), cx)
                    }))
                    .a11y(),
            );
            if i + 1 < n {
                crumbs = crumbs.child(div().opacity(0.4).child(icon("ChevronRight", 12., muted)));
            }
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .px(px(12.))
            .py(px(8.))
            // DirectoryPicker.tsx:349-379: four icon buttons, each named by
            // its `title`; Up and New folder are `disabled` (no tab stop)
            // as the TS has them.
            .child(
                tool("dir-picker-home", "Home", "Home", has_data)
                    .pressable(Role::Button, "Home", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(PickerModel::home, cx)))
                    .a11y(),
            )
            .child(
                tool("dir-picker-up", "ArrowUp", "Up", m.can_go_up()).clickable_or_disabled(
                    !m.can_go_up(),
                    Role::Button,
                    "Up",
                    c.accent,
                    cx.listener(|this, _, _, cx| this.act(PickerModel::up, cx)),
                ),
            )
            .child(
                tool("dir-picker-refresh", "RefreshCw", "Refresh", has_data)
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(PickerModel::refresh, cx)))
                    .a11y(),
            )
            .child(
                tool(
                    "directory-picker-new-folder",
                    "FolderPlus",
                    "New folder here",
                    !m.new_folder_disabled(),
                )
                .clickable_or_disabled(
                    m.new_folder_disabled(),
                    Role::Button,
                    "New folder here",
                    c.accent,
                    cx.listener(|this, _, _, cx| {
                        if !this.model.new_folder_disabled() {
                            this.act(
                                |m| {
                                    m.open_create();
                                    Vec::new()
                                },
                                cx,
                            )
                        }
                    }),
                ),
            )
            .child(crumbs)
            .into_any_element()
    }

    /// Loading, the error, the empty note, the create row, the entries.
    fn listing(&self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let (muted, panel_2) = (h(c.muted), h(c.panel_2));
        let vh = f32::from(window.viewport_size().height);
        let list_scroll = scroll::area_handle("dir-picker-list-scroll", window, cx);
        let mut list = div()
            .id("dir-picker-list")
            .debug_selector(|| "dir-picker-list".into())
            .flex()
            .flex_col()
            .max_h(px(vh * 0.55))
            .overflow_y_scroll()
            .text_size(px(12.));
        if m.loading {
            list = list.child(
                tag(div(), "dir-picker-loading")
                    .px(px(12.))
                    .py(px(12.))
                    .text_color(muted)
                    .child("Loading\u{2026}"),
            );
        }
        if let Some(e) = &m.error {
            list = list.child(
                div()
                    .m(px(12.))
                    .child(error_box("dir-picker-error", e, 12.)),
            );
        }
        if m.shows_empty() {
            list = list.child(
                tag(div(), "dir-picker-empty")
                    .px(px(12.))
                    .py(px(24.))
                    .text_center()
                    .text_color(muted)
                    .child("No subdirectories."),
            );
        }
        if m.creating {
            // (Tab's focus scrolls the field's frame into view, U22k2e.)
            let input = self.name_input.as_ref().map(|(i, _)| {
                let focused = !m.create_busy && i.read(cx).focus_handle(cx).is_focused(window);
                // `rounded-sm px-2 py-1 font-mono text-xs` (DirectoryPicker.tsx:430):
                // 26 px around a bare line, `rounded-sm`'s 4 px corners
                // (U21p13n).
                scroll::field(
                    div()
                        .flex_1()
                        .min_w_0()
                        .rounded(px(4.))
                        .border_1()
                        // DirectoryPicker.tsx:429: border-[var(--border)] focus:border-[var(--accent)]
                        .border_color(if focused { h(c.accent) } else { h(c.border) })
                        .bg(h(c.panel))
                        .font_family(fonts::MONO)
                        .debug_selector(|| "directory-picker-new-folder-name".into())
                        .px(px(8.))
                        .py(px(4.))
                        // `disabled={createBusy}` (DirectoryPicker.tsx:429).
                        .child(
                            TextBox::XS
                                .mono()
                                .bare(Input::new(i).disabled(m.create_busy)),
                        ),
                )
            });
            let disabled = m.create_disabled();
            list = list.child(
                tag(div(), "directory-picker-create-row")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(icon("FolderPlus", 14., h(c.accent)))
                    .children(input)
                    .child(
                        // DirectoryPicker.tsx:431-437: `disabled` while
                        // busy or the name is blank. The foreground's ring:
                        // the accent's would not show on the accent button.
                        button("dir-picker-create", m.create_label(), true, disabled, c)
                            .text_size(px(11.))
                            .px(px(10.))
                            .py(px(4.))
                            .clickable_or_disabled(
                                disabled,
                                Role::Button,
                                m.create_label(),
                                c.foreground,
                                cx.listener(|this, _, _, cx| {
                                    if !this.model.create_disabled() {
                                        this.submit_create(cx)
                                    }
                                }),
                            ),
                    )
                    .child(
                        button(
                            "dir-picker-create-cancel",
                            "Cancel",
                            false,
                            m.create_busy,
                            c,
                        )
                        .text_size(px(11.))
                        .px(px(10.))
                        .py(px(4.))
                        // DirectoryPicker.tsx:438-444: `disabled` while busy.
                        .clickable_or_disabled(
                            m.create_busy,
                            Role::Button,
                            "Cancel",
                            c.accent,
                            cx.listener(|this, _, _, cx| {
                                this.act(
                                    |m| {
                                        m.cancel_create();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }),
                        ),
                    ),
            );
        }
        if let Some(e) = &m.create_error {
            list = list.child(div().mx(px(12.)).mt(px(8.)).child(error_box(
                "dir-picker-create-error",
                e,
                12.,
            )));
        }
        for (i, e) in m.data.iter().flat_map(|d| d.entries.iter()).enumerate() {
            let path = e.path.clone();
            let sel = if e.protected {
                format!("directory-picker-protected-entry-{i}")
            } else {
                format!("dir-picker-entry-{i}")
            };
            // DirectoryPicker.tsx:455-477: a `<button>` named by its text
            // (the folder, then "macOS-protected" on a protected one,
            // whose `title` describes it).
            let name = if e.protected {
                format!("{} macOS-protected", e.name)
            } else {
                e.name.clone()
            };
            // By path, as the web's `key` (GF594).
            let mut row = div()
                .id(SharedString::from(format!("dir-picker-entry-{}", e.path)))
                .debug_selector(move || sel.clone())
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(panel_2))
                .child(icon("Folder", 14., h(c.accent)))
                .child(div().font_family(fonts::MONO).child(e.name.clone()))
                .when(e.protected, |d| d.aria_description(PROTECTED_TITLE))
                .pressable(Role::Button, name, c.accent)
                .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                    // A double-click's second press is the layer's (render).
                    if ev.click_count() < 2 {
                        let p = path.clone();
                        this.opened_by_click = Some(p.clone());
                        this.act(|m| m.load(Some(p)), cx);
                    }
                }))
                .a11y();
            if e.protected {
                row = row
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(icon("Lock", 12., muted))
                            .child("macOS-protected"),
                    )
                    .tooltip(tooltip(PROTECTED_TITLE.into()));
            }
            list = list.child(row);
        }
        // A control or field Tab focuses is scrolled into view (U22k2d),
        // as a browser does in DirectoryPicker.tsx's `overflow-y-auto` list.
        list.scroll_focus_into_view(&list_scroll).into_any_element()
    }

    fn footer(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            .px(px(16.))
            .py(px(12.))
            .child(
                tag(div(), "dir-picker-path")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .text_color(h(c.muted))
                    .child(m.data.as_ref().map(|d| d.path.clone()).unwrap_or_default()),
            )
            // DirectoryPicker.tsx:486-498: Cancel, and "Pick this folder"
            // (`disabled={!data}`).
            .child(
                button("dir-picker-cancel", "Cancel", false, false, c)
                    .pressable(Role::Button, "Cancel", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .a11y(),
            )
            .child(
                button(
                    "dir-picker-pick",
                    "Pick this folder",
                    true,
                    m.data.is_none(),
                    c,
                )
                .clickable_or_disabled(
                    m.data.is_none(),
                    Role::Button,
                    "Pick this folder",
                    c.foreground,
                    cx.listener(|this, _, _, cx| this.pick_current(cx)),
                ),
            )
            .into_any_element()
    }

    /// `TccHeadsUpModal` (DirectoryPicker.tsx:533): `z-[60] bg-black/70`,
    /// 14vh down, 440px; Escape cancels, Enter continues.
    fn heads_up(
        &self,
        category: &str,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (title, body) = tcc_heads_up_copy(category);
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        // The heads-up takes the focus, and leaves it on a button Tab moved
        // it to.
        if !self.tcc_focus.contains_focused(window, cx) {
            window.focus(&self.tcc_focus, cx);
        }
        let muted = h(c.muted);
        let card = tag(div(), "tcc-heads-up-card")
            .id("tcc-heads-up-card")
            .w(px(440f32.min(vw * 0.92)))
            .rounded(px(12.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .shadow_2xl()
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .px(px(16.))
                    .py(px(16.))
                    .child(div().mt(px(2.)).child(icon("Lock", 20., h(c.accent))))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                tag(div(), "tcc-heads-up-title")
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .mt(px(6.))
                                    .text_size(px(12.))
                                    .line_height(px(19.5))
                                    .text_color(muted)
                                    .child(body),
                            )
                            .child(
                                div()
                                    .mt(px(8.))
                                    .flex()
                                    .flex_wrap()
                                    .text_size(px(11.))
                                    .line_height(px(17.875))
                                    .text_color(a(c.muted, 80.))
                                    .child(TCC_REVOKE_PREFIX)
                                    .child(div().font_family(fonts::MONO).child(TCC_REVOKE_PATH))
                                    .child("."),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .px(px(16.))
                    .py(px(12.))
                    // DirectoryPicker.tsx:573-587.
                    .child(
                        button("tcc-heads-up-cancel", "Cancel", false, false, c)
                            .pressable(Role::Button, "Cancel", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(
                                    |m| {
                                        m.ack_cancel();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .a11y(),
                    )
                    .child(
                        button("tcc-heads-up-continue", "Continue", true, false, c)
                            .pressable(Role::Button, "Continue", c.foreground)
                            .on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.act(PickerModel::ack_continue, cx)
                                }),
                            )
                            .a11y(),
                    ),
            );
        hit("tcc-heads-up-modal")
            .track_focus(&self.tcc_focus)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(vh * 0.14))
            .px(px(16.))
            .bg(a(step("black"), 70.))
            .occlude()
            .on_key_down(cx.listener(
                |this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.act(
                            |m| {
                                m.ack_cancel();
                                Vec::new()
                            },
                            cx,
                        );
                    }
                    "enter" => {
                        cx.stop_propagation();
                        this.act(PickerModel::ack_continue, cx);
                    }
                    _ => {}
                },
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.act(
                    |m| {
                        m.ack_cancel();
                        Vec::new()
                    },
                    cx,
                )
            }))
            .child(card)
            .into_any_element()
    }
}
