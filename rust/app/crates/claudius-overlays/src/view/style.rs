//! The overlays' colors and the few helpers they share, after the React
//! components' Tailwind classes (`bg-[var(--panel)]`, `text-[11px]`, …).

use claudius_gpui_theme::{ThemeName, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnyView, App, AppContext as _, BoxShadow, Context, Div, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Stateful, StyleRefinement, Styled as _,
    Window, div, px,
};

/// The palette colors the overlays use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub foreground: Rgba,
    pub panel: Rgba,
    pub panel_2: Rgba,
    pub border: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub dark: bool,
}

impl Colors {
    pub fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
            dark: theme.is_dark(),
        }
    }
}

/// A palette color.
pub fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N` on a color.
pub fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

/// A Tailwind step (`emerald-400`).
pub fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)).text_color(color))
}

/// The keyboard focus ring of a control without a background of its own
/// (the header's X, a row): claudius-a11y's outer `Ring` is a drop shadow,
/// which GPUI paints under the whole box and so fills a transparent control
/// with the accent. An inset shadow is painted over the background and cut
/// to the element: a 2 px ring along its inside edge (U22e's `inset_ring`).
pub fn inset_ring(c: Rgba) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    let color = hsla(c);
    move |s| {
        s.shadow(vec![
            BoxShadow::new(px(0.), px(0.), color)
                .spread_radius(px(claudius_a11y::press::RING_WIDTH))
                .inset(),
        ])
    }
}

/// An element with an id and a test selector.
pub fn tagged(id: impl Into<SharedString>) -> Stateful<Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    div().id(id).debug_selector(move || sel)
}

/// A `title` tooltip: gpui-component's `Tooltip` with the text, as the
/// pages' `tooltip` helpers build it, in a view whose test selector is
/// `tooltip: {text}` (so a view test can see which tooltip a hover opened).
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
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
