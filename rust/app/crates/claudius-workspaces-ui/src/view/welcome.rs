//! [`WelcomeScreen`]: `WelcomeSplash.tsx`'s page on screen, the content of
//! `/welcome` while no workspace exists: the mark, the steps and the two
//! calls to action. "Open a workspace" asks the host for the form
//! ([`WelcomeEvent::CreateWorkspace`]: the host's form, the same as the
//! rail's "+"), the community link navigates.

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use gpui_kit::{
    Context, EventEmitter, FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};

use super::{Colors, a, h, hit, icon, tag};
use crate::data::WorkspacesData;
use crate::welcome::{COMMUNITY, CREATE, LEAD, SIGN_IN_NOTE, TITLE, steps};

/// The Claudius silhouette (`public/claudius.svg`, `fill="#000"`).
const MARK_SVG: &str = include_str!("../../assets/claudius.svg");

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WelcomeEvent {
    /// "Open a workspace": the new-workspace form.
    CreateWorkspace,
    /// A link (`/community`, and `/usage` for the sign-in).
    Navigate(String),
}

/// See the module docs.
pub struct WelcomeScreen {
    theme: ThemeName,
    /// `null` while `/api/accounts` loads, then whether any is configured.
    has_accounts: Option<bool>,
    mark: Option<(ThemeName, Arc<Image>)>,
}

impl EventEmitter<WelcomeEvent> for WelcomeScreen {}

impl WelcomeScreen {
    /// The page, reading `/api/accounts` on mount.
    pub fn new(data: Arc<dyn WorkspacesData>, theme: ThemeName, cx: &mut Context<Self>) -> Self {
        let fut = data.has_accounts();
        cx.spawn(async move |this, cx| {
            let has = fut.await;
            this.update(cx, |this, cx| {
                this.has_accounts = Some(has);
                cx.notify();
            })
            .ok();
        })
        .detach();
        WelcomeScreen {
            theme,
            has_accounts: None,
            mark: None,
        }
    }

    pub fn has_accounts(&self) -> Option<bool> {
        self.has_accounts
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// The mark in the theme's foreground (`color="var(--foreground)"`).
    fn mark(&mut self, c: &Colors) -> Arc<Image> {
        if let Some((t, m)) = &self.mark
            && *t == self.theme
        {
            return m.clone();
        }
        let [r, g, b, _] = c.foreground.to_rgba8();
        let svg = MARK_SVG.replace("fill=\"#000\"", &format!("fill=\"#{r:02x}{g:02x}{b:02x}\""));
        let m = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
        self.mark = Some((self.theme, m.clone()));
        m
    }
}

impl Render for WelcomeScreen {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let mark = self.mark(&c);
        let (muted, fg, accent) = (h(c.muted), h(c.foreground), h(c.accent));
        let not_logged_in = self.has_accounts == Some(false);
        let mut list = div().mb(px(32.)).w_full().flex().flex_col().gap(px(16.));
        for s in steps(self.has_accounts) {
            list = list.child(
                tag(div(), format!("welcome-step-{}", s.n))
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded_full()
                            .bg(a(c.accent, 15.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(s.n.to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child(s.title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(muted)
                                    .child(s.body),
                            ),
                    ),
            );
        }
        let bg_fg = h(c.background);
        let sign_in = not_logged_in.then(|| {
            tag(div(), "welcome-sign-in")
                .mb(px(16.))
                .w_full()
                .rounded(px(6.))
                .border_1()
                .border_color(a(c.accent, 30.))
                .bg(a(c.accent, 5.))
                .px(px(16.))
                .py(px(16.))
                .child(
                    div()
                        .mb(px(12.))
                        .text_size(px(12.))
                        .text_color(muted)
                        .child(SIGN_IN_NOTE),
                )
                .child(
                    hit("welcome-login-btn")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w(gpui_kit::relative(1.))
                        .max_w(px(200.))
                        .rounded(px(6.))
                        .bg(accent)
                        .px(px(16.))
                        .py(px(8.))
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(bg_fg)
                        .cursor_pointer()
                        .child(icon("LogIn", 16., bg_fg))
                        .child("Sign in with Claude")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(WelcomeEvent::Navigate("/usage".into()))
                        })),
                )
        });
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let actions = div()
            .flex()
            .w_full()
            .justify_center()
            .gap(px(8.))
            .child(
                hit("welcome-create-workspace")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .bg(accent)
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(bg_fg)
                    .cursor_pointer()
                    .child(icon("FolderPlus", 16., bg_fg))
                    .child(CREATE)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::CreateWorkspace))),
            )
            .child(
                hit("welcome-community-link")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(panel)
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2))
                    .child(icon("Radio", 16., fg))
                    .child(COMMUNITY)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WelcomeEvent::Navigate("/community".into()))
                    })),
            );
        let column = div()
            .flex()
            .flex_col()
            .items_center()
            .max_w(px(448.))
            .text_center()
            .child(
                div()
                    .mb(px(24.))
                    .opacity(0.9)
                    .child(img(mark).w(px(96.)).h(px(120.))),
            )
            .child(
                tag(div(), "welcome-title")
                    .mb(px(8.))
                    .text_size(px(30.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(TITLE),
            )
            .child(
                div()
                    .mb(px(32.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(muted)
                    .child(LEAD),
            )
            .child(list.text_align(gpui_kit::TextAlign::Left))
            .children(sign_in)
            .child(actions);
        div()
            .id("welcome-splash")
            .debug_selector(|| "welcome-splash".into())
            .flex()
            .flex_1()
            .size_full()
            .items_center()
            .justify_center()
            .overflow_y_scroll()
            .p(px(32.))
            .bg(h(c.background))
            .text_color(fg)
            .child(column)
    }
}
