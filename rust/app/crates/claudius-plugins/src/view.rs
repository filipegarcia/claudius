//! [`PluginsScreen`]: the Plugins page on screen over a [`PluginsData`].
//! The host keeps one and tells it the active workspace whenever the
//! route shows the page ([`PluginsScreen::sync`]: `None` unmounts it, as
//! leaving the route does, so coming back reads everything again); the
//! page's rules are [`PluginsPage`]'s, and this carries out its [`Out`]s
//! and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the "enabled here" checkbox is drawn (12 px, the accent when on), its
//!   label clickable as the `<label>` is;
//! - "What can I install?" (`<details>`) is a clickable line that opens
//!   the three hints below it;
//! - the inline `<code>` runs inside running text (the install form's
//!   intro and hints, the user-settings line, the load-errors hint) are
//!   plain text in the line's font: GPUI wraps one text run per element;
//! - a row's description is cut at two lines (`line-clamp-2`) by GPUI's
//!   own line clamp;
//! - the options form (U13p1): a boolean option's checkbox is the drawn
//!   one, as a `claudius-a11y` pressable named by the option's label (the
//!   TS box has no name); an enum option's `<select>` is a
//!   `claudius-select`; the number field is a plain field whose text is
//!   read as a `type="number"` input's value when it loses focus. A press
//!   anywhere outside a focused option field blurs it, as in the browser
//!   (GPUI keeps the focus on a press over something that takes none), so
//!   the edit is sent as the TS's `onBlur` sends it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_select::{self as select, Answer, Ids, Look, PageSelect, Spec};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, ElementId, Entity, EventEmitter,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled, Subscription, Window,
    div, px,
};

use crate::data::PluginsData;
use crate::options::{self, Control};
use crate::page::{After, OptionsForm, Out, PluginsPage};
use crate::types::{self, AvailablePlugin, Row, Scope};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum PluginsEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
    /// A catalog homepage (`<a target="_blank">`).
    External(String),
}

/// The page's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The install ref.
    Ref,
    /// The install form's marketplace source.
    Source,
    /// The catalog search.
    Search,
}

struct Mounted {
    page: PluginsPage,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

struct Inputs {
    reference: Entity<InputState>,
    source: Entity<InputState>,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// An option of an options form: the row's id and the option's name.
type OptionKey = (String, String);

/// A number or text option's field, made when its form mounts
/// ([`crate::page::Form::key`]) with the value of that moment
/// (`defaultValue`), and never set again.
struct OptionInput {
    form: u64,
    state: Entity<InputState>,
    _blur: Subscription,
}

/// An enum option's select.
struct OptionSelect {
    form: u64,
    select: Option<PageSelect>,
}

/// See the module docs.
pub struct PluginsScreen {
    data: Arc<dyn PluginsData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    generation: u64,
    inputs: Option<Inputs>,
    option_inputs: BTreeMap<OptionKey, OptionInput>,
    option_selects: BTreeMap<OptionKey, OptionSelect>,
    /// The enum select whose list is open.
    select_open: Option<OptionKey>,
}

/// The selector of an option's control: the TS's `plugin-option-<name>`
/// and the row's id.
pub fn option_selector(plugin_id: &str, name: &str) -> String {
    format!("plugin-option-{name}-{plugin_id}")
}

/// The enum select's look: `w-40 px-1.5 py-1 text-[11px]` (page.tsx:986).
const OPTION_SELECT: Look = Look {
    mono: false,
    pad_x: 6.,
    pad_y: 4.,
    height: None,
    list_min_width: 160.,
    list_max_height: 280.,
    priority: 1,
    text_size: 11.,
    on_panel: false,
    focus_accent: false,
    fit: false,
};

impl EventEmitter<PluginsEvent> for PluginsScreen {}

impl PluginsScreen {
    pub fn new(data: Arc<dyn PluginsData>, _cx: &mut Context<Self>) -> Self {
        PluginsScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            generation: 0,
            inputs: None,
            option_inputs: BTreeMap::new(),
            option_selects: BTreeMap::new(),
            select_open: None,
        }
    }

    /// The options forms' fields and selects go with their page.
    fn drop_options(&mut self) {
        self.option_inputs.clear();
        self.option_selects.clear();
        self.select_open = None;
    }

    /// The route's active cwd (`None` off the page, or while the
    /// workspaces load): mounts the page over a new cwd, unmounts it off
    /// the route; the same cwd again changes nothing.
    pub fn sync(&mut self, cwd: Option<String>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match cwd {
            None => {
                if self.mounted.take().is_some() {
                    self.inputs = None;
                    self.drop_options();
                    cx.notify();
                }
            }
            Some(cwd) => {
                if self.mounted.as_ref().is_some_and(|m| m.page.cwd() == cwd) {
                    return;
                }
                self.generation += 1;
                let (page, outs) = PluginsPage::mount(&cwd);
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                self.inputs = None;
                self.drop_options();
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&PluginsPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut PluginsPage) -> Vec<Out>, cx: &mut Context<Self>) {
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
            this: &mut PluginsScreen,
            generation: u64,
            cx: &mut Context<PluginsScreen>,
            f: impl FnOnce(&mut PluginsPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::Sessions => {
                    let fut = data.sessions();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.sessions_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::List {
                    cwd,
                    session_id,
                    after,
                } => {
                    let fut = data.list(&cwd, session_id.as_deref());
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.list_settled(reply, after))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Available => {
                    let fut = data.available();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.available_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Toggle {
                    scope,
                    cwd,
                    plugin_id,
                    enabled,
                } => {
                    let fut = data.toggle(scope, &cwd, &plugin_id, enabled);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.toggle_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::SetOption {
                    scope,
                    cwd,
                    plugin_id,
                    name,
                    value,
                    form,
                } => {
                    let fut = data.set_option(scope, &cwd, &plugin_id, &name, value.as_ref());
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.option_settled(&plugin_id, form, reply)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Reload { session_id } => {
                    let fut = data.reload(&session_id);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.reload_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Install {
                    session_id,
                    text,
                    origin,
                } => {
                    let fut = data.install(&session_id, &text);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.install_settled(origin, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::RefreshLater {
                    ms,
                    cwd,
                    session_id,
                } => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(ms))
                            .await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.refresh_with(cwd, session_id, After::Nothing)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Navigate(url) => cx.emit(PluginsEvent::Navigate(url)),
                Out::External(url) => cx.emit(PluginsEvent::External(url)),
            }
        }
    }

    /// Types `text` into a field (as the user would).
    pub fn fill(&mut self, field: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let input = match field {
                Field::Ref => &i.reference,
                Field::Source => &i.source,
                Field::Search => &i.search,
            };
            let text = text.to_owned();
            input.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let text = text.to_owned();
        self.act(
            move |p| {
                set_field(p, field, &text);
                Vec::new()
            },
            cx,
        );
    }

    /// A field's text as drawn (`None` before the first frame).
    pub fn text(&self, field: Field, cx: &App) -> Option<String> {
        let i = self.inputs.as_ref()?;
        let input = match field {
            Field::Ref => &i.reference,
            Field::Source => &i.source,
            Field::Search => &i.search,
        };
        Some(input.read(cx).value().to_string())
    }

    /// The text fields, made on the first frame of a mount; a field the
    /// page cleared (a sent install) is emptied.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.page() else {
            self.inputs = None;
            return;
        };
        let want = [
            p.draft.clone(),
            p.marketplace_source.clone(),
            p.query.clone(),
        ];
        if self.inputs.is_none() {
            let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
            let reference = line(types::INSTALL_PLACEHOLDER, window, cx);
            let source = line(types::SOURCE_PLACEHOLDER, window, cx);
            let search = line(types::SEARCH_PLACEHOLDER, window, cx);
            let mut subs = Vec::new();
            for (input, field) in [
                (&reference, Field::Ref),
                (&source, Field::Source),
                (&search, Field::Search),
            ] {
                subs.push(cx.subscribe(
                    input,
                    move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            this.act(
                                |p| {
                                    set_field(p, field, &text);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                        // Enter in the install form submits it.
                        InputEvent::PressEnter { .. } if field != Field::Search => {
                            this.act(PluginsPage::submit_install, cx);
                        }
                        _ => {}
                    },
                ));
            }
            self.inputs = Some(Inputs {
                reference,
                source,
                search,
                _subscriptions: subs,
            });
        }
        let Some(i) = &self.inputs else {
            return;
        };
        for (input, want) in [&i.reference, &i.source, &i.search].into_iter().zip(want) {
            if input.read(cx).value().as_ref() != want.as_str() {
                input.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }
}

impl PluginsScreen {
    /// The options forms' fields and selects, for the forms the page has
    /// mounted now: a field is made with its form (`defaultValue`) and
    /// dropped with it; a select follows the page's value.
    fn ensure_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (key, form, first text, the "(default)" placeholder)
        let mut fields: Vec<(OptionKey, u64, String, bool)> = Vec::new();
        // (key, form, the options' text, the selected one, the label)
        let mut selects: Vec<(OptionKey, u64, Vec<String>, usize, String)> = Vec::new();
        if let Some(p) = self.page() {
            for id in &p.open {
                let Some(form) = p.options_form(id) else {
                    continue;
                };
                for row in form.rows {
                    let key = (id.clone(), row.name);
                    match row.control {
                        Control::Number { text } => fields.push((key, form.key, text, false)),
                        Control::Text { text } => fields.push((key, form.key, text, true)),
                        Control::Select { labels, selected } => {
                            selects.push((key, form.key, labels, selected, row.label))
                        }
                        Control::Sensitive | Control::Checkbox { .. } => {}
                    }
                }
            }
        }
        self.option_inputs.retain(|k, v| {
            fields
                .iter()
                .any(|(key, form, ..)| key == k && *form == v.form)
        });
        for (key, form, text, placeholder) in fields {
            if self.option_inputs.contains_key(&key) {
                continue;
            }
            let state = cx.new(|cx| {
                let s = InputState::new(window, cx).default_value(text);
                if placeholder {
                    s.placeholder(options::DEFAULT_LABEL)
                } else {
                    s
                }
            });
            let (id, name) = key.clone();
            // `onBlur`: the field's text, changed or not.
            let blur = cx.subscribe(
                &state,
                move |this: &mut Self, input, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Blur) {
                        let text = input.read(cx).value().to_string();
                        this.act(|p| p.blur_option(&id, &name, &text), cx);
                    }
                },
            );
            self.option_inputs.insert(
                key,
                OptionInput {
                    form,
                    state,
                    _blur: blur,
                },
            );
        }
        self.option_selects.retain(|k, v| {
            selects
                .iter()
                .any(|(key, form, ..)| key == k && *form == v.form)
        });
        if self
            .select_open
            .as_ref()
            .is_some_and(|k| !self.option_selects.contains_key(k))
        {
            self.select_open = None;
        }
        for (key, form, labels, selected, label) in selects {
            // The options' selectors are by value: `""` for "(default)".
            let keys: Vec<String> = std::iter::once(String::new())
                .chain(labels.iter().skip(1).cloned())
                .collect();
            let spec = Spec::new(
                Ids::new(option_selector(&key.0, &key.1)),
                labels,
                Some(selected),
            )
            .keys(keys)
            .label(label)
            .look(OPTION_SELECT)
            .open(self.select_open.as_ref() == Some(&key));
            let slot = self
                .option_selects
                .entry(key)
                .or_insert(OptionSelect { form, select: None });
            select::sync(&mut slot.select, Some(spec), cx);
        }
    }

    /// An enum option's select answered: its list opened or closed, or an
    /// option picked (the `<select>`'s `onChange`). Enter on the closed
    /// select would submit its form; it has none.
    pub fn option_select_answer(
        &mut self,
        key: (String, String),
        answer: Answer,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Answer::Open => self.select_open = Some(key),
            Answer::Close | Answer::Submit => {
                if self.select_open.as_ref() == Some(&key) {
                    self.select_open = None;
                }
            }
            Answer::Pick(i) => {
                if self.select_open.as_ref() == Some(&key) {
                    self.select_open = None;
                }
                self.act(|p| p.pick_option(&key.0, &key.1, i), cx);
            }
        }
        cx.notify();
    }

    /// A number or text option's field text as drawn (`None` when its form
    /// isn't on screen).
    pub fn option_text(&self, plugin_id: &str, name: &str, cx: &App) -> Option<String> {
        let key = (plugin_id.to_owned(), name.to_owned());
        let input = self.option_inputs.get(&key)?;
        Some(input.state.read(cx).value().to_string())
    }

    /// Types `text` into a number or text option's field (nothing is sent
    /// before the field loses focus).
    pub fn fill_option(
        &mut self,
        plugin_id: &str,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_options(window, cx);
        let key = (plugin_id.to_owned(), name.to_owned());
        if let Some(input) = self.option_inputs.get(&key) {
            let text = text.to_owned();
            input
                .state
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.notify();
    }

    /// An enum option's select (`None` when its form isn't on screen).
    pub fn option_select(&self, plugin_id: &str, name: &str) -> Option<&PageSelect> {
        let key = (plugin_id.to_owned(), name.to_owned());
        self.option_selects.get(&key)?.select.as_ref()
    }

    /// `PluginOptionsForm` (page.tsx:911).
    fn options_form(&self, id: &str, form: OptionsForm, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let mut list = div().flex().flex_col().gap(px(8.));
        for row in &form.rows {
            let key: OptionKey = (id.to_owned(), row.name.clone());
            let selector = option_selector(id, &row.name);
            let label = div()
                .min_w_0()
                .child(
                    tag(format!("plugin-option-label-{}-{id}", row.name))
                        .font_family(fonts::MONO)
                        .text_size(px(11.))
                        .child(row.label.clone()),
                )
                .when_some(row.description.clone(), |d, text| {
                    d.child(
                        tag(format!("plugin-option-description-{}-{id}", row.name))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(text),
                    )
                });
            let control = match &row.control {
                Control::Sensitive => tag(format!("plugin-option-sensitive-{}-{id}", row.name))
                    .flex_none()
                    .rounded(px(4.))
                    .bg(a(step("amber-500"), 15.))
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(9.))
                    .text_color(h(step("amber-400")))
                    .child(tracked(
                        options::SENSITIVE_BADGE.to_uppercase(),
                        TRACKING_WIDE,
                    ))
                    .into_any_element(),
                Control::Checkbox { checked } => {
                    let mark = checkbox(*checked, c);
                    hit(selector)
                        .pressable(Role::CheckBox, row.label.clone(), c.accent)
                        .toggle(*checked)
                        .flex_none()
                        .rounded(px(3.))
                        .cursor_pointer()
                        .child(mark)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.act(|p| p.toggle_option(&key.0, &key.1), cx)
                        }))
                        .a11y()
                        .into_any_element()
                }
                Control::Select { .. } => {
                    let drawn = self
                        .option_selects
                        .get(&key)
                        .and_then(|s| s.select.as_ref())
                        .map(|s| {
                            s.render(self.theme, cx, move |this: &mut Self, answer, _, cx| {
                                this.option_select_answer(key.clone(), answer, cx)
                            })
                        });
                    tag(format!("plugin-option-select-{}-{id}", row.name))
                        .flex_none()
                        .w(px(160.))
                        .children(drawn)
                        .into_any_element()
                }
                Control::Number { .. } | Control::Text { .. } => {
                    let input = self.option_inputs.get(&key).map(|i| i.state.clone());
                    option_field(&selector, input, c, cx)
                }
            };
            list = list.child(
                tag(format!("plugin-option-row-{}-{id}", row.name))
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.))
                    .child(label)
                    .child(control),
            );
        }
        tag(format!("plugin-options-{id}"))
            .mt(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .pt(px(8.))
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(muted)
                    .child(icon("Settings2", 12., muted))
                    .child(options::OPTIONS_HEADING)
                    .child(
                        tag(format!("plugin-options-scope-{id}"))
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .child(form.scope_tag.clone()),
                    ),
            )
            .when_some(form.error.clone(), |d, e| {
                d.child(
                    tag(format!("plugin-option-error-{id}"))
                        .mb(px(8.))
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("amber-500"), 30.))
                        .bg(a(step("amber-500"), 10.))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(11.))
                        .text_color(h(step("amber-100")))
                        .child(div().flex_none().mt(px(1.)).child(icon(
                            "AlertTriangle",
                            14.,
                            h(step("amber-400")),
                        )))
                        .child(div().min_w_0().flex_1().child(e)),
                )
            })
            .child(list)
    }
}

/// A number or text option's field (`w-40 rounded-md border
/// bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px]`, page.tsx:1005).
/// A press outside it while it has the focus blurs it (see the module
/// docs). GPUI draws a frame, and tells the field of its blur, before it
/// handles the next event, so the edit is sent before the release of that
/// press can unmount the form (a scope tab, the row's header).
fn option_field(
    selector: &str,
    input: Option<Entity<InputState>>,
    c: &Colors,
    cx: &mut Context<PluginsScreen>,
) -> AnyElement {
    let focus = input.as_ref().map(|i| i.read(cx).focus_handle(cx));
    tag(selector)
        .flex()
        .flex_none()
        .items_center()
        .w(px(160.))
        .h(px(26.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        // No padding of its own: the input's is 10 px (the TS's `px-2`: 8).
        .font_family(fonts::MONO)
        .when_some(focus, |d, focus| {
            d.on_mouse_down_out(move |_, window, cx| {
                if focus.is_focused(window) {
                    window.blur(cx);
                }
            })
        })
        .when_some(input, |d, s| {
            d.child(
                div().flex_1().min_w_0().child(
                    Input::new(&s)
                        .appearance(false)
                        .h(px(20.))
                        .text_size(px(11.)),
                ),
            )
        })
        .into_any_element()
}

fn set_field(p: &mut PluginsPage, field: Field, text: &str) {
    match field {
        Field::Ref => p.set_draft(text),
        Field::Source => p.set_marketplace_source(text),
        Field::Search => p.set_query(text),
    }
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

/// A `title` tooltip, in a view whose test selector is `tooltip: {text}`
/// (`claudius_overlays::view::style::tooltip`'s pattern).
fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text: SharedString = text.into();
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        cx.new(|_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: SharedString,
    tip: AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div().debug_selector(move || sel).child(self.tip.clone())
    }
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
fn tag(selector: impl Into<String>) -> Div {
    let selector: String = selector.into();
    div().debug_selector(move || selector.clone())
}

/// A checkbox (`h-3.5 w-3.5`, the accent when checked).
fn checkbox(checked: bool, c: &Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.muted) })
        .when(checked, |d| {
            d.bg(h(c.accent))
                .child(icon("Check", 10., h(step("white"))))
        })
}

/// An outlined button (`border bg-[var(--panel-2)]`).
fn outline_button(id: &str, label: &str, c: &Colors, size: f32) -> Stateful<Div> {
    let panel = h(c.panel);
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(2.))
        .text_size(px(size))
        .cursor_pointer()
        .hover(move |d| d.bg(panel))
        .child(icon("RefreshCw", 12., h(c.foreground)))
        .child(label.to_owned())
}

/// An accent button (`bg-[var(--accent)] text-white`, 40% when disabled).
fn accent_button(id: &str, enabled: bool, c: &Colors) -> Stateful<Div> {
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .bg(h(c.accent))
        .text_color(h(step("white")))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
        .when(!enabled, |d| d.opacity(0.4))
}

/// `TrustNote` (page.tsx:650): the shield and the engine's words, muted;
/// the install warning's shield amber.
fn trust_note(selector: &str, text: &str, warning: bool, compact: bool, c: &Colors) -> Div {
    let shield = if warning {
        h(step("amber-400"))
    } else {
        h(c.muted)
    };
    tag(selector)
        .flex()
        .items_start()
        .gap(px(if compact { 4. } else { 6. }))
        .text_size(px(if compact { 10. } else { 11. }))
        .line_height(px(if compact { 16. } else { 18. }))
        .text_color(h(c.muted))
        .child(
            div()
                .flex_none()
                .mt(px(2.))
                .child(icon("ShieldAlert", 12., shield)),
        )
        .child(div().flex_1().min_w_0().child(text.to_owned()))
}

/// An amber line with the triangle (the lint and settings lines).
fn amber_line(selector: &str, text: String, size: f32) -> Div {
    let amber = h(step("amber-400"));
    tag(selector)
        .mt(px(8.))
        .flex()
        .items_start()
        .gap(px(4.))
        .text_size(px(size))
        .text_color(amber)
        .child(
            div()
                .flex_none()
                .mt(px(1.))
                .child(icon("AlertTriangle", 12., amber)),
        )
        .child(div().flex_1().min_w_0().child(text))
}

/// A field box around an `Input` (`border bg-[var(--panel-2)] font-mono`).
fn field_box(selector: &str, input: Option<&Entity<InputState>>, c: &Colors) -> Div {
    tag(selector)
        .flex()
        .items_center()
        .h(px(26.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .font_family(fonts::MONO)
        .when_some(input.cloned(), |d, s| {
            d.child(
                div().flex_1().min_w_0().child(
                    Input::new(&s)
                        .appearance(false)
                        .h(px(20.))
                        .text_size(px(12.)),
                ),
            )
        })
}

/// A row's selector part.
fn key(s: &str) -> String {
    s.to_owned()
}

// ---- the page -----------------------------------------------------------------

impl Render for PluginsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.ensure_options(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("plugins-screen")
            .debug_selector(|| "plugins-screen".into())
            .relative()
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
        let rows = p.rows();
        let header = self.header(p, rows.len(), &c, cx);
        let tabs = self.tabs(p, &c, cx);
        let mut inner = div()
            .w_full()
            .max_w(px(896.))
            .mx_auto()
            .px(px(24.))
            .py(px(24.))
            .flex()
            .flex_col()
            .gap(px(20.));
        if let Some(s) = p.active()
            && let Some(reason) = &s.parse_error
        {
            inner = inner.child(settings_invalid(p.scope, &s.path, reason));
        }
        inner = inner
            .child(self.install_section(p, &c, cx))
            .child(self.available_section(p, &rows, &c, cx))
            .children(load_errors(p, &c))
            .child(self.installed_section(p, &rows, &c, cx));
        let body = div()
            .id("plugins-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(inner);
        root.child(header).child(tabs).child(body)
    }
}

/// `SettingsInvalidBanner` (page.tsx:696).
fn settings_invalid(scope: Scope, path: &str, reason: &str) -> Div {
    tag("plugin-settings-invalid")
        .rounded(px(8.))
        .border_1()
        .border_color(a(step("amber-500"), 30.))
        .bg(a(step("amber-500"), 10.))
        .px(px(12.))
        .py(px(8.))
        .text_size(px(11.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(h(step("amber-300")))
                .child(icon("AlertTriangle", 14., h(step("amber-300"))))
                .child(types::settings_invalid_title(scope)),
        )
        .child(
            div()
                .mt(px(4.))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(a(step("amber-200"), 80.))
                .child(path.to_owned()),
        )
        .child(
            div()
                .mt(px(4.))
                .line_height(px(18.))
                .text_color(a(step("amber-100"), 90.))
                .child(types::settings_invalid_body(reason)),
        )
}

/// `PluginErrorsSection` (page.tsx:735): nothing for a clean load.
fn load_errors(p: &PluginsPage, c: &Colors) -> Option<Div> {
    if p.plugin_errors.is_empty() {
        return None;
    }
    let amber4 = h(step("amber-400"));
    let mut list = div().flex().flex_col().gap(px(6.));
    for (i, e) in p.plugin_errors.iter().enumerate() {
        list = list.child(
            tag(format!("plugin-load-error-{i}"))
                .rounded(px(8.))
                .border_1()
                .border_color(a(step("amber-500"), 30.))
                .bg(a(step("amber-500"), 10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(11.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_family(fonts::MONO)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(h(step("amber-100")))
                                .child(e.plugin.clone()),
                        )
                        .child(
                            tag(format!("plugin-load-error-type-{i}"))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(a(step("amber-500"), 30.))
                                .bg(a(step("amber-500"), 10.))
                                .px(px(6.))
                                .py(px(2.))
                                .font_family(fonts::MONO)
                                .text_size(px(10.))
                                .text_color(h(step("amber-200")))
                                .child(e.kind.clone()),
                        ),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .line_height(px(18.))
                        .text_color(a(step("amber-100"), 90.))
                        .child(e.message.clone()),
                )
                .when_some(e.path.clone().filter(|p| !p.is_empty()), |d, path| {
                    d.child(
                        tag(format!("plugin-load-error-path-{i}"))
                            .mt(px(4.))
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(a(step("amber-200"), 70.))
                            .child(path),
                    )
                })
                .when_some(e.managed_lock.as_ref(), |d, lock| {
                    d.child(
                        tag(format!("plugin-load-error-managed-lock-{i}"))
                            .mt(px(4.))
                            .text_size(px(10.))
                            .text_color(a(step("amber-200"), 80.))
                            .child(types::describe_managed_lock(lock)),
                    )
                }),
        );
    }
    Some(
        tag("plugin-load-errors")
            .flex()
            .flex_col()
            .child(
                tag("plugin-load-errors-heading")
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(amber4)
                    .child(icon("AlertTriangle", 14., amber4))
                    .child(tracked(
                        types::load_errors_heading(p.plugin_errors.len()).to_uppercase(),
                        TRACKING_WIDE,
                    )),
            )
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(11.))
                    .text_color(h(c.muted))
                    .child("Reported when this session loaded plugins. Fix the cause, then press Reload above to re-check."),
            )
            .child(list),
    )
}

impl PluginsScreen {
    fn header(&self, p: &PluginsPage, count: usize, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let can_reload = p.session_id.is_some();
        div()
            .debug_selector(|| "plugins-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(16.))
            .text_size(px(12.))
            .child(
                hit("plugins-chat-link")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx))),
            )
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("Plug", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Plugins"))
            .child(
                tag("plugins-count")
                    .flex_none()
                    .text_color(muted)
                    .child(format!("({count})")),
            )
            .when(p.loading, |d| {
                d.child(
                    tag("plugins-loading")
                        .flex_none()
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    tag("plugins-error")
                        .flex_none()
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .when_some(p.installed_error.clone(), |d, e| {
                d.child(
                    tag("plugins-installed-error")
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("amber-400")))
                        .child(format!("live status: {e}")),
                )
            })
            .child(div().flex_1())
            .child(
                outline_button("plugins-refresh", "Refresh", c, 12.)
                    .on_click(cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh, cx))),
            )
            .child(
                accent_button("plugins-reload", can_reload, c)
                    .px(px(8.))
                    .py(px(2.))
                    .tooltip(tooltip(p.reload_title()))
                    .child(icon("Power", 12., h(step("white"))))
                    .child("Reload")
                    .on_click(cx.listener(|this, _, _, cx| this.act(PluginsPage::reload, cx))),
            )
    }

    /// The scope tabs and the active scope's path (page.tsx:161-190).
    fn tabs(&self, p: &PluginsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let mut bar = div()
            .debug_selector(|| "plugin-scope-tabs".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(16.))
            .py(px(8.));
        for s in Scope::ALL {
            let sc = p.scope_view(s);
            let total = sc.map_or(0, |v| v.on_count());
            let broken = sc.is_some_and(|v| v.parse_error.is_some());
            let on = p.scope == s;
            let title = sc.map(|v| v.tab_title());
            bar = bar.child(
                hit(format!("plugin-scope-tab-{}", s.as_str()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if broken {
                        a(step("amber-500"), 40.)
                    } else {
                        h(c.border)
                    })
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(h(c.panel_2)))
                    .when(!on, |d| {
                        d.bg(h(c.panel))
                            .text_color(muted)
                            .hover(move |d| d.text_color(fg))
                    })
                    .when_some(title, |d, t| d.tooltip(tooltip(t)))
                    .child(s.label())
                    .child(
                        tag(format!("plugin-scope-count-{}", s.as_str()))
                            .ml(px(4.))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(total.to_string()),
                    )
                    .when(broken, |d| {
                        d.child(
                            tag(format!("plugin-scope-broken-{}", s.as_str()))
                                .ml(px(4.))
                                .child(icon("AlertTriangle", 12., h(step("amber-400")))),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_scope(s), cx))),
            );
        }
        bar.child(
            tag("plugin-scope-path")
                .ml(px(8.))
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(muted)
                .child(p.active().map_or("\u{2014}".to_owned(), |s| s.path.clone())),
        )
    }

    /// `InstallSection` (page.tsx:293).
    fn install_section(&self, p: &PluginsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let can = p.can_install();
        let (reference, source) = match &self.inputs {
            Some(i) => (Some(&i.reference), Some(&i.source)),
            None => (None, None),
        };
        let form = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                field_box("plugin-install-input", reference, c)
                    .flex_1()
                    .min_w(px(280.)),
            )
            .child(
                div()
                    .id("plugin-install-source-box")
                    .flex_1()
                    .min_w(px(220.))
                    .tooltip(tooltip(
                        "Offer to add this marketplace before installing, instead of adding it separately below first",
                    ))
                    .child(field_box("plugin-install-marketplace-source", source, c)),
            )
            .child(
                accent_button("plugin-install-submit", can, c)
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .tooltip(tooltip(p.install_title()))
                    .child(icon("Download", 12., h(step("white"))))
                    .child(if p.submitting {
                        "Sending\u{2026}"
                    } else {
                        "Install"
                    })
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::submit_install, cx)),
                    ),
            )
            .child(
                outline_button("plugin-install-refresh", "Refresh", c, 12.)
                    .py(px(4.))
                    .tooltip(tooltip("Refresh the installed list"))
                    .on_click(cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh, cx))),
            );
        let help = div()
            .mt(px(12.))
            .text_size(px(11.))
            .text_color(muted)
            .child(
                hit("plugin-install-help")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon(
                        if p.help_open {
                            "ChevronDown"
                        } else {
                            "ChevronRight"
                        },
                        12.,
                        muted,
                    ))
                    .child("What can I install?")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| {
                                p.toggle_help();
                                Vec::new()
                            },
                            cx,
                        )
                    })),
            )
            .when(p.help_open, |d| {
                d.child(
                    tag("plugin-install-help-body")
                        .mt(px(8.))
                        .pl(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child("name@marketplace \u{2014} a plugin from a known marketplace, e.g. frontend-design@claude-plugins-official.")
                        .child("A plain name if it's unique across known marketplaces. The SDK will disambiguate.")
                        .child("Add custom marketplaces in the Marketplaces section below before referencing plugins from them \u{2014} or fill in the marketplace source field above to have the SDK offer to add it as part of this install."),
                )
            });
        tag("plugin-install")
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .p(px(16.))
            .child(
                div()
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon("Download", 16., h(c.accent)))
                    .child("Install a plugin"),
            )
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .child("Sends /plugin install <ref> to your active chat session. Watch progress in chat \u{2014} the SDK handles the marketplace lookup, download, and any permission prompts. The list refreshes itself once the install finishes."),
            )
            .child(
                trust_note(
                    "plugin-install-trust-warning",
                    types::PLUGIN_INSTALL_TRUST_WARNING,
                    true,
                    false,
                    c,
                )
                .mb(px(12.)),
            )
            .child(form)
            .when_some(p.ref_warning(), |d, w| {
                d.child(amber_line("plugin-ref-warning", w, 11.))
            })
            .when_some(p.user_settings_error(), |d, (path, reason)| {
                d.child(amber_line(
                    "plugin-install-settings-invalid",
                    types::install_settings_invalid(&path, &reason),
                    11.,
                ))
            })
            .when_some(p.status.clone(), |d, s| {
                d.child(
                    tag(if s.ok {
                        "plugin-install-status-ok"
                    } else {
                        "plugin-install-status-error"
                    })
                    .mt(px(8.))
                    .text_size(px(11.))
                    .text_color(if s.ok {
                        h(step("emerald-300"))
                    } else {
                        h(step("red-400"))
                    })
                    .child(s.msg),
                )
            })
            .when(p.session_id.is_none(), |d| {
                d.child(
                    tag("plugin-install-no-session")
                        .mt(px(8.))
                        .text_size(px(11.))
                        .text_color(h(step("amber-300")))
                        .child("No active session for this workspace yet \u{2014} open the chat once and come back."),
                )
            })
            .child(help)
    }

    /// `AvailableSection` (page.tsx:464).
    fn available_section(
        &self,
        p: &PluginsPage,
        rows: &[Row],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(8.))
            .child(icon("Package", 16., h(c.accent)))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Available plugins"),
            )
            .child(
                tag("plugin-catalog-count")
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(p.catalog_count()),
            )
            .child(div().flex_1())
            .child(
                outline_button("plugin-catalog-refresh", "Refresh", c, 11.)
                    .tooltip(tooltip("Re-read marketplace manifests from disk"))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh_available, cx)),
                    ),
            );
        let chip = |id: String, label: String, on: bool| {
            hit(id)
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .px(px(8.))
                .py(px(2.))
                .text_size(px(11.))
                .cursor_pointer()
                .when(on, |d| d.bg(panel_2))
                .when(!on, |d| {
                    d.bg(panel)
                        .text_color(muted)
                        .hover(move |d| d.text_color(fg))
                })
                .child(label)
        };
        let search = self.inputs.as_ref().map(|i| i.search.clone());
        let mut filters = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(8.))
            .child(
                tag("plugin-catalog-search")
                    .relative()
                    .flex_1()
                    .min_w(px(220.))
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel_2)
                    .pl(px(28.))
                    .pr(px(8.))
                    .child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .top(px(6.))
                            .child(icon("Search", 12., muted)),
                    )
                    .when_some(search, |d, s| {
                        d.child(
                            div().flex_1().min_w_0().child(
                                Input::new(&s)
                                    .appearance(false)
                                    .h(px(20.))
                                    .text_size(px(12.)),
                            ),
                        )
                    }),
            )
            .child(
                chip(
                    "plugin-category-all".into(),
                    "all".into(),
                    p.category.is_none(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |p| {
                            p.pick_category(None);
                            Vec::new()
                        },
                        cx,
                    )
                })),
            );
        for cat in p.categories() {
            let on = p.category.as_deref() == Some(cat.as_str());
            let pick = cat.clone();
            filters = filters.child(chip(format!("plugin-category-{cat}"), cat, on).on_click(
                cx.listener(move |this, _, _, cx| {
                    let pick = pick.clone();
                    this.act(
                        move |p| {
                            p.pick_category(Some(&pick));
                            Vec::new()
                        },
                        cx,
                    )
                }),
            ));
        }
        let installed = types::installed_refs(rows);
        let body = if p.available.is_empty() && !p.available_loading {
            tag("plugin-catalog-empty")
                .px(px(16.))
                .py(px(32.))
                .flex()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child("No marketplaces cached yet. Add one in the Marketplaces section below, then refresh.")
                .into_any_element()
        } else {
            let mut list = div()
                .id("plugin-catalog-list")
                .debug_selector(|| "plugin-catalog-list".into())
                .flex()
                .flex_col()
                .max_h(px(480.))
                .overflow_y_scroll();
            for (i, e) in p.filtered().into_iter().enumerate() {
                let here = installed.iter().any(|r| *r == e.install_ref());
                list = list.child(self.catalog_row(p, e, here, i > 0, c, cx));
            }
            list.into_any_element()
        };
        tag("plugin-catalog")
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .child(head)
            .child(filters)
            .when(!p.available.is_empty(), |d| {
                d.child(
                    trust_note(
                        "plugin-catalog-trust-note",
                        types::PLUGIN_RUNS_CODE_NOTE,
                        false,
                        false,
                        c,
                    )
                    .border_b_1()
                    .border_color(h(c.border))
                    .px(px(16.))
                    .py(px(8.)),
                )
            })
            .child(body)
    }

    fn catalog_row(
        &self,
        p: &PluginsPage,
        e: &AvailablePlugin,
        installed_here: bool,
        divided: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let r = e.install_ref();
        let k = key(&r);
        let mut line = div().flex().items_center().gap(px(8.)).child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(14.))
                .child(e.title().to_owned()),
        );
        if let Some(cat) = e.category.as_deref().filter(|c| !c.is_empty()) {
            line = line.child(
                div()
                    .rounded(px(6.))
                    .bg(h(c.panel_2))
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(cat.to_owned()),
            );
        }
        line = line.child(
            div()
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(muted)
                .child(format!("@{}", e.marketplace)),
        );
        if let (Some(n), Some(title)) = (e.installs, e.installs_title()) {
            line = line.child(
                hit(format!("plugin-catalog-installs-{k}"))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 60.))
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .tooltip(tooltip(title))
                    .child(format!("\u{2193} {}", types::format_installs(n))),
            );
        }
        if let Some(url) = e.homepage.clone().filter(|u| !u.is_empty()) {
            let open = url.clone();
            line = line.child(
                hit(format!("plugin-catalog-homepage-{k}"))
                    .cursor_pointer()
                    .tooltip(tooltip(url))
                    .child(icon("ExternalLink", 12., muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let open = open.clone();
                        this.act(move |p| p.open_homepage(&open), cx)
                    })),
            );
        }
        let left = div()
            .min_w_0()
            .flex_1()
            .child(line)
            .when_some(
                e.description.clone().filter(|d| !d.is_empty()),
                |d, desc| {
                    d.child(
                        div()
                            .mt(px(4.))
                            .text_size(px(11.))
                            .line_height(px(18.))
                            .text_color(muted)
                            .line_clamp(2)
                            .child(desc),
                    )
                },
            )
            .when_some(e.author_name().filter(|a| !a.is_empty()), |d, name| {
                d.child(
                    div()
                        .mt(px(4.))
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(format!("by {name}")),
                )
            });
        let right = if installed_here {
            tag(format!("plugin-catalog-installed-{k}"))
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("emerald-500"), 30.))
                .bg(a(step("emerald-500"), 10.))
                .px(px(8.))
                .py(px(2.))
                .text_size(px(10.))
                .text_color(h(step("emerald-200")))
                .child("installed")
                .into_any_element()
        } else {
            let sending = p.installing.as_deref() == Some(r.as_str());
            let enabled = p.session_id.is_some() && !sending;
            let send = r.clone();
            accent_button(&format!("plugin-catalog-install-{k}"), enabled, c)
                .px(px(8.))
                .py(px(4.))
                .text_size(px(11.))
                .tooltip(tooltip(p.catalog_install_title(&r)))
                .child(icon("Download", 12., h(step("white"))))
                .child(if sending {
                    "Sending\u{2026}"
                } else {
                    "Install"
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let send = send.clone();
                    this.act(move |p| p.install_from_catalog(&send), cx)
                }))
                .into_any_element()
        };
        let _ = fg;
        tag(format!("plugin-catalog-row-{k}"))
            .flex()
            .items_start()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .when(divided, |d| d.border_t_1().border_color(h(c.border)))
            .child(left)
            .child(right)
    }

    /// The installed list (page.tsx:224-263).
    fn installed_section(
        &self,
        p: &PluginsPage,
        rows: &[Row],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let mut section = tag("plugins-installed").flex().flex_col().child(
            tag("plugins-installed-heading")
                .mb(px(8.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(tracked(p.installed_heading().to_uppercase(), TRACKING_WIDE)),
        );
        if let Some(e) = &p.toggle_error {
            let amber4 = h(step("amber-400"));
            section = section.child(
                tag("plugin-toggle-error")
                    .mb(px(8.))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .text_color(h(step("amber-100")))
                    .child(
                        div()
                            .flex_none()
                            .mt(px(1.))
                            .child(icon("AlertTriangle", 14., amber4)),
                    )
                    .child(div().min_w_0().flex_1().child(e.clone())),
            );
        }
        if rows.is_empty() {
            section.child(
                tag("plugins-installed-empty")
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 40.))
                    .px(px(16.))
                    .py(px(32.))
                    .flex()
                    .justify_center()
                    .text_size(px(14.))
                    .text_color(muted)
                    .child("No plugins installed."),
            )
        } else {
            let mut list = div().flex().flex_col().gap(px(6.));
            for row in rows {
                list = list.child(self.plugin_row(p, row, c, cx));
            }
            section.child(list)
        }
    }

    /// `PluginRow` (page.tsx:781).
    fn plugin_row(&self, p: &PluginsPage, row: &Row, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let k = key(&row.id);
        let open = p.open.contains(&row.id);
        let here = p.enabled_here(&row.id);
        let note = p.version_note(row);
        let emerald = |d: Div| {
            d.rounded(px(6.))
                .border_1()
                .border_color(a(step("emerald-500"), 30.))
                .bg(a(step("emerald-500"), 10.))
                .px(px(6.))
                .py(px(2.))
                .text_size(px(10.))
                .text_color(h(step("emerald-200")))
        };
        let mut button = hit(format!("plugin-row-head-{k}"))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(icon(
                if open { "ChevronDown" } else { "ChevronRight" },
                14.,
                h(c.foreground),
            ))
            .child(icon("Plug", 14., h(c.accent)))
            .child(
                tag(format!("plugin-row-name-{k}"))
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(14.))
                    .child(row.title().to_owned()),
            );
        if let Some(v) = row.version_badge() {
            button = button.child(
                hit(format!("plugin-version-{k}"))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .tooltip(tooltip(
                        "Version declared in the plugin's manifest (plugin-author-controlled)",
                    ))
                    .child(v),
            );
        }
        if let Some(src) = row.source_line() {
            button = button.child(
                tag(format!("plugin-row-source-{k}"))
                    .min_w_0()
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(src.to_owned()),
            );
        }
        if !row.enabled_in.is_empty() {
            let mut badges = div().ml(px(8.)).flex().gap(px(4.));
            for s in &row.enabled_in {
                badges = badges.child(
                    emerald(tag(format!("plugin-scope-badge-{k}-{}", s.as_str()))).child(s.label()),
                );
            }
            button = button.child(badges);
        }
        if row.configured_not_installed() {
            button = button.child(
                tag(format!("plugin-not-installed-{k}"))
                    .ml(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .text_color(h(step("amber-200")))
                    .child("configured but not installed"),
            );
        }
        let toggle_id = row.id.clone();
        let open_id = row.id.clone();
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .child(button.on_click(cx.listener(move |this, _, _, cx| {
                let id = open_id.clone();
                this.act(
                    move |p| {
                        p.toggle_open(&id);
                        Vec::new()
                    },
                    cx,
                )
            })))
            .child(
                hit(format!("plugin-toggle-{k}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(px(11.))
                    .child(checkbox(here, c))
                    .child("enabled here")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = toggle_id.clone();
                        this.act(move |p| p.toggle(&id), cx)
                    })),
            );
        let note_el = note.map(|n| {
            let amber4 = h(step("amber-400"));
            tag(format!("plugin-version-list-note-{k}"))
                .flex()
                .items_start()
                .gap(px(6.))
                .border_t_1()
                .border_color(a(step("amber-500"), 20.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(11.))
                .text_color(h(step("amber-300")))
                .child(
                    div()
                        .flex_none()
                        .mt(px(1.))
                        .child(icon("AlertTriangle", 14., amber4)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_wrap()
                        .child(format!("{} ", types::VERSION_LIST_NOT_ENABLED_MESSAGE))
                        .child(
                            tag(format!("plugin-version-list-fix-{k}"))
                                .text_color(muted)
                                .child(n.fix_text()),
                        ),
                )
        });
        let details = open.then(|| {
            let inst = row.installed.as_ref();
            tag(format!("plugin-details-{k}"))
                .border_t_1()
                .border_color(h(c.border))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(11.))
                .when_some(
                    inst.and_then(|i| i.description.clone())
                        .filter(|d| !d.is_empty()),
                    |d, desc| {
                        d.child(
                            tag(format!("plugin-description-{k}"))
                                .mb(px(8.))
                                .text_color(a(c.foreground, 80.))
                                .child(desc),
                        )
                    },
                )
                .child(div().text_color(muted).child("id"))
                .child(
                    div()
                        .mb(px(8.))
                        .font_family(fonts::MONO)
                        .child(row.id.clone()),
                )
                .when_some(
                    inst.map(|i| i.path.clone()).filter(|p| !p.is_empty()),
                    |d, path| {
                        d.child(div().text_color(muted).child("path")).child(
                            tag(format!("plugin-path-{k}"))
                                .font_family(fonts::MONO)
                                .child(path),
                        )
                    },
                )
                .when_some(p.options_form(&row.id), |d, form| {
                    d.child(self.options_form(&row.id, form, c, cx))
                })
        });
        tag(format!("plugin-row-{k}"))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .child(head)
            .children(note_el)
            .children(details)
    }
}
