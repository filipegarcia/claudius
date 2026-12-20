//! The pane-name overlay (U32, `components/overlays/PaneLabels{Host,
//! Overlay}.tsx`) over the fixture shell, in headless GPUI windows: ⌘. (or
//! Ctrl+.) toggles it outside a text field, never inside one; Esc and the
//! close pill close it; `claudius:open-pane-labels` only opens it; each
//! change asks for a frame; the UI under it still takes the pointer; ⌘. on
//! the chat also cycles focus mode (the `view.focusMode` clash), in the
//! composer only that, off the chat only the labels; a mouse move resolves
//! the innermost region, pins its label (clamped to the viewport) and paints
//! its box last; and every `data-pane-name` the native shell draws is boxed
//! where it is drawn, route by route. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::pane::{OpenPaneLabels, PaneRect};
use claudius_a11y::{Role, probe};
use claudius_app::chat_banners::NoticeKind;
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{Quit, quit_hud_shown};
use claudius_app::nav::FocusLevel;
use claudius_app::pane_labels::{
    CLOSE, CLOSE_LABEL, Hover, LABEL_FADE, LABEL_H, OVERLAY, PINNED, box_selector, hover_at,
    is_toggle_chord, is_typing, label_key, label_opacity, label_selector, page_pane, paint_order,
    pinned_at, same_hover,
};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::event::JsObject;
use claudius_client::state::{ChatState, RecapStatus, SessionRecap};
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_gpui_theme::motion::cubic_bezier;
use claudius_ui_driver::Drive as _;
use futures::channel::mpsc;
use gpui::{
    Bounds, Entity, Focusable as _, KeyContext, Keystroke, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use serde_json::{Value, json};

const W1: &str = "wks_3f2a9c81d0e4";
const SSE: &str = "e2a96d07-4b1c-4f3e-8d5a-6c7b8a9f0e1d";
/// The banners' clock (the token-expiring panel counts down from it).
const NOW: f64 = 1_700_000_000_000.0;

/// The fixture's transcripts, with every chat banner and notice panel the
/// shell tags laid over each session once `banners` is set.
struct Banners {
    inner: Arc<FixtureTranscripts>,
    on: Mutex<bool>,
}

fn obj(v: Value) -> JsObject {
    v.as_object().cloned().expect("a JSON object")
}

impl Banners {
    fn show(&self) {
        *self.on.lock().unwrap() = true;
    }
}

impl TranscriptSource for Banners {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let on = *self.on.lock().unwrap();
        self.inner.read(session_id, &mut |base| {
            if !on {
                return f(base);
            }
            let mut s = base.clone();
            s.session_id = Some(session_id.to_owned());
            s.ready = true;
            s.replaying = false;
            s.feedback_survey = Some(obj(json!({"id": "fb-1"})));
            s.opus_overload_nudge = Some(obj(json!({"model": "claude-opus-4-6"})));
            s.long_context_credits_nudge = Some(obj(json!({"reason": "billing"})));
            s.auth_failed_nudge = Some(obj(json!({"reason": "invalid"})));
            s.token_expiring_nudge = Some(obj(json!({
                "expiresAt": NOW + 4.0 * 3_600_000.0,
                "kind": "access_token"
            })));
            // The six notices (`tests/notices.rs`'s samples).
            s.fast_mode_notice = json!({"uuid": "1", "kind": "cooldown", "reason": "pending"});
            s.model_switch_notice =
                json!({"uuid": "1", "attempted": "claude-x", "error": "Model not available"});
            s.chat_command_model_notice =
                json!({"uuid": "1", "model": "claude-fable-5", "reason": "chat_command"});
            s.advisor_disabled_notice = json!({"uuid": "1", "previousAdvisor": "claude-opus-4-8",
                                              "newModel": "claude-fable-5"});
            s.auto_mode_off_notice = json!({"uuid": "1", "model": "Haiku 4.5"});
            s.mode_change_refused_notice = json!({"uuid": "1", "requested": "bypassPermissions",
                                                 "mode": "default", "reason": "disabled by policy"});
            s.session_recap = SessionRecap {
                status: RecapStatus::Ready,
                text: Some(json!("Wrapping up U32.")),
                ..SessionRecap::idle()
            };
            f(&s)
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| {
        claudius_app::init(ThemeName::Dark, cx);
        // The fixture's running tab pulses: stilled.
        cx.set_reduce_motion(true);
    });
    cx
}

/// The fixture shell on its chat route (`/W1`, the demo session), with the
/// status line, the composer and every page's demo data, in a 1440 x 900
/// window.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext, Arc<Banners>) {
    probe::enable();
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let inner = FixtureTranscripts::builtin();
    let composer = FixtureComposer::builtin(inner.clone(), None);
    let banners = Arc::new(Banners {
        inner,
        on: Mutex::new(false),
    });
    let transcripts: Arc<dyn TranscriptSource> = banners.clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let sessions = Arc::new(FixtureSessionsData::builtin().rebased(NOW));
    let (shell, cx) = claudius_ui_driver::window(app, size(px(1440.), px(900.)), |window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
        .with_sessions(sessions, window, cx)
    });
    shell.update(cx, |s, cx| {
        s.set_surface_banner_clock(NOW);
        s.set_status_target(status, cx);
        s.set_composer_target(composer, cx);
        install_pages(s, cx);
    });
    cx.settle();
    go(&shell, cx, chat());
    (shell, cx, banners)
}

/// Every page's demo data, as `main.rs` gives the shell over the fixture.
fn install_pages(s: &mut Shell, cx: &mut gpui::Context<Shell>) {
    s.set_settings_data(
        Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
        "/Users/demo/src/claudius".into(),
        cx,
    );
    s.set_skills_data(
        Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
        cx,
    );
    s.set_agents_data(
        Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
        cx,
    );
    s.set_hooks_data(
        Arc::new(claudius_hooks::fixture::FixtureHooksData::demo()),
        cx,
    );
    s.set_memory_data(
        Arc::new(claudius_memory::fixture::FixtureMemoryData::demo()),
        cx,
    );
    s.set_permissions_data(
        Arc::new(claudius_permissions::fixture::FixturePermissionsData::demo()),
        cx,
    );
    s.set_keybindings_data(
        Arc::new(claudius_keybindings::fixture::FixtureKeybindingsData::demo()),
        cx,
    );
    s.set_schedule_data(
        Arc::new(claudius_schedule::fixture::FixtureScheduleData::demo()),
        cx,
    );
    s.set_workspace_page_data(
        Arc::new(claudius_workspace_page::fixture::FixtureWorkspacePageData::demo()),
        cx,
    );
    s.set_assets_data(
        Arc::new(claudius_assets::fixture::FixtureAssetsData::demo()),
        cx,
    );
    s.set_usage_data(
        Arc::new(claudius_usage::fixture::FixtureUsageData::demo()),
        cx,
    );
    s.set_plugins_data(
        Arc::new(claudius_plugins::fixture::FixturePluginsData::demo()),
        cx,
    );
    s.set_release_notes_data(
        Arc::new(claudius_release_notes::fixture::FixtureReleaseNotesData::demo()),
        cx,
    );
    s.set_doctor_data(
        Arc::new(claudius_doctor::fixture::FixtureDoctorData::demo()),
        cx,
    );
    s.set_git_data(Arc::new(claudius_git::fixture::FixtureGitData::demo()), cx);
    s.set_mcp_data(Arc::new(claudius_mcp::fixture::FixtureMcpData::demo()), cx);
    s.set_cost_data(
        Arc::new(claudius_cost::fixture::FixtureCostData::demo()),
        cx,
    );
    s.set_files_data(
        Arc::new(claudius_files::fixture::FixtureFilesData::builtin()),
        cx,
    );
}

fn chat() -> Route {
    Route::Workspace {
        id: W1.into(),
        page: WorkspacePage::Chat {
            session: Some(SSE.into()),
        },
    }
}

fn page(page: WorkspacePage) -> Route {
    Route::Workspace {
        id: W1.into(),
        page,
    }
}

fn go(shell: &Entity<Shell>, cx: &mut VisualTestContext, route: Route) {
    shell.update(cx, |s, cx| s.navigate(route, cx));
    cx.settle();
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn is_open(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| shell.read(cx).pane_labels_open())
}

fn focus(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> FocusLevel {
    cx.read(|cx| shell.read(cx).state().focus())
}

fn hover(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Hover> {
    cx.read(|cx| shell.read(cx).pane_labels_hover().cloned())
}

fn drawn(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<PaneRect> {
    cx.read(|cx| shell.read(cx).pane_labels_drawn())
}

fn names(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    drawn(shell, cx)
        .iter()
        .map(|r| r.name.to_string())
        .collect()
}

fn rect(shell: &Entity<Shell>, cx: &mut VisualTestContext, name: &str) -> Bounds<Pixels> {
    drawn(shell, cx)
        .into_iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("{name} isn't boxed"))
        .bounds
}

fn open_labels(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    cx.settle();
    assert!(cx.drawn(OVERLAY));
}

fn focus_composer(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.settle();
    assert!(typing(cx), "the composer is a text field");
}

/// The focus leaves the composer (it takes it as the chat mounts): a
/// click on nothing focusable, the browser's `document.body`.
fn blur(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.blur(cx));
    cx.settle();
    assert!(!typing(cx));
}

/// Whether the focus is in a text field, as the host's `isTyping` reads it.
fn typing(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| is_typing(&window.context_stack()))
}

// ---- opening and closing ----------------------------------------------------

#[test]
fn cmd_dot_and_ctrl_dot_toggle_it_off_the_chat() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    go(&shell, cx, page(WorkspacePage::Skills));
    assert!(!is_open(&shell, cx));
    assert!(cx.hidden(OVERLAY));
    cx.press("cmd-.");
    assert!(is_open(&shell, cx));
    assert!(cx.drawn(OVERLAY));
    assert!(cx.drawn(CLOSE));
    // Off the chat ⌘. only toggles the labels (ChatSurface isn't mounted).
    assert_eq!(focus(&shell, cx), FocusLevel::Off);
    cx.press("cmd-.");
    assert!(!is_open(&shell, cx));
    assert!(cx.hidden(OVERLAY) && cx.hidden(CLOSE));
    // `(e.metaKey || e.ctrlKey)`.
    cx.press("ctrl-.");
    assert!(is_open(&shell, cx));
    cx.press("ctrl-.");
    assert!(!is_open(&shell, cx));
    // `!e.shiftKey && !e.altKey`, and the key itself.
    for k in ["cmd-alt-.", "cmd-shift-.", "ctrl-alt-.", "."] {
        cx.press(k);
        assert!(!is_open(&shell, cx), "{k}");
    }
    assert_eq!(route(&shell, cx), page(WorkspacePage::Skills));
}

#[test]
fn esc_and_the_close_pill_close_it() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    go(&shell, cx, page(WorkspacePage::Git));
    cx.press("cmd-.");
    assert!(is_open(&shell, cx));
    cx.press("escape");
    assert!(!is_open(&shell, cx));
    assert!(cx.hidden(OVERLAY));
    // Esc with the overlay shut does nothing of its own.
    cx.press("escape");
    assert!(!is_open(&shell, cx));

    cx.press("cmd-.");
    // The pill: a button named by its text, centred 16 px over the
    // window's bottom (`fixed bottom-4 left-1/2 -translate-x-1/2`).
    let pill = cx.bounds(CLOSE);
    assert!((f32::from(pill.center().x) - 720.).abs() < 0.5, "{pill:?}");
    assert!(
        (f32::from(pill.bottom()) - (900. - 16.)).abs() < 0.5,
        "{pill:?}"
    );
    assert!(cx.has_role(Role::Button, CLOSE_LABEL));
    cx.click_role(Role::Button, CLOSE_LABEL);
    assert!(!is_open(&shell, cx));
    assert!(cx.hidden(OVERLAY));
    // A plain click on it too.
    cx.press("cmd-.");
    cx.click(CLOSE);
    assert!(!is_open(&shell, cx));
}

#[test]
fn the_open_event_only_opens_it() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    // `claudius:open-pane-labels` → `setOpen(true)`, from wherever the
    // focus is.
    cx.dispatch_action(OpenPaneLabels);
    cx.settle();
    assert!(is_open(&shell, cx));
    cx.dispatch_action(OpenPaneLabels);
    cx.settle();
    assert!(is_open(&shell, cx), "a second open keeps it open");
    focus_composer(&shell, cx);
    cx.dispatch_action(OpenPaneLabels);
    cx.settle();
    assert!(is_open(&shell, cx));
    shell.update(cx, |s, cx| s.close_pane_labels(cx));
    cx.settle();
    cx.dispatch_action(OpenPaneLabels);
    cx.settle();
    assert!(is_open(&shell, cx), "it opens from the composer too");
}

/// The shell's `cx.notify()`s from here on (each asks the window for a
/// frame).
fn notifies(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Arc<AtomicUsize> {
    let n = Arc::new(AtomicUsize::new(0));
    let m = n.clone();
    cx.update(|_, cx| {
        cx.observe(shell, move |_, _| {
            m.fetch_add(1, Ordering::SeqCst);
        })
        .detach()
    });
    n
}

#[test]
fn opening_and_closing_ask_for_a_frame() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    let n = notifies(&shell, cx);
    let count = || n.load(Ordering::SeqCst);
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    assert_eq!(count(), 1, "opened: redraw");
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    assert_eq!(count(), 1, "already open: nothing to redraw");
    shell.update(cx, |s, cx| s.toggle_pane_labels(cx));
    assert_eq!(count(), 2, "closed: redraw");
    shell.update(cx, |s, cx| s.close_pane_labels(cx));
    assert_eq!(count(), 2, "already closed");
    shell.update(cx, |s, cx| s.toggle_pane_labels(cx));
    assert_eq!(count(), 3);
    assert!(is_open(&shell, cx));
}

// ---- the ⌘. clash -----------------------------------------------------------

#[test]
fn cmd_dot_on_the_chat_cycles_focus_mode_and_toggles_the_labels() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    assert!(
        typing(cx),
        "the composer takes the focus as the chat mounts"
    );
    blur(cx);
    assert_eq!(focus(&shell, cx), FocusLevel::Off);
    // Both window listeners see ⌘. (ChatSurface.tsx:1016-1025 and
    // PaneLabelsHost.tsx:28-33): focus mode steps and the labels toggle.
    cx.press("cmd-.");
    assert_eq!(focus(&shell, cx), FocusLevel::Focus);
    assert!(is_open(&shell, cx));
    cx.press("cmd-.");
    assert_eq!(focus(&shell, cx), FocusLevel::Zen);
    assert!(!is_open(&shell, cx));
    cx.press("cmd-.");
    assert_eq!(focus(&shell, cx), FocusLevel::Off);
    assert!(is_open(&shell, cx));
}

#[test]
fn in_a_text_field_cmd_dot_only_cycles_focus_mode_and_esc_still_closes() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    focus_composer(&shell, cx);
    // `isTyping(e.target)`: the host ignores it; focus mode doesn't check.
    cx.press("cmd-.");
    assert!(!is_open(&shell, cx));
    assert_eq!(focus(&shell, cx), FocusLevel::Focus);
    cx.press("ctrl-.");
    assert!(!is_open(&shell, cx));
    // The overlay's Esc listener doesn't check for a text field.
    shell.update(cx, |s, cx| s.open_pane_labels(cx));
    cx.settle();
    focus_composer(&shell, cx);
    cx.press("escape");
    assert!(!is_open(&shell, cx));
}

// ---- non-modal --------------------------------------------------------------

#[test]
fn the_ui_under_it_still_takes_the_pointer() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    open_labels(&shell, cx);
    // The nav rail's Skills, under the dim layer and the left-nav box.
    let skills = cx.bounds("nav-nav.skills");
    assert!(rect(&shell, cx, "left-nav").contains(&skills.center()));
    cx.click("nav-nav.skills");
    assert_eq!(route(&shell, cx), page(WorkspacePage::Skills));
    assert!(is_open(&shell, cx), "a click under it leaves it open");
    assert!(cx.drawn(&box_selector("skills-main")));
    // And the composer's field takes a click (and the focus).
    go(&shell, cx, chat());
    blur(cx);
    let field = cx.bounds("composer-input");
    assert!(rect(&shell, cx, "composer").contains(&field.center()));
    cx.click("composer-input");
    assert!(typing(cx), "the click reached the composer's field");
    assert!(is_open(&shell, cx));
}

// ---- regions drawn after it (U32a) ------------------------------------------

/// The quit chord's first press: the warning shows.
fn quit_once(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.cx.update(|cx| cx.dispatch_action(&Quit));
    cx.settle();
    assert!(cx.cx.update(|cx| quit_hud_shown(cx)));
}

#[test]
fn the_drawer_and_the_quit_warning_drawn_after_it_are_boxed() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    // Below `lg` the workspace rail is the drawer's (`deferred`), and the
    // quit warning is drawn last: both after the overlay.
    cx.simulate_resize(size(px(900.), px(700.)));
    cx.settle();
    shell.update(cx, |s, cx| s.toggle_drawer(cx));
    cx.settle();
    quit_once(cx);
    open_labels(&shell, cx);
    let drawer = cx.bounds("workspace-drawer");
    let toast = cx.bounds("quit-warning-toast");
    assert_eq!(rect(&shell, cx, "workspace-switcher"), drawer);
    assert_eq!(cx.bounds(&box_selector("workspace-switcher")), drawer);
    assert_eq!(
        cx.bounds(&label_selector("workspace-switcher")).origin,
        drawer.origin + point(px(6.), px(6.))
    );
    assert_eq!(rect(&shell, cx, "quit-warning-toast"), toast);
    assert_eq!(cx.bounds(&box_selector("quit-warning-toast")), toast);
    // Last in paint order: the drawer's backdrop (a cover, unboxed), the
    // drawer, and the warning over them (`z-[200]`).
    let all = names(&shell, cx);
    assert_eq!(
        all[all.len() - 3..],
        ["", "workspace-switcher", "quit-warning-toast"]
    );
    assert_eq!(all.iter().filter(|n| *n == "workspace-switcher").count(), 1);
    assert!(cx.hidden(&box_selector("")));
    // The cover isn't a region: the labels' React keys count the boxed
    // regions only (U32b).
    let keys: Vec<String> = cx
        .read(|cx| shell.read(cx).pane_label_opacities())
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let n = all.iter().filter(|n| !n.is_empty()).count();
    assert_eq!(keys.len(), n);
    assert_eq!(
        keys[n - 2..],
        [
            label_key("workspace-switcher", n - 2),
            label_key("quit-warning-toast", n - 1)
        ]
    );
    // Over the drawer, the drawer; over its backdrop, nothing (a button in
    // no region); the warning is seen through (`pointer-events: none`), to
    // the backdrop under it.
    cx.hover(drawer.center());
    assert_eq!(hover(&shell, cx).unwrap().name, "workspace-switcher");
    cx.hover(point(drawer.right() + px(40.), drawer.top() + px(40.)));
    assert_eq!(hover(&shell, cx), None);
    cx.hover(toast.center());
    assert_eq!(hover(&shell, cx), None);
    // The backdrop still takes a click under the overlay: the drawer
    // closes, and its box and cover go with it.
    cx.click("workspace-drawer-backdrop");
    assert!(!cx.read(|cx| shell.read(cx).drawer_open()));
    assert!(is_open(&shell, cx));
    let all = names(&shell, cx);
    assert!(
        !all.iter()
            .any(|n| n.is_empty() || n == "workspace-switcher"),
        "{all:?}"
    );
    assert!(cx.hidden(&box_selector("workspace-switcher")));
    // Without the backdrop, the warning is seen through to the chat.
    cx.hover(toast.center());
    let under = hover(&shell, cx).expect("a region under the warning").name;
    assert_ne!(under, "quit-warning-toast");
    assert!(rect(&shell, cx, &under).contains(&toast.center()));
    // Closed with the drawer open, then opened again after it has gone:
    // the first frame hands on nothing from the last opening.
    shell.update(cx, |s, cx| s.toggle_drawer(cx));
    cx.settle();
    assert!(names(&shell, cx).iter().any(|n| n == "workspace-switcher"));
    shell.update(cx, |s, cx| s.close_pane_labels(cx));
    shell.update(cx, |s, cx| s.close_drawer(cx));
    cx.settle();
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| s.open_pane_labels(cx));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let first = names(&shell, cx);
    assert!(
        !first
            .iter()
            .any(|n| n.is_empty() || n == "workspace-switcher"),
        "{first:?}"
    );
    assert!(
        !first.iter().any(|n| n == "quit-warning-toast"),
        "a frame late"
    );
    cx.settle();
    assert!(names(&shell, cx).iter().any(|n| n == "quit-warning-toast"));
}

// ---- hover ------------------------------------------------------------------

#[test]
fn hover_resolves_the_innermost_region_and_pins_its_label() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    open_labels(&shell, cx);
    assert_eq!(hover(&shell, cx), None);
    assert!(cx.hidden(PINNED));
    // Every label shows while nothing is hovered.
    let composer = rect(&shell, cx, "composer");
    let message_list = rect(&shell, cx, "message-list");
    let chat_area = rect(&shell, cx, "chat-area");
    // The composer sits in the message list, in the chat area: the
    // innermost wins (`elementFromPoint` then `closest`).
    assert!(message_list.contains(&composer.center()) && chat_area.contains(&composer.center()));
    cx.hover(composer.center());
    let h = hover(&shell, cx).expect("a hover");
    assert_eq!(h.name, "composer");
    assert_eq!(
        (h.top, h.left),
        (f32::from(composer.top()), f32::from(composer.left()))
    );
    // Pinned 4 px inside its corner.
    let pinned = cx.bounds(PINNED);
    assert_eq!(pinned.origin, composer.origin + point(px(4.), px(4.)));
    // The hovered box draws on top; the others stay.
    assert!(cx.drawn(&box_selector("composer")));
    assert!(cx.drawn(&label_selector("message-list")));

    // The transcript is the message list's own.
    let transcript = cx.bounds("transcript");
    cx.hover(transcript.center());
    assert_eq!(hover(&shell, cx).unwrap().name, "message-list");
    assert_eq!(
        cx.bounds(PINNED).origin,
        message_list.origin + point(px(4.), px(4.))
    );
    for (name, sel) in [
        ("session-tabs", "session-tabs"),
        ("left-nav", "nav-rail"),
        ("workspace-switcher", "workspace-rail"),
    ] {
        let b = cx.bounds(sel);
        cx.hover(b.center());
        assert_eq!(hover(&shell, cx).unwrap().name, name, "over {sel}");
    }
    let header = rect(&shell, cx, "chat-header");
    cx.hover(header.center());
    assert_eq!(hover(&shell, cx).unwrap().name, "chat-header");

    // Over the close pill: nothing (the one element that takes the
    // pointer, in no region).
    let pill = cx.bounds(CLOSE);
    cx.hover(pill.center());
    assert_eq!(hover(&shell, cx), None);
    assert!(cx.hidden(PINNED));

    // `Math.min(…, innerHeight - LABEL_H)`: the hover keeps the rect the
    // last mouse move saw (the TS's too), so a shorter window clamps it.
    cx.hover(composer.center());
    let top = f32::from(composer.top());
    let shorter = top - 40.;
    cx.simulate_resize(size(px(1440.), px(shorter)));
    cx.settle();
    assert_eq!(hover(&shell, cx).unwrap().top, top);
    let pinned = cx.bounds(PINNED);
    assert_eq!(f32::from(pinned.top()), shorter - LABEL_H);
    assert_eq!(pinned.left(), composer.left() + px(4.));

    // Closing drops the hover.
    cx.press("escape");
    assert_eq!(hover(&shell, cx), None);
    open_labels(&shell, cx);
    assert!(cx.hidden(PINNED));
}

// ---- what it boxes ----------------------------------------------------------

/// Every box sits on its region's rect with its label in its corner, one
/// box per region.
fn assert_boxed(shell: &Entity<Shell>, cx: &mut VisualTestContext, at: &str) {
    let rects = drawn(shell, cx);
    for r in &rects {
        let b = cx.bounds(&box_selector(&r.name));
        assert_eq!(b, r.bounds, "{at}: {}'s box", r.name);
        let l = cx.bounds(&label_selector(&r.name));
        assert_eq!(l.origin, r.bounds.origin + point(px(6.), px(6.)), "{at}");
        assert!(r.visible.is_some(), "{at}: {} is drawn off screen", r.name);
    }
    let mut seen: Vec<&str> = rects.iter().map(|r| r.name.as_ref()).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), rects.len(), "{at}: one region per name");
}

/// The rails every routed page draws beside it.
const RAILS: [&str; 2] = ["workspace-switcher", "left-nav"];

#[test]
fn every_named_region_the_shell_draws_is_boxed() {
    let mut app = app();
    let (shell, cx, banners) = open(&mut app);
    open_labels(&shell, cx);
    let mut all: Vec<String> = Vec::new();

    // The chat, every banner and notice up.
    banners.show();
    shell.update(cx, |_, cx| cx.notify());
    go(&shell, cx, chat());
    let mut chat_names: Vec<&str> = RAILS.to_vec();
    chat_names.extend(["chat-area", "session-tabs", "chat-header"]);
    chat_names.extend([
        "feedback-banner",
        "opus-overload-nudge",
        "long-context-credits",
        "auth-failed",
        "token-expiring",
    ]);
    chat_names.extend(NoticeKind::ALL.iter().map(|k| k.pane()));
    chat_names.extend(["message-list", "session-recap", "composer"]);
    assert_eq!(names(&shell, cx), chat_names, "the chat");
    assert_boxed(&shell, cx, "the chat");
    all.extend(names(&shell, cx));

    // Each page's `<main>`.
    use WorkspacePage as P;
    let pages: Vec<(Route, &str)> = vec![
        (page(P::Agents), "agents-main"),
        (page(P::Assets), "assets-main"),
        (page(P::Cost), "cost-main"),
        (
            page(P::Files {
                root: None,
                path: None,
                line: None,
            }),
            "files-main",
        ),
        (page(P::Git), "git-main"),
        (page(P::Hooks), "hooks-main"),
        (page(P::Mcp), "mcp-main"),
        (page(P::Permissions), "permissions-main"),
        (page(P::Schedule), "schedule-main"),
        (page(P::Sessions), "sessions-main"),
        (page(P::Skills), "skills-main"),
        (page(P::Workspace), "workspace-main"),
        (Route::Settings, "settings-main"),
        (Route::Plugins, "plugins-main"),
        (Route::Usage, "usage-main"),
    ];
    for (r, main) in pages {
        go(&shell, cx, r.clone());
        assert_eq!(route(&shell, cx), r);
        assert_eq!(page_pane(&r), Some(main));
        let mut want: Vec<&str> = RAILS.to_vec();
        want.push(main);
        assert_eq!(names(&shell, cx), want, "{r:?}");
        assert_boxed(&shell, cx, main);
        // The page's region is the screen beside the rails.
        let m = rect(&shell, cx, main);
        let nav = rect(&shell, cx, "left-nav");
        assert!(m.left() >= nav.right(), "{main} right of the nav");
        all.push(main.to_owned());
    }

    // The pages with a `<main data-pane-name>` the native app draws as a
    // placeholder (not ported yet): no region.
    for r in [
        page(P::Database),
        page(P::Docker),
        page(P::Notebooks),
        page(P::Pipeline),
        page(P::Tracker),
        Route::Updater,
        Route::Customize,
    ] {
        go(&shell, cx, r.clone());
        let main = page_pane(&r).expect("a TS region");
        assert!(cx.drawn("placeholder"), "{r:?} is a placeholder");
        assert!(!names(&shell, cx).iter().any(|n| n == main), "{r:?}");
        assert!(cx.hidden(&box_selector(main)));
    }
    // And the pages whose `<main>` has no name in the TS.
    for r in [
        page(P::Memory),
        page(P::Keybindings),
        Route::ReleaseNotes,
        Route::Doctor { section: None },
    ] {
        go(&shell, cx, r.clone());
        assert_eq!(page_pane(&r), None);
        assert_eq!(names(&shell, cx), RAILS, "{r:?}");
    }

    // Everything the fixture shell draws, against the TS's names: the
    // right rail and its cards are the live chat's (`pane_labels_live.rs`
    // and claudius-panels' `pane_names.rs`).
    all.sort();
    all.dedup();
    let mut want: Vec<&str> = vec![
        "advisor-disabled-notice",
        "agents-main",
        "assets-main",
        "auth-failed",
        "auto-mode-off-notice",
        "chat-area",
        "chat-header",
        "composer",
        "cost-main",
        "fast-mode-notice",
        "feedback-banner",
        "files-main",
        "git-main",
        "hooks-main",
        "left-nav",
        "long-context-credits",
        "mcp-main",
        "message-list",
        "mode-change-refused-notice",
        "model-chat-command-notice",
        "model-switch-notice",
        "opus-overload-nudge",
        "permissions-main",
        "plugins-main",
        "schedule-main",
        "session-recap",
        "session-tabs",
        "sessions-main",
        "settings-main",
        "skills-main",
        "token-expiring",
        "usage-main",
        "workspace-main",
        "workspace-switcher",
    ];
    want.sort_unstable();
    assert_eq!(all, want);
}

#[test]
fn it_redraws_its_boxes_as_the_layout_moves() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    open_labels(&shell, cx);
    let before = rect(&shell, cx, "composer");
    cx.simulate_resize(size(px(1200.), px(760.)));
    cx.settle();
    let after = rect(&shell, cx, "composer");
    assert_ne!(before, after);
    assert_eq!(cx.bounds(&box_selector("composer")), after);
    // A region that stops drawing loses its box: the tabs, off the chat.
    assert!(cx.drawn(&box_selector("session-tabs")));
    go(&shell, cx, page(WorkspacePage::Git));
    assert!(cx.hidden(&box_selector("session-tabs")));
    assert!(!names(&shell, cx).iter().any(|n| n == "session-tabs"));
}

// ---- the labels' fade (U32b) -------------------------------------------------

/// The opacity `name`'s own label painted with in the last frame.
fn alpha(shell: &Entity<Shell>, cx: &mut VisualTestContext, name: &str) -> f32 {
    let prefix = format!("{name}:");
    cx.read(|cx| shell.read(cx).pane_label_opacities())
        .into_iter()
        .find(|(k, _)| k.starts_with(&prefix))
        .unwrap_or_else(|| panic!("{name} has no label"))
        .1
}

/// Tailwind's `cubic-bezier(0.4, 0, 0.2, 1)` at `t` of 150 ms.
fn ease(ms: f32) -> f32 {
    cubic_bezier(0.4, 0., 0.2, 1., ms / 150.)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// The shell with motion on (the fixture's [`app`] stills it).
fn moving(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx, _) = open(app);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    open_labels(&shell, cx);
    (shell, cx)
}

#[test]
fn each_label_is_keyed_as_the_ts_keys_it() {
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    open_labels(&shell, cx);
    let keys: Vec<String> = cx
        .read(|cx| shell.read(cx).pane_label_opacities())
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let want: Vec<String> = drawn(&shell, cx)
        .iter()
        .filter(|r| !r.is_cover())
        .enumerate()
        .map(|(i, r)| label_key(&r.name, i))
        .collect();
    assert!(want.len() > 5, "{want:?}");
    assert_eq!(keys, want);
    // No two regions share a name here, so a box finds its label's
    // opacity by name as well as by identity.
    let mut unique = names(&shell, cx);
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), want.len());
    assert_eq!(label_key("composer", 3), "composer:3");
}

#[test]
fn a_label_fades_over_150ms_from_what_it_painted() {
    let mut app = app();
    let (shell, cx) = moving(&mut app);
    assert_eq!(LABEL_FADE, Duration::from_millis(150));
    // Mounting shows every label at once.
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
    assert_eq!(alpha(&shell, cx, "message-list"), 1.);
    let composer = rect(&shell, cx, "composer");
    cx.hover(composer.center());
    assert_eq!(hover(&shell, cx).unwrap().name, "composer");
    // The instant the hover changed: what they painted.
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
    assert_eq!(alpha(&shell, cx, "message-list"), 1.);
    // Halfway: eased, toward 0 (hovered) and 0.2 (the others).
    cx.advance(Duration::from_millis(75));
    let e = ease(75.);
    assert!(e > 0.5, "ease-out at the middle: {e}");
    let (c, m) = (
        alpha(&shell, cx, "composer"),
        alpha(&shell, cx, "message-list"),
    );
    assert!(close(c, 1. - e), "composer {c}, want {}", 1. - e);
    assert!(
        close(m, 1. - 0.8 * e),
        "message-list {m}, want {}",
        1. - 0.8 * e
    );
    // Settled at 150 ms, and the labels stay put.
    cx.advance(Duration::from_millis(75));
    assert_eq!(alpha(&shell, cx, "composer"), 0.);
    assert_eq!(alpha(&shell, cx, "message-list"), 0.2);
    cx.advance(Duration::from_millis(500));
    assert_eq!(alpha(&shell, cx, "composer"), 0.);
    assert_eq!(alpha(&shell, cx, "message-list"), 0.2);
    for (k, a) in cx.read(|cx| shell.read(cx).pane_label_opacities()) {
        let want = if k.starts_with("composer:") { 0. } else { 0.2 };
        assert_eq!(a, want, "{k}");
    }
}

#[test]
fn a_reversed_fade_runs_back_from_where_it_was() {
    let mut app = app();
    let (shell, cx) = moving(&mut app);
    let composer = rect(&shell, cx, "composer");
    cx.hover(composer.center());
    cx.advance(Duration::from_millis(75));
    let mid = alpha(&shell, cx, "composer");
    assert!(close(mid, 1. - ease(75.)));
    // Off every region (the close pill): back toward 1 from `mid`.
    let pill = cx.bounds(CLOSE);
    cx.hover(pill.center());
    assert_eq!(hover(&shell, cx), None);
    assert!(close(alpha(&shell, cx, "composer"), mid));
    cx.advance(Duration::from_millis(40));
    let back = alpha(&shell, cx, "composer");
    assert!(back > mid && back < 1., "{mid} -> {back}");
    // CSS's reversing shortening: the way back takes 150 ms times the
    // part of the way it had come (ease(75) of it), so it lands before
    // a full 150 ms.
    let short = (150. * ease(75.)).ceil() as u64;
    assert!(short < 150);
    cx.advance(Duration::from_millis(short - 40));
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
    assert_eq!(alpha(&shell, cx, "message-list"), 1.);
}

#[test]
fn under_reduced_motion_the_labels_switch_at_once() {
    // The fixture's app runs with reduced motion.
    let mut app = app();
    let (shell, cx, _) = open(&mut app);
    open_labels(&shell, cx);
    let composer = rect(&shell, cx, "composer");
    cx.hover(composer.center());
    assert_eq!(alpha(&shell, cx, "composer"), 0.);
    assert_eq!(alpha(&shell, cx, "message-list"), 0.2);
    let pill = cx.bounds(CLOSE);
    cx.hover(pill.center());
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
}

#[test]
fn a_label_that_mounts_shows_at_once() {
    let mut app = app();
    let (shell, cx) = moving(&mut app);
    let composer = rect(&shell, cx, "composer");
    cx.hover(composer.center());
    cx.advance(LABEL_FADE);
    assert_eq!(alpha(&shell, cx, "composer"), 0.);
    // Off the chat the composer's label unmounts; the pointer leaves
    // every region; back on the chat it mounts at 1, not fading up from
    // the 0 it last painted.
    go(&shell, cx, page(WorkspacePage::Git));
    assert!(!names(&shell, cx).iter().any(|n| n == "composer"));
    let pill = cx.bounds(CLOSE);
    cx.hover(pill.center());
    assert_eq!(hover(&shell, cx), None);
    go(&shell, cx, chat());
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
    // Closing unmounts them all: reopened over a hover-dimmed frame, each
    // shows at once.
    let composer = rect(&shell, cx, "composer");
    cx.hover(composer.center());
    cx.advance(LABEL_FADE);
    assert_eq!(alpha(&shell, cx, "message-list"), 0.2);
    cx.press("escape");
    open_labels(&shell, cx);
    assert_eq!(alpha(&shell, cx, "message-list"), 1.);
    assert_eq!(alpha(&shell, cx, "composer"), 1.);
}

// ---- the pure parts ---------------------------------------------------------

fn h(name: &str, top: f32, left: f32) -> Hover {
    Hover {
        name: name.to_owned().into(),
        top,
        left,
    }
}

fn r(name: &str, x: f32, y: f32, w: f32, hgt: f32) -> PaneRect {
    let bounds = Bounds::new(point(px(x), px(y)), size(px(w), px(hgt)));
    PaneRect {
        name: name.to_owned().into(),
        bounds,
        visible: Some(bounds),
    }
}

#[test]
fn the_hovered_box_paints_last() {
    let panes = vec![
        r("chat-area", 0., 0., 500., 500.),
        r("message-list", 0., 100., 500., 300.),
        r("composer", 50., 400., 400., 80.),
    ];
    let names = |v: Vec<&PaneRect>| v.iter().map(|r| r.name.to_string()).collect::<Vec<_>>();
    assert_eq!(
        names(paint_order(&panes, None)),
        ["chat-area", "message-list", "composer"]
    );
    let on = h("message-list", 100., 0.);
    assert_eq!(
        names(paint_order(&panes, Some(&on))),
        ["chat-area", "composer", "message-list"]
    );
    // A hover whose region moved since: nothing on top.
    let stale = h("message-list", 90., 0.);
    assert_eq!(
        names(paint_order(&panes, Some(&stale))),
        ["chat-area", "message-list", "composer"]
    );
}

#[test]
fn the_chord() {
    for (k, yes) in [
        ("cmd-.", true),
        ("ctrl-.", true),
        ("cmd-ctrl-.", true),
        ("cmd-shift-.", false),
        ("cmd-alt-.", false),
        ("ctrl-alt-.", false),
        (".", false),
        ("cmd-,", false),
        ("cmd-p", false),
    ] {
        assert_eq!(is_toggle_chord(&Keystroke::parse(k).unwrap()), yes, "{k}");
    }
    assert!(!is_typing(&[KeyContext::parse("ClaudiusShell").unwrap()]));
    assert!(is_typing(&[
        KeyContext::parse("ClaudiusShell").unwrap(),
        KeyContext::parse("Input").unwrap(),
    ]));
}

#[test]
fn the_pinned_label_stays_in_the_viewport() {
    // 4 px inside the corner.
    assert_eq!(pinned_at(&h("a", 100., 200.), 900.), (104., 204.));
    // At least 4 px from the top and the left.
    assert_eq!(pinned_at(&h("a", -50., -30.), 900.), (4., 4.));
    // At most `LABEL_H` above the bottom.
    assert_eq!(pinned_at(&h("a", 890., 10.), 900.), (900. - 22., 14.));
    assert_eq!(LABEL_H, 22.);
    // A viewport shorter than 26 px: the bottom wins (`min` last).
    assert_eq!(pinned_at(&h("a", 0., 0.), 20.), (-2., 4.));
}

#[test]
fn hover_dedupe_and_label_opacity() {
    let a = h("composer", 10.2, 20.4);
    assert!(same_hover(Some(&a), Some(&h("composer", 9.6, 20.))));
    assert!(!same_hover(Some(&a), Some(&h("composer", 11., 20.))));
    assert!(!same_hover(Some(&a), Some(&h("message-list", 10., 20.))));
    assert!(!same_hover(Some(&a), None));
    assert!(same_hover(None, None));
    // `Math.round`: halves round up.
    assert!(same_hover(Some(&h("x", 0.5, 0.)), Some(&h("x", 1., 0.))));
    assert!(!same_hover(Some(&h("x", 0.4, 0.)), Some(&h("x", 1., 0.))));

    let composer = r("composer", 20., 10., 100., 50.);
    let other = r("message-list", 0., 0., 300., 300.);
    assert_eq!(label_opacity(None, &composer), 1.);
    let on = h("composer", 10., 20.);
    assert_eq!(label_opacity(Some(&on), &composer), 0.);
    assert_eq!(label_opacity(Some(&on), &other), 0.2);
    // The same name elsewhere isn't the hovered one.
    let moved = r("composer", 20., 400., 100., 50.);
    assert_eq!(label_opacity(Some(&on), &moved), 0.2);
}

#[test]
fn hover_at_is_the_last_region_under_the_point_and_never_the_pill() {
    let panes = vec![
        r("chat-area", 0., 0., 500., 500.),
        r("message-list", 0., 100., 500., 400.),
        r("composer", 50., 400., 400., 80.),
        r("right-rail", 500., 0., 200., 500.),
    ];
    let at = |x: f32, y: f32| point(px(x), px(y));
    assert_eq!(
        hover_at(&panes, at(100., 450.), None),
        Some(h("composer", 400., 50.))
    );
    assert_eq!(
        hover_at(&panes, at(10., 450.), None).unwrap().name,
        "message-list"
    );
    assert_eq!(
        hover_at(&panes, at(10., 50.), None).unwrap().name,
        "chat-area"
    );
    assert_eq!(
        hover_at(&panes, at(600., 50.), None).unwrap().name,
        "right-rail"
    );
    assert_eq!(hover_at(&panes, at(800., 50.), None), None);
    let pill = Bounds::new(at(80., 430.), size(px(100.), px(30.)));
    assert_eq!(hover_at(&panes, at(100., 450.), Some(pill)), None);
    assert_eq!(
        hover_at(&panes, at(300., 450.), Some(pill)).unwrap().name,
        "composer"
    );
    // A region clipped out of view isn't under the pointer.
    let mut clipped = r("hidden", 0., 0., 900., 900.);
    clipped.visible = None;
    assert_eq!(hover_at(&[clipped], at(10., 10.), None), None);
}

#[test]
fn the_pages_regions() {
    use WorkspacePage as P;
    for (p, name) in [
        (P::Agents, Some("agents-main")),
        (P::Assets, Some("assets-main")),
        (P::Cost, Some("cost-main")),
        (P::Database, Some("database-main")),
        (P::Docker, Some("docker-main")),
        (P::Git, Some("git-main")),
        (P::Hooks, Some("hooks-main")),
        (P::Mcp, Some("mcp-main")),
        (P::Notebooks, Some("notebooks-main")),
        (P::Permissions, Some("permissions-main")),
        (P::Pipeline, Some("pipeline-main")),
        (P::Schedule, Some("schedule-main")),
        (P::Sessions, Some("sessions-main")),
        (P::Skills, Some("skills-main")),
        (P::Tracker, Some("tracker-main")),
        (P::Workspace, Some("workspace-main")),
        (P::Memory, None),
        (P::Keybindings, None),
        (P::Chat { session: None }, None),
    ] {
        assert_eq!(page_pane(&page(p.clone())), name, "{p:?}");
    }
    for (r, name) in [
        (Route::Settings, Some("settings-main")),
        (Route::Plugins, Some("plugins-main")),
        (Route::Usage, Some("usage-main")),
        (Route::Updater, Some("updater-main")),
        (Route::Customize, Some("customize-main")),
        (
            Route::CustomizeDetail { id: "x".into() },
            Some("customize-detail-main"),
        ),
        (Route::Welcome, None),
        (Route::Community, None),
        (Route::ReleaseNotes, None),
        (Route::CustomizeSettings, None),
    ] {
        assert_eq!(page_pane(&r), name, "{r:?}");
    }
}
