//! [`KeybindingsScreen`]: the Keybindings page on screen over a
//! [`KeybindingsData`]. The host keeps one and tells it the route's
//! workspace whenever the route shows the page ([`KeybindingsScreen::sync`]:
//! `None` unmounts it, as leaving the route does, so coming back reads the
//! file again; another workspace remounts it, as the React route's new
//! param does; a page with unsaved text is kept for its return); the page's rules are [`KeybindingsPage`]'s, and this
//! carries out its [`Out`]s and draws its state.
//!
//! The inputs are controlled, as React's are: each frame an input whose
//! binding changed under it (a re-read, a removed row above it) is set back to what the binding shows. Rows are
//! keyed by their index, as the TS's `key={i}`.
//!
//! Where GPUI draws differently from the browser:
//! - the raw JSON is gpui-kit's plain `Textarea` (no spell check either
//!   way), 28 rows tall.
//!
//! Accessibility (U22j): the Chat link, the Raw JSON / Form toggle, Add,
//! Save and each row's Remove are `claudius-a11y` pressables with the role
//! and name the React page gives them (the citations are at each site); a
//! `disabled` Add or Save is marked and leaves the Tab order. The page's
//! inputs have no label in the TS (placeholders only), so none here. A
//! control or field Tab focuses is scrolled into the page's body, as a
//! browser scrolls the `overflow-y-auto` body (U22k2d1).

use std::collections::HashMap;
use std::sync::Arc;

use claudius_gpui_theme::density::{self, stack_below_sm};
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, Stateful,
    StatefulInteractiveElement as _, Styled, Subscription, Window, div, px,
};

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll, tab_leaves};

use crate::data::KeybindingsData;
use crate::page::{KeybindingsPage, Out};
use crate::types::{self, Field};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum KeybindingsEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
}

struct Mounted {
    page: KeybindingsPage,
    /// The route's workspace it was mounted for.
    workspace: String,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// A text field and what it holds as far as the page knows.
struct TextField<S: 'static> {
    state: Entity<S>,
    shown: String,
    _subscription: Subscription,
}

/// The form's inputs (one row per binding, by index) and the raw JSON's.
struct Inputs {
    rows: Vec<Vec<TextField<InputState>>>,
    raw: Option<TextField<TextareaState>>,
}

/// See the module docs.
pub struct KeybindingsScreen {
    data: Arc<dyn KeybindingsData>,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    theme: ThemeName,
    mounted: Option<Mounted>,
    /// The pages left with unsaved text, by workspace (GF375).
    kept: HashMap<String, KeybindingsPage>,
    generation: u64,
    inputs: Option<Inputs>,
}

impl EventEmitter<KeybindingsEvent> for KeybindingsScreen {}

impl KeybindingsScreen {
    pub fn new(data: Arc<dyn KeybindingsData>, _cx: &mut Context<Self>) -> Self {
        KeybindingsScreen {
            data,
            sm: true,
            theme: ThemeName::DEFAULT,
            mounted: None,
            kept: HashMap::new(),
            generation: 0,
            inputs: None,
        }
    }

    /// The route's workspace (`None` off the page): mounts the page, or
    /// remounts it for another workspace, and unmounts it off the route;
    /// the same workspace again changes nothing.
    pub fn sync(&mut self, workspace: Option<String>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match workspace {
            None => {
                if self.unmount() {
                    self.inputs = None;
                    cx.notify();
                }
            }
            Some(ws) => {
                if self.mounted.as_ref().is_some_and(|m| m.workspace == ws) {
                    return;
                }
                self.unmount();
                self.generation += 1;
                let (page, outs) = match self.kept.remove(&ws) {
                    Some(mut page) => {
                        let outs = page.resume();
                        (page, outs)
                    }
                    None => KeybindingsPage::mount(),
                };
                self.mounted = Some(Mounted {
                    page,
                    workspace: ws,
                    generation: self.generation,
                });
                self.inputs = None;
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The page goes; one with unsaved text is kept. Whether there was one.
    fn unmount(&mut self) -> bool {
        let Some(m) = self.mounted.take() else {
            return false;
        };
        if m.page.unsaved().is_some() {
            self.kept.insert(m.workspace, m.page);
        }
        true
    }

    /// What has unsaved text, on the page shown and on those left.
    pub fn unsaved(&self) -> Option<String> {
        let mut pages = self.page().into_iter().chain(self.kept.values());
        pages.find_map(KeybindingsPage::unsaved).map(str::to_owned)
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&KeybindingsPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(
        &mut self,
        f: impl FnOnce(&mut KeybindingsPage) -> Vec<Out>,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut KeybindingsScreen,
            generation: u64,
            cx: &mut Context<KeybindingsScreen>,
            f: impl FnOnce(&mut KeybindingsPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            match out {
                Out::Read { seq } => {
                    let fut = self.data.read();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.read_settled(seq, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Write { data } => {
                    let fut = self.data.write(&data);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.write_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Navigate(url) => cx.emit(KeybindingsEvent::Navigate(url)),
            }
        }
    }

    /// Types `text` over row `i`'s `field` (as the user would).
    pub fn type_into(
        &mut self,
        i: usize,
        field: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inputs(window, cx);
        let input = self
            .inputs
            .as_ref()
            .and_then(|n| n.rows.get(i))
            .map(|r| r[field_index(field)].state.clone());
        if let Some(input) = input {
            let text = text.to_owned();
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        self.typed(i, field, text.to_owned(), cx);
    }

    /// Types `text` over the raw JSON (as the user would).
    pub fn type_raw(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(raw) = self.inputs.as_ref().and_then(|n| n.raw.as_ref()) {
            let text = text.to_owned();
            raw.state.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        self.typed_raw(text.to_owned(), cx);
    }

    /// What row `i`'s `field` input holds now.
    pub fn input_text(&self, i: usize, field: Field, cx: &App) -> Option<String> {
        let n = self.inputs.as_ref()?;
        let f = n.rows.get(i)?.get(field_index(field))?;
        Some(f.state.read(cx).value().to_string())
    }

    /// What the raw JSON's textarea holds now.
    pub fn raw_text(&self, cx: &App) -> Option<String> {
        let raw = self.inputs.as_ref()?.raw.as_ref()?;
        Some(raw.state.read(cx).value().to_string())
    }

    fn typed(&mut self, i: usize, field: Field, text: String, cx: &mut Context<Self>) {
        if let Some(f) = self
            .inputs
            .as_mut()
            .and_then(|n| n.rows.get_mut(i))
            .and_then(|r| r.get_mut(field_index(field)))
        {
            f.shown = text.clone();
        }
        self.act(|p| p.type_text(i, field, &text), cx);
    }

    fn typed_raw(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(raw) = self.inputs.as_mut().and_then(|n| n.raw.as_mut()) {
            raw.shown = text.clone();
        }
        self.act(|p| p.edit_raw(&text), cx);
    }

    /// The inputs, made and set to what the page shows: a row's for each
    /// binding (by index), the textarea while the raw JSON shows.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.page() else {
            self.inputs = None;
            return;
        };
        let wants: Vec<Vec<String>> = (0..p.total())
            .map(|i| Field::ALL.iter().map(|f| p.text(i, *f)).collect())
            .collect();
        let raw_want = p.show_raw.then(|| p.raw_draft.clone());
        let inputs = self.inputs.get_or_insert_with(|| Inputs {
            rows: Vec::new(),
            raw: None,
        });
        inputs.rows.truncate(wants.len());
        for (i, want) in wants.into_iter().enumerate() {
            if let Some(row) = inputs.rows.get_mut(i) {
                for (f, want) in row.iter_mut().zip(want) {
                    if f.shown != want {
                        let text = want.clone();
                        f.state.update(cx, |s, cx| s.set_value(text, window, cx));
                        f.shown = want;
                    }
                }
                continue;
            }
            let row = Field::ALL
                .iter()
                .zip(want)
                .map(|(&field, want)| {
                    let text = want.clone();
                    let state = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(field.placeholder())
                            .default_value(text)
                    });
                    let sub = cx.subscribe(
                        &state,
                        move |this: &mut Self, input, ev: &InputEvent, cx| {
                            if let InputEvent::Change = ev {
                                let text = input.read(cx).value().to_string();
                                this.typed(i, field, text, cx);
                            }
                        },
                    );
                    TextField {
                        state,
                        shown: want,
                        _subscription: sub,
                    }
                })
                .collect();
            inputs.rows.push(row);
        }
        match raw_want {
            None => inputs.raw = None,
            Some(want) => match &mut inputs.raw {
                Some(raw) => {
                    if raw.shown != want {
                        let text = want.clone();
                        raw.state.update(cx, |s, cx| s.set_value(text, window, cx));
                        raw.shown = want;
                    }
                }
                None => {
                    let text = want.clone();
                    // `spellCheck={false}` (keybindings/page.tsx:155).
                    let state = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .default_value(text)
                            .spellcheck(false)
                    });
                    let sub =
                        cx.subscribe(&state, |this: &mut Self, input, ev: &InputEvent, cx| {
                            if let InputEvent::Change = ev {
                                let text = input.read(cx).value().to_string();
                                this.typed_raw(text, cx);
                            }
                        });
                    inputs.raw = Some(TextField {
                        state,
                        shown: want,
                        _subscription: sub,
                    });
                }
            },
        }
    }
}

fn field_index(field: Field) -> usize {
    Field::ALL
        .iter()
        .position(|f| *f == field)
        .expect("every field is in ALL")
}

// ---- colors and small pieces ------------------------------------------------

#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A test selector on a plain element.
fn tag(d: Div, selector: String) -> Div {
    d.debug_selector(move || selector.clone())
}

// ---- the page -----------------------------------------------------------------

impl Render for KeybindingsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.sm = density::is_sm(window.viewport_size().width);
        let c = Colors::of(self.theme);
        let root = div()
            .id("keybindings-screen")
            .debug_selector(|| "keybindings-screen".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let header = self.header(p, &c, cx);
        let path = tag(div(), "keybindings-path".into())
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 30.))
            .px(px(16.))
            .py(px(4.))
            .font_family(fonts::MONO)
            .text_size(px(10.))
            .line_height(px(15.))
            .text_color(h(c.muted))
            .when(!p.path.is_empty(), |d| d.child(p.path.clone()));
        let content = if p.show_raw {
            Some(self.raw(&c))
        } else {
            // Nothing to edit over a file that can't be read (GF295), nor
            // an empty list before the first read.
            p.form.is_ok().then(|| self.form(p, &c, cx))
        };
        let notices = self.notices(p, &c, cx);
        // A control or field Tab focuses is scrolled into view (U22k2d1),
        // as a browser does in the TS's `overflow-y-auto` body
        // (page.tsx:146).
        let body_scroll = scroll::area_handle("keybindings-body-scroll", window, cx);
        let body = div()
            .id("keybindings-body")
            .debug_selector(|| "keybindings-body".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&body_scroll)
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(768.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(notices)
                    .children(content),
            );
        root.child(header).child(path).child(body)
    }
}

impl KeybindingsScreen {
    fn header(&self, p: &KeybindingsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let white = h(step("white"));
        let can_add = p.can_add();
        let can_save = p.can_save();
        div()
            .debug_selector(|| "keybindings-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(panel)
            .px(px(16.))
            .text_size(px(12.))
            .child(
                hit("keybindings-chat-link")
                    // page.tsx:111-113: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("Keyboard", 14., muted))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child(types::TITLE),
            )
            .child(
                tag(div(), "keybindings-count".into())
                    .flex_none()
                    .text_color(muted)
                    .child(format!("({})", p.total())),
            )
            .when(!p.exists, |d| {
                d.child(
                    tag(div(), "keybindings-no-file".into())
                        .flex_none()
                        .text_color(muted)
                        .child(types::NO_FILE),
                )
            })
            .when(p.loading, |d| {
                d.child(
                    tag(div(), "keybindings-loading".into())
                        .flex_none()
                        .text_color(muted)
                        .child(types::LOADING),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    tag(div(), "keybindings-error".into())
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(
                hit("keybindings-toggle-raw")
                    // page.tsx:121-126: named by its text ("Raw JSON" /
                    // "Form"); the TS gives it no pressed state.
                    .pressable(Role::Button, p.toggle_label(), c.accent)
                    .ml_auto()
                    .flex_none()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .px(px(8.))
                    .py(px(2.))
                    .cursor_pointer()
                    .when(p.show_raw, |d| d.bg(panel))
                    .when(!p.show_raw, |d| d.bg(panel_2).hover(move |d| d.bg(panel)))
                    .child(p.toggle_label())
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.toggle_raw(), cx)))
                    .a11y(),
            )
            .child(
                hit("keybindings-add")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel_2)
                    .px(px(8.))
                    .py(px(2.))
                    .when(can_add, |d| d.cursor_pointer().hover(move |d| d.bg(panel)))
                    .when(!can_add, |d| d.opacity(0.4))
                    .child(icon("Plus", 12., fg))
                    .child(types::ADD)
                    // page.tsx:127-133: named by its text;
                    // `disabled={showRaw}` (no tab stop).
                    .clickable_or_disabled(
                        !can_add,
                        Role::Button,
                        types::ADD,
                        c.accent,
                        cx.listener(|this, _, _, cx| this.act(|p| p.add(), cx)),
                    ),
            )
            .child(
                hit("keybindings-save")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(h(c.accent))
                    .px(px(8.))
                    .py(px(2.))
                    .text_color(white)
                    .when(can_save, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
                    .when(!can_save, |d| d.opacity(0.4))
                    .child(icon("Save", 12., white))
                    .child(p.save_label())
                    // page.tsx:134-140: named by its text, "Save" or the
                    // saving label; `disabled={!dirty || saving}` (no tab
                    // stop). The ring is the foreground's: the accent's
                    // would not show on the accent button.
                    .clickable_or_disabled(
                        !can_save,
                        Role::Button,
                        p.save_label(),
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(|p| p.save(), cx)),
                    ),
            )
    }

    /// What the page has to say about the file, and the way back to it.
    fn notices(&self, p: &KeybindingsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let amber = h(step("amber-300"));
        let again = p.changed || (p.error.is_some() && p.form.is_err() && !p.loading);
        let lines = p.notices();
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.))
            .when(again || !lines.is_empty(), |d| d.mb(px(12.)))
            .children(lines.into_iter().enumerate().map(|(n, line)| {
                tag(div(), format!("keybindings-notice-{n}"))
                    .text_size(px(12.))
                    .text_color(amber)
                    .child(line)
            }))
            .when(again, |d| {
                d.child(
                    hit("keybindings-read-again")
                        .pressable(Role::Button, types::READ_AGAIN, c.accent)
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(panel_2)
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(panel))
                        .child(types::READ_AGAIN)
                        .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.discard(), cx)))
                        .a11y(),
                )
            })
    }

    /// The raw JSON's textarea (page.tsx:150).
    fn raw(&self, c: &Colors) -> AnyElement {
        let area = self
            .inputs
            .as_ref()
            .and_then(|n| n.raw.as_ref())
            .map(|r| r.state.clone());
        // `rows={28}` at `leading-5`, `p-3`, the border.
        let height = types::RAW_ROWS as f32 * 20. + 24. + 2.;
        // Tab and Shift-Tab leave the field, as the `<textarea>`
        // (page.tsx:149, U22i1); Tab's focus scrolls its frame into view
        // (U22k2d1).
        scroll::field(
            tab_leaves(tag(div(), "keybindings-raw".into()))
                .flex()
                .flex_col()
                .w_full()
                .h(px(height))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .font_family(fonts::MONO)
                .text_size(px(12.))
                .line_height(px(20.))
                .when_some(area, |d, t| {
                    // The textarea's editor pads its text by about the `p-3`.
                    d.child(
                        Textarea::new(&t)
                            .appearance(false)
                            .h_full()
                            .text_size(px(12.))
                            .line_height(px(20.)),
                    )
                }),
        )
        .into_any_element()
    }

    /// The bindings' list (page.tsx:161).
    fn form(&self, p: &KeybindingsPage, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap(px(6.));
        if p.total() == 0 {
            let [before, add, after] = types::EMPTY;
            list = list.child(
                tag(div(), "keybindings-empty".into())
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 40.))
                    .px(px(16.))
                    .py(px(32.))
                    .text_size(px(14.))
                    .text_color(h(c.muted))
                    .child(before.replace(' ', "\u{a0}"))
                    .child(div().font_weight(FontWeight::BOLD).child(add))
                    .child(after.replace(' ', "\u{a0}")),
            );
        }
        for i in 0..p.total() {
            list = list.child(self.row(p, i, c, cx));
        }
        list.into_any_element()
    }

    /// A binding's card (page.tsx:168).
    fn row(&self, p: &KeybindingsPage, i: usize, c: &Colors, cx: &mut Context<Self>) -> Div {
        let sm = self.sm;
        let field =
            |f: Field, size: fn(Div) -> Div| self.field(p, i, f, c, if sm { size } else { |d| d });
        let red = step("red-300");
        let red_500 = step("red-500");
        let amber = h(step("amber-300"));
        let remove = hit(format!("keybinding-remove-{i}"))
            // page.tsx:187-193: an icon button, named by its `title`.
            .pressable(Role::Button, types::REMOVE_TITLE, c.accent)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(30.))
            .rounded(px(6.))
            .border_1()
            .border_color(a(red_500, 30.))
            .bg(a(red_500, 10.))
            .px(px(8.))
            .cursor_pointer()
            .hover(move |d| d.bg(a(red_500, 20.)))
            .tooltip(tooltip(types::REMOVE_TITLE.into()))
            .child(icon("Trash2", 12., h(red)))
            .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.remove(i), cx)))
            .a11y();
        // `grid-cols-1 sm:grid-cols-[180px_180px_1fr_auto]`.
        let top = stack_below_sm(div().flex().gap(px(8.)), sm)
            .child(field(Field::Context, |d| d.w(px(150.)).flex_none()))
            .child(field(Field::Key, |d| d.w(px(210.)).flex_none()))
            .child(field(Field::Command, |d| d.flex_1().min_w_0()))
            .child(remove);
        let mut card = tag(div(), format!("keybinding-row-{i}"))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .p(px(12.))
            .child(top);
        for (n, w) in p.warnings(i).into_iter().enumerate() {
            card = card.child(
                tag(div(), format!("keybinding-key-warning-{i}-{n}"))
                    .mt(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(amber)
                    .child(div().flex_none().child(icon("AlertTriangle", 12., amber)))
                    .child(div().min_w_0().child(w)),
            );
        }
        card
    }

    /// One of a row's inputs, in its frame sized by `size`. Tab's focus
    /// scrolls the frame into the page's body (U22k2d1).
    fn field(
        &self,
        p: &KeybindingsPage,
        i: usize,
        f: Field,
        c: &Colors,
        size: fn(Div) -> Div,
    ) -> scroll::FocusField {
        let state = self
            .inputs
            .as_ref()
            .and_then(|n| n.rows.get(i))
            .map(|r| r[field_index(f)].state.clone());
        scroll::field(size(
            tag(div(), format!("keybinding-{}-{i}", f.prop()))
                .flex()
                .items_center()
                .h(px(30.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .font_family(fonts::MONO)
                .text_size(px(12.))
                .child(match state {
                    // The input's own padding is the `px-2`, its line the
                    // `text-xs` (U21p13n).
                    Some(s) => TextBox::XS
                        .mono()
                        .bare(Input::new(&s))
                        .w_full()
                        .px(px(8.))
                        .into_any_element(),
                    None => div()
                        .px(px(8.))
                        .truncate()
                        .child(p.text(i, f))
                        .into_any_element(),
                }),
        ))
    }
}
