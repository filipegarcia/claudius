//! [`WorktreesOverlayView`]: `WorktreesOverlay.tsx` on screen, in the
//! [`Overlay`] frame (640 wide): the intro strip with Refresh, then
//! "Loading…", the error box or the empty line over the list (each
//! worktree's path, the current one's badge, "Open session", and its
//! branch, head and flags). The view lists over an [`OverlayData`];
//! "Open session" hands the path to the host
//! ([`WorktreesEvent::Open`]).
//!
//! Not drawn as the TS: the Refresh button sits at the strip's right edge
//! (the TS's flows inline after the text).

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};

use super::frame::Overlay;
use super::style::{Colors, a, h, icon, step, tagged};
use crate::data::{OverlayData, OverlayRequest};
use crate::frame::FrameProps;
use crate::worktrees::{
    CURRENT, EMPTY_CODE, EMPTY_LEAD, EMPTY_TAIL, INTRO, LOADING, OPEN, REFRESH, TITLE, WIDTH,
    WorktreeRow, WorktreesModel, subtitle,
};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreesEvent {
    /// `onClose` (the X, Escape, the backdrop).
    Close,
    /// `onOpen(path)`: a fresh session in that worktree.
    Open(String),
}

pub struct WorktreesOverlayView {
    model: WorktreesModel,
    data: Arc<dyn OverlayData>,
    colors: Colors,
    focus: FocusHandle,
    /// The fetch out (replacing it aborts the older one).
    fetch: Option<Task<()>>,
}

impl EventEmitter<WorktreesEvent> for WorktreesOverlayView {}

impl WorktreesOverlayView {
    /// The picker over the session's cwd, its listing sent at once.
    pub fn new(
        cwd: Option<&str>,
        data: Arc<dyn OverlayData>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut model = WorktreesModel::new(cwd);
        let next = model.fetch();
        let mut view = WorktreesOverlayView {
            model,
            data,
            colors: Colors::of(theme),
            focus,
            fetch: None,
        };
        view.send(next, cx);
        view
    }

    fn send(&mut self, next: Option<(u64, OverlayRequest)>, cx: &mut Context<Self>) {
        let Some((generation, OverlayRequest::Worktrees { cwd })) = next else {
            return;
        };
        let reply = self.data.worktrees(&cwd);
        self.fetch = Some(cx.spawn(async move |this, cx| {
            let fetched = reply.await;
            this.update(cx, |this, cx| {
                if this.model.on_listed(generation, &fetched) {
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    pub fn model(&self) -> &WorktreesModel {
        &self.model
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    pub fn focus(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorktreesEvent::Close);
    }

    /// The session's cwd: another one than it shows is listed (the effect
    /// on `cwd`, GF290).
    pub fn set_cwd(&mut self, cwd: Option<&str>, cx: &mut Context<Self>) {
        if self.model.cwd() != cwd {
            self.model.set_cwd(cwd);
            let next = self.model.fetch();
            self.send(next, cx);
            cx.notify();
        }
    }

    /// Refresh: loading again, and a new listing (the one out is
    /// aborted).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let next = self.model.refresh();
        cx.notify();
        self.send(next, cx);
    }

    /// A row's "Open session" (disabled on the current worktree).
    pub fn open(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(path) = self.model.open(path) {
            cx.emit(WorktreesEvent::Open(path));
        }
    }

    fn small(&self) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .line_height(px(16.))
    }

    fn row(&self, i: usize, row: WorktreeRow, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let w = row.worktree;
        let weak = cx.entity().downgrade();
        let path = w.path.clone();
        let badge = row.current.then(|| {
            div()
                .debug_selector(move || format!("worktree-current-{i}"))
                .rounded(px(6.))
                .border_1()
                .border_color(a(c.accent, 40.))
                .bg(a(c.accent, 10.))
                .px(px(6.))
                .py(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(h(c.accent))
                .child(CURRENT)
        });
        // By path, as the web's `key` (GF594).
        let open = div()
            .id(SharedString::from(format!("worktree-open-{}", w.path)))
            .debug_selector(move || format!("worktree-open-{i}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .bg(h(c.accent))
            .px(px(8.))
            .py(px(2.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(gpui_kit::white())
            .children(icon("Plus", 12., gpui_kit::white()))
            .child(OPEN)
            // `disabled={w.path === cwd}`: `disabled:opacity-40`, and no
            // Tab stop.
            .when(row.current, |d| d.opacity(0.4))
            .when(!row.current, |d| {
                d.cursor_pointer().hover(|d| d.opacity(0.9))
            })
            .clickable_or_disabled(
                row.current,
                Role::Button,
                OPEN,
                c.accent,
                move |_, _, cx| {
                    weak.update(cx, |v, cx| v.open(&path, cx)).ok();
                },
            );
        let red = h(step("red-300"));
        let amber = h(step("amber-300"));
        let mut meta: Vec<AnyElement> = Vec::new();
        if let Some(b) = &w.branch {
            meta.push(
                self.small()
                    .children(icon("GitBranch", 12., h(c.muted)))
                    .child(
                        div()
                            .font_family(fonts::MONO)
                            .child(SharedString::from(b.clone())),
                    )
                    .into_any_element(),
            );
        }
        if w.detached {
            meta.push(
                self.small()
                    .text_color(amber)
                    .child("detached")
                    .into_any_element(),
            );
        }
        if w.bare {
            meta.push(self.small().child("bare").into_any_element());
        }
        if let Some(head) = w.short_head() {
            meta.push(
                self.small()
                    .font_family(fonts::MONO)
                    .opacity(0.7)
                    .child(SharedString::from(head))
                    .into_any_element(),
            );
        }
        if w.locked {
            meta.push(
                self.small()
                    .text_color(red)
                    .children(icon("Lock", 12., red))
                    .child("locked")
                    .into_any_element(),
            );
        }
        if w.prunable {
            meta.push(
                self.small()
                    .text_color(amber)
                    .children(icon("AlertTriangle", 12., amber))
                    .child("prunable")
                    .into_any_element(),
            );
        }
        tagged(SharedString::from(format!("worktree-{i}")))
            .rounded(px(6.))
            .border_1()
            .px(px(12.))
            .py(px(8.))
            .map(|d| {
                if row.current {
                    d.border_color(h(c.accent)).bg(a(c.panel_2, 60.))
                } else {
                    d.border_color(h(c.border)).bg(a(c.panel, 40.))
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .children(icon("Folder", 12., h(c.accent)).map(|i| i.flex_none()))
                            .child(
                                div()
                                    .min_w_0()
                                    .font_family(fonts::MONO)
                                    .child(SharedString::from(w.path.clone())),
                            )
                            .children(badge),
                    )
                    .child(open),
            )
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .text_color(h(c.muted))
                    .children(meta),
            )
            .into_any_element()
    }
}

impl Render for WorktreesOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let weak = cx.entity().downgrade();
        let refresh = {
            let weak = weak.clone();
            tagged("worktrees-refresh")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .ml(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .px(px(6.))
                .py(px(2.))
                .pressable(Role::Button, REFRESH, c.accent)
                .cursor_pointer()
                .hover(|d| d.bg(h(c.panel_2)))
                .children(icon("RefreshCw", 12., h(c.muted)))
                .child(REFRESH)
                .on_click(move |_, _, cx| {
                    weak.update(cx, |v, cx| v.refresh(cx)).ok();
                })
        };
        let intro = div()
            .flex()
            .items_end()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.muted))
            .child(div().flex_1().min_w_0().child(INTRO))
            .child(refresh);
        let m = &self.model;
        let loading = m.loading().then(|| {
            tagged("worktrees-loading")
                .px(px(12.))
                .py(px(12.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(LOADING)
        });
        let error = m.error().map(|e| {
            tagged("worktrees-error")
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(step("red-300")))
                .child(SharedString::from(e.to_owned()))
        });
        let empty = m.empty().then(|| {
            tagged("worktrees-empty")
                .flex()
                .flex_wrap()
                .justify_center()
                .px(px(12.))
                .py(px(24.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(EMPTY_LEAD)
                .child(div().font_family(fonts::MONO).child(EMPTY_CODE))
                .child(EMPTY_TAIL)
        });
        let rows: Vec<AnyElement> = m
            .rows()
            .into_iter()
            .enumerate()
            .map(|(i, r)| self.row(i, r, cx))
            .collect();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            weak.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(
            "worktrees-overlay",
            FrameProps::with_width(WIDTH),
            c,
            on_close,
        )
        .title(TITLE)
        .subtitle(subtitle(self.model.cwd()))
        .track_focus(&self.focus)
        .child(intro)
        .child(
            div()
                .px(px(8.))
                .py(px(8.))
                .children(loading)
                .children(error)
                .children(empty)
                .child(
                    tagged("worktrees-list")
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(rows),
                ),
        )
        .render(window, cx)
    }
}
