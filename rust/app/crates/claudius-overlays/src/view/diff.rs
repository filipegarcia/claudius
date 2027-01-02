//! [`DiffOverlayView`]: `DiffOverlay.tsx` on screen, in the [`Overlay`]
//! frame (880 wide, 82vh): the changed files on the left, the selected
//! file's diff on the right through claudius-git's `DiffViewer`
//! ([`claudius_git::view::diff_viewer`]). Read-only, as the TS.
//!
//! The fetches go through claudius-git's [`GitData`] (`git/status`,
//! `git/diff`), coalesced as `createCoalescedRunner` does; a new
//! [`DiffOverlayView::set_refresh_token`] (the session's edits,
//! `diffRefreshToken`) refreshes the list and the open diff in place.
//! Each file row has the TS's `title` tooltip (`{label} — {status}`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_a11y::scroll::{self, FocusScroll as _};
use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_git::changes::DiffMode;
use claudius_git::data::GitData;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use super::OverlayEvent;
use super::frame::Overlay;
use super::style::{Colors, a, h, step, tagged, tooltip};
use crate::data::OverlayData;
use crate::diff::{
    Body, DiffModel, EMPTY, Fetch, LOADING, LOADING_DIFF, MAX_HEIGHT_VH, NOT_REPO, Pane, SUBTITLE,
    TITLE, UNAVAILABLE, WIDTH, parse_git_diff_reply, parse_git_status_reply, parse_repos_reply,
};
use crate::frame::FrameProps;

pub struct DiffOverlayView {
    model: DiffModel,
    git: Option<Arc<dyn GitData>>,
    data: Option<Arc<dyn OverlayData>>,
    theme: ThemeName,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<OverlayEvent> for DiffOverlayView {}

impl DiffOverlayView {
    /// The overlay over `workspace_id`'s changes (`None`: "not available"),
    /// opened under the session's refresh `token` (single-repo `GitData` only).
    pub fn new(
        workspace_id: Option<String>,
        token: &str,
        git: Option<Arc<dyn GitData>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_data(workspace_id, token, git, None, theme, cx)
    }

    /// The overlay over `workspace_id`'s changes, with `data` for multi-repo
    /// discovery (`git/repos`) and repo-scoped status/diff fetches.
    pub fn with_data(
        workspace_id: Option<String>,
        token: &str,
        git: Option<Arc<dyn GitData>>,
        data: Option<Arc<dyn OverlayData>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let (mut model, fetches) = DiffModel::open(workspace_id, token);
        if data.is_none() {
            model.repos_settled = true;
        }
        let mut v = DiffOverlayView {
            model,
            git,
            data,
            theme,
            colors: Colors::of(theme),
            focus: cx.focus_handle(),
        };
        v.start(fetches, cx);
        v
    }

    /// Shows the changes in the folder of a chat that works outside of the
    /// workspace, by the id the server knows it by (GF513).
    pub fn of_chat(&mut self, folder: String, cx: &mut Context<Self>) {
        let fetches = self.model.of_chat(folder);
        self.start(fetches, cx);
    }

    pub fn model(&self) -> &DiffModel {
        &self.model
    }

    pub fn focus(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if theme != self.theme {
            self.theme = theme;
            self.colors = Colors::of(theme);
            cx.notify();
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(OverlayEvent::Close);
    }

    /// The session's edits moved on (`refreshToken`).
    pub fn set_refresh_token(&mut self, token: &str, cx: &mut Context<Self>) {
        let fetches = self.model.refresh(token);
        self.start(fetches, cx);
    }

    /// A file row's click.
    pub fn select(&mut self, path: &str, mode: DiffMode, cx: &mut Context<Self>) {
        let fetches = self.model.select(path, mode);
        cx.notify();
        self.start(fetches, cx);
    }

    /// A repository tab's click (`DiffOverlay.tsx:334-336`).
    pub fn pick_repo(&mut self, repo_id: &str, cx: &mut Context<Self>) {
        let fetches = self.model.pick_repo(repo_id);
        cx.notify();
        self.start(fetches, cx);
    }

    fn start(&mut self, fetches: Vec<Fetch>, cx: &mut Context<Self>) {
        for f in fetches {
            let t0 = Instant::now();
            match f {
                Fetch::Repos { ws, generation } => {
                    let Some(data) = self.data.clone() else {
                        continue;
                    };
                    let fut = data.git_repos(&ws);
                    cx.spawn(async move |this, cx| {
                        let parsed = match fut.await {
                            Ok(reply) => parse_repos_reply(&reply),
                            Err(e) => Err(e),
                        };
                        this.update(cx, |v, cx| {
                            let next = v.model.repos_settled(generation, parsed);
                            cx.notify();
                            v.start(next, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Fetch::Status {
                    ws,
                    repo,
                    generation,
                } => {
                    if repo.is_some() || self.git.is_none() {
                        let Some(data) = self.data.clone() else {
                            continue;
                        };
                        let fut = data.git_status(&ws, repo.as_deref());
                        cx.spawn(async move |this, cx| {
                            let (r, http_status) = match fut.await {
                                Ok(reply) => parse_git_status_reply(&reply),
                                Err(e) => (Err(e), None),
                            };
                            let ms = t0.elapsed().as_secs_f64() * 1000.;
                            this.update(cx, |v, cx| {
                                let (next, follow) = v.model.status_settled_with_http(
                                    generation,
                                    ms,
                                    r,
                                    http_status,
                                );
                                cx.notify();
                                v.start(next, cx);
                                if let Some(delay) = follow {
                                    v.arm(true, generation, delay, cx);
                                }
                            })
                            .ok();
                        })
                        .detach();
                    } else if let Some(git) = self.git.clone() {
                        let fut = git.status(&ws);
                        cx.spawn(async move |this, cx| {
                            let r = fut.await;
                            let ms = t0.elapsed().as_secs_f64() * 1000.;
                            this.update(cx, |v, cx| {
                                let (next, follow) = v.model.status_settled(generation, ms, r);
                                cx.notify();
                                v.start(next, cx);
                                if let Some(delay) = follow {
                                    v.arm(true, generation, delay, cx);
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
                Fetch::Diff {
                    ws,
                    repo,
                    sel,
                    generation,
                } => {
                    if repo.is_some() || self.git.is_none() {
                        let Some(data) = self.data.clone() else {
                            continue;
                        };
                        let fut = data.git_diff(&ws, &sel.path, sel.mode, repo.as_deref());
                        cx.spawn(async move |this, cx| {
                            let (r, http_status) = match fut.await {
                                Ok(reply) => parse_git_diff_reply(&reply),
                                Err(e) => (Err(e), None),
                            };
                            let ms = t0.elapsed().as_secs_f64() * 1000.;
                            this.update(cx, |v, cx| {
                                let (next, follow) =
                                    v.model
                                        .diff_settled_with_http(generation, ms, r, http_status);
                                cx.notify();
                                v.start(next, cx);
                                if let Some(delay) = follow {
                                    v.arm(false, generation, delay, cx);
                                }
                            })
                            .ok();
                        })
                        .detach();
                    } else if let Some(git) = self.git.clone() {
                        let fut = git.diff(&ws, &sel.path, sel.mode);
                        cx.spawn(async move |this, cx| {
                            let r = fut.await;
                            let ms = t0.elapsed().as_secs_f64() * 1000.;
                            this.update(cx, |v, cx| {
                                let follow = v.model.diff_settled(generation, ms, r);
                                cx.notify();
                                if let Some(delay) = follow {
                                    v.arm(false, generation, delay, cx);
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }
        }
    }

    /// Arms a runner's follow-up `delay_ms` out.
    fn arm(&mut self, status: bool, generation: u64, delay_ms: f64, cx: &mut Context<Self>) {
        let timer = cx
            .background_executor()
            .timer(Duration::from_secs_f64(delay_ms.max(0.) / 1000.));
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |v, cx| {
                let next = if status {
                    v.model.fire_status(generation)
                } else {
                    v.model.fire_diff(generation)
                };
                v.start(next, cx);
            })
            .ok();
        })
        .detach();
    }

    fn message(&self, sel: &'static str, text: impl Into<SharedString>, red: bool) -> AnyElement {
        let c = self.colors;
        div()
            .debug_selector(move || sel.into())
            .p(px(24.))
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(if red { h(step("red-400")) } else { h(c.muted) })
            .child(text.into())
            .into_any_element()
    }

    fn files(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let list_scroll = scroll::area_handle("diff-overlay-file-list-scroll", window, cx);
        let rows = self.model.rows().into_iter().map(|r| {
            let (path, mode) = (r.path.clone(), r.mode);
            tagged(format!("diff-overlay-file-{}", r.path))
                // DiffOverlay.tsx:230-248: a button named by its path (the
                // status letter is `aria-hidden`), its `title` the
                // description.
                .pressable(Role::Button, r.label.clone(), c.accent)
                .aria_description(r.title.clone())
                .flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .cursor_pointer()
                .when(r.selected, |d| {
                    d.bg(a(c.accent, 10.)).text_color(h(c.foreground))
                })
                .when(!r.selected, |d| {
                    d.text_color(h(c.muted)).hover(|d| d.bg(h(c.panel_2)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.select(&path, mode, cx)))
                .tooltip(tooltip(r.title))
                .child(
                    div()
                        .flex_none()
                        .w(px(12.))
                        .flex()
                        .justify_center()
                        .font_family(fonts::MONO)
                        .text_size(px(10.))
                        .text_color(h(c.accent))
                        .child(r.badge),
                )
                .child(div().min_w_0().truncate().child(r.label))
                .a11y()
        });
        let list = tagged("diff-overlay-file-list")
            .w(px(224.))
            .flex_none()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(h(c.border))
            .py(px(4.))
            // U22k2a: Tab shows the file it focuses.
            .scroll_focus_into_view(&list_scroll)
            .children(rows);
        let pane = match self.model.pane() {
            Pane::Loading => self.message("diff-overlay-diff-loading", LOADING_DIFF, false),
            Pane::Error(e) => self.message("diff-overlay-diff-error", e, true),
            Pane::Viewer { diff, binary } => div()
                // `key={`${selected.path}:${selected.mode}`}`.
                .id(SharedString::from(match &self.model.selected {
                    Some(s) => format!("{}:{:?}", s.path, s.mode),
                    None => String::new(),
                }))
                .debug_selector(|| "diff-overlay-viewer".into())
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(120.))
                .child(claudius_git::view::diff_viewer(diff, binary, self.theme))
                .into_any_element(),
        };
        div()
            .debug_selector(|| "diff-overlay-body".into())
            .flex()
            .min_h_0()
            .flex_1()
            .child(list)
            .child(div().min_w_0().flex_1().flex().flex_col().child(pane))
            .into_any_element()
    }
    fn repo_strip(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.model.show_repo_strip() {
            return None;
        }
        let repos = self.model.repos.as_deref()?;
        let active_id = self.model.active_repo_id();
        let c = self.colors;
        let scroll = scroll::area_handle("diff-repo-strip-scroll", window, cx);
        let tabs = repos.iter().enumerate().map(|(i, r)| {
            let active = active_id == Some(r.id.as_str());
            let id = r.id.clone();
            let title = r.tooltip();
            tagged(format!("diff-repo-tab-{}", r.id))
                .pressable(Role::Tab, r.label.clone(), c.accent)
                .aria_selected(active)
                .aria_description(title.clone())
                .flex_none()
                .px(px(8.))
                .py(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .cursor_pointer()
                .when(i > 0, |d| d.border_l_1().border_color(h(c.border)))
                .when(active, |d| {
                    d.bg(a(c.accent, 20.)).text_color(h(c.foreground))
                })
                .when(!active, |d| {
                    d.text_color(h(c.muted)).hover(|d| d.bg(h(c.panel_2)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.pick_repo(&id, cx)))
                .tooltip(tooltip(title))
                .child(SharedString::from(r.label.clone()))
                .a11y()
        });
        Some(
            tagged("diff-repo-strip")
                .flex()
                .flex_none()
                .overflow_x_scroll()
                .items_center()
                .border_b_1()
                .border_color(h(c.border))
                .bg(h(c.panel))
                .px(px(12.))
                .py(px(6.))
                .scroll_focus_into_view(&scroll)
                .child(
                    tagged("diff-repo-tabs")
                        .role(Role::TabList)
                        .aria_label("Repositories")
                        .flex()
                        .flex_none()
                        .overflow_hidden()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .children(tabs)
                        .a11y(),
                )
                .into_any_element(),
        )
    }
}

impl Render for DiffOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let strip = self.repo_strip(window, cx);
        let body = match self.model.body() {
            Body::Unavailable => self.message("diff-overlay-unavailable", UNAVAILABLE, false),
            Body::Loading => self.message("diff-overlay-loading", LOADING, false),
            Body::Error(e) => self.message("diff-overlay-error", e, true),
            Body::NotRepo => self.message("diff-overlay-not-repo", NOT_REPO, false),
            Body::Empty => self.message("diff-overlay-empty", EMPTY, false),
            Body::Files => self.files(window, cx),
        };
        let content = div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .children(strip)
            .child(body);
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        let props = FrameProps {
            max_height_vh: MAX_HEIGHT_VH,
            ..FrameProps::with_width(WIDTH)
        };
        Overlay::new("diff-overlay", props, c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(content)
            .render(window, cx)
    }
}
