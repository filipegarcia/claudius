//! [`UpdaterCard`]: the Settings page's desktop "Self-update" card
//! (`ElectronUpdaterSettings`, UpdaterSettingsSection.tsx L230-307) over the
//! app's [`Updater`]. The page keeps one and draws it in the place of the
//! React section; it redraws whenever the updater's status changes.
//!
//! Top to bottom: the header ("Self-update", its subtitle, and "Open
//! updater", a link to `/updater` that the host follows), then one row: the
//! status icon, the status text and the status's buttons
//! ([`crate::card`]). The buttons are pressables (a role, a name, a tab
//! stop) that call the updater; without one (a page whose host gave it
//! none) the card reads `idle` and its buttons do nothing.
//!
//! Where GPUI draws differently from the browser: the header's title and
//! subtitle are the native Settings cards' (13 px semibold, 11 px), the card
//! frame is the native `card_plain`'s (640 px, `--panel`), and the `title`
//! the TS puts on one span of the text is a tooltip over the whole text.

use std::time::Duration;

use claudius_a11y::{A11yExt as _, Live, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, hsla, icons};
use claudius_self_update::UpdaterStatus;
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, AnyElement, AnyView, App, ClickEvent, Context, Entity, EventEmitter,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, TextRun,
    Window, div, px,
};

use crate::card::{
    self, Button, ButtonKind, OPEN_UPDATER, OPEN_UPDATER_HREF, SUBTITLE, Span, TITLE, Tone,
};
use crate::updater::Updater;

/// What the card asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardEvent {
    /// "Open updater": a `<Link href>` into the app (`/updater`).
    Navigate(&'static str),
}

/// The card: see the [module docs](self).
pub struct UpdaterCard {
    updater: Option<(Entity<Updater>, Subscription)>,
    theme: ThemeName,
}

impl EventEmitter<CardEvent> for UpdaterCard {}

impl UpdaterCard {
    /// A card with no updater yet (it reads `idle`).
    pub fn new(theme: ThemeName) -> UpdaterCard {
        UpdaterCard {
            updater: None,
            theme,
        }
    }

    /// Shows `updater`'s status from now on (a no-op when it already does).
    pub fn set_updater(&mut self, updater: Entity<Updater>, cx: &mut Context<Self>) {
        if self
            .updater
            .as_ref()
            .is_some_and(|(u, _)| u.entity_id() == updater.entity_id())
        {
            return;
        }
        let sub = cx.observe(&updater, |_, _, cx| cx.notify());
        self.updater = Some((updater, sub));
        cx.notify();
    }

    /// The updater it shows, if any.
    pub fn updater(&self) -> Option<&Entity<Updater>> {
        self.updater.as_ref().map(|(u, _)| u)
    }

    /// The palette it draws with.
    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// The status drawn: the updater's, else `idle`.
    pub fn status(&self, cx: &App) -> UpdaterStatus {
        self.updater
            .as_ref()
            .map_or(UpdaterStatus::Idle, |(u, _)| u.read(cx).status().clone())
    }

    fn press(&mut self, button: Button, cx: &mut Context<Self>) {
        if let Some((updater, _)) = &self.updater {
            updater.update(cx, |u, cx| u.act(button.action, cx));
        }
    }
}

/// The palette's colours.
struct Colors {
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
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }

    fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Foreground => hsla(self.foreground),
            Tone::Muted => hsla(self.muted),
            Tone::Accent => hsla(self.accent),
            Tone::Step(name) => step(name, 100.),
        }
    }
}

/// A Tailwind step at `pct` opacity (`emerald-500/40`).
fn step(name: &str, pct: f64) -> Hsla {
    let c = tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"));
    hsla(color::with_opacity(c, pct))
}

/// Tailwind's `/N` on a palette colour.
fn alpha(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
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

/// [`icon`] turning as `animate-spin` (`spin 1s linear infinite`); GPUI
/// stills it under reduced motion, as `globals.css` does.
fn spinning_icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .with_animation(
                "updater-spin",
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

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// The status text's spans as one wrapping run of text.
fn styled(spans: &[Span], c: &Colors, window: &Window) -> StyledText {
    let base = window.text_style().font();
    let mut text = String::new();
    let mut runs = Vec::new();
    for s in spans {
        if s.text.is_empty() {
            continue;
        }
        text.push_str(&s.text);
        let mut font = base.clone();
        if s.medium {
            font.weight = FontWeight::MEDIUM;
        }
        runs.push(TextRun {
            len: s.text.len(),
            font,
            color: c.tone(s.tone),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    StyledText::new(text).with_runs(runs)
}

/// One of the row's buttons: `flex shrink-0 items-center gap-1 rounded-md
/// border px-2 py-1`, its 12 px icon and label, in its kind's colours.
fn button(
    b: Button,
    c: &Colors,
    theme: ThemeName,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (border, bg, hover, text) = match b.kind {
        ButtonKind::Emerald => (
            step("emerald-500", 40.),
            step("emerald-500", 15.),
            step("emerald-500", 25.),
            step("emerald-100", 100.),
        ),
        ButtonKind::Amber => (
            step("amber-500", 40.),
            step("amber-500", 15.),
            step("amber-500", 25.),
            step("amber-100", 100.),
        ),
        ButtonKind::Plain => (
            hsla(c.border),
            hsla(c.panel_2),
            hsla(c.panel),
            hsla(c.foreground),
        ),
    };
    div()
        .id(b.id)
        .debug_selector(move || b.id.into())
        .pressable(Role::Button, b.label, theme)
        .a11y()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .hover(move |s| s.bg(hover))
        .px(px(8.))
        .py(px(4.))
        .text_color(text)
        .cursor_pointer()
        .child(icon(b.icon, 12., text))
        .child(b.label)
        .on_click(on_click)
}

impl Render for UpdaterCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let c = Colors::of(theme);
        let status = self.status(cx);
        let model = card::card(&status);
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(TITLE),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(hsla(c.muted))
                            .child(SUBTITLE),
                    ),
            )
            .child(
                div()
                    .id("updater-open")
                    .debug_selector(|| "updater-open".into())
                    .pressable(Role::Link, OPEN_UPDATER, theme)
                    .a11y()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(hsla(c.border))
                    .bg(hsla(c.panel_2))
                    .hover(|s| s.bg(hsla(Colors::of(theme).panel)))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .child(OPEN_UPDATER)
                    .child(icon("ExternalLink", 12., hsla(c.foreground)))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(CardEvent::Navigate(OPEN_UPDATER_HREF));
                    })),
            );
        let i = model.icon;
        let icon_color = c.tone(i.tone);
        let glyph = if i.spin {
            spinning_icon(i.name, 16., icon_color)
        } else {
            icon(i.name, 16., icon_color)
        };
        let plain = model.text.plain();
        let text = div()
            .id("updater-status-text")
            .debug_selector(|| "updater-status-text".into())
            .role(Role::Label)
            .aria_label(SharedString::from(plain))
            .min_w_0()
            .flex_1()
            .text_size(px(12.))
            .line_height(px(16.))
            .child(styled(&model.text.spans, &c, window))
            .when_some(model.text.title.clone(), |d, title| {
                d.tooltip(tooltip(title))
            })
            .a11y_live(Live::Polite);
        let mut row = div()
            .id("updater-status")
            .debug_selector(|| "updater-status".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(hsla(c.border))
            .bg(alpha(c.panel, 40.))
            .p(px(12.))
            .text_size(px(12.))
            .child(
                div()
                    .flex_none()
                    .debug_selector(move || format!("updater-icon-{}", i.name))
                    .child(glyph),
            )
            .child(text);
        for b in model.buttons {
            row = row.child(button(
                b,
                &c,
                theme,
                cx.listener(move |this, _, _, cx| this.press(b, cx)),
            ));
        }
        div()
            .id("updater-card")
            .debug_selector(|| "updater-card".into())
            .w(px(640.))
            .max_w_full()
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(hsla(c.border))
            .bg(hsla(c.panel))
            .text_color(hsla(c.foreground))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header)
            .child(row)
    }
}
