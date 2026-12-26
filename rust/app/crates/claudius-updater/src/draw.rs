//! Drawing helpers the banner and the modal share (U30): palette colours,
//! Tailwind steps at an opacity, lucide icons (still or turning) and
//! tooltips.

use std::time::Duration;

use claudius_gpui_theme::{ThemeName, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    AnimationExt as _, AnyElement, AnyView, App, Hsla, IntoElement, Styled as _, Window, div, px,
};

/// The palette's colours.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) foreground: Rgba,
    pub(crate) panel_2: Rgba,
    pub(crate) border: Rgba,
    pub(crate) muted: Rgba,
    pub(crate) accent: Rgba,
}

impl Colors {
    pub(crate) fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            foreground: p.foreground,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

/// A palette colour, opaque.
pub(crate) fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N` on a palette colour.
pub(crate) fn alpha(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

/// A Tailwind step at `pct` opacity (`emerald-500/40`).
pub(crate) fn step(name: &str, pct: f64) -> Hsla {
    let c = tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"));
    hsla(color::with_opacity(c, pct))
}

/// A lucide icon (`h-N w-N`), or its empty box when the set lacks it.
pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// [`icon`] turning as `animate-spin` (`spin 1s linear infinite`); GPUI
/// stills it under reduced motion, as `globals.css` does. `id` keys the
/// animation's clock.
pub(crate) fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .with_animation(
                id,
                gpui_kit::Animation::new(Duration::from_secs(1)).repeat(),
                |icon, delta| {
                    icon.transform(gpui_kit::Transformation::rotate(gpui_kit::percentage(
                        delta,
                    )))
                },
            )
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// A `title` as a tooltip.
pub(crate) fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}
