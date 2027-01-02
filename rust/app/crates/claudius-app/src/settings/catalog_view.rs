//! The SDK settings catalog sections (U29, page.tsx:787): one card per
//! catalog section, each field with its key, its "deprecated" tag, its
//! "overridden" / "default" badge, the SDK's description and its control
//! (`CatalogField`, page.tsx:1715). Booleans and enums pick from a row of
//! options; numbers, strings and lists edit in place and apply on Enter,
//! when they lose focus and with Save, as the page's other text fields do. `advisorModel`, `attribution`,
//! `autoCompactWindow`, `modelPicker` and `modelPricing` have their own
//! controls, as in the TS.

use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use claudius_settings::Scope;
use claudius_settings::advisor::{self, AdvisorOption};
use claudius_settings::auto_compact::{self, Parsed};
use claudius_settings::catalog::{
    self, AttributionState, BoolChoice, CatalogType, NumberEdit, SettingMeta,
};
use claudius_settings::model_picker::normalize_model_picker;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use serde_json::{Map, Value};

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll};

use super::{EditKind, SettingsScreen, TextBox, card_plain, section_title};
use crate::ui::{Colors, tooltip};

/// The subtitle every catalog section carries (page.tsx:791).
pub(crate) const CATALOG_SUBTITLE: &str = "Claude Code settings from the SDK. Blank / “Default” means the key is absent and Claude Code's built-in default applies.";

/// A Tailwind step at an alpha (`bg-amber-500/15`).
pub(crate) fn tint(step: &str, alpha: f32) -> Hsla {
    Hsla {
        a: alpha,
        ..Colors::step(step)
    }
}

/// The editor key of a catalog text field.
pub(super) fn editor_key(key: &str) -> String {
    format!("catalog:{key}")
}

/// What a catalog editor's Enter writes, by the field's key and text.
pub(super) enum CatalogCommit {
    /// `update({ [key]: value })`.
    Key(&'static str, Option<Value>),
    /// The text doesn't parse: nothing changes.
    Nothing,
}

/// The commit of a generic text field's Enter (`CatalogField`'s onChange).
pub(super) fn commit_for(meta: &'static SettingMeta, text: &str) -> CatalogCommit {
    match meta.ty {
        CatalogType::Number => match catalog::number_edit(text) {
            NumberEdit::Remove => CatalogCommit::Key(meta.key, None),
            NumberEdit::Set(v) => CatalogCommit::Key(meta.key, Some(v)),
            NumberEdit::Ignore => CatalogCommit::Nothing,
        },
        CatalogType::StringList => CatalogCommit::Key(meta.key, catalog::string_list_value(text)),
        CatalogType::String => CatalogCommit::Key(meta.key, catalog::string_value(text)),
        CatalogType::Boolean | CatalogType::Enum => CatalogCommit::Nothing,
    }
}

/// The text a generic text field starts with.
pub(super) fn text_of(meta: &SettingMeta, value: Option<&Value>) -> String {
    match meta.ty {
        CatalogType::Number => catalog::number_text(value),
        CatalogType::StringList => catalog::string_list_text(value),
        CatalogType::String => catalog::string_text(value),
        CatalogType::Boolean | CatalogType::Enum => String::new(),
    }
}

/// The placeholder a generic text field shows.
pub(super) fn placeholder_of(meta: &SettingMeta) -> &'static str {
    meta.placeholder.unwrap_or(match meta.ty {
        CatalogType::Number => "(default)",
        CatalogType::StringList => "a, b, c",
        _ => "(unset)",
    })
}

/// Whether the field draws a generic text editor.
pub(super) fn has_text_editor(meta: &SettingMeta) -> bool {
    !is_custom(meta.key)
        && matches!(
            meta.ty,
            CatalogType::Number | CatalogType::String | CatalogType::StringList
        )
}

/// The keys with their own control (page.tsx:1732).
fn is_custom(key: &str) -> bool {
    matches!(
        key,
        "advisorModel" | "modelPicker" | "modelPricing" | "attribution" | "autoCompactWindow"
    )
}

/// The field's header: its key, the deprecated / experimental tag, and
/// the badge.
fn field_head(key: &str, tag: Option<&'static str>, set: bool, c: &Colors) -> Div {
    let mut head = div().flex().items_center().gap(px(8.)).child(
        div()
            .font_family(claudius_gpui_theme::fonts::MONO)
            .text_size(px(12.))
            .child(SharedString::from(key.to_owned())),
    );
    if let Some(tag) = tag {
        head = head.child(
            div()
                .rounded(px(3.))
                .bg(tint("amber-500", 0.15))
                .px(px(6.))
                .py(px(2.))
                .text_size(px(9.))
                .text_color(Colors::step("amber-400"))
                .child(tracked(tag, TRACKING_WIDE)),
        );
    }
    let badge = if set { "OVERRIDDEN" } else { "DEFAULT" };
    let badge_selector = format!("catalog-badge-{key}");
    head.child(
        div()
            .debug_selector(move || badge_selector.clone())
            .ml_auto()
            .text_size(px(9.))
            .text_color(if set { c.accent } else { c.muted })
            .test_text(badge)
            .child(tracked(badge, TRACKING_WIDE)),
    )
}

/// The muted description under a field's header.
fn desc(text: impl Into<SharedString>, c: &Colors) -> impl IntoElement {
    let text = text.into();
    div()
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(c.muted)
        .test_text(text.clone())
        .child(text)
}

/// The bordered box around one field (`rounded-md border … p-2`).
fn field_box(key: &str, c: &Colors) -> Stateful<Div> {
    let id = format!("catalog-field-{key}");
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id.clone())
        .flex()
        .flex_col()
        .gap(px(6.))
        .p(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
}

/// A catalog `<select>`'s spec: its trigger `<id>`, its options
/// `<id>-<index>` (the chips' ids from before, `catalog-effortLevel-3`).
fn select_spec(
    id: String,
    labels: impl IntoIterator<Item = &'static str>,
    selected: Option<usize>,
) -> claudius_select::Spec {
    let labels: Vec<&'static str> = labels.into_iter().collect();
    let n = labels.len();
    claudius_select::Spec::new(
        claudius_select::Ids::new(id.clone()).options(id),
        labels,
        selected,
    )
    .keys((0..n).map(|i| i.to_string()))
}

/// An amber note (`rounded-md border-amber-500/30 bg-amber-500/10 …`).
pub(super) fn amber_note(id: &'static str, text: String) -> impl IntoElement {
    let text = SharedString::from(text);
    div()
        .debug_selector(move || id.into())
        .rounded(px(6.))
        .border_1()
        .border_color(tint("amber-500", 0.3))
        .bg(tint("amber-500", 0.1))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(10.))
        .text_color(Colors::step("amber-300"))
        .test_text(text.clone())
        .child(text)
}

/// An editor drawn as the TS's `look` (U21p13l), or nothing before it
/// exists.
fn input_of(
    screen: &SettingsScreen,
    scope: Scope,
    key: &str,
    look: TextBox,
    c: &Colors,
) -> AnyElement {
    let selector = format!("catalog-input-{key}");
    screen
        .editors
        .get(&(scope, key.to_owned()))
        .map(|e| {
            scroll::field(
                div()
                    .w_full()
                    .debug_selector(move || selector.clone())
                    .child(look.input(&e.input, c)),
            )
            .into_any_element()
        })
        .unwrap_or_else(|| div().into_any_element())
}

/// A small bordered button.
fn small_button(id: String, label: &str, c: &Colors) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .flex_none()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(5.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .text_size(px(11.))
        .child(SharedString::from(label.to_owned()))
}

/// The auto-compact field's add button's `title` (page.tsx:2531): its name
/// and tooltip.
pub const AUTO_COMPACT_ADD_TITLE: &str = "Add a per-model window";
/// A per-model row's remove button's `title` (page.tsx:2600).
pub const AUTO_COMPACT_REMOVE_TITLE: &str = "Remove this model's window";

/// An icon button (page.tsx:2519-2534, :2595-2603): `shrink-0 rounded-md
/// border border-[var(--border)] bg-[var(--panel-2)] p-1` around a 12 px
/// lucide icon (`h-3 w-3`), 22 px square, the icon in the button's colour.
/// Its `title` is its tooltip; it names the button too (the svg is
/// `aria-hidden`), which the caller sets with the button's state.
fn icon_button(id: String, glyph: IconName, title: &'static str, c: &Colors) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(ICON_BUTTON))
        .rounded(px(6.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel_2)
        .tooltip(tooltip(title.to_owned()))
        .child(Icon::new(glyph).size(px(12.)))
}

/// The `title` of the advisor row's "custom" tag (page.tsx's
/// `AdvisorModelField`).
const ADVISOR_CUSTOM_TITLE: &str = "A non-standard advisor model is persisted in settings.json. Pick one of the options above to overwrite it, or edit settings.json directly to keep it.";

/// An icon button's side: its border, `p-1` and the 12 px icon.
const ICON_BUTTON: f32 = 22.;

impl SettingsScreen {
    /// Makes the catalog's editors for `scope`'s draft (before the frame
    /// draws them).
    pub(super) fn catalog_editors(
        &mut self,
        scope: Scope,
        draft: &Value,
        metas: &[&'static SettingMeta],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for meta in metas {
            if has_text_editor(meta) {
                let text = text_of(meta, draft.get(meta.key));
                self.editor_with(
                    scope,
                    &editor_key(meta.key),
                    EditKind::Text,
                    &text,
                    Some(placeholder_of(meta)),
                    window,
                    cx,
                );
            }
            match meta.key {
                "autoCompactWindow" => {
                    let top = draft.get("autoCompactWindow");
                    let top_text = match top {
                        Some(Value::Number(_)) => catalog::number_text(top),
                        Some(v) if !v.is_null() => claudius_agent::js::to_string(Some(v)),
                        _ => String::new(),
                    };
                    self.editor_with(
                        scope,
                        "acw:top",
                        EditKind::Text,
                        &top_text,
                        Some("(default) e.g. 200k"),
                        window,
                        cx,
                    );
                    for (model, w) in auto_compact::read_per_model(draft.get("modelSettings")) {
                        let seed = match &w {
                            Value::Number(_) | Value::String(_) => {
                                claudius_agent::js::to_string(Some(&w))
                            }
                            _ => String::new(),
                        };
                        self.editor_with(
                            scope,
                            &format!("acw:model:{model}"),
                            EditKind::Text,
                            &seed,
                            Some("auto / 200k"),
                            window,
                            cx,
                        );
                    }
                    self.editor_with(
                        scope,
                        "acw:new-model",
                        EditKind::Text,
                        "",
                        Some("claude-opus-4-8"),
                        window,
                        cx,
                    );
                    self.editor_with(
                        scope,
                        "acw:new-window",
                        EditKind::Text,
                        "",
                        Some("auto / 200k"),
                        window,
                        cx,
                    );
                }
                "modelPicker" => {
                    let picker = normalize_model_picker(draft.get("modelPicker"));
                    for (i, option) in picker.options.iter().enumerate() {
                        let id = option.model.as_str();
                        let label = option.label.as_deref().unwrap_or_default();
                        self.editor_with(
                            scope,
                            &format!("mp:id:{i}"),
                            EditKind::Text,
                            id,
                            Some(
                                "opusplan / claude-opus-4-8@20260115 / bedrock:anthropic.claude-…",
                            ),
                            window,
                            cx,
                        );
                        self.editor_with(
                            scope,
                            &format!("mp:label:{i}"),
                            EditKind::Text,
                            label,
                            Some("Label (optional)"),
                            window,
                            cx,
                        );
                    }
                }
                "modelPricing" => {
                    let pricing = draft.get("modelPricing");
                    let discount =
                        catalog::number_text(pricing.and_then(|p| p.get("discountMultiplier")));
                    self.editor_with(
                        scope,
                        "pr:discount",
                        EditKind::Text,
                        &discount,
                        Some("0.9"),
                        window,
                        cx,
                    );
                    let rates = pricing
                        .and_then(|p| p.get("rates"))
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    for (i, (model, rate)) in rates.iter().enumerate() {
                        self.editor_with(
                            scope,
                            &format!("pr:key:{i}"),
                            EditKind::Text,
                            model,
                            Some("opus / claude-opus-4-8"),
                            window,
                            cx,
                        );
                        for (field, ph) in PRICING_FIELDS {
                            let text = catalog::number_text(rate.get(field));
                            self.editor_with(
                                scope,
                                &format!("pr:{field}:{i}"),
                                EditKind::Text,
                                &text,
                                Some(ph),
                                window,
                                cx,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The catalog sections the search keeps, after "Chat".
    pub(super) fn catalog_sections(
        &self,
        scope: Scope,
        draft: &Value,
        sections: &[(&'static str, Vec<&'static SettingMeta>)],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        sections
            .iter()
            .map(|(section, metas)| {
                let mut card =
                    card_plain(c).child(section_title(section, Some(CATALOG_SUBTITLE), c));
                for meta in metas {
                    card = card.child(self.catalog_field(scope, draft, meta, c, cx));
                }
                if *section == super::MCP_SECTION {
                    let card = card.debug_selector(|| "mcp-section".into());
                    return self.anchored(super::Anchor::Mcp, card);
                }
                card
            })
            .collect()
    }

    /// One field (`CatalogField`).
    fn catalog_field(
        &self,
        scope: Scope,
        draft: &Value,
        meta: &'static SettingMeta,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let value = draft.get(meta.key);
        match meta.key {
            "advisorModel" => return self.advisor_field(scope, value, c, cx).into_any_element(),
            "attribution" => {
                return self
                    .attribution_field(scope, value, c, cx)
                    .into_any_element();
            }
            "autoCompactWindow" => {
                return self
                    .auto_compact_field(scope, draft, c, cx)
                    .into_any_element();
            }
            "modelPicker" => {
                return self
                    .model_picker_field(scope, value, c, cx)
                    .into_any_element();
            }
            "modelPricing" => {
                return self
                    .model_pricing_field(scope, value, c, cx)
                    .into_any_element();
            }
            _ => {}
        }
        let control: AnyElement = match meta.ty {
            CatalogType::Boolean => {
                // Default, On (true), Off (false) (page.tsx:1756).
                let current = BoolChoice::of(value);
                let key = meta.key;
                let spec = select_spec(
                    format!("catalog-{key}"),
                    BoolChoice::ALL.map(BoolChoice::label),
                    BoolChoice::ALL.iter().position(|c| *c == current),
                );
                self.page_select(scope, spec, cx, move |this, i, cx| {
                    if let Some(choice) = BoolChoice::ALL.get(i) {
                        this.commit_catalog(scope, key, choice.value(), cx);
                    }
                })
            }
            CatalogType::Enum => {
                // Default, then the options (page.tsx:1768); a string that
                // is none of them shows Default, as React's `<select>` does.
                let current = catalog::enum_current(value);
                let key = meta.key;
                let choices: Vec<Option<&'static str>> = std::iter::once(None)
                    .chain(meta.options.iter().map(|o| Some(*o)))
                    .collect();
                let spec = select_spec(
                    format!("catalog-{key}"),
                    choices.iter().map(|c| c.unwrap_or("Default")),
                    choices.iter().position(|c| *c == current).or(Some(0)),
                );
                self.page_select(scope, spec, cx, move |this, i, cx| {
                    if let Some(choice) = choices.get(i).copied() {
                        this.commit_catalog(scope, key, catalog::enum_value(choice), cx);
                    }
                })
            }
            _ => input_of(self, scope, &editor_key(meta.key), TextBox::MONO_XS, c),
        };
        field_box(meta.key, c)
            .child(field_head(
                meta.key,
                meta.deprecated.then_some("DEPRECATED"),
                catalog::is_set(value),
                c,
            ))
            .child(desc(meta.desc, c))
            .child(control)
            .children(super::override_note_el(
                meta.key,
                self.override_note_text(scope, meta.key),
            ))
            .into_any_element()
    }

    /// Whether the advisor is still offered: the date, under this
    /// environment and the `env` blocks of the loaded settings files.
    fn advisor_offered(&self) -> bool {
        let layers: Vec<Value> = [Scope::User, Scope::Project, Scope::Local]
            .into_iter()
            .filter_map(|s| self.settings_of(s))
            .collect();
        claudius_core::advisor::offered(claudius_core::advisor::off_at(
            &claudius_agent::process_env(),
            &layers,
        ))
    }

    /// `AdvisorCatalogField` (page.tsx:2580): the advisor picker's rows.
    fn advisor_field(
        &self,
        scope: Scope,
        value: Option<&Value>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (authoritative, fable) = self.advisor_access;
        let state = advisor::advisor_picker_state(value, fable, authoritative);
        let custom = advisor::custom_advisor(value);
        let set = value.and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        // page.tsx:2672-2676: `role="radiogroup"` named by the header.
        let mut list = div()
            .id("advisor-setting-options")
            .role(Role::RadioGroup)
            .aria_label(advisor::ADVISOR_HEADER)
            .flex()
            .flex_col()
            .gap(px(6.));
        // Turned off: what is saved still shows, and can be taken out.
        let offered = self.advisor_offered();
        for (i, opt) in advisor::advisor_options(state.include_fable)
            .into_iter()
            .enumerate()
        {
            let current = opt.value == state.current && custom.is_none();
            if !offered && !current && opt.value.is_some() {
                continue;
            }
            list = list.child(advisor_row(scope, i, opt, current, c, cx).a11y());
        }
        if let Some(custom) = custom {
            list = list.child(
                div()
                    .debug_selector(|| "advisor-setting-custom".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(tint("amber-500", 0.3))
                    .bg(tint("amber-500", 0.05))
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_full()
                            .border_1()
                            .border_color(tint("amber-500", 0.4))
                            .bg(tint("amber-500", 0.2)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(Colors::step("amber-200"))
                            .child(SharedString::from(custom)),
                    )
                    .child(
                        div()
                            .id("advisor-setting-custom-tag")
                            .debug_selector(|| "advisor-setting-custom-tag".into())
                            .rounded(px(3.))
                            .border_1()
                            .border_color(tint("amber-500", 0.3))
                            .bg(tint("amber-500", 0.1))
                            .px(px(6.))
                            .text_size(px(9.))
                            .text_color(Colors::step("amber-200"))
                            .tooltip(tooltip(ADVISOR_CUSTOM_TITLE.to_owned()))
                            .child("custom"),
                    ),
            );
        }
        let mut field = field_box("advisorModel", c)
            .p(px(12.))
            .child(field_head("advisorModel", Some("EXPERIMENTAL"), set, c))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(advisor::ADVISOR_HEADER),
            )
            .child(desc(advisor::ADVISOR_PARAGRAPH, c))
            .child(list.a11y());
        if let Some(name) = state.unavailable {
            field = field.child(amber_note(
                "advisor-setting-unavailable",
                format!(
                    "Saved advisor {name} isn't available to this account — pick another, or keep No advisor."
                ),
            ));
        }
        if !offered {
            return field.child(amber_note(
                "advisor-setting-off",
                claudius_core::advisor::OFF_NOTICE.to_owned(),
            ));
        }
        field.child(desc(advisor::ADVISOR_RECOMMENDED, c)).child(
            div()
                .id("advisor-learn-more")
                .text_size(px(11.))
                .text_color(c.accent)
                .cursor_pointer()
                .child(format!("{} →", advisor::ADVISOR_LEARN_MORE_LABEL))
                .pressable(
                    Role::Link,
                    format!("{} →", advisor::ADVISOR_LEARN_MORE_LABEL),
                    c.accent,
                )
                .on_click(|_, _, cx| {
                    crate::link_target::open(advisor::ADVISOR_LEARN_MORE_URL, cx);
                })
                .a11y(),
        )
    }

    /// `AutoCompactWindowCatalogField` (page.tsx:2210): the top-level window,
    /// the per-model ones, and the add row; the notes follow the typed text.
    fn auto_compact_field(
        &self,
        scope: Scope,
        draft: &Value,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let top = draft.get("autoCompactWindow");
        let overrides = auto_compact::read_per_model(draft.get("modelSettings"));
        let set = top.is_some() || !overrides.is_empty();
        // The inputs' text now (the notes follow it as it's typed).
        let typed_text: std::collections::HashMap<String, String> = self
            .editors
            .iter()
            .filter(|((s, k), _)| *s == scope && k.starts_with("acw:"))
            .map(|((_, k), e)| (k.clone(), e.input.read(cx).value().to_string()))
            .collect();
        let typed = |key: &str| typed_text.get(key).cloned();
        let mut field = field_box("autoCompactWindow", c)
            .child(field_head("autoCompactWindow", None, set, c))
            .child(desc(auto_compact::description(), c))
            .children(super::override_note_el(
                "autoCompactWindow",
                self.override_note_text(scope, "autoCompactWindow"),
            ))
            .child(input_of(self, scope, "acw:top", TextBox::MONO_11, c));
        // The top input's note: its typed text is ignored, or the file holds
        // a non-number; else an out-of-range number.
        let top_text = typed("acw:top").unwrap_or_default();
        let typed_ignored = auto_compact::input_warning(&top_text, false, false)
            == Some(auto_compact::Warning::Ignored);
        let stored_bad = top.is_some_and(|v| !v.is_number());
        if typed_ignored || stored_bad {
            let current = match top {
                Some(Value::Number(_)) => top.cloned(),
                None => Some(Value::String("default".into())),
                Some(_) => None,
            };
            field = field.child(amber_note(
                "auto-compact-window-top-warning",
                auto_compact::warning_text(auto_compact::Warning::Ignored, current.as_ref(), false),
            ));
        } else if auto_compact::is_out_of_range(top, false) {
            field = field.child(amber_note(
                "auto-compact-window-top-warning",
                auto_compact::warning_text(auto_compact::Warning::OutOfRange, None, false),
            ));
        }
        if !overrides.is_empty() {
            let n = overrides.len();
            field = field.child(
                div()
                    .debug_selector(|| "auto-compact-window-precedence".into())
                    .text_size(px(10.))
                    .text_color(tint("amber-300", 0.9))
                    .child(SharedString::from(format!(
                        "Overridden for {n} model{} below — those windows replace the value above for those models (saved by /autocompact).",
                        if n == 1 { "" } else { "s" }
                    ))),
            );
        }
        for (i, (model, window)) in overrides.iter().enumerate() {
            let key = format!("acw:model:{model}");
            let seed = match window {
                Value::Number(_) | Value::String(_) => claudius_agent::js::to_string(Some(window)),
                _ => String::new(),
            };
            let raw = typed(&key).unwrap_or_else(|| seed.clone());
            let stored_invalid = !window.is_number() && window.as_str() != Some("auto");
            let warning = if stored_invalid && raw == seed {
                Some(auto_compact::Warning::Ignored)
            } else {
                auto_compact::input_warning(&raw, true, true)
            };
            let current = (window.is_number() || window.as_str() == Some("auto")).then_some(window);
            let remove_model = model.clone();
            let red_400 = Colors::step("red-400");
            let mut row = div().flex().flex_col().gap(px(4.)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(c.muted)
                            .child(SharedString::from(model.clone())),
                    )
                    .child(div().w(px(112.)).child(input_of(
                        self,
                        scope,
                        &key,
                        TextBox::MONO_11,
                        c,
                    )))
                    .child(
                        // PerModelAutoCompactRow (page.tsx:2595-2603): a
                        // `Trash2`, muted, `hover:text-red-400`.
                        icon_button(
                            // By model, as the web's `key` (GF594).
                            format!("acw-remove-{model}"),
                            IconName::Trash,
                            AUTO_COMPACT_REMOVE_TITLE,
                            c,
                        )
                        .debug_selector(move || format!("acw-remove-{i}"))
                        .text_color(c.muted)
                        .hover(move |d| d.text_color(red_400))
                        .pressable(Role::Button, AUTO_COMPACT_REMOVE_TITLE, c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.commit_model_window(scope, &remove_model, None, cx);
                        }))
                        .a11y(),
                    ),
            );
            if let Some(w) = warning {
                let shown = if w == auto_compact::Warning::Ignored {
                    current
                } else {
                    None
                };
                row = row.child(amber_note(
                    "auto-compact-window-model-warning",
                    auto_compact::warning_text(w, shown, true),
                ));
            }
            field = field.child(row);
        }
        let new_window = typed("acw:new-window").unwrap_or_default();
        // page.tsx:2522: `disabled={newModel.trim() === "" ||
        // parseAutoCompactWindowInput(newWindow).kind !== "set"}`,
        // `disabled:opacity-40` (:2530, T07b2d6h).
        let add_disabled = claudius_agent::js::trim(&typed("acw:new-model").unwrap_or_default())
            .is_empty()
            || !matches!(auto_compact::parse_input(&new_window, true), Parsed::Set(_));
        // page.tsx:2519-2534: a `Plus` in the accent, `hover:bg-[var(--panel)]`.
        let panel = c.panel;
        let add = icon_button(
            "auto-compact-window-add".into(),
            IconName::Plus,
            AUTO_COMPACT_ADD_TITLE,
            c,
        )
        .text_color(c.accent);
        let add = if add_disabled {
            add.opacity(0.4)
        } else {
            add.hover(move |d| d.bg(panel))
        };
        field = field.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .pt(px(6.))
                .border_t_1()
                .border_color(c.border)
                .child(div().flex_1().child(input_of(
                    self,
                    scope,
                    "acw:new-model",
                    TextBox::MONO_11,
                    c,
                )))
                .child(div().w(px(112.)).child(input_of(
                    self,
                    scope,
                    "acw:new-window",
                    TextBox::MONO_11,
                    c,
                )))
                .child(add.clickable_or_disabled(
                    add_disabled,
                    Role::Button,
                    AUTO_COMPACT_ADD_TITLE,
                    c.accent,
                    cx.listener(move |this, _, window, cx| {
                        this.add_model_window(scope, window, cx);
                    }),
                )),
        );
        if !claudius_agent::js::trim(&new_window).is_empty()
            && let Some(w) = auto_compact::input_warning(&new_window, true, true)
        {
            field = field.child(amber_note(
                "auto-compact-window-new-warning",
                auto_compact::warning_text(w, None, true),
            ));
        }
        field
    }

    /// `ModelPickerCatalogField` (page.tsx:1861): the mode, and the ordered
    /// entries (id and label), each removable.
    fn model_picker_field(
        &self,
        scope: Scope,
        value: Option<&Value>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let picker = normalize_model_picker(value);
        let (rows, replace) = (picker.options.len(), picker.replace_built_in_options);
        // `data-testid="model-picker-mode"` (page.tsx:1907): no `w-full`,
        // `px-1.5 py-1 text-[11px]`.
        const MODES: [(bool, &str); 2] = [
            (false, "Append after built-in lineup"),
            (true, "Replace built-in lineup (keeps Default)"),
        ];
        let spec = select_spec(
            "model-picker-mode".into(),
            MODES.map(|(_, label)| label),
            MODES.iter().position(|(on, _)| *on == replace),
        )
        .look(super::select_view::small_look(6.));
        let modes = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.))
            .child(div().text_color(c.muted).child("Mode:"))
            .child(self.page_select(scope, spec, cx, move |this, i, cx| {
                if let Some((on, _)) = MODES.get(i).copied() {
                    this.apply_boxes(scope, "mp:", cx);
                    this.edit_model_picker(scope, cx, |next| {
                        if on {
                            next.insert("replaceBuiltInOptions".into(), Value::Bool(true));
                        } else {
                            next.shift_remove("replaceBuiltInOptions");
                        }
                    });
                }
            }));
        let mut list = div().flex().flex_col().gap(px(6.));
        for i in 0..rows {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(input_of(
                        self,
                        scope,
                        &format!("mp:id:{i}"),
                        TextBox::MONO_11,
                        c,
                    )))
                    .child(div().w(px(150.)).child(input_of(
                        self,
                        scope,
                        &format!("mp:label:{i}"),
                        TextBox::SANS_11,
                        c,
                    )))
                    .child(
                        small_button(format!("model-picker-entry-remove-{i}"), "Remove", c)
                            .text_color(c.muted)
                            .hover(move |d| d.text_color(Colors::step("red-400")))
                            .pressable(Role::Button, "Remove", c.accent)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_boxes(scope, "mp:", cx);
                                this.edit_model_picker(scope, cx, |next| {
                                    if let Some(Value::Array(items)) = next.get_mut("options")
                                        && i < items.len()
                                    {
                                        items.remove(i);
                                    }
                                });
                                // The rows after it moved up.
                                this.drop_editors(scope, "mp:");
                            }))
                            .a11y(),
                    ),
            );
        }
        let mut box_el = field_box("modelPicker", c)
            .p(px(12.))
            .child(field_head("modelPicker", None, rows > 0 || replace, c))
            .child(desc("Curate the /model picker with an ordered, labeled list of models (any id spelling, including Vertex/Bedrock ids, or an alias such as opusplan).", c))
            .child(modes);
        if claudius_settings::model_picker::is_replace_empty_for_editor(value) {
            box_el = box_el.child(amber_note(
                "model-picker-replace-empty-warning",
                claudius_settings::model_picker::MODEL_PICKER_REPLACE_EMPTY_WARNING.to_owned(),
            ));
        }
        box_el.child(list).child(
            small_button("model-picker-add-entry".into(), "+ Add model", c)
                .hover(|d| d.bg(c.panel))
                .self_start()
                .pressable(Role::Button, "+ Add model", c.accent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_model_picker(scope, cx, |next| {
                        if let Some(Value::Array(items)) = next.get_mut("options") {
                            items.push(serde_json::json!({ "model": "" }));
                        }
                    });
                }))
                .a11y(),
        )
    }

    /// `ModelPricingCatalogField` (page.tsx:1986): the pricing multiplier
    /// with its warning, and the per-model rates.
    fn model_pricing_field(
        &self,
        scope: Scope,
        value: Option<&Value>,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = value
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let rates = current
            .get("rates")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let discount = current.get("discountMultiplier");
        let set = discount.and_then(Value::as_f64).is_some_and(|d| d > 0.0) || !rates.is_empty();
        let max = claudius_agent::js::number_to_string(
            claudius_core::cost_pricing::MODEL_PRICING_MULTIPLIER_MAX,
        );
        let mut field = field_box("modelPricing", c)
            .p(px(12.))
            .child(field_head("modelPricing", None, set, c))
            .child(desc("Organization-contracted per-model $/MT rates and/or a pricing multiplier, used on the Cost page instead of LiteLLM list price where a rate matches.", c))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(11.))
                    .child(
                        div()
                            .text_color(c.muted)
                            .test_text("Pricing multiplier:")
                            .child("Pricing multiplier:"),
                    )
                    .child(div().w(px(80.)).child(input_of(
                        self,
                        scope,
                        "pr:discount",
                        TextBox::MONO_10,
                        c,
                    ))),
            );
        if let Some(w) = catalog::pricing_multiplier_warning(discount) {
            field = field.child(amber_note("model-pricing-discount-warning", w));
        }
        field = field.child(desc(
            format!("0.1–{max} — e.g. 0.9 for a 10% discount, or up to {max}x for a marked-up internal chargeback rate (stored as the discountMultiplier key). Values above {max} clamp to it."),
            c,
        ));
        let mut list = div().flex().flex_col().gap(px(8.));
        for (i, (model, _)) in rates.iter().enumerate() {
            // A name another row has can't be this row's too: the rename
            // waits, and the row says so.
            let taken = self
                .editors
                .get(&(scope, format!("pr:key:{i}")))
                .map(|e| e.input.read(cx).value().to_string())
                .filter(|name| name != model && rates.contains_key(name));
            let mut grid = div().flex().gap(px(4.));
            for (field_name, _) in PRICING_FIELDS {
                grid = grid.child(div().flex_1().min_w_0().child(input_of(
                    self,
                    scope,
                    &format!("pr:{field_name}:{i}"),
                    TextBox::MONO_10,
                    c,
                )));
            }
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .p(px(8.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(input_of(
                                self,
                                scope,
                                &format!("pr:key:{i}"),
                                TextBox::MONO_11,
                                c,
                            )))
                            .child(
                                small_button(format!("model-pricing-rate-remove-{i}"), "Remove", c)
.text_color(c.muted).hover(move |d| d.text_color(Colors::step("red-400")))
                                    .pressable(Role::Button, "Remove", c.accent)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        // The other rows' text first; the
                                        // row goes by its place, as its name
                                        // may change just now.
                                        this.apply_boxes(scope, "pr:", cx);
                                        this.edit_model_pricing(scope, cx, |next| {
                                            if let Some(Value::Object(rates)) =
                                                next.get_mut("rates")
                                                && let Some(model) = rates.keys().nth(i).cloned()
                                            {
                                                rates.shift_remove(&model);
                                            }
                                        });
                                        this.drop_editors(scope, "pr:");
                                    }))
                                    .a11y(),
                            ),
                    )
                    .children(taken.map(|name| {
                        amber_note(
                            "model-pricing-rate-taken",
                            format!("Another row already sets “{name}”. This row keeps the name “{model}”."),
                        )
                    }))
                    .child(grid),
            );
        }
        field.child(list).child(
            small_button("model-pricing-add-rate".into(), "+ Add model rate", c)
                .hover(|d| d.bg(c.panel))
                .self_start()
                .pressable(Role::Button, "+ Add model rate", c.accent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_boxes(scope, "pr:", cx);
                    this.edit_model_pricing(scope, cx, |next| {
                        let mut rates = next
                            .get("rates")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        // A row still without a name keeps its prices.
                        rates
                            .entry(String::new())
                            .or_insert_with(|| Value::Object(Map::new()));
                        next.insert("rates".into(), Value::Object(rates));
                    });
                }))
                .a11y(),
        )
    }

    /// `update({ [key]: value })` on `scope`'s draft.
    pub(super) fn commit_catalog(
        &mut self,
        scope: Scope,
        key: &str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = self
            .draft_of(scope)
            .and_then(|s| catalog::update_key(&s, key, value))
        {
            self.edit(scope, next, cx);
        }
    }

    /// Applies `f` to `modelPicker` in the SDK's shape and commits it
    /// (`ModelPickerCatalogField`'s `commit`): an older `{mode, entries}`
    /// value is rewritten by its first edit (GF122).
    fn edit_model_picker(
        &mut self,
        scope: Scope,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Map<String, Value>),
    ) {
        let Some(draft) = self.draft_of(scope) else {
            return;
        };
        let mut next = claudius_settings::model_picker::editable(draft.get("modelPicker"));
        f(&mut next);
        self.commit_catalog(scope, "modelPicker", catalog::model_picker_value(next), cx);
    }

    /// Applies `f` to a copy of `modelPricing` and commits it
    /// (`ModelPricingCatalogField`'s `commit`).
    fn edit_model_pricing(
        &mut self,
        scope: Scope,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Map<String, Value>),
    ) {
        let Some(draft) = self.draft_of(scope) else {
            return;
        };
        let mut next = draft
            .get("modelPricing")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        f(&mut next);
        self.commit_catalog(
            scope,
            "modelPricing",
            catalog::model_pricing_value(next),
            cx,
        );
    }

    /// `commitModel(model, value)`: one model's window under
    /// `modelSettings`.
    pub(super) fn commit_model_window(
        &mut self,
        scope: Scope,
        model: &str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.draft_of(scope) else {
            return;
        };
        if value.is_none() {
            self.drop_editor(scope, &format!("acw:model:{model}"));
        }
        let next = auto_compact::set_model_window(draft.get("modelSettings"), model, value);
        self.commit_catalog(scope, "modelSettings", next, cx);
    }

    /// The add row's "+": the new model's window, then the row clears.
    fn add_model_window(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        let read = |this: &Self, key: &str| {
            this.editors
                .get(&(scope, key.to_owned()))
                .map(|e| e.input.read(cx).value().to_string())
                .unwrap_or_default()
        };
        let model = claudius_agent::js::trim(&read(self, "acw:new-model")).to_owned();
        let Parsed::Set(value) = auto_compact::parse_input(&read(self, "acw:new-window"), true)
        else {
            return;
        };
        if model.is_empty() || !self.is_read(scope) {
            return;
        }
        self.commit_model_window(scope, &model, Some(value), cx);
        // A row of that model shows the new window.
        self.drop_editor(scope, &format!("acw:model:{model}"));
        for key in ["acw:new-model", "acw:new-window"] {
            if let Some(e) = self.editors.get(&(scope, key.to_owned())) {
                e.input
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            }
        }
    }

    /// A catalog editor's Enter: the generic fields, and the custom ones'
    /// inputs. `false` when `key` isn't a catalog editor.
    pub(super) fn commit_catalog_text(
        &mut self,
        scope: Scope,
        key: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(k) = key.strip_prefix("catalog:") {
            if let Some(meta) = catalog::SDK_SETTINGS_CATALOG.iter().find(|m| m.key == k)
                && let CatalogCommit::Key(key, value) = commit_for(meta, text)
            {
                self.commit_catalog(scope, key, value, cx);
            }
            return true;
        }
        if key == "acw:top" {
            match auto_compact::parse_input(text, false) {
                Parsed::Remove => self.commit_catalog(scope, "autoCompactWindow", None, cx),
                Parsed::Set(v) => self.commit_catalog(scope, "autoCompactWindow", Some(v), cx),
                Parsed::Ignore => cx.notify(),
            }
            return true;
        }
        if let Some(model) = key.strip_prefix("acw:model:") {
            match auto_compact::parse_input(text, true) {
                Parsed::Ignore => cx.notify(),
                Parsed::Remove => {
                    let model = model.to_owned();
                    self.commit_model_window(scope, &model, None, cx);
                }
                Parsed::Set(v) => {
                    let model = model.to_owned();
                    self.commit_window_in_place(scope, &model, v, cx);
                }
            }
            return true;
        }
        if key.starts_with("acw:new-") {
            cx.notify();
            return true;
        }
        if let Some(rest) = key.strip_prefix("mp:") {
            let Some((field, index)) = rest.split_once(':') else {
                return true;
            };
            let Ok(i) = index.parse::<usize>() else {
                return true;
            };
            let text = text.to_owned();
            let field = field.to_owned();
            self.edit_model_picker(scope, cx, move |next| {
                if let Some(Value::Array(items)) = next.get_mut("options")
                    && let Some(Value::Object(entry)) = items.get_mut(i)
                {
                    if field == "id" {
                        entry.insert("model".into(), Value::String(text));
                    } else if text.is_empty() {
                        entry.shift_remove("label");
                    } else {
                        entry.insert("label".into(), Value::String(text));
                    }
                }
            });
            return true;
        }
        if let Some(rest) = key.strip_prefix("pr:") {
            self.commit_pricing_text(scope, rest, text, cx);
            return true;
        }
        false
    }

    /// A per-model window typed into its own row: the row keeps its text.
    fn commit_window_in_place(
        &mut self,
        scope: Scope,
        model: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.draft_of(scope) {
            let next =
                auto_compact::set_model_window(draft.get("modelSettings"), model, Some(value));
            self.commit_catalog(scope, "modelSettings", next, cx);
        }
    }

    /// The pricing field's inputs (`pr:discount`, `pr:key:<i>`,
    /// `pr:<rate field>:<i>`).
    fn commit_pricing_text(
        &mut self,
        scope: Scope,
        rest: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.draft_of(scope) else {
            return;
        };
        let mut next = draft
            .get("modelPricing")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        // `e.target.value === "" ? undefined : Number(e.target.value)`.
        let number = || -> Option<Option<Value>> {
            match catalog::number_edit(text) {
                NumberEdit::Remove => Some(None),
                NumberEdit::Set(v) => Some(Some(v)),
                NumberEdit::Ignore => None,
            }
        };
        if rest == "discount" {
            match number() {
                Some(Some(v)) => {
                    next.insert("discountMultiplier".into(), v);
                }
                Some(None) => {
                    next.shift_remove("discountMultiplier");
                }
                None => return,
            }
        } else if let Some((field, index)) = rest.split_once(':') {
            let Ok(i) = index.parse::<usize>() else {
                return;
            };
            let mut rates = next
                .get("rates")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let Some((model, rate)) = rates.iter().nth(i).map(|(k, v)| (k.clone(), v.clone()))
            else {
                return;
            };
            if field == "key" {
                // The TS moves a renamed row last, and over a row of that
                // name; here it keeps its place, and a taken name waits
                // (GF663).
                if rates.contains_key(text) {
                    return;
                }
                rates = rates
                    .into_iter()
                    .map(|(k, v)| (if k == model { text.to_owned() } else { k }, v))
                    .collect();
            } else {
                let Some(n) = number() else {
                    return;
                };
                let mut r = rate.as_object().cloned().unwrap_or_default();
                match n {
                    Some(v) => {
                        r.insert(field.to_owned(), v);
                    }
                    None => {
                        r.shift_remove(field);
                    }
                }
                rates.insert(model, Value::Object(r));
            }
            next.insert("rates".into(), Value::Object(rates));
        }
        self.commit_catalog(
            scope,
            "modelPricing",
            catalog::model_pricing_value(next),
            cx,
        );
    }
}

/// Whether a catalog field's box `key` takes `text` (its commit isn't
/// ignored); `None` for a box that isn't one of theirs.
pub(super) fn takes(key: &str, text: &str) -> Option<bool> {
    if let Some(k) = key.strip_prefix("catalog:") {
        let meta = catalog::SDK_SETTINGS_CATALOG.iter().find(|m| m.key == k)?;
        return Some(matches!(commit_for(meta, text), CatalogCommit::Key(..)));
    }
    if key == "acw:top" || key.starts_with("acw:model:") {
        return Some(!matches!(
            auto_compact::parse_input(text, key != "acw:top"),
            Parsed::Ignore
        ));
    }
    let field = key.strip_prefix("pr:")?;
    Some(field.starts_with("key:") || !matches!(catalog::number_edit(text), NumberEdit::Ignore))
}

/// The rate inputs, in the TS's grid order, with their placeholders.
const PRICING_FIELDS: [(&str, &str); 5] = [
    ("input", "in $/MT"),
    ("output", "out $/MT"),
    ("cacheRead", "cache read"),
    ("cacheWrite5m", "write 5m"),
    ("cacheWrite1h", "write 1h"),
];

/// One advisor row (a radio).
fn advisor_row(
    scope: Scope,
    index: usize,
    opt: AdvisorOption,
    current: bool,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Stateful<Div> {
    let id = format!("advisor-setting-option-{index}");
    let selector = id.clone();
    // page.tsx:2681-2712: `role="radio"` with `aria-checked`, named by its
    // text (the label, and the "recommended" pill).
    let name = if opt.recommended {
        format!("{} recommended", opt.label)
    } else {
        opt.label.to_string()
    };
    let mut row = div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(8.))
        .rounded(px(4.))
        .border_1()
        .border_color(if current {
            Hsla { a: 0.5, ..c.accent }
        } else {
            c.border
        })
        .bg(if current {
            Hsla { a: 0.1, ..c.accent }
        } else {
            c.panel_2
        })
        .when(!current, |d| d.hover(|d| d.bg(c.panel)))
        .child(
            div()
                .size(px(12.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(if current { c.accent } else { c.border })
                .when_some_bg(current.then_some(c.accent)),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(12.))
                .child(SharedString::from(opt.label)),
        );
    if opt.recommended {
        row = row.child(
            div()
                .flex_none()
                .rounded(px(3.))
                .border_1()
                .border_color(Hsla { a: 0.4, ..c.accent })
                .bg(Hsla { a: 0.1, ..c.accent })
                .px(px(6.))
                .text_size(px(9.))
                .text_color(c.accent)
                .child("recommended"),
        );
    }
    let value = opt.value;
    row.pressable(Role::RadioButton, name, c.accent)
        .toggle(current)
        .on_click(cx.listener(move |this, _, _, cx| {
            // `set(choice ?? undefined)`: "No advisor" removes the key.
            this.commit_catalog(
                scope,
                "advisorModel",
                value.map(|v| Value::String(v.to_owned())),
                cx,
            );
        }))
}

/// A background only when `color` is given.
trait WhenSomeBg {
    fn when_some_bg(self, color: Option<Hsla>) -> Self;
}

impl WhenSomeBg for Div {
    fn when_some_bg(self, color: Option<Hsla>) -> Self {
        match color {
            Some(c) => self.bg(c),
            None => self,
        }
    }
}

impl SettingsScreen {
    /// `AttributionCatalogField` (page.tsx:2516): Default or Hidden (a
    /// `<select>`, :2554), or a note when a custom object is set.
    fn attribution_field(
        &self,
        scope: Scope,
        value: Option<&Value>,
        c: &Colors,
        cx: &mut Context<SettingsScreen>,
    ) -> Stateful<Div> {
        attribution_box(
            self.attribution_control(scope, value, c, cx),
            value,
            super::override_note_el("attribution", self.override_note_text(scope, "attribution")),
            c,
        )
    }

    fn attribution_control(
        &self,
        scope: Scope,
        value: Option<&Value>,
        c: &Colors,
        cx: &mut Context<SettingsScreen>,
    ) -> AnyElement {
        let state = catalog::attribution_field_state(value);
        if state == AttributionState::Custom {
            return desc(
                "A custom attribution object is set — edit it as raw JSON in the Other section below.",
                c,
            )
            .into_any_element();
        }
        const OPTIONS: [(bool, &str); 2] = [
            (false, "Default (attribution shown)"),
            (true, "Hidden (attribution: false)"),
        ];
        let hidden = state == AttributionState::Hidden;
        let spec = select_spec(
            "catalog-attribution".into(),
            OPTIONS.map(|(_, label)| label),
            OPTIONS.iter().position(|(h, _)| *h == hidden),
        );
        self.page_select(scope, spec, cx, move |this, i, cx| {
            if let Some((hidden, _)) = OPTIONS.get(i).copied() {
                this.commit_catalog(scope, "attribution", catalog::attribution_value(hidden), cx);
            }
        })
    }
}

/// The attribution field's box around its control.
fn attribution_box(
    control: AnyElement,
    value: Option<&Value>,
    note: Option<AnyElement>,
    c: &Colors,
) -> Stateful<Div> {
    field_box("attribution", c)
        .child(field_head("attribution", None, value.is_some(), c))
        .child(desc(
            "Attribution in commits and PRs. Default shows the standard Claude Code attribution; Hidden writes attribution: false to suppress all of it. For per-field customization (custom commit/PR text, session URL), edit the object form as raw JSON in the Other section below. Supersedes the deprecated includeCoAuthoredBy.",
            c,
        ))
        .child(control)
        .children(note)
}
