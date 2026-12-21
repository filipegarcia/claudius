//! [`BashViewerView`]: `BashViewer.tsx` on screen (U28a), in the shared
//! overlay frame (`width={720}`), light and dark. It follows the chat it
//! was opened over: the shell's live copy and the transcript's output, on
//! every change of the chat's feed, and its elapsed time on a one-second
//! clock. New output scrolls into view while the reader is near the
//! bottom (it opens at the bottom). "Copy output" puts the output on the
//! clipboard; the host closes it on [`BashViewerEvent::Close`] (the X,
//! Escape, the backdrop, "Close").

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role};
use claudius_client::types::BackgroundBash;
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::view::frame::caps;
use claudius_overlays::view::style::{Colors, a, h, icon, step, tagged};
use claudius_status::StatusTarget;
use claudius_theme::Theme as Tokens;
use futures::StreamExt as _;
use gpui_kit::{
    App, ClipboardItem, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};

use crate::bash_viewer::{self, BashViewerModel, CLOSE, NOTE, WIDTH};

/// The overlay's id: the panel is `bash-viewer`, the frame adds
/// `-backdrop`, `-close`, `-title`, `-subtitle` and `-body`.
pub const ID: &str = "bash-viewer";

/// What the viewer asks of its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BashViewerEvent {
    /// `onClose` (`setOpenBash(null)`).
    Close,
}

pub struct BashViewerView {
    target: Arc<dyn StatusTarget>,
    /// The shell the row handed over (`openBash`), for when the chat no
    /// longer has it.
    opened: BackgroundBash,
    model: BashViewerModel,
    theme: ThemeName,
    fixed_now: Option<f64>,
    /// `copyTick`.
    copies: u32,
    scroll: ScrollHandle,
    focus: FocusHandle,
    ticks: usize,
    _listen: Task<()>,
    _ticker: Task<()>,
}

impl EventEmitter<BashViewerEvent> for BashViewerView {}

impl BashViewerView {
    /// The viewer of `opened` over the chat `target` reads.
    pub fn new(
        target: Arc<dyn StatusTarget>,
        opened: BackgroundBash,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut changes = target.changes();
        let listen = cx.spawn(async move |this, cx| {
            while changes.next().await.is_some() {
                if this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        // `setInterval(() => setNow(Date.now()), 1000)`.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    this.ticks += 1;
                    if let Some(now) = &mut this.fixed_now {
                        *now += 1000.;
                    }
                    this.refresh(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let model = BashViewerModel::new(&opened, &[], 0.);
        let scroll = ScrollHandle::new();
        // The mount's effect: the reader starts near the bottom.
        scroll.scroll_to_bottom();
        let mut view = BashViewerView {
            target,
            opened,
            model,
            theme,
            fixed_now: None,
            copies: 0,
            scroll,
            focus: cx.focus_handle(),
            ticks: 0,
            _listen: listen,
            _ticker: ticker,
        };
        view.read_model();
        view
    }

    pub fn model(&self) -> &BashViewerModel {
        &self.model
    }

    /// The tool-use id of the shell it shows.
    pub fn tool_use_id(&self) -> &str {
        &self.opened.tool_use_id
    }

    /// How many times "Copy output" copied.
    pub fn copies(&self) -> u32 {
        self.copies
    }

    /// The clock's ticks so far.
    pub fn ticks(&self) -> usize {
        self.ticks
    }

    /// What the host focuses while it's open (Escape reaches the frame
    /// through it).
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The output's scroll.
    pub fn scroll_handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// Fixes the clock (each tick then moves it a second): the tests and
    /// the screenshots.
    pub fn set_now(&mut self, now_ms: f64, cx: &mut Context<Self>) {
        self.fixed_now = Some(now_ms);
        self.refresh(cx);
    }

    fn now(&self) -> f64 {
        self.fixed_now
            .unwrap_or_else(|| claudius_core::now_ms() as f64)
    }

    /// Reads the chat again: the live shell, its output. New output
    /// scrolls to the bottom while the reader is near it (the effect on
    /// `[out]`, BashViewer.tsx:61-66).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let was = self.model.out.clone();
        self.read_model();
        if self.model.out != was && self.near_bottom() {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn read_model(&mut self) {
        let now = self.now();
        let opened = &self.opened;
        let mut model = None;
        self.target.read(&mut |s| {
            let live = bash_viewer::live_bash(opened, s);
            model = Some(BashViewerModel::new(&live, &s.messages, now));
        });
        // Without the chat: the shell as handed over, no output.
        self.model = model.unwrap_or_else(|| BashViewerModel::new(opened, &[], now));
    }

    /// `isNearBottomRef` as of the last scroll: the output's distance from
    /// the bottom at its last layout.
    pub fn near_bottom(&self) -> bool {
        let max = f32::from(self.scroll.max_offset().y);
        let top = -f32::from(self.scroll.offset().y);
        bash_viewer::near_bottom(max, top, 0.)
    }

    /// `onCopy`: the output on the clipboard, and "Copied!".
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.model.out.clone()));
        self.copies += 1;
        cx.notify();
    }

    /// `onClose`.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(BashViewerEvent::Close);
    }
}

/// `rounded-md border border-[var(--border)] px-3 py-1.5 text-xs`.
fn button(sel: &'static str, c: &Colors) -> gpui_kit::Stateful<gpui_kit::Div> {
    tagged(sel)
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .cursor_pointer()
}

impl Render for BashViewerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let background = h(Tokens::of(self.theme).palette.background);
        let m = &self.model;
        let vh = f32::from(window.viewport_size().height);
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_family(fonts::MONO)
            .children(icon("Terminal", 14., h(c.accent)))
            .child(
                div()
                    .debug_selector(|| format!("{ID}-command"))
                    .min_w_0()
                    .child(m.title.clone()),
            );
        // The chip: `killed` quiet, `running` emerald.
        let (chip_bg, chip_fg) = if m.killed {
            (h(c.panel_2), h(c.muted))
        } else {
            (a(step("emerald-500"), 15.), h(step("emerald-200")))
        };
        let subtitle = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| format!("{ID}-status"))
                    .rounded(px(4.))
                    .bg(chip_bg)
                    .text_color(chip_fg)
                    .px(px(6.))
                    .py(px(1.))
                    .child(caps(m.status)),
            )
            .child(
                div()
                    .debug_selector(|| format!("{ID}-elapsed"))
                    .child(caps(&m.elapsed)),
            )
            .children(m.id.as_ref().map(|id| {
                div()
                    .debug_selector(|| format!("{ID}-id"))
                    .font_family(fonts::MONO)
                    .child(caps(id))
            }));
        let note = div()
            .debug_selector(|| format!("{ID}-note"))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(10.))
            .line_height(px(15.))
            .text_color(h(c.muted))
            .child(NOTE);
        let output = tagged(format!("{ID}-output"))
            .flex_none()
            .max_h(px(vh * 0.6))
            .overflow_y_scroll()
            .bg(background)
            .p(px(12.))
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .line_height(px(16.))
            .child(m.shown().to_owned())
            .scroll_focus_into_view(&self.scroll)
            .keyboard_scroll(self.theme);
        let copy_label = bash_viewer::copy_label(self.copies);
        let copy = button("bash-viewer-copy", &c)
            .bg(h(c.panel))
            .hover(|d| d.bg(h(c.panel_2)))
            .pressable(Role::Button, copy_label, self.theme)
            .children(icon("Copy", 12., h(c.foreground)))
            .child(copy_label)
            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
            .a11y();
        let close = button("bash-viewer-close-button", &c)
            .ml_auto()
            .bg(h(c.panel_2))
            .hover(|d| d.bg(h(c.panel)))
            .pressable(Role::Button, CLOSE, self.theme)
            .child(CLOSE)
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .a11y();
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            .px(px(16.))
            .py(px(12.))
            .child(copy)
            .child(close);
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(ID, FrameProps::with_width(WIDTH), c, on_close)
            .title(title)
            // The title is an element (icon + command), so name the Dialog
            // explicitly from the command text (U22h4).
            .name(m.title.clone())
            .subtitle_element(subtitle)
            .track_focus(&self.focus)
            .child(note)
            .child(output)
            .child(footer)
            .render(window, cx)
    }
}
