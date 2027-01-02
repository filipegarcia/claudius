//! [`PluginsScreen`]: the Plugins page on screen over a [`PluginsData`].
//! The host keeps one and tells it the active workspace's root whenever
//! the route shows the page ([`PluginsScreen::sync`]: `None` unmounts it,
//! as leaving the route does, so coming back reads everything again; a new
//! root keeps the page and runs its `[cwd]` effects again, U21p6i4); the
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
//!   the edit is sent as the TS's `onBlur` sends it;
//! - the Marketplaces section (U13p2): the add form's github / url
//!   `<select>` is a `claudius-select`; Remove and Add are `claudius-a11y`
//!   pressables named by their `title`s; the rows' selectors carry the
//!   row's index (`marketplace-extra-0`, `marketplace-policy-blocked-1`),
//!   and each policy list's error its list
//!   (`marketplace-policy-error-strict`);
//! - keyboard and VoiceOver access (U22j): every control is a
//!   `claudius-a11y` pressable with the TS's role, name and state, in the
//!   DOM's Tab order; a `disabled` one keeps its role and name and leaves
//!   the Tab order. The focus ring on an accent-filled button is the
//!   foreground's (the accent's would not show on it). The three boxes the
//!   TS marks `role="alert"` are Alerts named by their text. The
//!   marketplace name field's `aria-invalid` is on the field's box, which
//!   is a Group only while the name lint speaks: the text input's own node
//!   is gpui-base's, which has no hook for it. A control or field Tab
//!   focuses is scrolled into the page's body and the catalog's list, as a
//!   browser scrolls those `overflow-y-auto` boxes (U22k2d1).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{
    A11yExt as _, A11yExtra, FocusScroll as _, Invalid, Live, Message, Messages as _,
    Pressable as _, Role, scroll,
};
use claudius_dialog::{Ids as DialogIds, PageDialog, Spec as DialogSpec};
use claudius_gpui_theme::clamp::clamped_text;
use claudius_gpui_theme::selectable::selectable_line;
use claudius_gpui_theme::text_box::{self, TextBox};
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
use crate::marketplaces::{self, Kind, Policy, SourceView};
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
    /// The marketplace add form's name.
    MarketName,
    /// The marketplace add form's source.
    MarketRef,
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
    market_name: Entity<InputState>,
    market_ref: Entity<InputState>,
    /// The kind whose placeholder the source field shows.
    market_kind: Kind,
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn of(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::Ref => &self.reference,
            Field::Source => &self.source,
            Field::Search => &self.search,
            Field::MarketName => &self.market_name,
            Field::MarketRef => &self.market_ref,
        }
    }
}

/// An option of an options form: the row's id and the option's name.
type OptionKey = (String, String);

/// A number, array or text option's field, made when its form mounts
/// ([`crate::page::Form::key`]) with the value of that moment
/// (`defaultValue`). Array fields also remount when the formatted effective
/// value changes (`key={`${o.name}:${formatArrayOption(val)}`}`, page.tsx:1136).
struct OptionInput {
    form: u64,
    array_key: Option<String>,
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
    /// The marketplace add form's github / url select.
    market_select: Option<PageSelect>,
    market_select_open: bool,
    /// CC 2.1.330 — marketplace Remove `confirm()` dialog.
    confirm_dialog: Option<PageDialog>,
}

/// The install form's marketplace source field's `title` (page.tsx:372):
/// its tooltip and its name.
pub const SOURCE_TITLE: &str =
    "Offer to add this marketplace before installing, instead of adding it separately below first";

/// The marketplace add form's `<select>`.
pub const MARKET_KIND_SELECT: &str = "marketplace-kind";

/// Its classes: `px-1.5 py-1 text-xs` (page.tsx:1386).
const MARKET_BOX: TextBox = TextBox::XS.pad(6., 4.);

/// The marketplace row's height: Chromium draws the select 28 px tall
/// (2 px over an `<input>` with its classes, U21p13n1), and the row
/// (`flex flex-wrap gap-1`, no `items-*`) stretches its fields and Add to
/// it.
const MARKET_ROW_HEIGHT: f32 = MARKET_BOX.select_height();

/// Its look: `px-1.5 py-1 text-xs`, as wide as its options plus Chromium's
/// 4 px before the text and the arrow's 16 (page.tsx:1386), as tall as
/// Chromium draws it.
const MARKET_SELECT: Look = Look {
    mono: false,
    pad_x: MARKET_BOX.pad_x,
    pad_y: MARKET_BOX.pad_y,
    height: Some(MARKET_ROW_HEIGHT),
    list_min_width: 72.,
    list_max_height: 280.,
    priority: select::DEFAULT_PRIORITY,
    text_size: 12.,
    on_panel: false,
    focus_accent: false,
    fit: true,
};

/// The selector of an option's control: the TS's `plugin-option-<name>`
/// and the row's id.
pub fn option_selector(plugin_id: &str, name: &str) -> String {
    format!("plugin-option-{name}-{plugin_id}")
}

/// The enum select's classes: `w-40 px-1.5 py-1 text-[11px]`
/// (page.tsx:1099).
const OPTION_BOX: TextBox = TextBox::PX11.pad(6., 4.);

/// The enum select's look: Chromium draws it 26 px tall, its text on
/// Geist's 14 px `normal` line (not the page's 16.5) and 11 px in
/// (U21p13n1).
const OPTION_SELECT: Look = Look {
    mono: false,
    pad_x: OPTION_BOX.pad_x,
    pad_y: OPTION_BOX.pad_y,
    height: Some(OPTION_BOX.select_height()),
    list_min_width: 160.,
    list_max_height: 280.,
    priority: select::DEFAULT_PRIORITY,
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
            market_select: None,
            market_select_open: false,
            confirm_dialog: None,
        }
    }

    /// The options forms' fields and selects go with their page (and the
    /// marketplace form's select and confirm dialog).
    fn drop_options(&mut self) {
        self.option_inputs.clear();
        self.option_selects.clear();
        self.select_open = None;
        self.market_select = None;
        self.market_select_open = false;
        self.confirm_dialog = None;
    }

    /// The active workspace's root (`None` off the page, or while the
    /// workspaces load): mounts the page on the route, unmounts it off the
    /// route; a new root keeps the page.
    ///
    /// Coming back to the route is a new React page. But `/plugins` isn't
    /// under a workspace, and the TS never loads it anew for another one:
    /// every `select` names a route away from it (WorkspaceSwitcher.tsx:250,
    /// :269, :443, :688; StatusLine.tsx:792; PeerMessageHeader.tsx:81). So
    /// a root that changes under the page keeps it, whether the active
    /// workspace's `rootPath` moved (another client's save, another
    /// window's move) or another workspace became the active one (a list
    /// re-read after the selected one was deleted elsewhere), as the TS's
    /// page stays mounted once `useWorkspaces`' re-read lands
    /// (useWorkspaces.ts:119-136): only its `[cwd]` effects run again
    /// ([`PluginsPage::set_cwd`], U21p6i4). The scope, the rows, the forms
    /// and their fields stay.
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
                if let Some(m) = self.mounted.as_mut() {
                    let outs = m.page.set_cwd(&cwd);
                    if !outs.is_empty() {
                        self.run(outs, cx);
                        cx.notify();
                    }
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
                Out::Sessions { ticket } => {
                    let fut = data.sessions();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.sessions_settled(ticket, reply))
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
                            back(this, generation, cx, |p| p.list_settled(&cwd, reply, after))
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
                Out::Marketplace {
                    scope,
                    cwd,
                    op,
                    mount,
                } => {
                    let fut = data.marketplace(scope, &cwd, &op);
                    let target = op.target();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.marketplace_settled(target, mount, reply)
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
            let text = text.to_owned();
            i.of(field)
                .update(cx, |s, cx| s.set_value(text, window, cx));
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
        Some(i.of(field).read(cx).value().to_string())
    }

    /// A field's placeholder as drawn (`None` before the first frame).
    pub fn placeholder(&self, field: Field, cx: &App) -> Option<String> {
        let i = self.inputs.as_ref()?;
        Some(
            i.of(field)
                .read(cx)
                .presentation()
                .placeholder()
                .to_string(),
        )
    }

    /// The text fields, made on the first frame of a mount; a field the
    /// page cleared (a sent install) is emptied.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.page() else {
            self.inputs = None;
            return;
        };
        let markets = p.markets().cloned().unwrap_or_default();
        let want = [
            p.draft.clone(),
            p.marketplace_source.clone(),
            p.query.clone(),
            markets.name,
            markets.reference,
        ];
        if self.inputs.is_none() {
            let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
            let reference = line(types::INSTALL_PLACEHOLDER, window, cx);
            let source = line(types::SOURCE_PLACEHOLDER, window, cx);
            // `spellCheck={false}` on these two (app/plugins/page.tsx:395, 402).
            for input in [&reference, &source] {
                input.update(cx, |s, cx| s.set_spellcheck(false, cx));
            }
            let search = line(types::SEARCH_PLACEHOLDER, window, cx);
            let market_name = line(marketplaces::NAME_PLACEHOLDER, window, cx);
            let market_ref = line(markets.kind.placeholder(), window, cx);
            let mut subs = Vec::new();
            for (input, field) in [
                (&reference, Field::Ref),
                (&source, Field::Source),
                (&search, Field::Search),
                (&market_name, Field::MarketName),
                (&market_ref, Field::MarketRef),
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
                        // Enter in a form's field submits that form.
                        InputEvent::PressEnter { .. } => match field {
                            Field::Ref | Field::Source => this.act(PluginsPage::submit_install, cx),
                            Field::MarketName | Field::MarketRef => {
                                this.act(PluginsPage::submit_marketplace, cx)
                            }
                            Field::Search => {}
                        },
                        _ => {}
                    },
                ));
            }
            self.inputs = Some(Inputs {
                reference,
                source,
                search,
                market_name,
                market_ref,
                market_kind: markets.kind,
                _subscriptions: subs,
            });
        }
        let Some(i) = &mut self.inputs else {
            return;
        };
        // The source field's placeholder follows the select (page.tsx:1218).
        if i.market_kind != markets.kind {
            i.market_kind = markets.kind;
            i.market_ref.update(cx, |s, cx| {
                s.set_placeholder(markets.kind.placeholder(), window, cx)
            });
        }
        let inputs = [
            &i.reference,
            &i.source,
            &i.search,
            &i.market_name,
            &i.market_ref,
        ];
        for (input, want) in inputs.into_iter().zip(want) {
            if input.read(cx).value().as_ref() != want.as_str() {
                input.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }

    /// The marketplace add form's select, while the form shows (the
    /// section mounted, no legacy entries).
    fn ensure_market_select(&mut self, cx: &mut Context<Self>) {
        let kind = self
            .page()
            .filter(|p| !p.legacy_extra())
            .and_then(|p| p.markets().map(|m| m.kind));
        if kind.is_none() {
            self.market_select_open = false;
        }
        let spec = kind.map(|kind| {
            Spec::new(
                Ids::new(MARKET_KIND_SELECT),
                Kind::ALL.map(Kind::as_str),
                Some(kind.index()),
            )
            .label("Marketplace source kind")
            .look(MARKET_SELECT)
            .line_height(MARKET_BOX.select_line())
            .text_inset(text_box::SELECT_INNER_X)
            .open(self.market_select_open)
        });
        select::sync(&mut self.market_select, spec, cx);
    }

    /// The marketplace add form's select answered: its list opened or
    /// closed, a kind picked (`onChange`), or Enter on the closed select
    /// (the form's submit).
    pub fn market_select_answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.market_select_open = true,
            Answer::Close => self.market_select_open = false,
            Answer::Pick(i) => {
                self.market_select_open = false;
                self.act(
                    |p| {
                        p.pick_market_kind(i);
                        Vec::new()
                    },
                    cx,
                );
            }
            Answer::Submit => {
                self.market_select_open = false;
                self.act(PluginsPage::submit_marketplace, cx);
            }
        }
        cx.notify();
    }

    /// The marketplace add form's select (`None` when the form isn't on
    /// screen).
    pub fn market_select(&self) -> Option<&PageSelect> {
        self.market_select.as_ref()
    }

    /// Syncs the marketplace Remove `confirm()` dialog with `page.confirm`.
    fn ensure_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self
            .page()
            .and_then(|p| p.confirm.as_ref())
            .map(|c| DialogSpec::confirm(c.message.clone(), DialogIds::page("plugins", "confirm")));
        claudius_dialog::sync(&mut self.confirm_dialog, spec, window, cx);
    }

    /// Renders the marketplace Remove `confirm()` dialog, when open.
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.confirm_dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            this.act(|p| p.answer_remove(answer.ok()), cx)
        }))
    }
}

impl PluginsScreen {
    /// The options forms' fields and selects, for the forms the page has
    /// mounted now: a field is made with its form (`defaultValue`) and
    /// dropped with it; a select follows the page's value.
    fn ensure_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        struct FieldSpec {
            key: OptionKey,
            form: u64,
            text: String,
            placeholder: Option<&'static str>,
            array_key: Option<String>,
        }
        let mut fields: Vec<FieldSpec> = Vec::new();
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
                        Control::Number { text } => fields.push(FieldSpec {
                            key,
                            form: form.key,
                            text,
                            placeholder: None,
                            array_key: None,
                        }),
                        Control::Array { text } => {
                            let arr_key = text.clone();
                            fields.push(FieldSpec {
                                key,
                                form: form.key,
                                text,
                                placeholder: Some(options::ARRAY_PLACEHOLDER),
                                array_key: Some(arr_key),
                            });
                        }
                        Control::Text { text } => fields.push(FieldSpec {
                            key,
                            form: form.key,
                            text,
                            placeholder: Some(options::DEFAULT_LABEL),
                            array_key: None,
                        }),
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
                .any(|f| &f.key == k && f.form == v.form && f.array_key == v.array_key)
        });
        for FieldSpec {
            key,
            form,
            text,
            placeholder,
            array_key,
        } in fields
        {
            if self.option_inputs.contains_key(&key) {
                continue;
            }
            let state = cx.new(|cx| {
                let s = InputState::new(window, cx).default_value(text);
                if let Some(ph) = placeholder {
                    s.placeholder(ph)
                } else {
                    s
                }
            });
            let (id, name) = key.clone();
            // `onBlur`: the field's text (unchanged-value guard lives in `blur_option`).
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
                    array_key,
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
            .line_height(OPTION_BOX.select_line())
            .text_inset(text_box::SELECT_INNER_X)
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
                Control::Array { .. } => {
                    let input = self.option_inputs.get(&key).map(|i| i.state.clone());
                    div()
                        .flex()
                        .flex_none()
                        .w(px(160.))
                        .flex_col()
                        .gap(px(2.))
                        .child(option_field(&selector, &row.label, input, c, cx))
                        .child(
                            tag(format!("plugin-option-{}-hint-{id}", row.name))
                                .text_size(px(10.))
                                .text_color(muted)
                                .child(options::ARRAY_HINT),
                        )
                        .into_any_element()
                }
                Control::Number { .. } | Control::Text { .. } => {
                    let input = self.option_inputs.get(&key).map(|i| i.state.clone());
                    option_field(&selector, &row.label, input, c, cx)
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
                    // page.tsx:938-947: `role="alert"`.
                    hit(format!("plugin-option-error-{id}"))
                        .a11y_message(Message::Alert, Live::Assertive, e.clone())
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
///
/// Its name is the option's label (the `title ?? name` line beside it,
/// page.tsx:955), as the checkbox's and the select's: the TS field has no
/// `<label>`, so a browser names the text one by its "(default)"
/// placeholder and the number one by nothing.
fn option_field(
    selector: &str,
    label: &str,
    input: Option<Entity<InputState>>,
    c: &Colors,
    cx: &mut Context<PluginsScreen>,
) -> AnyElement {
    let focus = input.as_ref().map(|i| i.read(cx).focus_handle(cx));
    // Tab's focus scrolls the field's frame into the page's body (U22k2d1).
    scroll::field(
        tag(selector)
            .flex()
            .flex_none()
            .items_center()
            .w(px(160.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            // `px-2 py-1` around a `text-[11px]` line on the page's 1.5:
            // 26.5 px (U21p13n).
            .px(px(8.))
            .py(px(4.))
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
                        TextBox::PX11
                            .mono()
                            .bare(Input::new(&s).aria_label(label.to_owned())),
                    ),
                )
            }),
    )
    .into_any_element()
}

fn set_field(p: &mut PluginsPage, field: Field, text: &str) {
    match field {
        Field::Ref => p.set_draft(text),
        Field::Source => p.set_marketplace_source(text),
        Field::Search => p.set_query(text),
        Field::MarketName => p.set_market_name(text),
        Field::MarketRef => p.set_market_ref(text),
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
        .when(enabled, |d| d.hover(|d| d.opacity(0.9)))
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
/// `label` is the field's name where the TS gives it one (a `title`);
/// without one the `Input` is named by its placeholder, as a browser names
/// an `<input>` that has nothing else.
fn field_box(
    selector: &str,
    input: Option<&Entity<InputState>>,
    label: Option<&'static str>,
    c: &Colors,
) -> Div {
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
            // Its `text-xs` line (U21p13n).
            d.child(
                div().flex_1().min_w_0().child(
                    TextBox::XS
                        .mono()
                        .bare(Input::new(&s).when_some(label, |i, label| i.aria_label(label))),
                ),
            )
        })
}

/// A row's selector part.
fn key(s: &str) -> String {
    s.to_owned()
}

/// A row head's name: the `<button>`'s text (page.tsx:876-934), its flex
/// children joined by a space as a browser joins them: the title, the
/// version badge, the source line, the org badge, the scopes' badges and
/// "configured but not installed".
pub fn head_name(row: &Row, state: &types::PluginRowState) -> String {
    let mut parts = vec![row.title().to_owned()];
    parts.extend(row.version_badge());
    parts.extend(row.source_line().map(str::to_owned));
    if let Some(badge) = &state.org_badge {
        parts.push(badge.label.to_owned());
    }
    parts.extend(state.enabled_badges.iter().map(|s| s.label().to_owned()));
    if row.installed.is_none() && state.effective_on {
        parts.push("configured but not installed".into());
    }
    parts.join(" ")
}

// ---- the page -----------------------------------------------------------------

impl Render for PluginsScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.ensure_options(window, cx);
        self.ensure_market_select(cx);
        self.ensure_confirm(window, cx);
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
            .child(self.available_section(p, &c, window, cx))
            .children(load_errors(p, &c))
            .child(self.installed_section(p, &rows, &c, cx))
            .children(self.marketplaces_section(p, &c, cx));
        // A control or field Tab focuses is scrolled into view (U22k2d1),
        // as a browser does in the TS's `overflow-y-auto` body
        // (page.tsx:222).
        let body_scroll = scroll::area_handle("plugins-body-scroll", window, cx);
        let body = div()
            .id("plugins-body")
            .debug_selector(|| "plugins-body".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&body_scroll)
            .child(inner);
        let confirm = self.confirm(cx);
        root.child(header).child(tabs).child(body).children(confirm)
    }
}

/// `SettingsInvalidBanner` (page.tsx:696): `role="alert"` (:708), named by
/// its text.
fn settings_invalid(scope: Scope, path: &str, reason: &str) -> A11yExtra<Stateful<Div>> {
    hit("plugin-settings-invalid")
        .a11y_message(
            Message::Alert,
            Live::Assertive,
            format!(
                "{} {path} {}",
                types::settings_invalid_title(scope),
                types::settings_invalid_body(reason)
            ),
        )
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
                    // page.tsx:133-135: `<Link href="/">`.
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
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
                        .child(selectable_line("plugins-error-text", e)),
                )
            })
            .when_some(p.installed_error.clone(), |d, e| {
                d.child(
                    tag("plugins-installed-error")
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("amber-400")))
                        .child(selectable_line(
                            "plugins-installed-error-text",
                            format!("live status: {e}"),
                        )),
                )
            })
            .when_some(p.managed_not_read.clone(), |d, why| {
                d.child(
                    tag("plugins-managed-not-read")
                        .id("plugins-managed-not-read")
                        .min_w_0()
                        .truncate()
                        .text_color(h(step("amber-400")))
                        .tooltip(tooltip(why.clone()))
                        .child(selectable_line("plugins-managed-not-read-text", why)),
                )
            })
            .child(div().flex_1())
            .child(
                outline_button("plugins-refresh", "Refresh", c, 12.)
                    // page.tsx:145-150.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh, cx)))
                    .a11y(),
            )
            .child(
                accent_button("plugins-reload", can_reload, c)
                    .px(px(8.))
                    .py(px(2.))
                    .tooltip(tooltip(p.reload_title()))
                    .child(icon("Power", 12., h(step("white"))))
                    .child("Reload")
                    // page.tsx:151-158: its text and its `title`; `disabled`
                    // without a session.
                    .aria_description(p.reload_title())
                    .clickable_or_disabled(
                        !can_reload,
                        Role::Button,
                        "Reload",
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::reload, cx)),
                    ),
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
                    .when(!p.scope_available(s), |d| d.opacity(0.5))
                    .when(on, |d| d.bg(h(c.panel_2)))
                    .when(!on, |d| {
                        d.bg(h(c.panel))
                            .text_color(muted)
                            .hover(move |d| d.text_color(fg))
                    })
                    .when_some(title, |d, t| {
                        d.aria_description(t.clone()).tooltip(tooltip(t))
                    })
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
                    // page.tsx:166-184: a `<button>` named by its text (the
                    // label and the count), described by its `title`.
                    .pressable(Role::Button, format!("{} {total}", s.label()), c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| this.act(|p| p.set_scope(s), cx)))
                    .a11y(),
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
        let install_label = if p.submitting {
            "Sending\u{2026}"
        } else {
            "Install"
        };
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
                // page.tsx:359-365: no name but its placeholder. (Tab's
                // focus scrolls a field's frame into view, U22k2d1.)
                scroll::field(
                    field_box("plugin-install-input", reference, None, c)
                        .flex_1()
                        .min_w(px(280.)),
                ),
            )
            .child(
                div()
                    .id("plugin-install-source-box")
                    .flex_1()
                    .min_w(px(220.))
                    .tooltip(tooltip(SOURCE_TITLE))
                    // page.tsx:366-374: named by its `title`.
                    .child(scroll::field(field_box(
                        "plugin-install-marketplace-source",
                        source,
                        Some(SOURCE_TITLE),
                        c,
                    ))),
            )
            .child(
                accent_button("plugin-install-submit", can, c)
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .tooltip(tooltip(p.install_title()))
                    .child(icon("Download", 12., h(step("white"))))
                    .child(install_label)
                    // page.tsx:375-382: its text and its `title`; `disabled`
                    // without a session, a ref, or while sending.
                    .aria_description(p.install_title())
                    .clickable_or_disabled(
                        !can,
                        Role::Button,
                        install_label,
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::submit_install, cx)),
                    ),
            )
            .child(
                outline_button("plugin-install-refresh", "Refresh", c, 12.)
                    .py(px(4.))
                    .tooltip(tooltip("Refresh the installed list"))
                    // page.tsx:383-390: its text and its `title`.
                    .aria_description("Refresh the installed list")
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh, cx)))
                    .a11y(),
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
                    // page.tsx:434-437: the `<details>`' `<summary>`, which
                    // says whether the hints show.
                    .pressable(Role::Button, "What can I install?", c.accent)
                    .disclosure(p.help_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| {
                                p.toggle_help();
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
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

    /// `AvailableSection` (page.tsx:496).
    fn available_section(
        &self,
        p: &PluginsPage,
        c: &Colors,
        window: &mut Window,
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
                    // page.tsx:507-513: its text and its `title`.
                    .aria_description("Re-read marketplace manifests from disk")
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::refresh_available, cx)),
                    )
                    .a11y(),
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
            .child(scroll::field(
                // page.tsx:517-524. (Tab's focus scrolls the box into view,
                // U22k2d1.)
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
                        // The box's `pl-7 pr-2`, its `text-xs` line (U21p13n).
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(TextBox::XS.bare(Input::new(&s))),
                        )
                    }),
            ))
            .child(
                chip(
                    "plugin-category-all".into(),
                    "all".into(),
                    p.category.is_none(),
                )
                // page.tsx:526-534.
                .pressable(Role::Button, "all", c.accent)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |p| {
                            p.pick_category(None);
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .a11y(),
            );
        for cat in p.categories() {
            let on = p.category.as_deref() == Some(cat.as_str());
            let pick = cat.clone();
            let name = cat.clone();
            filters = filters.child(
                chip(format!("plugin-category-{cat}"), cat, on)
                    // page.tsx:536-545.
                    .pressable(Role::Button, name, c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let pick = pick.clone();
                        this.act(
                            move |p| {
                                p.pick_category(Some(&pick));
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            );
        }
        let installed = p.installed_refs();
        let filtered = p.filtered();
        let body = if let Some(err) = p.available_error.as_deref()
            && !p.available_loading
        {
            let msg = types::available_error_text(err);
            let red3 = h(step("red-300"));
            hit("plugins-available-error")
                .a11y_message(Message::Alert, Live::Assertive, msg.clone())
                .px(px(16.))
                .py(px(32.))
                .flex()
                .items_start()
                .justify_center()
                .gap(px(6.))
                .text_size(px(14.))
                .text_color(red3)
                .child(
                    div()
                        .flex_none()
                        .mt(px(2.))
                        .child(icon("AlertTriangle", 16., red3)),
                )
                .child(msg)
                .into_any_element()
        } else if p.available.is_empty() && !p.available_loading {
            tag("plugin-catalog-empty")
                .px(px(16.))
                .py(px(32.))
                .flex()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child("No marketplaces cached yet. Add one in the Marketplaces section below, then refresh.")
                .into_any_element()
        } else if filtered.is_empty() && !p.available_loading {
            tag("plugins-available-no-match")
                .px(px(16.))
                .py(px(32.))
                .flex()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child(types::available_no_match_text(
                    &p.query,
                    p.category.as_deref(),
                ))
                .into_any_element()
        } else {
            // `max-h-[480px] overflow-y-auto` (page.tsx:616): a row's
            // button Tab focuses is scrolled into the list, then the list
            // into the page (U22k2d1). The handle lives while the list is
            // drawn.
            let list_scroll = scroll::area_handle("plugin-catalog-list-scroll", window, cx);
            let mut list = div()
                .id("plugin-catalog-list")
                .debug_selector(|| "plugin-catalog-list".into())
                .flex()
                .flex_col()
                .max_h(px(480.))
                .overflow_y_scroll()
                .scroll_focus_into_view(&list_scroll);
            for (i, e) in filtered.into_iter().enumerate() {
                let here = installed.contains(&e.install_ref());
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
            let name = url.clone();
            line = line.child(
                hit(format!("plugin-catalog-homepage-{k}"))
                    .cursor_pointer()
                    .tooltip(tooltip(url))
                    .child(icon("ExternalLink", 12., muted))
                    // page.tsx:594-602: an icon `<a>`, named by its `title`
                    // (the URL).
                    .pressable(Role::Link, name, c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let open = open.clone();
                        this.act(move |p| p.open_homepage(&open), cx)
                    }))
                    .a11y(),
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
                            // `line-clamp-2` (plugins/page.tsx:606): "…" ends
                            // the second line when there is more (Chromium's
                            // last line).
                            .child(clamped_text(desc, 2)),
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
            let label = if sending {
                "Sending\u{2026}"
            } else {
                "Install"
            };
            accent_button(&format!("plugin-catalog-install-{k}"), enabled, c)
                .px(px(8.))
                .py(px(4.))
                .text_size(px(11.))
                .tooltip(tooltip(p.catalog_install_title(&r)))
                .child(icon("Download", 12., h(step("white"))))
                .child(label)
                // page.tsx:619-631: its text and its `title`; `disabled`
                // without a session or while sending.
                .aria_description(p.catalog_install_title(&r))
                .clickable_or_disabled(
                    !enabled,
                    Role::Button,
                    label,
                    c.foreground,
                    cx.listener(move |this, _, _, cx| {
                        let send = send.clone();
                        this.act(move |p| p.install_from_catalog(&send), cx)
                    }),
                )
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
                // page.tsx:228-237: `role="alert"`.
                hit("plugin-toggle-error")
                    .a11y_message(Message::Alert, Live::Assertive, e.clone())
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

    /// `PluginRow` (page.tsx:834).
    fn plugin_row(&self, p: &PluginsPage, row: &Row, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let k = key(&row.id);
        let open = p.open.contains(&row.id);
        let rs = p.row_state(row);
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
        if let Some(badge) = &rs.org_badge {
            // CC 2.1.335 — sky for Required, amber (not red) for Disabled.
            let (border, bg, fg, ic) = if badge.decision {
                (
                    a(step("sky-500"), 30.),
                    a(step("sky-500"), 10.),
                    h(step("sky-200")),
                    "ShieldCheck",
                )
            } else {
                (
                    a(step("amber-500"), 30.),
                    a(step("amber-500"), 10.),
                    h(step("amber-200")),
                    "ShieldAlert",
                )
            };
            button = button.child(
                hit(format!("plugin-org-badge-{k}"))
                    .ml(px(8.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .text_color(fg)
                    .tooltip(tooltip(badge.title))
                    .child(icon(ic, 12., fg))
                    .child(badge.label),
            );
        }
        if !rs.enabled_badges.is_empty() {
            let mut badges = div().ml(px(8.)).flex().gap(px(4.));
            for s in &rs.enabled_badges {
                badges = badges.child(
                    emerald(tag(format!("plugin-scope-badge-{k}-{}", s.as_str()))).child(s.label()),
                );
            }
            button = button.child(badges);
        }
        if row.installed.is_none() && rs.effective_on {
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
        let head_name = head_name(row, &rs);
        let toggle_label = rs.toggle_label();
        let toggle_el = hit(format!("plugin-toggle-{k}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .when(!rs.toggle_disabled, |d| d.cursor_pointer())
            .when(rs.toggle_disabled, |d| d.opacity(0.6).cursor_not_allowed())
            .when_some(rs.org_badge.as_ref(), |d, badge| {
                d.tooltip(tooltip(badge.title))
                    .aria_description(badge.label)
            })
            .child(checkbox(rs.checked, c))
            .child(toggle_label)
            .toggle(rs.checked)
            // `<input type="checkbox" disabled={rowState.toggleDisabled}>`
            // (page.tsx:942-949): out of the Tab order while disabled.
            .clickable_or_disabled(
                rs.toggle_disabled,
                Role::CheckBox,
                toggle_label,
                c.accent,
                cx.listener(move |this, _, _, cx| {
                    let id = toggle_id.clone();
                    this.act(move |p| p.toggle(&id), cx)
                }),
            );
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .child(
                button
                    // page.tsx:876-934: a `<button>` named by its text; the
                    // TS gives it no `aria-expanded`.
                    .pressable(Role::Button, head_name, c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = open_id.clone();
                        this.act(
                            move |p| {
                                p.toggle_open(&id);
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            )
            .child(toggle_el);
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

// ---- the Marketplaces section (U13p2) -------------------------------------------

/// A section's small title (`text-[10px] uppercase tracking-wide`).
fn small_title(text: &str, c: &Colors) -> Div {
    div()
        .mb(px(4.))
        .text_size(px(10.))
        .text_color(h(c.muted))
        .child(tracked(text.to_uppercase(), TRACKING_WIDE))
}

/// A small badge of a source row (`rounded px-1 text-[9px] uppercase`).
fn source_badge(selector: String, text: &str, bg: Hsla, fg: Hsla) -> Div {
    tag(selector)
        .flex_none()
        .rounded(px(4.))
        .bg(bg)
        .px(px(4.))
        .text_size(px(9.))
        .text_color(fg)
        .child(tracked(text.to_uppercase(), TRACKING_WIDE))
}

/// `SourceRow` (page.tsx:1091): the label, the kind, and the legacy,
/// headers and helper marks. `row` is the row's selector.
fn source_row(row: &str, view: &SourceView, c: &Colors) -> Div {
    let muted = h(c.muted);
    div()
        .flex()
        .min_w_0()
        .flex_1()
        .items_center()
        .gap(px(6.))
        .child(
            tag(format!("{row}-label"))
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .child(view.shown_label().to_owned()),
        )
        .child(source_badge(
            format!("{row}-kind"),
            &view.kind,
            h(c.panel),
            muted,
        ))
        .when(view.legacy, |d| {
            d.child(source_badge(
                format!("{row}-legacy"),
                marketplaces::LEGACY_BADGE,
                a(step("amber-500"), 15.),
                h(step("amber-400")),
            ))
        })
        .when_some(view.headers_mark(), |d, mark| {
            d.child(
                hit(format!("{row}-headers"))
                    .flex_none()
                    .text_size(px(9.))
                    .text_color(muted)
                    .tooltip(tooltip(view.headers_title()))
                    .child(mark),
            )
        })
        .when(view.has_headers_helper, |d| {
            d.child(
                hit(format!("{row}-helper"))
                    .flex_none()
                    .text_size(px(9.))
                    .text_color(muted)
                    .tooltip(tooltip(marketplaces::HELPER_TITLE))
                    .child(marketplaces::HELPER_MARK),
            )
        })
}

/// A list row's frame (`rounded-md border bg-[var(--panel-2)]/40 px-2
/// py-1`).
fn market_row(selector: String, c: &Colors) -> Div {
    tag(selector)
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel_2, 40.))
        .px(px(8.))
        .py(px(4.))
}

/// A row's Remove (`rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)]
/// hover:text-red-400 disabled:opacity-40`, the X at 12 px), before its role
/// and its click (the call site makes it the pressable, where the ratchet reads it).
fn remove_button(selector: String, enabled: bool, c: &Colors) -> Stateful<Div> {
    let panel = h(c.panel);
    let red = h(step("red-400"));
    let mark = match icons::icon("X") {
        // No colour of its own: the button's, so the hover's red reaches it.
        Some(i) => Icon::new(i).size(px(12.)).into_any_element(),
        None => div().size(px(12.)).into_any_element(),
    };
    hit(selector)
        .flex_none()
        .rounded(px(4.))
        .p(px(2.))
        .text_color(h(c.muted))
        .when(enabled, |d| d.hover(move |d| d.bg(panel).text_color(red)))
        .when(!enabled, |d| d.opacity(0.4))
        .tooltip(tooltip(marketplaces::REMOVE_TITLE))
        .child(mark)
}

/// A 10 px amber line under the lists (`mt-1`).
fn market_warning(selector: impl Into<String>, text: String) -> Div {
    amber_line(&selector.into(), text, 10.).mt(px(4.))
}

impl PluginsScreen {
    /// `MarketplacesSection` (page.tsx:1031): nothing while the active
    /// scope isn't listed.
    fn marketplaces_section(
        &self,
        p: &PluginsPage,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        p.markets()?;
        let muted = h(c.muted);
        Some(
            tag("plugin-marketplaces")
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
                        .child(icon("ShieldCheck", 16., h(c.accent)))
                        .child(marketplaces::HEADING),
                )
                .child(
                    div()
                        .mb(px(12.))
                        .text_size(px(11.))
                        .text_color(muted)
                        .child(marketplaces::INTRO),
                )
                .child(self.extra_list(p, c, cx))
                .child(self.policy_list(p, Policy::Strict, c, cx))
                .child(self.policy_list(p, Policy::Blocked, c, cx))
                .child(
                    tag("marketplace-policy-note")
                        .mt(px(8.))
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(marketplaces::POLICY_NOTE),
                ),
        )
    }

    /// `ExtraList` (page.tsx:1276): the named rows, then the add form or
    /// the legacy line, the two lint lines and the trust note.
    fn extra_list(&self, p: &PluginsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let can_remove = !p.is_removing_extra();
        let mut list = div().flex().flex_col().gap(px(4.));
        for (i, m) in p.extra_marketplaces().into_iter().enumerate() {
            let row = format!("marketplace-extra-{i}");
            let name = m.name.clone();
            list = list.child(
                market_row(row.clone(), c)
                    .child(
                        tag(format!("{row}-name"))
                            .flex_none()
                            .font_family(fonts::MONO)
                            .text_size(px(11.))
                            .text_color(h(c.accent))
                            .child(m.name.clone()),
                    )
                    .child(source_row(&row, &m.source, c))
                    .child(
                        remove_button(format!("marketplace-remove-{i}"), can_remove, c)
                            .clickable_or_disabled(
                                !can_remove,
                                Role::Button,
                                marketplaces::REMOVE_TITLE,
                                c.accent,
                                cx.listener(move |this, _, _, cx| {
                                    let name = name.clone();
                                    this.act(move |p| p.remove_extra_marketplace(&name), cx)
                                }),
                            ),
                    ),
            );
        }
        let form = if p.legacy_extra() {
            market_warning("marketplace-legacy", marketplaces::LEGACY_LINE.into())
        } else {
            self.market_form(p, c, cx)
        };
        div()
            .mt(px(12.))
            .child(small_title(marketplaces::EXTRA_TITLE, c))
            .child(list)
            .child(form)
            .when_some(p.market_name_lint(), |d, w| {
                d.child(market_warning("marketplace-name-warning", w))
            })
            .when_some(p.market_ref_warning(), |d, w| {
                d.child(market_warning("marketplace-ref-warning", w))
            })
            .when(p.market_trust_note(), |d| {
                d.child(
                    trust_note(
                        "marketplace-trust-note",
                        types::MARKETPLACE_TRUST_NOTE,
                        false,
                        true,
                        c,
                    )
                    .mt(px(4.)),
                )
            })
    }

    /// The add form (page.tsx:1191-1231): the name, the github / url
    /// select, the source and Add.
    fn market_form(&self, p: &PluginsPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let can = p.can_add_market();
        let invalid = p.market_name_lint().is_some();
        let (name, reference) = match &self.inputs {
            Some(i) => (Some(&i.market_name), Some(&i.market_ref)),
            None => (None, None),
        };
        let select = self.market_select.as_ref().map(|s| {
            s.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
                this.market_select_answer(answer, cx)
            })
        });
        div()
            .mt(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .child(
                // page.tsx:1199-1206: no name but its placeholder, and
                // `aria-invalid={!!nameLint}`. The text input's node is
                // gpui-base's own and takes no such property, so the field's
                // box carries it, as a Group while the lint speaks and as
                // nothing otherwise.
                // (Tab's focus scrolls a field's frame into view, U22k2d1.)
                scroll::field(
                    field_box("marketplace-name-input", name, None, c)
                        .id("marketplace-name-input")
                        .h(px(MARKET_ROW_HEIGHT))
                        .flex_none()
                        .w(px(112.))
                        .when(invalid, |d| d.role(Role::Group))
                        .a11y_invalid(invalid.then_some(Invalid::True)),
                ),
            )
            .child(div().flex_none().children(select))
            .child(
                // page.tsx:1215-1221: no name but its placeholder.
                scroll::field(
                    field_box("marketplace-source-input", reference, None, c)
                        .h(px(MARKET_ROW_HEIGHT))
                        .flex_1()
                        .min_w_0(),
                ),
            )
            .child(
                // `p-1` around its 12 px Plus: 20 px wide, stretched to the
                // row's height.
                accent_button("marketplace-add-button", can, c)
                    .justify_center()
                    .w(px(20.))
                    .h(px(MARKET_ROW_HEIGHT))
                    .tooltip(tooltip(marketplaces::ADD_TITLE))
                    .child(icon("Plus", 12., h(step("white"))))
                    // page.tsx:1222-1230: an icon button named by its
                    // `title`; `disabled` leaves the Tab order.
                    .clickable_or_disabled(
                        !can,
                        Role::Button,
                        marketplaces::ADD_TITLE,
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(PluginsPage::submit_marketplace, cx)),
                    ),
            )
    }

    /// `PolicyList` (page.tsx:1265): the rows or "None.", and the list's
    /// error.
    fn policy_list(
        &self,
        p: &PluginsPage,
        list: Policy,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let entries = p.policy_marketplaces(list);
        let key = list.as_str();
        let can_remove = !p.is_removing_policy(list);
        let body = if entries.is_empty() {
            tag(format!("marketplace-policy-{key}-none"))
                .text_size(px(10.))
                .italic()
                .text_color(h(c.muted))
                .child(marketplaces::NONE)
        } else {
            let mut rows = div().flex().flex_col().gap(px(4.));
            for (i, e) in entries.iter().enumerate() {
                let row = format!("marketplace-policy-{key}-{i}");
                rows = rows.child(
                    market_row(row.clone(), c)
                        .child(source_row(&row, e, c))
                        .child(
                            remove_button(
                                format!("marketplace-policy-remove-{key}-{i}"),
                                can_remove,
                                c,
                            )
                            .clickable_or_disabled(
                                !can_remove,
                                Role::Button,
                                marketplaces::REMOVE_TITLE,
                                c.accent,
                                cx.listener(move |this, _, _, cx| {
                                    this.act(move |p| p.remove_policy_marketplace(list, i), cx)
                                }),
                            ),
                        ),
                );
            }
            rows
        };
        tag(format!("marketplace-policy-{key}"))
            .mt(px(12.))
            .child(small_title(list.title(), c))
            .child(body)
            .when_some(p.policy_error(list).map(str::to_owned), |d, e| {
                d.child(market_warning(format!("marketplace-policy-error-{key}"), e))
            })
    }
}
