//! [`CommandPaletteView`]: `CommandPalette.tsx` on screen, in the
//! [`Overlay`] frame (680 wide): the search box (focused as it opens),
//! the result rows and "No matches.". ↑ / ↓ move the selection, Enter
//! activates it, a hovered row is selected, a clicked one activated. The
//! host (the app's shell) opens and closes it and follows its
//! [`PaletteEvent`]s.
//!
//! Accessibility (U22h): the field is named "Command palette search"
//! (CommandPalette.tsx:321); the results are a `ListBox` named "Command
//! palette results" (:329-330) whose rows are `ListBoxOption`s named by
//! their label (the detail is the description), the highlighted one
//! selected, each with its position and the set's size. The rows are not
//! tab stops (`tabIndex={-1}`, :400, :408), and a press on one leaves the
//! focus in the field.
//!
//! Active descendant (U22h3): the field keeps the focus for typing and the
//! IME, and the highlighted row is reported as the focused node, the web's
//! combobox pattern. The field controls the results (`aria_controls`, the
//! list's accessibility id [`RESULTS_ID`]), and the vendored gpui-pre
//! honours a row's `aria_active_descendant` in a list the focused node
//! controls (`window/a11y.rs`, `focus_controls_ancestor_of_current`), as it
//! does for a descendant of the focused node. The row claims it only while
//! the field has the focus: a row that is itself focused (VoiceOver's focus
//! action) while it claims panics a debug build (`set_active_descendant
//! called on the focused node`). The TS has no `aria-activedescendant`
//! (its rows are only `aria-selected`); this is the native port's addition,
//! so VoiceOver follows the arrows.

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, rounded::clipped_fill};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, px,
};

use super::frame::{Overlay, PANEL_RADIUS};
use super::style::{Colors, a, h, icon, tagged};
use crate::frame::FrameProps;
use crate::palette::{Activation, Item, ItemKind, NO_MATCHES, PLACEHOLDER, Palette, PaletteKey};

gpui_kit::actions!(command_palette, [SelectNext, SelectPrev]);

/// The palette's key context (its arrows).
pub const CONTEXT: &str = "CommandPalette";

/// `<Overlay title="Command palette" subtitle="Cmd+K" width={680}>`.
pub const TITLE: &str = "Command palette";
pub const SUBTITLE: &str = "Cmd+K";
pub const WIDTH: f32 = 680.;
/// The field's `aria-label` (CommandPalette.tsx:321).
pub const SEARCH_LABEL: &str = "Command palette search";
/// The results' `aria-label` (CommandPalette.tsx:330).
pub const RESULTS_LABEL: &str = "Command palette results";
/// The results' accessibility id, which the field controls (U22h3).
pub const RESULTS_ID: &str = "command-palette-results";

/// What the palette asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteEvent {
    /// Close it (Escape, the backdrop, the X, an informational row).
    Close,
    /// Close it and go to a page (`router.push(href)`).
    Navigate(String),
}

pub struct CommandPaletteView {
    model: Palette,
    colors: Colors,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PaletteEvent> for CommandPaletteView {}

impl CommandPaletteView {
    /// A palette as `togglePalette` opens it: an empty query, the first row
    /// selected, the search box focused.
    pub fn new(
        items: Vec<Item>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // `placeholder:text-[var(--muted)]` (CommandPalette.tsx:329, U43a2).
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
        });
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.model.set_query(&text);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.key(PaletteKey::Enter, cx),
                _ => {}
            },
        );
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        CommandPaletteView {
            model: Palette::new(items),
            colors: Colors::of(theme),
            input,
            _subs: vec![sub],
        }
    }

    /// The palette colors it draws with (its theme's).
    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn model(&self) -> &Palette {
        &self.model
    }

    /// The search box's focus.
    pub fn focus(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    /// Types into the search box (as the keyboard would).
    pub fn type_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        self.model.set_query(text);
        cx.notify();
    }

    /// A search-box key.
    pub fn key(&mut self, key: PaletteKey, cx: &mut Context<Self>) {
        if let Some(a) = self.model.key(key) {
            self.activate(a, cx);
        }
        cx.notify();
    }

    fn activate(&mut self, a: Activation, cx: &mut Context<Self>) {
        cx.emit(match a {
            Activation::Close => PaletteEvent::Close,
            Activation::Navigate(href) => PaletteEvent::Navigate(href),
        });
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(PaletteEvent::Close);
    }

    fn row(
        &self,
        i: usize,
        count: usize,
        item: &Item,
        active: bool,
        field_focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = self.colors;
        let name = match item.kind {
            ItemKind::Nav => "Navigation",
            ItemKind::Slash => "Terminal",
            ItemKind::Shortcut => "Keyboard",
        };
        let id = SharedString::from(format!("command-palette-row-{i}"));
        let group = id.clone();
        div()
            .id(id.clone())
            .group(id.clone())
            .debug_selector(move || id.to_string())
            // An option, not a tab stop (`tabIndex={-1}`).
            .pressable(Role::ListBoxOption, item.label.clone(), c.accent)
            .tab_stop(false)
            .when_some(item.detail.clone(), |d, detail| d.aria_description(detail))
            .aria_selected(active)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(count)
            // U22h3: the highlighted row is what VoiceOver reads while the
            // field (which controls the list) has the focus.
            .when(active && field_focused, |d| d.aria_active_descendant())
            // The field keeps the focus: a press on a row doesn't take it.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(14.))
            .line_height(px(20.))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.model.active() != i as i64 {
                    this.model.hover(i);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(a) = this.model.click(i) {
                    this.activate(a, cx);
                }
            }))
            // The results scroll under the panel's bottom corners. Its
            // 4px padding is smaller than the 11px inner radius, even
            // with just one match (CommandPalette.tsx:331,373).
            .relative()
            .when(active, |d| {
                d.child(clipped_fill(a(c.accent, 12.), PANEL_RADIUS))
                    .text_color(h(c.foreground))
            })
            .when(!active, |d| {
                d.text_color(a(c.foreground, 90.)).child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .child(clipped_fill(h(c.panel_2), PANEL_RADIUS)),
                )
            })
            .children(icon(name, 14., h(c.muted)).map(|i| i.flex_none()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(item.label.clone()),
            )
            .when_some(item.detail.clone(), |d, detail| {
                d.child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(h(c.muted))
                        .child(detail),
                )
            })
            .when(item.href.is_some() && active, |d| {
                d.children(icon("ArrowRight", 12., h(c.muted)).map(|i| i.flex_none().ml(px(4.))))
            })
            .a11y()
            .into_any_element()
    }
}

impl Render for CommandPaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let vh = f32::from(window.viewport_size().height);
        let active = self.model.active();
        let field_focused = self.input.focus_handle(cx).is_focused(window);
        let rows: Vec<AnyElement> = if self.model.rows().is_empty() {
            vec![
                div()
                    .debug_selector(|| "command-palette-empty".into())
                    .px(px(16.))
                    .py(px(24.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(NO_MATCHES)
                    .into_any_element(),
            ]
        } else {
            let items: Vec<Item> = self.model.rows().to_vec();
            let count = items.len();
            items
                .iter()
                .enumerate()
                .map(|(i, it)| self.row(i, count, it, i as i64 == active, field_focused, cx))
                .collect()
        };
        let search = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(10.))
            .children(icon("Search", 16., h(c.muted)).map(|i| i.flex_none()))
            .child(
                div()
                    .debug_selector(|| "command-palette-input".into())
                    .flex_1()
                    .min_w_0()
                    .child(
                        Input::new(&self.input)
                            .appearance(false)
                            .text_size(px(14.))
                            .aria_label(SEARCH_LABEL)
                            .aria_controls(RESULTS_ID),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .line_height(px(12.))
                    .text_color(h(c.muted))
                    .child("ESC"),
            );
        let scroll = window
            .use_keyed_state("command-palette-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let results = tagged("command-palette-results")
            .role(Role::ListBox)
            .aria_label(RESULTS_LABEL)
            .accessibility_id(RESULTS_ID)
            .max_h(px(vh * 0.6))
            .overflow_y_scroll()
            .py(px(4.))
            .flex()
            .flex_col()
            .scroll_focus_into_view(&scroll)
            .children(rows);
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut gpui_kit::App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(
            "command-palette",
            FrameProps::with_width(WIDTH),
            c,
            on_close,
        )
        .title(TITLE)
        .subtitle(SUBTITLE)
        .child(
            div()
                .key_context(CONTEXT)
                .flex()
                .flex_col()
                .min_h_0()
                .on_action(
                    cx.listener(|this, _: &SelectNext, _, cx| this.key(PaletteKey::Down, cx)),
                )
                .on_action(cx.listener(|this, _: &SelectPrev, _, cx| this.key(PaletteKey::Up, cx)))
                .child(search)
                .child(results),
        )
        .render(window, cx)
    }
}
