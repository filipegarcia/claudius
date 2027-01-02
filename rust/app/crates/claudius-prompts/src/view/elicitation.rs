//! The MCP elicitation card on screen (`McpElicitationPrompt.tsx`): the
//! schema-driven form, or the sign-in link. One view per request.

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll};
use claudius_select::{self as select, Answer, PageSelect};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::style::{
    Colors, Look, PANEL_RADIUS, TEXT_SM_LINE, a, backdrop, button, caps, clickable, h, icon,
    icon_button, inner_radius, panel, pill, step, tint, white,
};
use crate::elicitation::{
    ElicitationCard, ElicitationDecision, ElicitationForm, ElicitationStep, Field, FieldKind,
    FieldValue,
};

/// What the card asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum ElicitationEvent {
    Resolve(ElicitationDecision),
    /// Open this link (the overlay opens it through the platform).
    Open(String),
}

pub struct ElicitationView {
    pub(crate) card: ElicitationCard,
    pub(crate) form: ElicitationForm,
    colors: Colors,
    /// The text fields' inputs by field key (made on the first render).
    inputs: Vec<(String, Entity<InputState>)>,
    /// The enum fields' selects by field key (synced on each render).
    selects: Vec<(String, Option<PageSelect>)>,
    /// The enum field whose select list is open.
    select_open: Option<String>,
    body_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ElicitationEvent> for ElicitationView {}

impl ElicitationView {
    pub fn new(card: ElicitationCard, colors: Colors) -> Self {
        let form = ElicitationForm::new(&card);
        ElicitationView {
            card,
            form,
            colors,
            inputs: Vec::new(),
            selects: Vec::new(),
            select_open: None,
            body_scroll: ScrollHandle::new(),
            _subs: Vec::new(),
        }
    }

    pub fn card(&self) -> &ElicitationCard {
        &self.card
    }

    pub fn form(&self) -> &ElicitationForm {
        &self.form
    }

    /// A text field's input, once drawn.
    pub fn input(&self, key: &str) -> Option<Entity<InputState>> {
        self.inputs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, i)| i.clone())
    }

    /// The text fields' inputs drawn so far.
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.inputs.iter().map(|(_, i)| i)
    }

    /// An enum field's select, once drawn.
    pub fn select(&self, key: &str) -> Option<&PageSelect> {
        self.selects
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, s)| s.as_ref())
    }

    /// The enum field whose select list is open, if any.
    pub fn select_open(&self) -> Option<&str> {
        self.select_open.as_deref()
    }

    pub fn set_colors(&mut self, colors: Colors) {
        self.colors = colors;
    }

    pub fn refresh(&mut self, card: ElicitationCard, cx: &mut Context<Self>) {
        if card != self.card {
            self.card = card;
            cx.notify();
        }
    }

    pub fn set(&mut self, key: &str, value: FieldValue, cx: &mut Context<Self>) {
        self.form.set(key, value);
        cx.notify();
    }

    fn step(&mut self, step: ElicitationStep, cx: &mut Context<Self>) {
        match step {
            ElicitationStep::Resolve(d) => cx.emit(ElicitationEvent::Resolve(d)),
            ElicitationStep::OpenAndWait(url) => cx.emit(ElicitationEvent::Open(url)),
            ElicitationStep::OpenAndAccept(url) => {
                cx.emit(ElicitationEvent::Open(url));
                cx.emit(ElicitationEvent::Resolve(ElicitationDecision::Accept(None)));
            }
            ElicitationStep::Stay => {}
        }
        cx.notify();
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let step = self.form.submit(&self.card);
        self.step(step, cx);
    }

    pub fn open_link(&mut self, cx: &mut Context<Self>) {
        let step = self.form.open_link(&self.card);
        self.step(step, cx);
    }

    pub fn resolve(&mut self, d: ElicitationDecision, cx: &mut Context<Self>) {
        cx.emit(ElicitationEvent::Resolve(d));
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inputs.is_empty() {
            return;
        }
        let text_fields: Vec<Field> = self
            .card
            .fields
            .iter()
            .filter(|f| matches!(f.kind, FieldKind::String { .. } | FieldKind::Number { .. }))
            .cloned()
            .collect();
        for f in text_fields {
            let start = match self.form.value(&f.key) {
                Some(FieldValue::Text(t)) => t.clone(),
                _ => String::new(),
            };
            let input = cx.new(|cx| InputState::new(window, cx).default_value(start));
            let key = f.key.clone();
            let sub = cx.subscribe(
                &input,
                move |this: &mut Self, input, e: &InputEvent, cx| match e {
                    InputEvent::Change => {
                        let v = input.read(cx).value().to_string();
                        this.set(&key, FieldValue::Text(v), cx);
                    }
                    InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    _ => {}
                },
            );
            self._subs.push(sub);
            self.inputs.push((f.key.clone(), input));
        }
    }

    fn sync_selects(&mut self, cx: &mut Context<Self>) {
        let enum_keys: Vec<String> = self
            .card
            .fields
            .iter()
            .filter(|f| matches!(f.kind, FieldKind::Enum { .. }))
            .map(|f| f.key.clone())
            .collect();
        self.selects.retain(|(k, _)| enum_keys.contains(k));
        if let Some(open) = &self.select_open
            && !enum_keys.contains(open)
        {
            self.select_open = None;
        }
        let look = select::Look {
            text_size: 14.,
            focus_accent: true,
            ..select::Look::default()
        };
        for f in &self.card.fields {
            let FieldKind::Enum { options, .. } = &f.kind else {
                continue;
            };
            let cur = match self.form.value(&f.key) {
                Some(FieldValue::Text(t)) => t.as_str(),
                _ => "",
            };
            let selected = if cur.is_empty() {
                Some(0)
            } else {
                options.iter().position(|o| o.value == cur).map(|i| i + 1)
            };
            let labels = std::iter::once("Choose\u{2026}".to_owned())
                .chain(options.iter().map(|o| o.label.clone()));
            let spec = select::Spec::new(
                select::Ids::new(format!("mcp-elicitation-field-{}", f.key))
                    .options(format!("mcp-elicitation-option-{}", f.key)),
                labels,
                selected,
            )
            .keys((0..=options.len()).map(|i| i.to_string()))
            .label(f.label.clone())
            .open(self.select_open.as_deref() == Some(f.key.as_str()))
            .look(look);
            let slot = match self.selects.iter_mut().find(|(k, _)| k == &f.key) {
                Some((_, slot)) => slot,
                None => {
                    self.selects.push((f.key.clone(), None));
                    &mut self.selects.last_mut().expect("just pushed").1
                }
            };
            select::sync(slot, Some(spec), cx);
        }
    }

    fn select_answer(&mut self, key: &str, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.select_open = Some(key.to_owned()),
            Answer::Close => {
                if self.select_open.as_deref() == Some(key) {
                    self.select_open = None;
                }
            }
            Answer::Pick(i) => {
                if self.select_open.as_deref() == Some(key) {
                    self.select_open = None;
                }
                let value = if i == 0 {
                    Some(String::new())
                } else {
                    self.card
                        .fields
                        .iter()
                        .find(|f| f.key == key)
                        .and_then(|f| f.options().get(i - 1))
                        .map(|o| o.value.clone())
                };
                if let Some(v) = value {
                    self.set(key, FieldValue::Text(v), cx);
                    return;
                }
            }
            Answer::Submit => {}
        }
        cx.notify();
    }

    fn label(&self, f: &Field) -> Div {
        div()
            .mb(px(4.))
            .flex()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(f.label.clone())
            .when(f.required, |d| {
                d.child(div().ml(px(2.)).text_color(h(step("red-400"))).child("*"))
            })
    }

    fn tick(on: bool, round: bool, c: &Colors) -> Div {
        div()
            .size(px(14.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .map(|d| {
                if round {
                    d.rounded_full()
                } else {
                    d.rounded(px(3.))
                }
            })
            .border_color(if on { h(c.accent) } else { h(c.border) })
            .when(on, |d| d.bg(h(c.accent)))
            .children(on.then(|| icon("Check", 10., white())).flatten())
    }

    fn field(&self, f: &Field, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let error = self.form.error(&f.key).map(str::to_owned);
        let help = f.description.clone().map(|d| {
            div()
                .mt(px(4.))
                .text_size(px(11.))
                .text_color(h(c.muted))
                .child(d)
        });
        let err = error.clone().map(|e| {
            let key = f.key.clone();
            div()
                .debug_selector(move || format!("mcp-elicitation-error-{key}"))
                .mt(px(4.))
                .text_size(px(11.))
                .text_color(h(step("red-400")))
                .child(e)
        });
        let key = f.key.clone();
        let body: AnyElement = match &f.kind {
            FieldKind::Boolean { .. } => {
                let on = matches!(self.form.value(&key), Some(FieldValue::Bool(true)));
                let k = key.clone();
                clickable(format!("mcp-elicitation-field-{key}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(14.))
                    .child(Self::tick(on, false, &c))
                    .child(div().font_weight(FontWeight::MEDIUM).child(f.label.clone()))
                    .pressable(Role::CheckBox, f.label.clone(), c.accent)
                    .toggle(on)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set(&k, FieldValue::Bool(!on), cx)),
                    )
                    .a11y()
                    .into_any_element()
            }
            FieldKind::MultiEnum { options, .. } => {
                let picked = match self.form.value(&key) {
                    Some(FieldValue::Multi(p)) => p.clone(),
                    _ => Vec::new(),
                };
                let mut list = div().flex().flex_col().gap(px(4.));
                for (i, o) in options.iter().enumerate() {
                    let on = picked.contains(&o.value);
                    let (k, v) = (key.clone(), o.value.clone());
                    list = list.child(
                        clickable(format!("mcp-elicitation-option-{key}-{i}"))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .pressable(Role::CheckBox, o.label.clone(), c.accent)
                            .toggle(on)
                            .child(Self::tick(on, false, &c))
                            .child(o.label.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.form.toggle_multi(&k, &v, !on);
                                cx.notify();
                            }))
                            .a11y(),
                    );
                }
                // `<fieldset><legend>`.
                let k = key.clone();
                div()
                    .id(gpui_kit::ElementId::Name(
                        format!("mcp-elicitation-group-{key}").into(),
                    ))
                    .debug_selector(move || format!("mcp-elicitation-group-{k}"))
                    .role(Role::Group)
                    .aria_label(f.label.clone())
                    .child(self.label(f))
                    .child(list)
                    .a11y()
                    .into_any_element()
            }
            FieldKind::Enum { .. } => {
                let k = key.clone();
                let select = self.select(&key).map(|s| {
                    s.render(c.theme, cx, move |this: &mut Self, a, _, cx| {
                        this.select_answer(&k, a, cx)
                    })
                });
                div()
                    .child(self.label(f))
                    .children(select)
                    .into_any_element()
            }
            FieldKind::String { .. } | FieldKind::Number { .. } => {
                let input = self.input(&key);
                let focused = input
                    .as_ref()
                    .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
                let border = if error.is_some() {
                    a(step("red-500"), 60.)
                } else if focused {
                    a(c.accent, 60.)
                } else {
                    h(c.border)
                };
                let k = key.clone();
                div()
                    .child(self.label(f))
                    // Tab scrolls it into the card (GF613).
                    .child(scroll::field(
                        div()
                            .debug_selector(move || format!("mcp-elicitation-field-{k}"))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(h(c.panel_2))
                            .children(input.map(|i| {
                                Input::new(&i)
                                    .aria_label(f.label.clone())
                                    .appearance(false)
                                    .px(px(8.))
                                    .py(px(4.))
                            })),
                    ))
                    .into_any_element()
            }
        };
        div()
            .child(body)
            .children(help)
            .children(err)
            .into_any_element()
    }
}

impl Render for ElicitationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.sync_selects(cx);
        let c = self.colors;
        let card = self.card.clone();
        let amber = tint(&c, "amber-300", "amber-700");

        // `flex items-center gap-2 text-[11px]` (McpElicitationPrompt.tsx:114):
        // the server's 19.5 px pill, the caps' 16.5 px line centered on it.
        let mut tags = div()
            .debug_selector(|| "mcp-elicitation-caps-row".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(caps("MCP server request", &c).debug_selector(|| "mcp-elicitation-caps".into()))
            .child(
                pill(
                    card.server_name.clone(),
                    h(c.accent),
                    a(c.accent, 30.),
                    a(c.accent, 10.),
                )
                .debug_selector(|| "mcp-elicitation-server".into()),
            );
        if let Some(q) = &card.queue_label {
            tags = tags.child(
                pill(q.clone(), h(c.foreground), h(c.border), h(c.panel_2))
                    .debug_selector(|| "mcp-elicitation-queue-count".into()),
            );
        }
        let header = div()
            .debug_selector(|| "mcp-elicitation-header".into())
            .flex()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .debug_selector(|| "mcp-elicitation-icon".into())
                    .mt(px(2.))
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .bg(a(c.accent, 15.))
                    .children(icon(
                        if card.is_url {
                            "KeyRound"
                        } else {
                            "ClipboardList"
                        },
                        14.,
                        h(c.accent),
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(tags)
                    .child(
                        div()
                            .debug_selector(|| "mcp-elicitation-heading".into())
                            .mt(px(2.))
                            .text_size(px(14.))
                            .line_height(px(TEXT_SM_LINE))
                            .font_weight(FontWeight::MEDIUM)
                            .child(card.heading.clone()),
                    )
                    .children(card.description.clone().map(|d| {
                        div()
                            .debug_selector(|| "mcp-elicitation-description".into())
                            .mt(px(4.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(h(c.muted))
                            .child(d)
                    })),
            );

        let mut body = div()
            .id("mcp-elicitation-body")
            .debug_selector(|| "mcp-elicitation-body".into())
            .max_h(window.viewport_size().height * 0.6)
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(12.));
        if let Some(m) = &card.message {
            body = body.child(
                div()
                    .debug_selector(|| "mcp-elicitation-message".into())
                    .text_size(px(14.))
                    .child(m.clone()),
            );
        }
        if card.is_url {
            body = body.child(match &card.url {
                Some(u) => div()
                    .mt(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        caps("Opens", &c)
                            .debug_selector(|| "mcp-elicitation-opens".into())
                            .text_size(px(10.)),
                    )
                    .child(
                        div()
                            .debug_selector(|| "mcp-elicitation-host".into())
                            .font_weight(FontWeight::MEDIUM)
                            .child(u.host.clone()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(h(c.muted))
                            .child(u.href.clone()),
                    ),
                None => div()
                    .debug_selector(|| "mcp-elicitation-unsafe-url".into())
                    .mt(px(12.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .text_color(amber)
                    .children(icon("TriangleAlert", 14., amber))
                    .child("This server sent a link that can\u{2019}t be opened safely (only http and https links are allowed)."),
            });
        } else if !card.fields.is_empty() {
            let mut list = div().mt(px(12.)).flex().flex_col().gap(px(12.));
            for f in &card.fields {
                list = list.child(self.field(f, window, cx));
            }
            body = body.child(list);
        }

        let primary =
            if card.is_url {
                if self.form.shows_done(&card) {
                    button(
                        "mcp-elicitation-done",
                        "I\u{2019}m done, continue",
                        Look::Primary,
                        false,
                        false,
                        &c,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.resolve(ElicitationDecision::Accept(None), cx)
                    }))
                } else {
                    // `disabled={!url}` (McpElicitationPrompt.tsx:207).
                    let disabled = card.url.is_none();
                    icon_button(
                        "mcp-elicitation-open",
                        "ExternalLink",
                        "Open link",
                        Look::Primary,
                        disabled,
                        &c,
                    )
                    .when(!disabled, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.open_link(cx)))
                    })
                }
            } else {
                button(
                    "mcp-elicitation-submit",
                    card.submit_label(),
                    Look::Primary,
                    false,
                    false,
                    &c,
                )
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
            };
        let footer =
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .border_t_1()
                .border_color(h(c.border))
                .bg(a(c.panel_2, 50.))
                // The card's last row: on its inner curve (U21c2y).
                .rounded_b(inner_radius(PANEL_RADIUS))
                .px(px(16.))
                .py(px(12.))
                .child(primary)
                .child(
                    div().ml_auto().child(
                        button(
                            "mcp-elicitation-decline",
                            "Decline",
                            Look::Danger,
                            false,
                            false,
                            &c,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve(ElicitationDecision::Decline, cx)
                        })),
                    ),
                );

        backdrop("mcp-elicitation-backdrop").child(
            panel(&c, 560.)
                .debug_selector(|| "mcp-elicitation-modal".into())
                .child(header)
                .child(body.scroll_focus_into_view(&self.body_scroll))
                .child(footer)
                .a11y_texts(),
        )
    }
}
