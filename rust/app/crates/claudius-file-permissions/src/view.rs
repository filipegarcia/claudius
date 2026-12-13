//! [`FilePermissionsModal`]: `FilePermissionsModal.tsx` on screen, in the
//! shared [`Overlay`] frame (`title`, `subtitle="Permissions"`,
//! `width={520}`), light and dark. "Allow & set up" runs the [`Priming`]'s
//! scan on the background executor; the host closes the modal on
//! [`ModalEvent::Close`] (the X, Escape, the backdrop, "Not now", "Done").
//!
//! Keyboard and VoiceOver access (U22j): the frame is a modal Dialog named
//! by its title, with the frame's Tab trap; "Done", "Not now" and "Allow &
//! set up" are `claudius-a11y` Buttons named by their text, and a `disabled`
//! one keeps its role and name and leaves the Tab order. The focus ring on
//! the accent-filled buttons is the foreground's (the accent's would not
//! show on them).

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, icons};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::view::style::{Colors, a, h, icon, step, tagged};
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, AnyElement, App, AppContext as _, Context, Div, EventEmitter, FocusHandle,
    FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, px,
};

use crate::modal::{
    ALLOW, BRIDGE_NOTE, DONE, EMPTY_NOTE, INTRO_1, INTRO_2, ModalModel, NOT_NOW, Run,
    SETTINGS_HINT, SUBTITLE, TITLE, WIDTH, row_detail,
};
use crate::priming::Priming;

/// What the modal asks of its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalEvent {
    /// `onClose`.
    Close,
}

/// The overlay's id: the panel is `file-permissions`, the frame adds
/// `-backdrop`, `-close`, `-title`, `-subtitle` and `-body`.
pub const ID: &str = "file-permissions";

pub struct FilePermissionsModal {
    model: ModalModel,
    priming: Option<Arc<dyn Priming>>,
    theme: ThemeName,
    focus: FocusHandle,
}

impl EventEmitter<ModalEvent> for FilePermissionsModal {}

impl FilePermissionsModal {
    /// A fresh modal at its intro; `priming` is the bridge (`None`: the
    /// desktop-only note, "Allow & set up" disabled).
    pub fn new(
        priming: Option<Arc<dyn Priming>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        FilePermissionsModal {
            model: ModalModel::new(priming.is_some()),
            priming,
            theme,
            focus: cx.focus_handle(),
        }
    }

    pub fn model(&self) -> &ModalModel {
        &self.model
    }

    /// What the host focuses while the modal is open (Escape reaches the
    /// frame through it).
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// `handleAllow`: the scan, then its results. The scan finishes (and
    /// writes its marker) even if the modal closes first, as the IPC call
    /// does.
    pub fn allow(&mut self, cx: &mut Context<Self>) {
        let Some(priming) = self.priming.clone() else {
            return;
        };
        if !self.model.allow() {
            return;
        }
        let scan = cx.background_spawn(priming.run_scan());
        cx.spawn(async move |this, cx| {
            let results = scan.await;
            this.update(cx, |v, cx| {
                v.model.scanned(results);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// `onClose`.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(ModalEvent::Close);
    }

    /// Changes the model directly (the screenshots' states).
    pub fn act(&mut self, f: impl FnOnce(&mut ModalModel), cx: &mut Context<Self>) {
        f(&mut self.model);
        cx.notify();
    }

    fn intro(&self, c: &Colors) -> Div {
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .mt(px(2.))
                    .children(icon("FolderLock", 20., h(c.accent))),
            )
            .child(
                div()
                    .debug_selector(|| format!("{ID}-intro"))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .min_w_0()
                    .text_color(h(c.muted))
                    .child(paragraph(&INTRO_1, h(c.foreground)))
                    .child(paragraph(&INTRO_2, h(c.foreground))),
            )
    }

    fn results(&self, c: &Colors) -> Option<Div> {
        let list = self.model.list()?;
        let mut ul = div()
            .debug_selector(|| format!("{ID}-results"))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .p(px(12.));
        if list.is_empty() {
            ul = ul.child(
                div()
                    .debug_selector(|| format!("{ID}-empty"))
                    .text_size(px(12.))
                    .line_height(px(LINE_12))
                    .text_color(h(c.muted))
                    .child(EMPTY_NOTE),
            );
        }
        for r in list {
            let (mark, tone) = if r.ok {
                ("Check", "emerald-500")
            } else {
                ("X", "red-500")
            };
            let sel = format!("{ID}-row-{}", r.category);
            ul = ul.child(
                div()
                    .debug_selector(move || sel)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .line_height(px(LINE_12))
                    .child(div().flex_none().children(icon(mark, 14., h(step(tone)))))
                    .child(
                        div()
                            .flex_none()
                            .text_color(h(c.foreground))
                            .child(r.category.clone()),
                    )
                    .when_some(row_detail(r), |d, detail| {
                        d.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(h(c.muted))
                                .child(detail),
                        )
                    }),
            );
        }
        Some(ul)
    }

    fn buttons(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .pt(px(4.));
        if self.model.shows_done() {
            return row.child(
                accent_button(format!("{ID}-done"), c, false)
                    .child(DONE)
                    // FilePermissionsModal.tsx:142-147.
                    .pressable(Role::Button, DONE, c.foreground)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .a11y(),
            );
        }
        let not_now_disabled = self.model.not_now_disabled();
        let not_now = tagged(format!("{ID}-not-now"))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .text_size(px(13.))
            .line_height(px(LINE_13))
            .child(NOT_NOW)
            // FilePermissionsModal.tsx:150-156: `disabled` while scanning.
            .map(|d| {
                if not_now_disabled {
                    d.opacity(0.5).role(Role::Button).aria_label(NOT_NOW)
                } else {
                    d.cursor_pointer()
                        .hover(|s| s.bg(h(c.panel_2)))
                        .pressable(Role::Button, NOT_NOW, c.accent)
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                }
            })
            .a11y_disabled(not_now_disabled);
        let allow_disabled = self.model.allow_disabled();
        let allow = accent_button(format!("{ID}-allow"), c, allow_disabled)
            .when(self.model.spinner(), |d| d.child(spinner()))
            .child(ALLOW)
            // FilePermissionsModal.tsx:157-164: `disabled` without the
            // bridge or while scanning.
            .map(|d| {
                if allow_disabled {
                    d.role(Role::Button).aria_label(ALLOW)
                } else {
                    // The press disables the button under the focus, and
                    // a focus on nothing drawn is out of Escape's reach: it
                    // goes back to the modal, as a browser's goes to the
                    // body.
                    d.pressable(Role::Button, ALLOW, c.foreground)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.allow(cx);
                            window.focus(&this.focus, cx);
                        }))
                }
            })
            .a11y_disabled(allow_disabled);
        row.child(not_now).child(allow)
    }
}

/// `text-[12px]` and `text-[13px]` under the body's `text-sm`: Tailwind's
/// `--text-sm--line-height` is the ratio 1.25 / 0.875, which they inherit.
const LINE_RATIO: f32 = 1.25 / 0.875;
const LINE_12: f32 = 12. * LINE_RATIO;
const LINE_13: f32 = 13. * LINE_RATIO;

/// A paragraph of runs: the `text-[var(--foreground)]` spans highlighted.
fn paragraph(runs: &[Run], foreground: Hsla) -> StyledText {
    let mut text = String::new();
    let mut spans: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (run, strong) in runs {
        let start = text.len();
        text.push_str(run);
        if *strong {
            spans.push((
                start..text.len(),
                HighlightStyle {
                    color: Some(foreground),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(text).with_highlights(spans)
}

/// The accent button (`bg-[var(--accent)] text-white font-medium`, 90%
/// on hover, 50% while disabled).
fn accent_button(id: String, c: &Colors, disabled: bool) -> gpui_kit::Stateful<Div> {
    tagged(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(h(c.accent))
        .text_color(gpui_kit::white())
        .text_size(px(13.))
        .line_height(px(LINE_13))
        .font_weight(FontWeight::MEDIUM)
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)))
}

/// `<Loader2 className="h-3.5 w-3.5 animate-spin" />`.
fn spinner() -> AnyElement {
    let sel = format!("{ID}-spinner");
    match icons::icon("Loader2") {
        Some(i) => div()
            .debug_selector(move || sel)
            .flex_none()
            .child(
                Icon::new(i)
                    .size(px(14.))
                    .text_color(gpui_kit::white())
                    .with_animation(
                        "file-permissions-spin",
                        gpui_kit::Animation::new(Duration::from_secs(1)).repeat(),
                        |icon, delta| {
                            icon.transform(gpui_kit::Transformation::rotate(gpui_kit::percentage(
                                delta,
                            )))
                        },
                    ),
            )
            .into_any_element(),
        None => div().size(px(14.)).into_any_element(),
    }
}

impl Render for FilePermissionsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(16.))
            .text_size(px(14.))
            .line_height(px(20.))
            .child(self.intro(&c))
            .children(self.results(&c))
            .when(self.model.shows_hint(), |d| {
                d.child(
                    div()
                        .debug_selector(|| format!("{ID}-hint"))
                        .text_size(px(12.))
                        .line_height(px(LINE_12))
                        .text_color(h(c.muted))
                        .child(SETTINGS_HINT),
                )
            })
            .when(self.model.shows_bridge_note(), |d| {
                d.child(
                    div()
                        .debug_selector(|| format!("{ID}-bridge-note"))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(a(c.panel_2, 40.))
                        .p(px(8.))
                        .text_size(px(12.))
                        .line_height(px(LINE_12))
                        .text_color(h(c.muted))
                        .child(BRIDGE_NOTE),
                )
            })
            .child(self.buttons(&c, cx));
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(ID, FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(body)
            .render(window, cx)
    }
}
