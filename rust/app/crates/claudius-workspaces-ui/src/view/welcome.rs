//! [`WelcomeScreen`]: `WelcomeSplash.tsx`'s page on screen, the content of
//! `/welcome` while no workspace exists: the mark, the steps, the sign-in
//! (no account yet) and the two calls to action. "Open a workspace" asks
//! the host for the form ([`WelcomeEvent::CreateWorkspace`]: the host's
//! form, the same as the rail's "+"), the community link navigates.
//!
//! "Sign in with Claude" signs in in place, as the TS does
//! ([`crate::welcome::WelcomeModel`]): the start request, the authorize page
//! in the system browser ([`WelcomeEvent::External`]: the host opens it, so
//! tests record it instead), the code box, then complete.

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll};
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::tracking::{TRACKING_TIGHT, tracked_text};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img, px,
};

use super::{Colors, a, h, hit, icon, spinner, step, tag};
use crate::data::WorkspacesData;
use crate::welcome::{
    CANCEL, CODE_PLACEHOLDER, COMMUNITY, COMPLETE_LABEL, COMPLETE_NOTE, COMPLETE_TITLE, CONFIRM,
    CREATE, LEAD, MARK_LABEL, Out, Panel, REOPEN, SIGN_IN, SIGN_IN_NOTE, SignInErrorParts, TITLE,
    WelcomeModel, sign_in_error_parts,
};

/// The Claudius silhouette (`public/claudius.svg`, `fill="#000"`).
const MARK_SVG: &str = include_str!("../../assets/claudius.svg");

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WelcomeEvent {
    /// "Open a workspace": the new-workspace form.
    CreateWorkspace,
    /// An app link (`/community`).
    Navigate(String),
    /// The sign-in page (`window.open(authUrl, "_blank")`): the system
    /// browser.
    External(String),
}

/// See the module docs.
pub struct WelcomeScreen {
    data: Arc<dyn WorkspacesData>,
    theme: ThemeName,
    model: WelcomeModel,
    /// The code box, while it shows (a new one each time, empty as
    /// `oauthCode` is then), and whether it still wants the focus
    /// (`autoFocus`).
    code: Option<(Entity<InputState>, Subscription)>,
    focus_code: bool,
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
                this.model.accounts_read(has);
                cx.notify();
            })
            .ok();
        })
        .detach();
        WelcomeScreen {
            data,
            theme,
            model: WelcomeModel::default(),
            code: None,
            focus_code: false,
            mark: None,
        }
    }

    pub fn has_accounts(&self) -> Option<bool> {
        self.model.has_accounts
    }

    pub fn model(&self) -> &WelcomeModel {
        &self.model
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// Runs `f` on the model and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut WelcomeModel) -> Vec<Out>, cx: &mut Context<Self>) {
        let outs = f(&mut self.model);
        self.run(outs, cx);
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::Start => {
                    let fut = self.data.oauth_start();
                    cx.spawn(async move |this, cx| {
                        let answer = fut.await;
                        this.update(cx, |this, cx| {
                            let outs = this.model.started(answer);
                            this.run(outs, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Complete { flow_id, code } => {
                    let fut = self.data.oauth_complete(&flow_id, &code, COMPLETE_LABEL);
                    cx.spawn(async move |this, cx| {
                        let answer = fut.await;
                        this.update(cx, |this, cx| {
                            this.model.completed(answer);
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Open(url) => cx.emit(WelcomeEvent::External(url)),
            }
        }
        cx.notify();
    }

    /// "Sign in with Claude" (nothing while it's disabled).
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.model.can_start() {
            self.act(WelcomeModel::start, cx);
        }
    }

    /// Confirm (nothing while it's disabled).
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.model.can_confirm() {
            self.act(WelcomeModel::complete, cx);
        }
    }

    /// Types `text` into the code box, as the user would.
    pub fn type_code(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_code(window, cx);
        if let Some((i, _)) = &self.code {
            let t = text.to_owned();
            i.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        self.model.set_code(text);
        cx.notify();
    }

    /// The code box's text as shown (tests).
    pub fn code_text(&self, cx: &gpui_kit::App) -> Option<String> {
        self.code
            .as_ref()
            .map(|(i, _)| i.read(cx).value().to_string())
    }

    /// Makes the code box when its panel shows (focused, as `autoFocus`),
    /// drops it when the panel goes.
    fn sync_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.panel() != Panel::Code {
            self.code = None;
            self.focus_code = false;
            return;
        }
        if self.code.is_none() {
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(CODE_PLACEHOLDER)
                    .masked(true)
            });
            let sub = cx.subscribe(&i, |this: &mut Self, i, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let t = i.read(cx).value().to_string();
                    if this.model.code != t {
                        this.model.set_code(&t);
                        cx.notify();
                    }
                }
                // `onKeyDown` Enter: `completeLogin()`, busy or not.
                InputEvent::PressEnter { .. } => this.act(WelcomeModel::complete, cx),
                _ => {}
            });
            self.code = Some((i, sub));
            self.focus_code = true;
        }
        if self.focus_code
            && let Some((i, _)) = &self.code
        {
            self.focus_code = false;
            i.update(cx, |s, cx| s.focus(window, cx));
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

    /// The red line under a panel (`mt-2 text-xs text-red-400`), with
    /// `SignInErrorText` rendering a vetted `appealUrl` as a clickable link
    /// (CC 2.1.330).
    fn error_line(&self, c: &Colors, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        let message = self.model.error.as_deref()?;
        let base = tag(div(), "welcome-login-error")
            .mt(px(8.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(h(step("red-400")));
        match sign_in_error_parts(message, self.model.appeal_url.as_deref()) {
            SignInErrorParts::Plain(text) => Some(base.child(text.to_owned())),
            SignInErrorParts::WithAppeal {
                prefix,
                appeal_url,
                suffix,
            } => {
                let link_label = appeal_url.to_owned();
                let mut container = base.flex().flex_wrap().items_baseline();
                if !prefix.is_empty() {
                    container = container.child(div().max_w_full().child(prefix.to_owned()));
                }
                container = container.child(
                    hit("account-on-hold-appeal")
                        .max_w_full()
                        .underline()
                        .cursor_pointer()
                        .child(link_label.clone())
                        // SignInErrorText.tsx:21-29: `<a href={appealUrl} target="_blank">`.
                        .pressable(Role::Link, link_label, c.accent)
                        .on_click(cx.listener(|this, _, _, cx| this.act(|m| m.open_appeal(), cx)))
                        .a11y(),
                );
                if !suffix.is_empty() {
                    container = container.child(div().max_w_full().child(suffix.to_owned()));
                }
                Some(container)
            }
        }
    }

    /// The sign-in panel (`notLoggedIn && !oauthFlow`).
    fn sign_in_panel(&self, c: &Colors, cx: &mut Context<Self>) -> gpui_kit::Div {
        let (muted, accent, bg_fg) = (h(c.muted), h(c.accent), h(c.background));
        let busy = self.model.busy;
        panel_frame("welcome-sign-in", c)
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .child(SIGN_IN_NOTE),
            )
            .child(
                div().flex().child(
                    hit("welcome-login-btn")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .bg(accent)
                        .px(px(16.))
                        .py(px(8.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(bg_fg)
                        .when(busy, |d| d.opacity(0.5))
                        .when(!busy, |d| d.cursor_pointer())
                        .child(if busy {
                            spinner(16., bg_fg, "welcome-login-spinner")
                        } else {
                            icon("LogIn", 16., bg_fg)
                        })
                        .child(SIGN_IN)
                        // WelcomeSplash.tsx:146-158: `disabled={loginBusy}`
                        // (no tab stop). The foreground's ring: the
                        // accent's would not show on the accent button.
                        .map(|d| {
                            if busy {
                                d.role(Role::Button).aria_label(SIGN_IN)
                            } else {
                                d.pressable(Role::Button, SIGN_IN, c.foreground)
                                    .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx)))
                            }
                        })
                        .a11y_disabled(busy),
                ),
            )
            .children(self.error_line(c, cx))
    }

    /// The code-paste step (`notLoggedIn && oauthFlow`).
    fn code_panel(&self, c: &Colors, focused: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
        let (muted, fg, accent, bg_fg) =
            (h(c.muted), h(c.foreground), h(c.accent), h(c.background));
        let busy = self.model.busy;
        let can_confirm = self.model.can_confirm();
        // (Tab's focus scrolls the code field's frame into view, U22k2d.)
        let field = match &self.code {
            Some((i, _)) => scroll::field(
                tag(div(), "welcome-oauth-code")
                    .flex_1()
                    .min_w_0()
                    .rounded(px(6.))
                    .border_1()
                    // `focus:ring-1 focus:ring-[var(--accent)]`, on the border.
                    .border_color(if focused { accent } else { h(c.border) })
                    .bg(h(c.panel_2))
                    // `px-3 py-1.5 text-sm` (the input's own padding, replaced).
                    .child(
                        Input::new(i)
                            .appearance(false)
                            .px(px(12.))
                            .py(px(6.))
                            .h(px(32.))
                            .text_size(px(14.)),
                    ),
            )
            .into_any_element(),
            None => div().flex_1().into_any_element(),
        };
        panel_frame("welcome-oauth", c)
            .child(
                div()
                    .mb(px(4.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(COMPLETE_TITLE),
            )
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .child(COMPLETE_NOTE),
            )
            .child(
                div().flex().gap(px(8.)).child(field).child(
                    hit("welcome-oauth-confirm")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .bg(accent)
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(bg_fg)
                        .when(!can_confirm, |d| d.opacity(0.5))
                        .when(can_confirm, |d| d.cursor_pointer())
                        .child(if busy {
                            spinner(16., bg_fg, "welcome-oauth-spinner")
                        } else {
                            div().child(CONFIRM).into_any_element()
                        })
                        // WelcomeSplash.tsx:183-190: `disabled` while busy
                        // or without a code. While busy its only content is
                        // the spinner, so it has no name then.
                        .map(|d| {
                            let name = if busy { "" } else { CONFIRM };
                            if can_confirm {
                                d.pressable(Role::Button, name, c.foreground)
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                            } else {
                                d.role(Role::Button).aria_label(name)
                            }
                        })
                        .a11y_disabled(!can_confirm),
                ),
            )
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(
                        hit("welcome-oauth-reopen")
                            .text_color(accent)
                            .underline()
                            .cursor_pointer()
                            .child(REOPEN)
                            // WelcomeSplash.tsx:193-200: an `<a>`.
                            .pressable(Role::Link, REOPEN, c.accent)
                            .on_click(cx.listener(|this, _, _, cx| this.act(|m| m.reopen(), cx)))
                            .a11y(),
                    )
                    .child(
                        hit("welcome-oauth-cancel")
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |d| d.text_color(fg))
                            .child(CANCEL)
                            // WelcomeSplash.tsx:201-211.
                            .pressable(Role::Button, CANCEL, c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(
                                    |m| {
                                        m.cancel();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .a11y(),
                    ),
            )
            .children(self.error_line(c, cx))
    }
}

/// A sign-in panel's box: `mb-4 w-full rounded-md border
/// border-[var(--accent)]/30 bg-[var(--accent)]/5 px-4 py-4 text-left`.
fn panel_frame(selector: &str, c: &Colors) -> gpui_kit::Div {
    tag(div(), selector)
        .mb(px(16.))
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(a(c.accent, 30.))
        .bg(a(c.accent, 5.))
        .px(px(16.))
        .py(px(16.))
        .text_align(gpui_kit::TextAlign::Left)
}

impl Render for WelcomeScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_code(window, cx);
        let c = Colors::of(self.theme);
        let mark = self.mark(&c);
        let (muted, fg, accent) = (h(c.muted), h(c.foreground), h(c.accent));
        let mut list = div().mb(px(32.)).w_full().flex().flex_col().gap(px(16.));
        for s in self.model.steps() {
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
        let panel = match self.model.panel() {
            Panel::None => None,
            Panel::SignIn => Some(self.sign_in_panel(&c, cx)),
            Panel::Code => {
                let focused = self
                    .code
                    .as_ref()
                    .is_some_and(|(i, _)| i.read(cx).focus_handle(cx).is_focused(window));
                Some(self.code_panel(&c, focused, cx))
            }
        };
        let bg_fg = h(c.background);
        let (panel_bg, panel_2) = (h(c.panel), h(c.panel_2));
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
                    // WelcomeSplash.tsx:218-226. The foreground's ring: the
                    // accent's would not show on the accent button.
                    .pressable(Role::Button, CREATE, c.foreground)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WelcomeEvent::CreateWorkspace)))
                    .a11y(),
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
                    .bg(panel_bg)
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2))
                    .child(icon("Radio", 16., fg))
                    .child(COMMUNITY)
                    // WelcomeSplash.tsx:227-234: a `<Link href="/community">`.
                    .pressable(Role::Link, COMMUNITY, c.accent)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WelcomeEvent::Navigate("/community".into()))
                    }))
                    .a11y(),
            );
        let column = div()
            .flex()
            .flex_col()
            .items_center()
            .max_w(px(448.))
            .text_center()
            .child(
                // `<ClaudiusMark className="mb-6 opacity-90">`: an image
                // named "Claudius", as the splash's mark.
                hit("welcome-mark")
                    .role(Role::Image)
                    .aria_label(MARK_LABEL)
                    .mb(px(24.))
                    .opacity(0.9)
                    .child(img(mark).w(px(96.)).h(px(120.)))
                    .a11y(),
            )
            .child(
                // The `<h1>` (T07b2d5): `mb-2 text-3xl font-semibold
                // tracking-tight` (T07b2d2), named by its text as the
                // splash greeting is.
                hit("welcome-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label(TITLE)
                    .mb(px(8.))
                    .text_size(px(30.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tracked_text(TITLE, TRACKING_TIGHT))
                    .a11y(),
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
            .children(panel)
            .child(actions);
        // A control or field Tab focuses is scrolled into view (U22k2d),
        // as a browser does in WelcomeSplash.tsx's `overflow-y-auto` root.
        let splash_scroll = scroll::area_handle("welcome-splash-scroll", window, cx);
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
            .scroll_focus_into_view(&splash_scroll)
            .child(column)
    }
}
