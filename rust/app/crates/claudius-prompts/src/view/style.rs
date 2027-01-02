//! The cards' colors and the few controls they share (buttons, badges,
//! the modal backdrop), after the React cards' Tailwind classes.

use claudius_a11y::{A11yExtra, Pressable as _, Role};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked_text};
use claudius_gpui_theme::{ThemeName, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Div, FontWeight, Hsla, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, div, px, relative,
};

/// The palette colors the cards use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub theme: ThemeName,
    pub background: Rgba,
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
            theme,
            background: p.background,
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

/// Over a card that came back: why ([`claudius_client::prompts::ANSWER_FAILED`]
/// of the prompt it shows).
pub fn answer_failed(prompt: &serde_json::Value, c: &Colors) -> Option<Div> {
    let why = prompt
        .get(claudius_client::prompts::ANSWER_FAILED)?
        .as_str()?;
    Some(
        div()
            .debug_selector(|| "prompt-answer-failed".into())
            .w_full()
            .rounded(px(6.))
            .border_1()
            .border_color(a(step("amber-500"), 50.))
            .bg(h(c.panel))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(tint(c, "amber-300", "amber-700"))
            .child(why.to_owned()),
    )
}

/// A palette color.
pub fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N` on a color.
pub fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

/// The darker Tailwind v4 steps the light palettes take for the tints
/// (`theme.css`); claudius-theme lists only the steps the TS uses.
const LIGHT_STEPS: [(&str, &str); 5] = [
    ("amber-700", "oklch(55.5% 0.163 48.998)"),
    ("emerald-700", "oklch(50.8% 0.118 165.612)"),
    ("sky-700", "oklch(50% 0.134 242.749)"),
    ("violet-600", "oklch(54.1% 0.281 293.009)"),
    ("violet-700", "oklch(49.1% 0.27 292.581)"),
];

/// A Tailwind step (`amber-300`).
pub fn step(name: &str) -> Rgba {
    tailwind::color(name)
        .or_else(|| {
            LIGHT_STEPS
                .iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, src)| color::parse(src))
        })
        .unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

/// The light-on-dark Tailwind tints (`text-amber-300`) read badly on the
/// light palettes; there the card takes the darker step.
pub fn tint(c: &Colors, dark_step: &str, light_step: &str) -> Hsla {
    h(step(if c.dark { dark_step } else { light_step }))
}

pub fn white() -> Hsla {
    gpui_kit::white()
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)).text_color(color))
}

/// An icon in its parent's text color, which a hover on the parent changes.
pub fn plain_icon(name: &str, size: f32) -> Option<Icon> {
    icons::icon(name).map(|i| Icon::new(i).size(px(size)))
}

/// A clickable element with an id and a test selector.
pub fn clickable(id: impl Into<SharedString>) -> Stateful<Div> {
    let id: SharedString = id.into();
    let sel = id.to_string();
    div().id(id).debug_selector(move || sel).cursor_pointer()
}

/// A card header's icon button (`rounded p-1 text-[var(--muted)]
/// hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]`): the caller
/// makes it pressable. The icon takes the button's text color.
pub fn header_button(id: impl Into<SharedString>, icon_name: &str, c: &Colors) -> Stateful<Div> {
    let (fg, bg) = (h(c.foreground), h(c.panel_2));
    clickable(id)
        .rounded(px(4.))
        .p(px(4.))
        .text_color(h(c.muted))
        .hover(move |s| s.bg(bg).text_color(fg))
        .children(plain_icon(icon_name, 16.))
}

/// The button looks the cards use.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// `bg-[var(--accent)] text-white`.
    Primary,
    /// `border bg-[var(--panel)]`.
    Secondary,
    /// `border-red-500/40 bg-red-500/10 text-red-300`.
    Danger,
    /// `bg-red-500/90 text-white`.
    DangerSolid,
    /// The auto-mode tip's `border-[var(--accent)]/40 bg-[var(--accent)]/10`.
    AccentSoft,
    /// The plan's Accept beside "use auto mode": `border-[var(--accent)]/50
    /// bg-[var(--panel)] text-[var(--accent)]`.
    AccentOutline,
    /// The plan's "Send feedback": `border-violet-500/50 bg-violet-500/15
    /// text-violet-100`.
    Violet,
}

impl Look {
    /// The label's and the icon's color.
    fn text(self, c: &Colors) -> Hsla {
        match self {
            Look::Primary | Look::DangerSolid => white(),
            Look::Secondary => h(c.foreground),
            Look::Danger => tint(c, "red-300", "red-600"),
            Look::AccentSoft | Look::AccentOutline => h(c.accent),
            Look::Violet => tint(c, "violet-100", "violet-700"),
        }
    }

    /// The look under the pointer (its `hover:` classes).
    fn hover(self, s: StyleRefinement, c: &Colors) -> StyleRefinement {
        match self {
            Look::Primary => s.opacity(0.9),
            Look::Secondary | Look::AccentOutline => s.bg(h(c.panel_2)),
            Look::Danger => s.bg(a(step("red-500"), 20.)),
            Look::DangerSolid => s.bg(h(step("red-500"))),
            Look::AccentSoft => s.bg(a(c.accent, 20.)),
            Look::Violet => s.bg(a(step("violet-500"), 25.)),
        }
    }
}

/// A button: `px-3 py-1.5 text-sm rounded-md` (`small`: `text-xs`).
/// `disabled` is `<button disabled>` (`disabled:opacity-40`): out of the Tab
/// order, and the caller adds its click only while enabled.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    look: Look,
    small: bool,
    disabled: bool,
    c: &Colors,
) -> A11yExtra<Stateful<Div>> {
    let label: SharedString = label.into();
    button_base(id, look, small, disabled, c)
        .child(label.clone())
        .when(disabled, |b| b.opacity(0.4).cursor_default())
        .pressable_or_disabled(disabled, Role::Button, label, c.accent)
}

/// A small [`button`] whose label wraps inside its row, for one that quotes
/// a rule of any length.
pub fn wrapping_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    look: Look,
    c: &Colors,
) -> A11yExtra<Stateful<Div>> {
    let label: SharedString = label.into();
    button_base(id, look, true, false, c)
        .flex_initial()
        .min_w_0()
        .max_w_full()
        .child(div().min_w_0().whitespace_normal().child(label.clone()))
        .pressable_or_disabled(false, Role::Button, label, c.accent)
}

/// A disabled button keeps its look under the pointer
/// (`disabled:opacity-40` comes after `hover:`).
fn button_base(
    id: impl Into<SharedString>,
    look: Look,
    small: bool,
    disabled: bool,
    c: &Colors,
) -> Stateful<Div> {
    let base = clickable(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(if small { 10. } else { 12. }))
        .py(px(if small { 4. } else { 6. }))
        .rounded(px(6.))
        .text_size(px(if small { 12. } else { 14. }))
        .line_height(px(if small { 16. } else { 20. }))
        .flex_none()
        .text_color(look.text(c))
        .when(!disabled, |b| b.hover(|s| look.hover(s, c)));
    match look {
        Look::Primary => base.bg(h(c.accent)),
        Look::Secondary => base.border_1().border_color(h(c.border)).bg(h(c.panel)),
        Look::Danger => base
            .border_1()
            .border_color(a(step("red-500"), 40.))
            .bg(a(step("red-500"), 10.)),
        Look::DangerSolid => base.bg(a(step("red-500"), 90.)),
        Look::AccentSoft => base
            .border_1()
            .border_color(a(c.accent, 40.))
            .bg(a(c.accent, 10.))
            .font_weight(FontWeight::MEDIUM),
        Look::AccentOutline => base
            .border_1()
            .border_color(a(c.accent, 50.))
            .bg(h(c.panel)),
        Look::Violet => base
            .border_1()
            .border_color(a(step("violet-500"), 50.))
            .bg(a(step("violet-500"), 15.)),
    }
}

/// A [`button`] with a leading icon (`<Check /> Accept`), `disabled` as
/// [`button`]'s.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon_name: &str,
    label: impl Into<SharedString>,
    look: Look,
    disabled: bool,
    c: &Colors,
) -> A11yExtra<Stateful<Div>> {
    let label: SharedString = label.into();
    button_base(id, look, false, disabled, c)
        .children(icon(icon_name, 14., look.text(c)))
        .child(label.clone())
        .when(disabled, |b| b.opacity(0.4).cursor_default())
        .pressable_or_disabled(disabled, Role::Button, label, c.accent)
}

/// The page's line height: Tailwind's preflight gives `html` a unitless
/// `line-height: 1.5`, so every text that sets only a size (`text-[11px]`,
/// `text-[10px]`, `text-[9px]`) has lines 1.5 times that size.
pub const PAGE_LEADING: f32 = 1.5;

/// `text-sm`'s line: Tailwind's `--text-sm--line-height`, `calc(1.25 /
/// 0.875)` of its 14 px, 20 px. A card header's title is `mt-0.5 text-sm`
/// (Overlay.tsx:168, PermissionPrompt.tsx:192, McpElicitationPrompt.tsx:131).
pub const TEXT_SM_LINE: f32 = 20.;

/// A rounded pill (`rounded-full border px-1.5 py-0.5 font-mono text-[9px]`,
/// PermissionPrompt.tsx:164, McpElicitationPrompt.tsx:118): its line is the
/// page's 1.5, so it is 13.5 + 2 x 2 + 2 = 19.5 px tall, as in Chromium,
/// and a header's caps row with one is that tall. A name wider than the
/// row wraps in it.
pub fn pill(text: impl Into<SharedString>, fg: Hsla, border: Hsla, bg: Hsla) -> Div {
    div()
        .min_w_0()
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(6.))
        .py(px(2.))
        .font_family(claudius_gpui_theme::fonts::MONO)
        .text_size(px(9.))
        .line_height(relative(PAGE_LEADING))
        .text_color(fg)
        .child(text.into())
}

/// A button's `title`: its tooltip, and what a screen reader says after its
/// name, before `more`.
pub fn titled(
    button: A11yExtra<Stateful<Div>>,
    title: impl Into<SharedString>,
    more: &str,
) -> A11yExtra<Stateful<Div>> {
    let title: SharedString = title.into();
    let description = match more {
        "" => title.clone(),
        more => format!("{title}. {more}").into(),
    };
    button
        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
        .aria_description(description)
}

/// A `title` on what is no button (none when empty).
pub fn hinted(el: Stateful<Div>, title: impl Into<SharedString>) -> Stateful<Div> {
    let title: SharedString = title.into();
    if title.is_empty() {
        return el;
    }
    el.tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx))
}

/// `el` read out as `text`, the text drawn in it: one static text, whatever the
/// element's lines and highlights. `id` is its own within the card.
pub fn said(el: Div, id: &'static str, text: impl Into<SharedString>) -> Stateful<Div> {
    el.id(id).role(Role::Label).aria_value(text)
}

/// The dimmed backdrop a modal card sits on (`fixed inset-0 bg-black/60`),
/// over the window (U21c2q); it takes the pointer so nothing behind is
/// clicked.
pub fn backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui_kit::black().opacity(0.6))
        .occlude()
}

/// `rounded-xl`: the permission and elicitation cards' and the plan
/// panel's corners (PermissionPrompt.tsx:152, McpElicitationPrompt.tsx:108,
/// Overlay.tsx:152).
pub const PANEL_RADIUS: f32 = 12.;

pub use claudius_gpui_theme::rounded::{clipped_fill, inner_radius};

/// A card's panel: `rounded-xl border bg-[var(--panel)] shadow-2xl`.
pub fn panel(c: &Colors, width: f32) -> Div {
    div()
        .w(px(width))
        .max_w(gpui_kit::relative(0.92))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(PANEL_RADIUS))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel))
        .shadow_2xl()
        .text_color(h(c.foreground))
}

/// `text-[11px] uppercase tracking-wide text-[var(--muted)]`. The class sets
/// no line height, so the line is the page's 1.5 of the size: 16.5 px, and
/// 15 px for the callers that make it `text-[10px]` (the relative height
/// follows their size, as the inherited `1.5` does). The letters are
/// `0.025em` apart in lines that wrap (U43a3, `tracking::tracked_text`):
/// the ask's question header and "Preview · {label}" can be long.
pub fn caps(text: impl Into<SharedString>, c: &Colors) -> Div {
    let t: SharedString = text.into();
    div()
        .text_size(px(11.))
        .line_height(relative(PAGE_LEADING))
        .text_color(h(c.muted))
        .child(tracked_text(t.to_uppercase(), TRACKING_WIDE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_the_cards_use_resolves() {
        for name in [
            "amber-200",
            "amber-300",
            "amber-400",
            "amber-500",
            "amber-700",
            "emerald-200",
            "emerald-300",
            "emerald-400",
            "emerald-700",
            "red-300",
            "red-400",
            "red-500",
            "red-600",
            "sky-200",
            "sky-500",
            "sky-700",
            "violet-100",
            "violet-200",
            "violet-300",
            "violet-500",
            "violet-600",
            "violet-700",
        ] {
            let _ = step(name);
        }
    }
}
