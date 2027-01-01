//! [`UpdateModal`]: the floating update window
//! (components/updater/UpdateModal.tsx, U30) over the banner's state and
//! the app's [`Updater`], drawn from [`crate::modal`]'s model in
//! `claudius_overlays::Overlay` (`width = 560`, no backdrop, draggable;
//! Escape closes it only while nothing runs, `dismissOnBackdrop =
//! !busy`).
//!
//! The banner ([`UpdaterBanner`]) owns it while it is open and the host
//! draws it while the status is the strip's. Its buttons go through the
//! banner: Download starts the download and closes the window (the strip
//! shows the progress), Restart now applies, the others close it.
//!
//! Above the steps, "What's new since v{current}": the banner's
//! [`ChangelogState`] for the offered version, its lists drawn by
//! claudius-release-notes' `ChangelogGroups` port. Its links ("See
//! releases on GitHub", "Full diff on GitHub") open in the browser through
//! the host ([`crate::banner_view::BannerEvent::External`]).
//!
//! Not drawn: the header drag (the Overlay port doesn't draw `draggable`
//! yet), and the progress bar's `transition-[width]`.

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::view::frame::Handler;
use claudius_overlays::view::style::Colors as OverlayColors;
use claudius_release_notes::view::changelog_groups_view;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, px, relative,
};

use crate::banner_view::UpdaterBanner;
use crate::changelog::ChangelogState;
use crate::draw::{Colors, alpha, h, icon, spinning_icon, step};
use crate::modal::{self, ButtonKind, ModalAction, ModalButton, Step, StepState};
use crate::updater::Updater;

/// The modal: see the [module docs](self).
pub struct UpdateModal {
    banner: WeakEntity<UpdaterBanner>,
    updater: Entity<Updater>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _observe: [Subscription; 2],
}

impl UpdateModal {
    /// The modal of `banner`, over `updater`; it redraws when either
    /// changes.
    pub fn new(
        banner: &Entity<UpdaterBanner>,
        updater: Entity<Updater>,
        cx: &mut Context<Self>,
    ) -> UpdateModal {
        let observe = [
            cx.observe(banner, |_, _, cx| cx.notify()),
            cx.observe(&updater, |_, _, cx| cx.notify()),
        ];
        UpdateModal {
            banner: banner.downgrade(),
            updater,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _observe: observe,
        }
    }

    /// The handle the frame tracks (so Escape reaches it).
    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn act(&mut self, action: ModalAction, window: &mut Window, cx: &mut Context<Self>) {
        self.banner
            .update(cx, |b, cx| b.modal_act(action, window, cx))
            .ok();
    }

    fn external(&mut self, url: String, cx: &mut Context<Self>) {
        self.banner.update(cx, |b, cx| b.external(url, cx)).ok();
    }
}

/// A step's row (`Step`): the 28 px circle (a check once done, the spinner
/// while active, the step's icon before), the label and its detail.
fn step_row(s: &Step, c: &Colors) -> AnyElement {
    let (border, bg, fg) = match s.state {
        StepState::Done => (
            step("emerald-500", 50.),
            step("emerald-500", 15.),
            step("emerald-400", 100.),
        ),
        StepState::Active => (alpha(c.accent, 50.), alpha(c.accent, 15.), h(c.accent)),
        StepState::Pending => (h(c.border), h(c.panel_2), h(c.muted)),
    };
    let glyph = match s.state {
        StepState::Done => icon("CheckCircle2", 16., fg),
        StepState::Active => spinning_icon("Loader2", 16., fg, "updater-step-spin"),
        StepState::Pending => icon(s.icon, 16., fg),
    };
    let (id, state) = (s.id, s.state);
    div()
        .debug_selector(move || id.into())
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .debug_selector(move || format!("{id}-{state:?}").to_lowercase())
                .flex()
                .flex_none()
                .size(px(28.))
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(glyph),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .map(|d| match s.state {
                            StepState::Pending => d.text_color(h(c.muted)),
                            _ => d.font_weight(FontWeight::MEDIUM),
                        })
                        .child(s.label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(h(c.muted))
                        .child(s.detail.clone()),
                ),
        )
        .into_any_element()
}

/// A text link in the accent colour (`hover:underline`).
fn link(
    id: &'static str,
    label: &'static str,
    c: &Colors,
    trailing: Option<AnyElement>,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .pressable(Role::Link, label, c.accent)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .text_color(h(c.accent))
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(label)
        .children(trailing)
        .on_click(on_click)
        .a11y()
        .into_any_element()
}

impl Render for UpdateModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(banner) = self.banner.upgrade() else {
            return div().into_any_element();
        };
        let (theme, current, version, changelog) = {
            let b = banner.read(cx);
            (
                b.theme(),
                b.current().to_owned(),
                b.memory().version.clone(),
                b.changelog(),
            )
        };
        let (status, size, restarting) = {
            let u = self.updater.read(cx);
            let size = u
                .pending()
                .and_then(|t| t.zip.as_ref())
                .and_then(|z| z.size);
            (u.status().clone(), size, u.restarting())
        };
        let m = modal::modal(&status, version.as_deref(), size);
        let c = Colors::of(theme);
        let muted = h(c.muted);

        let mut body = div()
            .id("updater-update-modal")
            .debug_selector(|| "updater-update-modal".into())
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(16.))
            .text_color(h(c.foreground));

        if let Some(state) = changelog {
            let content: AnyElement = match state {
                ChangelogState::Loading => div()
                    .debug_selector(|| "updater-changelog-loading".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .child(spinning_icon(
                        "Loader2",
                        14.,
                        muted,
                        "updater-changelog-spin",
                    ))
                    .child(modal::LOADING)
                    .into_any_element(),
                ChangelogState::Unavailable => div()
                    .debug_selector(|| "updater-changelog-unavailable".into())
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .child(modal::UNAVAILABLE)
                    .child(link(
                        "updater-changelog-releases",
                        modal::RELEASES_LINK,
                        &c,
                        None,
                        cx.listener(|this, _, _, cx| {
                            this.external(modal::RELEASES_HREF.into(), cx)
                        }),
                    ))
                    .into_any_element(),
                ChangelogState::Ready(log) => {
                    let list: AnyElement = if log.shown() == 0 {
                        div()
                            .debug_selector(|| "updater-changelog-internal".into())
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(muted)
                            .child(modal::INTERNAL_ONLY)
                            .into_any_element()
                    } else {
                        div()
                            .id("updater-changelog")
                            .debug_selector(|| "updater-changelog".into())
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .max_h(px(288.))
                            .overflow_y_scroll()
                            .scroll_focus_into_view(&self.scroll)
                            .pr(px(4.))
                            .child(changelog_groups_view(&log.groups, theme))
                            .into_any_element()
                    };
                    let compare = log.compare_url.clone();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(list)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(muted)
                                .children(modal::hidden_label(log.hidden()).map(|t| {
                                    div()
                                        .debug_selector(|| "updater-changelog-hidden".into())
                                        .child(t)
                                }))
                                .child(div().flex_1())
                                .child(link(
                                    "updater-changelog-diff",
                                    modal::FULL_DIFF,
                                    &c,
                                    Some(icon("ExternalLink", 12., h(c.accent))),
                                    cx.listener(move |this, _, _, cx| {
                                        this.external(compare.clone(), cx)
                                    }),
                                )),
                        )
                        .into_any_element()
                }
            };
            body = body.child(
                div()
                    .debug_selector(|| "updater-whats-new".into())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(h(c.border))
                    .pb(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(modal::WHATS_NEW)
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(muted)
                                    .child(modal::since_label(&current)),
                            ),
                    )
                    .child(content),
            );
        }

        let mut steps = div().flex().flex_col().gap(px(12.));
        for (i, s) in m.steps.iter().enumerate() {
            steps = steps.child(step_row(s, &c));
            if i == 0
                && let Some(p) = m.percent
            {
                steps = steps.child(
                    div()
                        .id("updater-modal-progress")
                        .debug_selector(|| "updater-modal-progress".into())
                        .role(Role::ProgressIndicator)
                        .aria_label(modal::PROGRESS_LABEL)
                        .aria_min_numeric_value(0.)
                        .aria_max_numeric_value(100.)
                        .aria_numeric_value(f64::from(p))
                        .h(px(6.))
                        .w_full()
                        .overflow_hidden()
                        .rounded_full()
                        .bg(h(c.panel_2))
                        .child(
                            div()
                                .h_full()
                                .w(relative(p.min(100) as f32 / 100.))
                                .rounded_full()
                                .bg(h(c.accent)),
                        ),
                );
            }
        }
        body = body.child(steps);

        if let Some(message) = m.error.clone() {
            body = body.child(
                div()
                    .debug_selector(|| "updater-modal-error".into())
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(step("amber-500", 40.))
                    .bg(step("amber-500", 10.))
                    .p(px(8.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(div().flex_none().mt(px(2.)).child(icon(
                        "AlertTriangle",
                        14.,
                        step("amber-400", 100.),
                    )))
                    .child(div().min_w_0().child(message)),
            );
        }

        let mut footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .pt(px(12.));
        for b in m.buttons.iter().copied() {
            let off = restarting && b.action == ModalAction::Apply;
            footer = footer.child(footer_button(b, off, &c, theme, cx));
        }
        body = body.child(footer);

        let entity = cx.entity().downgrade();
        let on_close: Handler = Rc::new(move |window, cx| {
            entity
                .update(cx, |m, cx| m.act(ModalAction::Close, window, cx))
                .ok();
        });
        let props = FrameProps {
            width: modal::WIDTH,
            backdrop: false,
            draggable: true,
            dismiss_on_backdrop: !m.busy,
            ..FrameProps::default()
        };
        Overlay::new("updater-modal", props, OverlayColors::of(theme), on_close)
            .title(m.title)
            .subtitle(modal::SUBTITLE)
            .track_focus(&self.focus)
            .child(body)
            .render(window, cx)
    }
}

/// A footer button: `rounded border px-3 py-1.5 text-xs`, plain
/// (`hover:bg-panel-2`) or tinted (`/40` border, `/15` fill, `/25` hover,
/// `font-medium`, its 14 px icon).
fn footer_button(
    b: ModalButton,
    off: bool,
    c: &Colors,
    theme: ThemeName,
    cx: &mut Context<UpdateModal>,
) -> AnyElement {
    let (border, bg, hover) = match b.kind {
        ButtonKind::Plain => (h(c.border), None, h(c.panel_2)),
        ButtonKind::Emerald => (
            step("emerald-500", 40.),
            Some(step("emerald-500", 15.)),
            step("emerald-500", 25.),
        ),
        ButtonKind::Accent => (
            alpha(c.accent, 40.),
            Some(alpha(c.accent, 15.)),
            alpha(c.accent, 25.),
        ),
    };
    let fg = h(c.foreground);
    div()
        .id(b.id)
        .debug_selector(move || b.id.into())
        .pressable_or_disabled(off, Role::Button, b.label, theme)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .when_some(bg, |d, bg| d.bg(bg).font_weight(FontWeight::MEDIUM))
        .when(off, |d| d.opacity(0.5))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .when_some(b.icon, |d, name| d.child(icon(name, 14., fg)))
        .child(b.label)
        .when(!off, |d| {
            d.hover(move |s| s.bg(hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.act(b.action, window, cx)))
        })
        .into_any_element()
}
