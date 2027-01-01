//! The content area. Every route is a placeholder naming its page and
//! parameters until its unit ports the screen; the chat shows the bound
//! session's transcript (claudius-chat's `TranscriptView`), or
//! `ChatSurface`'s empty state; over a live chat whose transcript no
//! source holds yet, its state: ready, the turn,
//! the stream and its reconnect badge (`StatusLine`'s "Reconnecting"),
//! "Catching up…", the errors.

use claudius_a11y::{A11yExt as _, FocusScroll as _, PaneExt as _, Pressable as _, Role, scroll};
use claudius_chat::TranscriptView;
use claudius_gpui_theme::fonts;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, Div, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, div, px,
};

use gpui_kit::assets::IconName;
use serde_json::Value;

use crate::nav::FocusLevel;
use crate::notice_host::NoticeHost;
use crate::pane::PaneId;
use crate::route::{Route, WorkspacePage};
use crate::shell::{Shell, focus_label};
use crate::split_view::{SPLIT_RATIO_STEP, SplitPaneId};
use crate::tabs::TabView;
use crate::ui::{Colors, icon};

pub(crate) fn screen(
    this: &Shell,
    c: &Colors,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let route = this.state.route();
    // `WorkspaceIdGuard` renders `null` while it asks about the route's
    // workspace (U21p6i3, WorkspaceRedirects.tsx:183): no page, no `*-main`
    // region, until the answer replaces the route or lets it arrive.
    if this.state.is_checking_workspace() {
        return div()
            .id("screen")
            .debug_selector(|| "screen".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .into_any_element();
    }
    // `RootRedirect` and `WelcomeGate` render nothing until the workspace
    // list answers, and `RedirectError` when it can't be read (GF353).
    if matches!(route, Route::Welcome) && !this.state.is_listed() {
        return centered()
            .id("screen")
            .debug_selector(|| "screen".into())
            .min_h_0()
            .children(this.state.workspaces_never_read().map(|error| {
                let text = SharedString::from(format!("Couldn't load your workspaces: {error}"));
                div()
                    .debug_selector(|| "workspace-redirect-error".into())
                    .text_size(px(14.))
                    .text_color(c.muted)
                    .test_text(text.clone())
                    .child(text)
            }))
            .into_any_element();
    }
    let scrolls_itself = matches!(
        route,
        Route::Workspace {
            page: WorkspacePage::Chat { .. } | WorkspacePage::Files { .. },
            ..
        }
    );
    // A page that isn't drawn (no data yet, or not ported) is no
    // `*-main` region (U32): every arm falls back through this.
    let fell_back = std::cell::Cell::new(false);
    let placeholder = |route: &Route, c: &Colors| {
        fell_back.set(true);
        self::placeholder(route, c)
    };
    let content = match route {
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        } => {
            let chat = if this.split_open() {
                split_view(this, c, window, cx)
            } else {
                with_status_line(this, chat(this, c, window, cx))
            };
            with_rail(this, chat, cx)
        }
        Route::Workspace {
            page: WorkspacePage::Sessions | WorkspacePage::Session { .. },
            ..
        } => crate::sessions::view::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Files { .. },
            ..
        } => crate::files::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Git,
            ..
        } => this
            .git
            .clone()
            .map_or_else(|| placeholder(route, c), IntoElement::into_any_element),
        Route::Workspace {
            page: WorkspacePage::GitFile { .. },
            ..
        } => crate::git_file::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Cost,
            ..
        } => crate::cost::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Assets,
            ..
        } => crate::assets::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::ReleaseNotes => {
            crate::release_notes::element(this).unwrap_or_else(|| placeholder(route, c))
        }
        Route::Workspace {
            page: WorkspacePage::Workspace,
            ..
        } => crate::workspace_page::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Doctor { .. } => {
            crate::doctor::element(this).unwrap_or_else(|| placeholder(route, c))
        }
        Route::Workspace {
            page: WorkspacePage::Schedule { .. },
            ..
        } => crate::schedule::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Settings => this
            .settings
            .clone()
            .map_or_else(|| placeholder(route, c), IntoElement::into_any_element),
        Route::Workspace {
            page: WorkspacePage::Mcp,
            ..
        } => crate::mcp::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Skills,
            ..
        } => crate::skills::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Welcome => {
            crate::workspaces::welcome_element(this).unwrap_or_else(|| placeholder(route, c))
        }
        Route::Workspace {
            page: WorkspacePage::Permissions,
            ..
        } => crate::permissions::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Keybindings,
            ..
        } => crate::keybindings::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Usage => crate::usage::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Plugins => crate::plugins::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Community => {
            crate::community::element(this).unwrap_or_else(|| placeholder(route, c))
        }
        Route::Workspace {
            page: WorkspacePage::Hooks,
            ..
        } => crate::hooks::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Memory,
            ..
        } => crate::memory::element(this).unwrap_or_else(|| placeholder(route, c)),
        Route::Workspace {
            page: WorkspacePage::Agents,
            ..
        } => crate::agents::element(this).unwrap_or_else(|| placeholder(route, c)),
        _ => placeholder(route, c),
    };
    // The transcript scrolls itself (a virtualized list), the Files page
    // its tree and its pane.
    let screen = div()
        .id("screen")
        .debug_selector(|| "screen".into())
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(content);
    let screen = if scrolls_itself {
        screen.into_any_element()
    } else {
        // A control or field Tab focuses is scrolled into view (U22k2f),
        // as a browser does in the shell's `overflow-y-auto` screen.
        let scroll = scroll::area_handle("screen-scroll", window, cx);
        screen
            .overflow_y_scroll()
            .scroll_focus_into_view(&scroll)
            .into_any_element()
    };
    // The page's `<main data-pane-name="…-main">` (U32).
    match crate::pane_labels::page_pane(route).filter(|_| !fell_back.get()) {
        Some(name) => screen.pane(name).into_any_element(),
        None => screen,
    }
}

/// `StatusLine` over the chat (ChatSurface.tsx:2428): over a live chat
/// mounted here ([`Shell::shown_live_chat`]), or the fixture's (U09e),
/// once a tab is open (the empty state has none), unless the screenshots
/// left it out ([`Shell::set_chat_chrome_hidden`]).
fn with_status_line(this: &Shell, chat: AnyElement) -> AnyElement {
    let mounted = !this.state.is_live_chat() || this.shown_live_chat().is_some();
    match this
        .status_view()
        .filter(|_| mounted && this.chat_tab().is_some() && !this.status_line_hidden)
    {
        Some(status) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(status.pane("chat-header"))
            .child(chat)
            .into_any_element(),
        None => chat,
    }
}

/// Whether the live chat is mounted on the shown workspace
/// ([`Shell::shown_live_chat`]), with a session: a closed last tab's still
/// runs, and the rail shows what (GF394).
fn live_mounted(this: &Shell) -> bool {
    this.shown_live_chat().is_some() && this.prompt_tab().is_some()
}

/// Whether the chat the rail and the goal row read is mounted: the live
/// chat ([`live_mounted`]), or over the fixture the shown tab's (T07b2a:
/// their target, when the shell has one, reads that tab).
fn rail_mounted(this: &Shell) -> bool {
    if this.state.is_live_chat() {
        live_mounted(this)
    } else {
        this.chat_tab().is_some()
    }
}

/// `BackgroundTasksPanel` beside the chat column (ChatSurface.tsx:2941):
/// over a live chat (or the fixture's, [`rail_mounted`]) once a tab is
/// open, and only with focus off (`!isFocus`). Cached: a frame the rail
/// didn't change (each chunk the transcript streams) reuses its last
/// layout and paint.
fn with_rail(this: &Shell, chat: AnyElement, cx: &App) -> AnyElement {
    let shown = rail_mounted(this) && this.state.effective_focus() == FocusLevel::Off;
    match this
        .rail_view()
        .filter(|r| shown && r.read(cx).model().is_some())
    {
        Some(rail) => div()
            .flex()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(chat),
            )
            .child(
                // Uncached while the pane-name overlay is open (U32): a
                // reused prepaint doesn't report the cards' bounds.
                if this.pane_labels_open() {
                    rail.clone().into_any_element()
                } else {
                    rail.clone()
                        .cached(
                            StyleRefinement::default()
                                .w(px(rail.read(cx).width()))
                                .h_full()
                                .flex_none(),
                        )
                        .into_any_element()
                }
                .pane("right-rail"),
            )
            .into_any_element(),
        None => chat,
    }
}

/// The session header's goal row (ChatSurface.tsx:2527): over a live chat
/// bound to the shown tab (over the fixture, the shown tab's, which its
/// target reads), hidden in zen.
fn goal_banner(this: &Shell, tab: &str) -> Option<AnyElement> {
    let bound = if this.state.is_live_chat() {
        this.live_chat()
            .is_some_and(|l| l.shown_session().as_deref() == Some(tab))
    } else {
        this.chat_tab().as_deref() == Some(tab)
    };
    let shown = rail_mounted(this) && bound && this.state.effective_focus() != FocusLevel::Zen;
    this.goal_view()
        .filter(|_| shown)
        .map(|g| g.into_any_element())
}

fn row(key: &str, value: impl Into<SharedString>, c: &Colors) -> Div {
    div()
        .flex()
        .gap(px(12.))
        .text_size(px(12.))
        .child(
            div()
                .w(px(96.))
                .flex_none()
                .text_color(c.muted)
                .child(key.to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .font_family(fonts::MONO)
                .text_color(c.foreground)
                .child(value.into()),
        )
}

fn card(c: &Colors) -> Div {
    div()
        .w(px(520.))
        .max_w_full()
        .p(px(20.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.border)
        .bg(c.panel)
        .flex()
        .flex_col()
        .gap(px(8.))
}

fn centered() -> Div {
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(24.))
}

/// The page that isn't ported yet: its name, path and parameters.
fn placeholder(route: &Route, c: &Colors) -> AnyElement {
    let params = route.params();
    let body = card(c)
        .debug_selector(|| "placeholder".into())
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(route.title()),
        )
        .child(row("route", route.path(), c))
        .when(params.is_empty(), |d| d.child(row("params", "none", c)))
        .children(params.into_iter().map(|(k, v)| row(k, v, c)))
        .child(
            div()
                .pt(px(4.))
                .text_size(px(11.))
                .text_color(c.muted)
                .child("This screen is a placeholder until its unit ports it."),
        );
    centered().child(body).into_any_element()
}

/// The chat: the bound session's id, title and status, or the empty state.
/// Of the route's workspace ([`crate::state::ShellState::chat_workspace`]),
/// whose chat is the one mounted: on a kept, deleted workspace its own tab
/// and strip, as `ChatSurface` reads the route's id (U21p6i8).
fn chat(this: &Shell, c: &Colors, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let state = &this.state;
    let Some(ws) = state.chat_workspace() else {
        return placeholder(state.route(), c);
    };
    let active = active_tab(this, &ws.id);
    let chat = this.live_chat().filter(|c| c.workspace_id() == ws.id);
    let live = chat.map(|c| c.state());
    // Its restored tab was closed: it boots nothing (GF307).
    let resting = chat.is_some_and(|c| c.is_resting());
    // A new chat that failed to start left the tab before it: its error
    // shows, as `sessionId` is null (GF392).
    let failed = live
        .as_ref()
        .is_some_and(|l| !resting && l.session_id.is_none() && l.create_error.is_some());
    let Some(tab) = active.filter(|_| !failed) else {
        let create_error = live.as_ref().and_then(|l| l.create_error.clone());
        // A live chat that hasn't bound yet is still booting.
        let loading = !state.is_loaded(&ws.id)
            || live
                .as_ref()
                .is_some_and(|l| !resting && l.session_id.is_none() && l.create_error.is_none());
        return centered()
            .flex_col()
            .gap(px(12.))
            .children(slow_open(this, PaneId::Main, cx))
            .child(
                div()
                    .debug_selector(|| "chat-empty".into())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Claudius"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(c.muted)
                            .child(if loading {
                                "Loading session…"
                            } else {
                                "No session open."
                            }),
                    )
                    .children(create_error.map(|e| {
                        div()
                            // ChatSurface.tsx:2418's id, which the chat's
                            // error list shares (:2832, `session-error`).
                            .debug_selector(|| "session-error".into())
                            .max_w(px(520.))
                            .text_size(px(12.))
                            .text_color(Colors::step("red-400"))
                            .child(e)
                    }))
                    .when(!loading, |d| {
                        d.child(
                            div()
                                .id("chat-new-session")
                                .pressable(Role::Button, "+ New session", c.foreground)
                                .debug_selector(|| "chat-new-session".into())
                                .mt(px(8.))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(c.accent)
                                .text_color(Colors::white())
                                .text_size(px(13.))
                                .cursor_pointer()
                                .child("+ New session")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update_state(cx, |s| s.new_tab())
                                }))
                                .a11y(),
                        )
                    }),
            )
            .into_any_element();
    };
    // The bound session's transcript (U05): over the fixture always (a
    // session it doesn't hold shows the splash), over a live chat when the
    // transcripts' source has it, over the composer (U07). Its prompt
    // cards (U08a): the plan-mode banner above, the live ask in the
    // transcript as its last item (MessageList's last row, the shell's
    // `sync_chat_tail`, T07b2b); the modal cards are the window's
    // ([`prompt_layer`]).
    if draws_transcript(this, &tab.id) {
        let transcript = this.chat_view(&tab.id);
        let transcript = transcript.map(|v| TranscriptView::kept(&v, cx));
        let prompts = this.chat_prompts(&tab.id);
        let pane = this.pane(PaneId::Main, cx).expect("the main pane");
        let host = NoticeHost::of(this, &pane, cx);
        let chat = div()
            .debug_selector(|| "chat-session".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            // ChatSurface.tsx:2515-2689 in exact mount order.
            .child(crate::chat_surface_banners::loading_bar_el(&pane, &host))
            .children(prompts.as_ref().map(|p| p.banner.clone()))
            .children(crate::chat_surface_banners::session_header_el(
                this,
                &tab.id,
                goal_banner(this, &tab.id),
                window,
                cx,
            ))
            .children(crate::notice_host::todos(&pane, &host))
            .children(
                crate::chat_surface_banners::feedback_banner_el(this, window, cx)
                    .map(|e| e.pane("feedback-banner")),
            )
            .children(crate::notice_host::nudges(&pane, &host))
            // The notice panels (U04m).
            .children(crate::chat_banners::notice_panels_el(&pane, &host))
            // SkippedSessionNotice (U04j, U07j), whose "Open anyway" loads
            // the page: only the main pane has one.
            .children(crate::chat_banners::skipped_notice_el(this, &tab.id, cx))
            .children(crate::notice_host::notices(&pane, &host, cx));
        // `<div data-pane-name="message-list" className="flex flex-1
        // flex-col overflow-hidden">` (ChatSurface.tsx:2690-2910): the
        // search and the transcript over the bottom banners and the
        // composer (U32). Laid out as before: the transcript takes what
        // the banners leave.
        let message_list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(crate::overlays::transcript_search_element(this, cx))
                    .children(transcript),
            )
            // ChatSurface.tsx:2821-2853: session errors + session-ended-hint.
            .children(crate::chat_surface_banners::error_list_el(&pane, &host))
            // ChatSurface.tsx:2867: TabClaimBanner when read-only.
            .children(crate::chat_surface_banners::pane_claim_el(
                this,
                PaneId::Main,
                cx,
            ))
            // CapBreachBanner (U07g) over the composer, then
            // ResumeFromSummaryPanel, ContextWarningBanner (U09n), and
            // SessionRecapBanner (ChatSurface.tsx:2903).
            .children(crate::limits::cap_banner_el(this, PaneId::Main, cx))
            .children(crate::chat_banners::resume_offer_el(this, cx))
            .children(crate::chat_banners::context_banner_el(this, cx))
            .children(
                crate::chat_surface_banners::session_recap_el(&pane, &host)
                    .map(|e| e.pane("session-recap")),
            )
            // ChatSurface.tsx:3872: what auto mode blocked, over the composer.
            .children(
                this.chat_prompts(&tab.id)
                    .map(|p| p.docked_permission.clone()),
            )
            .children(this.composer().map(|c| c.pane("composer")))
            .pane("message-list");
        return chat
            .child(message_list)
            // The whole chat is the composer's drop zone (U07c4).
            .map(|d| crate::composer_host::drop_zone(this.composer(), d, cx))
            .into_any_element();
    }
    let session = state.sessions(&ws.id).iter().find(|s| s.id == tab.id);
    // The bound session's live title (`session.sessionTitle`) first.
    let live_bound = live
        .as_ref()
        .filter(|l| l.session_id.as_deref() == Some(tab.id.as_str()));
    let title = live_bound
        .and_then(|l| l.session_title.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .or_else(|| session.and_then(|s| s.title.clone()))
        .or_else(|| {
            state
                .strip(&ws.id)
                .and_then(|s| s.saved_title(&tab.id))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "(untitled)".into());
    let route = state.route();
    let body = card(c)
        .debug_selector(|| "chat-session".into())
        .child(
            div()
                .text_size(px(11.))
                .text_color(c.muted)
                .child("CHAT · SESSION"),
        )
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(row("session", tab.id.clone(), c))
        .child(row("tab label", tab.label.clone(), c))
        .child(row("status", tab.status.as_str(), c))
        .child(row(
            "workspace",
            format!("{} ({})", ws.display_name(), ws.id),
            c,
        ))
        .child(row("cwd", ws.root_path.clone(), c))
        .child(row("route", route.path(), c))
        .child(row("focus", focus_label(state.focus()), c))
        .children(
            live_bound
                .and_then(|l| l.model.as_str().map(str::to_owned))
                .or_else(|| session.and_then(|s| s.model.clone()))
                .map(|m| row("model", m, c)),
        )
        .children(live.as_ref().map(|l| live_rows(l, live_bound.is_some(), c)))
        .child(
            div()
                .pt(px(4.))
                .text_size(px(11.))
                .text_color(c.muted)
                .child("No transcript source holds this session yet."),
        );
    centered()
        .flex_col()
        .gap(px(12.))
        .children(slow_open(this, PaneId::Main, cx))
        .child(body)
        .into_any_element()
}

/// The notice of a session that doesn't open, where no transcript is drawn
/// yet ([`crate::notice_host::notices`] has it over one).
fn slow_open(this: &Shell, at: PaneId, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let pane = this.pane(at, cx)?;
    crate::chat_notices::slow_open_el(&pane, &NoticeHost::of(this, &pane, cx))
}

/// The chat route's active tab in workspace `ws`, as [`chat`] shows it.
fn active_tab(this: &Shell, ws: &str) -> Option<TabView> {
    let views = this.state.tab_views(this.bound_state(ws), this.now_year);
    views.into_iter().find(|t| t.active)
}

/// Whether the chat route draws `tab`'s transcript, and so its prompt
/// cards: over the fixture always, over a live chat once the transcripts'
/// source holds the session.
fn draws_transcript(this: &Shell, tab: &str) -> bool {
    !this.state.is_live_chat() || this.has_transcript(tab)
}

/// The shown chat's modal prompts (U21c2q): the plan overlay, the
/// permission and elicitation cards, the resurrected ask, the toast and
/// the minimized plan's pill, on the chat route exactly when [`chat`]
/// draws the tab's transcript. The window's layer, not the chat pane's:
/// the shell draws it at its root ([`crate::ui`]), over the title bar, the
/// rails, the tab strip and the status line, as the TS's `fixed inset-0`
/// layers are the viewport's (Overlay.tsx:137, PermissionPrompt.tsx:148,
/// McpElicitationPrompt.tsx:104, AskUserQuestionPrompt.tsx:332; the toast
/// is `fixed bottom-24 left-1/2`, ChatSurface.tsx:3176, the pill `fixed
/// bottom-24 right-6`, PlanOverlay.tsx:44). No ancestor of ChatSurface's
/// root (`flex h-full`, ChatSurface.tsx:2317) up to `<html>` has a
/// `transform`, `filter`, `perspective`, `contain` or `will-change`
/// (app/layout.tsx, app/[workspaceId]/layout.ts, the providers render no
/// element), so `fixed` is the window's.
fn active_prompts(this: &Shell) -> Option<claudius_prompts::ChatPrompts> {
    let state = &this.state;
    if !state.on_chat() || state.is_checking_workspace() {
        return None;
    }
    let ws = state.chat_workspace()?;
    let tab = match active_tab(this, &ws.id) {
        Some(tab) => tab.id,
        None => this.prompt_tab()?,
    };
    if !draws_transcript(this, &tab) {
        return None;
    }
    this.tab_prompts(&tab)
}

/// The chat's `z-40` resurrected ask layer (`AskUserQuestionPrompt.tsx:332`),
/// drawn before `PaneLabelsOverlay` (`z-40`, mounted last in `app/layout.tsx`,
/// U21c2x).
pub(crate) fn prompt_ask_layer(this: &Shell) -> Option<AnyElement> {
    Some(active_prompts(this)?.ask_overlay.into_any_element())
}

/// The chat's `z-50` modal prompts (`PlanOverlay`, `PermissionPrompt`,
/// `McpElicitationPrompt`, `chat-toast`, `ChatSurface.tsx:3091-3180`), drawn
/// over `PaneLabelsOverlay` (`z-40`) and ChatSurface's other `z-50` overlays,
/// under `CommandPalette` (`z-50`, `app/layout.tsx:136`). The minimized plan
/// pill portals itself to `z-[70]` (`deferred(70)`, `PlanOverlay.tsx:44`).
pub(crate) fn prompt_modal_layer(this: &Shell) -> Option<AnyElement> {
    Some(active_prompts(this)?.overlays.into_any_element())
}

/// Split-view pane prompts (U40): contained inside the pane.
fn split_prompts_for_pane(
    this: &Shell,
    pane: SplitPaneId,
) -> Option<claudius_prompts::ChatPrompts> {
    match pane {
        SplitPaneId::Primary => active_prompts(this),
        SplitPaneId::Split => {
            let tab = this.split_chat_tab()?;
            if this.state.is_live_chat() && !this.has_split_transcript(&tab) {
                return None;
            }
            this.split_chat_prompts(&tab)
        }
    }
}

/// `ChatPaneHeader.tsx`: slim 28px title bar shown above each chat pane in
/// split view, carrying the accent top edge when active, an "Open in new
/// window" button, and the close-split button on the right pane.
fn chat_pane_header(
    pane: SplitPaneId,
    title: String,
    session_id: Option<String>,
    active: bool,
    c: &Colors,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let header_sel = format!("chat-pane-header-{}", pane.as_str());
    let title_sel = format!("chat-pane-title-{}", pane.as_str());
    let active_sel = format!("chat-pane-active-{}", pane.as_str());
    let popout_sel = format!("chat-pane-popout-{}", pane.as_str());
    let popout_btn = session_id.map(|sid| {
        div()
            .id(gpui_kit::ElementId::Name(popout_sel.clone().into()))
            .debug_selector(move || popout_sel.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .text_color(c.muted)
            .hover(|d| d.bg(c.panel_2).text_color(c.foreground))
            .child(icon(IconName::AppWindow, 13., c.muted))
            .pressable(Role::Button, "Open in new window", c.accent)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pop_out_session(&sid, window, cx);
            }))
            .a11y()
    });
    let close_btn = (pane == SplitPaneId::Split).then(|| {
        div()
            .id("chat-pane-close")
            .debug_selector(|| "chat-pane-close".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(px(4.))
            .text_color(c.muted)
            .hover(|d| d.bg(c.panel_2).text_color(c.foreground))
            .child(icon(IconName::X, 13., c.muted))
            .pressable(Role::Button, "Close split view", c.accent)
            .on_click(cx.listener(|this, _, _, cx| this.close_split(cx)))
            .a11y()
    });
    div()
        .id(gpui_kit::ElementId::Name(header_sel.clone().into()))
        .debug_selector(move || header_sel.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(28.))
        .px(px(12.))
        .border_b_1()
        .border_color(c.border)
        .bg(c.panel)
        .text_size(px(11.))
        .when(active, |d| {
            d.child(
                div()
                    .debug_selector(move || active_sel.clone())
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(c.accent),
            )
        })
        .child(
            div()
                .debug_selector(move || title_sel.clone())
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .text_color(if active { c.foreground } else { c.muted })
                .child(title),
        )
        .children(popout_btn)
        .children(close_btn)
        .into_any_element()
}

/// `SplitDivider.tsx`: draggable vertical divider between the two split panes.
/// Dragging resizes the ratio (clamped `[0.2, 0.8]`), double-click resets to
/// 0.5, and Left/Right arrow keys nudge by 5% while focused.
fn split_divider(this: &Shell, c: &Colors, cx: &mut Context<Shell>) -> AnyElement {
    let focus = this.split_divider_focus();
    div()
        .id("split-divider")
        .debug_selector(|| "split-divider".into())
        .role(Role::Splitter)
        .aria_label("Resize split view")
        .when_some(focus, |d, f| d.track_focus(&f))
        .relative()
        .flex()
        .flex_none()
        .items_stretch()
        .justify_center()
        .w(px(5.))
        .h_full()
        .cursor(CursorStyle::ResizeLeftRight)
        .hover(|d| d.bg(c.alpha(c.accent, 25.)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if let Some(f) = this.split_divider_focus() {
                    window.focus(&f, cx);
                }
                if e.click_count >= 2 {
                    this.reset_split_ratio(cx);
                } else {
                    this.start_split_divider_drag(cx);
                }
            }),
        )
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            let m = e.keystroke.modifiers;
            if m.platform || m.control || m.alt || m.shift {
                return;
            }
            match e.keystroke.key.as_str() {
                "left" => {
                    this.nudge_split_ratio(-SPLIT_RATIO_STEP, cx);
                    cx.stop_propagation();
                }
                "right" => {
                    this.nudge_split_ratio(SPLIT_RATIO_STEP, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        }))
        .child(div().w(px(1.)).h_full().bg(c.border))
        .a11y()
        .into_any_element()
}

/// Title displayed in `ChatPaneHeader` for a session id.
pub(crate) fn pane_title(this: &Shell, session_id: Option<&str>) -> String {
    let Some(id) = session_id else {
        return "Starting\u{2026}".into();
    };
    if let Some(t) = this.tab_views().into_iter().find(|t| t.id == id) {
        return t.a11y_name();
    }
    crate::tabs::short_id(id)
}

/// The secondary (right-hand) split pane's chat body: its own transcript
/// (the live ask as its last item, T07b2b), search bar, inline prompts, and
/// composer.
fn split_chat(
    this: &Shell,
    c: &Colors,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    // A session that can't start says why.
    let waiting = this
        .split_live_chat()
        .and_then(|c| c.state().create_error.clone())
        .unwrap_or_else(|| "Loading session…".into());
    let Some(tab_id) = this.split_chat_tab() else {
        return centered()
            .flex_col()
            .gap(px(12.))
            .children(slow_open(this, PaneId::Split, cx))
            .child(
                div()
                    .debug_selector(|| "split-chat-loading".into())
                    .text_size(px(13.))
                    .text_color(c.muted)
                    .child(waiting),
            )
            .into_any_element();
    };
    let draws = !this.state.is_live_chat() || this.has_split_transcript(&tab_id);
    if draws {
        let transcript = this.split_chat_view(&tab_id);
        let transcript = transcript.map(|v| TranscriptView::kept(&v, cx));
        let prompts = this.split_chat_prompts(&tab_id);
        let composer = this.split_composer().map(|comp| {
            div()
                .debug_selector(|| "split-composer-host".into())
                .child(comp)
        });
        let pane = this.pane(PaneId::Split, cx).expect("the split pane");
        let host = NoticeHost::of(this, &pane, cx);
        return div()
            .debug_selector(|| "split-chat-session".into())
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(crate::chat_surface_banners::loading_bar_el(&pane, &host))
            .children(prompts.as_ref().map(|p| p.banner.clone()))
            .children(crate::notice_host::above(&pane, &host, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .children(crate::overlays::transcript_search_element_for_pane(
                        this,
                        PaneId::Split,
                        cx,
                    ))
                    .children(transcript),
            )
            .children(crate::chat_surface_banners::error_list_el(&pane, &host))
            .children(crate::chat_surface_banners::pane_claim_el(
                this,
                PaneId::Split,
                cx,
            ))
            .children(crate::limits::cap_banner_el(this, PaneId::Split, cx))
            .children(crate::notice_host::recap(&pane, &host))
            .children(prompts.as_ref().map(|p| p.docked_permission.clone()))
            .children(composer)
            .map(|d| crate::composer_host::drop_zone(this.split_composer(), d, cx))
            .into_any_element();
    }
    centered()
        .flex_col()
        .gap(px(12.))
        .children(slow_open(this, PaneId::Split, cx))
        .child(
            div()
                .debug_selector(|| "split-chat-booting".into())
                .text_size(px(13.))
                .text_color(c.muted)
                .child(waiting),
        )
        .into_any_element()
}

/// Side-by-side split view container (`ChatSurface.tsx` split layout): primary
/// pane on the left, draggable `SplitDivider`, and secondary pane on the right.
/// Each pane has `.relative().overflow_hidden()` to contain its own modals and
/// toasts.
fn split_view(
    this: &Shell,
    c: &Colors,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let ratio = this.split_ratio() as f32;
    let focused = this.focused_pane();
    let primary_active = focused == SplitPaneId::Primary;
    let split_active = focused == SplitPaneId::Split;
    let primary_title = pane_title(this, this.chat_tab().as_deref());
    let split_title = pane_title(this, this.split_chat_tab().as_deref());

    let primary_prompts = split_prompts_for_pane(this, SplitPaneId::Primary);
    let split_prompts = split_prompts_for_pane(this, SplitPaneId::Split);

    let primary_pane = div()
        .id("chat-pane-primary")
        .debug_selector(|| "chat-pane-primary".into())
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .flex_none()
        .w(gpui_kit::relative(ratio))
        .min_w_0()
        .h_full()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.set_active_pane(SplitPaneId::Primary, cx)),
        )
        .child(chat_pane_header(
            SplitPaneId::Primary,
            primary_title,
            this.chat_tab(),
            primary_active,
            c,
            cx,
        ))
        .child(with_status_line(this, chat(this, c, window, cx)))
        .children(primary_prompts.as_ref().map(|p| p.ask_overlay.clone()))
        .children(crate::overlays::chat_element(this, PaneId::Main, cx))
        .children(primary_prompts.as_ref().map(|p| p.overlays.clone()));

    let secondary_pane = div()
        .id("split-pane")
        .debug_selector(|| "split-pane".into())
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.set_active_pane(SplitPaneId::Split, cx)),
        )
        .child(chat_pane_header(
            SplitPaneId::Split,
            split_title,
            this.split_chat_tab(),
            split_active,
            c,
            cx,
        ))
        .child(split_chat(this, c, window, cx))
        .children(split_prompts.as_ref().map(|p| p.ask_overlay.clone()))
        .children(crate::overlays::chat_element(this, PaneId::Split, cx))
        .children(split_prompts.as_ref().map(|p| p.overlays.clone()));

    let entity = cx.entity().downgrade();
    div()
        .on_children_prepainted(move |bounds, _, cx| {
            if let (Some(first), Some(last)) = (bounds.first(), bounds.last()) {
                let left = f32::from(first.origin.x);
                let right = f32::from(last.origin.x + last.size.width);
                let width = (right - left).max(0.0);
                entity
                    .update(cx, |this, _| this.set_split_area_bounds(left, width))
                    .ok();
            }
        })
        .id("split-view-area")
        .debug_selector(|| "split-view-area".into())
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .child(primary_pane)
        .child(split_divider(this, c, cx))
        .child(secondary_pane)
        .into_any_element()
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// The live chat's own state under the session's rows.
fn live_rows(l: &claudius_client::state::ChatState, bound: bool, c: &Colors) -> Div {
    let amber = Colors::step("amber-300");
    let reconnecting = l.stream_status == "reconnecting";
    let last_error = l.errors.last().map(|e| match e {
        Value::String(s) => s.clone(),
        Value::Null => "(no message)".into(),
        other => other.to_string(),
    });
    div()
        .debug_selector(|| "chat-live".into())
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(8.))
        .border_t_1()
        .border_color(c.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c.muted)
                        .child("LIVE · useSession"),
                )
                .when(reconnecting, |d| {
                    // `StatusLine`'s badge.
                    d.child(
                        div()
                            .debug_selector(|| "chat-reconnecting".into())
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(gpui_kit::Hsla {
                                a: 0.4,
                                ..Colors::step("amber-500")
                            })
                            .bg(gpui_kit::Hsla {
                                a: 0.1,
                                ..Colors::step("amber-500")
                            })
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(Colors::step("amber-200"))
                            .child(icon(IconName::WifiOff, 12., Colors::step("amber-200")))
                            .child("Reconnecting"),
                    )
                }),
        )
        .child(row(
            "bound",
            l.session_id.clone().unwrap_or_else(|| "(none)".into()),
            c,
        ))
        .child(row("ready", yes_no(l.ready), c))
        .child(row("pending", yes_no(l.pending), c))
        .child(row("stream", l.stream_status, c))
        .when(l.catching_up, |d| d.child(row("catching up", "yes", c)))
        .child(row("messages", l.messages.len().to_string(), c))
        .when(l.needs_input, |d| d.child(row("needs input", "yes", c)))
        .children(last_error.map(|e| row("error", format!("{} · {e}", l.errors.len()), c)))
        .when(bound && l.pending, |d| {
            // `MessageList`'s working row.
            d.child(
                div()
                    .debug_selector(|| "chat-working".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(if reconnecting {
                        icon(IconName::WifiOff, 14., amber)
                    } else {
                        icon(IconName::LoaderCircle, 14., c.accent)
                    })
                    .child(if reconnecting {
                        "Disconnected — reconnecting…"
                    } else {
                        "Claude is working…"
                    }),
            )
        })
        .when(bound && l.catching_up && !l.pending, |d| {
            d.child(
                div()
                    .debug_selector(|| "chat-catching-up".into())
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .child(if reconnecting {
                        "Disconnected — reconnecting…"
                    } else {
                        "Catching up…"
                    }),
            )
        })
}
