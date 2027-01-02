//! Detached / pop-out chat windows (U41; `tests/e2e/split-view.spec.ts`,
//! `electron/ipc/chat-window.ts`, `lib/client/chat-window.ts`):
//! - Double-click a session tab or right-click → "Open in new window"
//!   (`tab-menu-popout`) detaches the session into a standalone frameless
//!   native GPUI window (no sidebar or tab strip, live chat + composer +
//!   write lock).
//! - Detaching a tab currently shown in split view closes the split pane
//!   cleanly; split pane headers also expose "Open in new window".
//! - Duplicate pop-out of an already detached session focuses the existing
//!   child window instead of opening a second window.
//! - "Move to main window" (`chat-window-dock`) docks the tab back into the
//!   main strip, selects it, focuses the main window, and closes the child
//!   window.
//! - Closing the child window directly (`remove_window` or `Cmd+W` `CloseTab`)
//!   cleans up its registry entry so the session can be popped out again.
//! - Child windows inherit global outbound link routing (`link_target`) and
//!   context menus (`AppendToComposer` / `StartNewChatWithText`).
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use claudius_app::chat_window::{
    CHAT_WINDOW_MIN_HEIGHT, CHAT_WINDOW_MIN_WIDTH, chat_window_options, chat_window_path,
    chat_window_url, is_chat_window_path,
};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::link_target::{self, LinkTarget};
use claudius_app::main_window;
use claudius_app::menu_bar::{AboutClaudius, CloseWindow, Quit, ShowMainWindow, WhatsNew};
use claudius_app::overlays::OverlayKind;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts::{CloseTab, OpenSettings, OpenWorkspace, ToggleCommandPalette};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_context_menu::native::AppendToComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{FixturePromptSource, PromptSource};
use claudius_schedule::fixture::FixtureScheduleData;
use claudius_schedule::view::Field;
use claudius_ui_driver::Drive as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    TestAppContext, VisualTestContext, point, px, size,
};

const WIDTH: f32 = 1440.;

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open(app: &mut TestAppContext) -> (Entity<Shell>, AnyWindowHandle, VisualTestContext) {
    open_with(app, Arc::new(FixtureShellData::builtin()))
}

fn open_with(
    app: &mut TestAppContext,
    data: Arc<dyn ShellData>,
) -> (Entity<Shell>, AnyWindowHandle, VisualTestContext) {
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let store = LocalStore::in_memory();
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(gpui::WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_parts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        store,
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("open main shell window");
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(WIDTH), px(900.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_composer_target(fx, cx)));
    cx.settle();
    (shell, handle, cx)
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    })
}

fn primary_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).chat_tab())
}

fn double_click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx.bounds(selector);
    let p = point(
        b.origin.x + b.size.width / 2.,
        b.origin.y + b.size.height / 2.,
    );
    for count in [1usize, 2usize] {
        cx.simulate_event(MouseDownEvent {
            position: p,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: p,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
    }
    cx.settle();
}

#[test]
fn double_click_tab_detaches_into_standalone_frameless_window_and_docks_back() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let initial_tabs = tabs(&shell, &mut main_cx);
    assert!(initial_tabs.len() >= 3, "fixture has >= 3 tabs");
    let primary_id = primary_tab(&shell, &mut main_cx).expect("primary bound");
    let target_idx = initial_tabs
        .iter()
        .position(|id| id != &primary_id)
        .unwrap();
    let target_id = initial_tabs[target_idx].clone();

    // Double-click the tab to pop it out.
    double_click(&mut main_cx, &format!("tab-{target_idx}"));

    // Moved, not copied: removed from main strip and tracked in detached_windows.
    assert!(
        !tabs(&shell, &mut main_cx).contains(&target_id),
        "detached session left main strip"
    );
    let entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&target_id).cloned())
        .expect("detached window tracked in registry");
    assert_eq!(entry.session_id, target_id);
    assert_eq!(
        main_cx.read(|cx| shell.read(cx).detached_windows().len()),
        1
    );

    // Inspect the standalone child window.
    let mut child_cx = VisualTestContext::from_window(entry.window, &app);
    child_cx.simulate_resize(size(px(820.), px(900.)));
    child_cx.settle();

    // Frameless chrome + single chat pane + dock button; NO sidebar or tab strip.
    assert!(child_cx.drawn("claudius-chat-window"));
    assert!(child_cx.drawn("chat-window-titlebar"));
    assert!(child_cx.drawn("chat-pane-header-window"));
    assert!(child_cx.drawn("chat-pane-title-window"));
    assert!(child_cx.drawn("chat-window-dock"));
    assert!(child_cx.drawn("chat-window-body"));
    assert!(child_cx.drawn("chat-window-composer"));
    assert!(!child_cx.drawn("workspace-rail"));
    assert!(!child_cx.drawn("nav-rail"));
    assert!(!child_cx.drawn("session-tabs"));
    assert!(!child_cx.drawn("tab-claim-banner"));

    // Holds write lock and has its own independent ComposerView.
    let child_composer = child_cx
        .read(|cx| {
            let v = entry.view.read(cx);
            assert!(v.holds_write_lock());
            v.composer()
        })
        .expect("child composer mounted");
    let main_composer = main_cx
        .read(|cx| shell.read(cx).composer())
        .expect("main composer mounted");
    assert_ne!(child_composer.entity_id(), main_composer.entity_id());

    child_cx.hover("chat-window-dock");
    child_cx.advance(std::time::Duration::from_millis(600));
    assert!(child_cx.drawn("tooltip: Move this chat back into the main window"));

    // Click "Move to main window" to dock back (the click closes the child
    // window, so dispatch mouse down/up directly and settle the main window).
    dock(&mut child_cx);
    main_cx.settle();

    // Child window closed, registry cleared, tab restored & selected in main window.
    assert!(
        main_cx.read(|cx| shell.read(cx).detached_windows().is_empty()),
        "registry cleaned up after dock-back"
    );
    assert!(
        tabs(&shell, &mut main_cx).contains(&target_id),
        "docked session returned to main strip"
    );
    assert_eq!(
        primary_tab(&shell, &mut main_cx).as_deref(),
        Some(target_id.as_str()),
        "docked session is active in main window"
    );
    assert_eq!(
        app.update(|cx| cx.windows().len()),
        1,
        "child window closed on dock-back"
    );
}

#[test]
fn context_menu_open_in_new_window_and_split_pane_popout() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let ids = tabs(&shell, &mut main_cx);
    let primary_id = primary_tab(&shell, &mut main_cx).unwrap();
    let split_idx = ids.iter().position(|id| id != &primary_id).unwrap();
    let split_id = ids[split_idx].clone();

    // Open split_id in split view first.
    main_cx.right_click(&format!("tab-{split_idx}"));
    assert!(main_cx.drawn("tab-menu"));
    assert!(main_cx.drawn("tab-menu-split"));
    assert!(main_cx.drawn("tab-menu-popout"));
    main_cx.click("tab-menu-split");
    assert!(main_cx.read(|cx| shell.read(cx).split_open()));
    assert!(main_cx.drawn("chat-pane-popout-primary"));
    assert!(main_cx.drawn("chat-pane-popout-split"));

    // Right-click the split tab → "Open in new window": closes split & detaches it.
    let split_idx_now = tabs(&shell, &mut main_cx)
        .iter()
        .position(|id| id == &split_id)
        .unwrap();
    main_cx.right_click(&format!("tab-{split_idx_now}"));
    assert!(main_cx.drawn("tab-menu-popout"));
    main_cx.click("tab-menu-popout");

    assert!(
        !main_cx.read(|cx| shell.read(cx).split_open()),
        "detaching split tab closes split view"
    );
    assert!(!tabs(&shell, &mut main_cx).contains(&split_id));
    assert!(main_cx.read(|cx| shell.read(cx).detached_windows().contains(&split_id)));
    assert_eq!(app.update(|cx| cx.windows().len()), 2);
}

#[test]
fn duplicate_popout_focuses_existing_window_instead_of_spawning_second() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let ids = tabs(&shell, &mut main_cx);
    let target_id = ids[1].clone();

    // First pop-out opens a child window.
    let opened = main_cx
        .update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&target_id, window, cx)));
    assert!(opened);
    main_cx.settle();

    let first_entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&target_id).cloned())
        .expect("first child entry");
    assert_eq!(app.update(|cx| cx.windows().len()), 2);

    // Second pop-out of the same session focuses the existing window without
    // spawning a duplicate.
    let reopened = main_cx
        .update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&target_id, window, cx)));
    assert!(reopened);
    main_cx.settle();

    let second_entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&target_id).cloned())
        .expect("still one child entry");
    assert_eq!(
        first_entry.window.window_id(),
        second_entry.window.window_id()
    );
    assert_eq!(first_entry.view.entity_id(), second_entry.view.entity_id());
    assert_eq!(
        main_cx.read(|cx| shell.read(cx).detached_windows().len()),
        1
    );
    assert_eq!(
        app.update(|cx| cx.windows().len()),
        2,
        "no duplicate window spawned"
    );
}

#[test]
fn closing_child_window_directly_cleans_up_registry_state() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let ids = tabs(&shell, &mut main_cx);
    let first_id = ids[1].clone();
    let second_id = ids[2].clone();

    // Pop out first_id, then close it via CloseTab (Cmd+W).
    main_cx.update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&first_id, window, cx)));
    main_cx.settle();
    let entry1 = main_cx
        .read(|cx| shell.read(cx).detached_window(&first_id).cloned())
        .unwrap();
    {
        let mut child_cx = VisualTestContext::from_window(entry1.window, &app);
        child_cx.settle();
        child_cx.update(|window, cx| window.dispatch_action(Box::new(CloseTab), cx));
        child_cx.run_until_parked();
    }
    main_cx.settle();
    assert!(
        !main_cx.read(|cx| shell.read(cx).detached_windows().contains(&first_id)),
        "Cmd+W cleaned up registry entry"
    );
    assert_eq!(app.update(|cx| cx.windows().len()), 1);

    // Pop out second_id, then close it directly via window.remove_window().
    main_cx
        .update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&second_id, window, cx)));
    main_cx.settle();
    let entry2 = main_cx
        .read(|cx| shell.read(cx).detached_window(&second_id).cloned())
        .unwrap();
    entry2
        .window
        .update(&mut app, |_, w, _| w.remove_window())
        .expect("remove child window");
    main_cx.settle();
    assert!(
        main_cx.read(|cx| shell.read(cx).detached_windows().is_empty()),
        "direct window close cleaned up registry entry"
    );
    assert_eq!(app.update(|cx| cx.windows().len()), 1);
}

#[test]
fn child_window_inherits_link_routing_and_context_menus() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let target_id = tabs(&shell, &mut main_cx)[1].clone();

    // Configure global in-app link routing before opening the child window.
    let routed: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    {
        let routed = routed.clone();
        app.update(|cx| {
            link_target::set(LinkTarget::InApp, cx);
            link_target::set_in_app_handler(
                Some(Arc::new(move |url, _| {
                    routed.lock().unwrap().push(url.to_owned());
                })),
                cx,
            );
        });
    }

    main_cx
        .update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&target_id, window, cx)));
    main_cx.settle();

    let entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&target_id).cloned())
        .unwrap();
    let mut child_cx = VisualTestContext::from_window(entry.window, &app);
    child_cx.simulate_resize(size(px(820.), px(900.)));
    child_cx.settle();

    // Link routing in the child window inherits the global InApp handler.
    child_cx.update(|_, cx| {
        entry
            .view
            .update(cx, |v, cx| v.open_link("https://example.com/docs", cx));
    });
    assert_eq!(
        routed.lock().unwrap().as_slice(),
        &["https://example.com/docs".to_owned()]
    );

    // Context menu action AppendToComposer targets the child window's composer,
    // leaving the main window's composer untouched.
    child_cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(AppendToComposer {
                text: "snippet from child".into(),
            }),
            cx,
        );
    });
    child_cx.settle();

    let child_text = child_cx.read(|cx| {
        entry
            .view
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    let main_text = main_cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    assert_eq!(child_text, "snippet from child");
    assert_eq!(main_text, "");
}

#[test]
fn chat_window_helpers_and_frameless_options_match_spec() {
    assert_eq!(
        chat_window_path("wks_3f2a9c81d0e4"),
        "/wks_3f2a9c81d0e4/chat"
    );
    assert_eq!(
        chat_window_url("wks_3f2a9c81d0e4", "abc-123"),
        "/wks_3f2a9c81d0e4/chat?session=abc-123"
    );
    assert!(is_chat_window_path("/wks_3f2a9c81d0e4/chat"));
    assert!(!is_chat_window_path("/customize/cust_123/chat/window"));

    let opts = chat_window_options(Some("Detached".into()), None);
    assert_eq!(
        opts.window_min_size,
        Some(size(px(CHAT_WINDOW_MIN_WIDTH), px(CHAT_WINDOW_MIN_HEIGHT)))
    );
    let tb = opts.titlebar.expect("frameless titlebar options");
    assert!(tb.appears_transparent);
    assert_eq!(tb.title.as_deref(), Some("Detached"));
}

/// The cards' `window` listeners are the pop-out's too: Escape denies.
#[test]
fn escape_in_a_popped_out_chat_denies_its_permission() {
    let mut app = app();
    let (shell, _main_handle, mut main_cx) = open(&mut app);
    let source = FixturePromptSource::new();
    let id = tabs(&shell, &mut main_cx)[1].clone();
    let prompts = source.session(&id);
    let source: Arc<dyn PromptSource> = source;
    shell.update(&mut main_cx, |s, cx| s.set_prompt_source(source, cx));
    main_cx.update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&id, window, cx)));
    main_cx.settle();
    let entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&id).cloned())
        .expect("the pop-out");
    let mut child = VisualTestContext::from_window(entry.window, &app);
    child.simulate_resize(size(px(820.), px(900.)));
    prompts.event(samples::permission_bash("p1"));
    child.settle();
    assert!(child.drawn("permission-modal"));
    child
        .executor()
        .advance_clock(std::time::Duration::from_millis(500));
    child.simulate_keystrokes("escape");
    child.settle();
    assert_eq!(prompts.posts().len(), 1, "{:?}", prompts.posts());
    assert!(!child.drawn("permission-modal"));
}

/// Clicks "Move to main window". The click closes the window, so its events are sent
/// one by one, with nothing drawn after them.
fn dock(child_cx: &mut VisualTestContext) {
    let b = child_cx.bounds("chat-window-dock");
    let p = point(
        b.origin.x + b.size.width / 2.,
        b.origin.y + b.size.height / 2.,
    );
    child_cx.simulate_event(MouseDownEvent {
        position: p,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 1,
        first_mouse: false,
    });
    child_cx.simulate_event(MouseUpEvent {
        position: p,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 1,
    });
}

/// A main window kept as `main.rs` keeps it, with a popped-out chat: the
/// chat, its window, and how often the main window was hidden and the app
/// told to quit.
struct Kept {
    shell: Entity<Shell>,
    main: AnyWindowHandle,
    main_cx: VisualTestContext,
    chat: String,
    popped: VisualTestContext,
    hidden: Rc<Cell<usize>>,
    quits: Rc<Cell<usize>>,
}

fn kept(app: &mut TestAppContext) -> Kept {
    let (shell, main, mut main_cx) = open(app);
    let (hidden, quits) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (hide, quit) = (hidden.clone(), quits.clone());
    app.update(|cx| {
        main_window::keep(
            &shell,
            move |_, _| hide.set(hide.get() + 1),
            move |_| quit.set(quit.get() + 1),
            cx,
        )
    });
    let ids = tabs(&shell, &mut main_cx);
    let primary = primary_tab(&shell, &mut main_cx).unwrap();
    let at = ids.iter().position(|id| *id != primary).unwrap();
    double_click(&mut main_cx, &format!("tab-{at}"));
    let popped = app
        .update(|cx| cx.windows())
        .into_iter()
        .find(|w| *w != main)
        .expect("the popped-out window");
    Kept {
        shell,
        main,
        main_cx,
        chat: ids[at].clone(),
        popped: VisualTestContext::from_window(popped, app),
        hidden,
        quits,
    }
}

#[test]
fn a_chat_docks_after_the_main_window_was_closed() {
    let mut app = app();
    let mut k = kept(&mut app);
    // The window's close button, with the chat still popped out.
    assert!(!k.main_cx.simulate_close(), "the window stays");
    app.run_until_parked();
    assert_eq!((k.hidden.get(), k.quits.get()), (1, 0));
    assert!(app.update(|cx| main_window::is_closed(cx)));

    dock(&mut k.popped);
    app.run_until_parked();
    assert!(!app.update(|cx| main_window::is_closed(cx)));
    assert_eq!(app.update(|cx| cx.windows()), [k.main]);
    assert_eq!(primary_tab(&k.shell, &mut k.main_cx), Some(k.chat.clone()));
    assert_eq!(k.quits.get(), 0, "docking doesn't quit");

    // The only window left: it closes, and the app with it.
    app.dispatch_action(k.main, CloseWindow);
    app.run_until_parked();
    assert_eq!((k.hidden.get(), k.quits.get()), (1, 1));
}

#[test]
fn a_closed_main_window_comes_back_for_a_link_and_the_menu() {
    let mut app = app();
    let mut k = kept(&mut app);
    let closed = |app: &mut TestAppContext| app.update(|cx| main_window::is_closed(cx));
    k.main_cx.dispatch_action(CloseWindow);
    app.run_until_parked();
    assert!(closed(&mut app));
    let shell = k.shell.clone();
    app.update(|cx| {
        shell.update(cx, |s, cx| {
            s.open_deep_links(vec!["claudius://session/none".into()], cx)
        })
    });
    app.run_until_parked();
    assert!(!closed(&mut app));

    k.main_cx.dispatch_action(CloseWindow);
    app.run_until_parked();
    assert!(closed(&mut app));
    // From the pop-out, as the menu bar sends it.
    k.popped.dispatch_action(ShowMainWindow);
    app.run_until_parked();
    assert!(!closed(&mut app));

    // Closed again, then the last window on screen goes: the app quits.
    k.main_cx.dispatch_action(CloseWindow);
    app.run_until_parked();
    k.popped.dispatch_action(CloseWindow);
    app.run_until_parked();
    assert_eq!(k.quits.get(), 1);
}

/// GF854: the last window on screen is a pop-out; the hidden main one comes
/// back with the question.
#[test]
fn closing_the_last_pop_out_asks_while_claude_is_at_work() {
    let mut app = app();
    let mut k = kept(&mut app);
    app.update(|cx| claudius_app::at_work::watch(Arc::new(|| vec!["A".into()]), cx));
    k.main_cx.dispatch_action(CloseWindow);
    app.run_until_parked();
    k.popped.dispatch_action(CloseWindow);
    app.run_until_parked();
    assert_eq!(k.quits.get(), 0);
    assert!(!app.update(|cx| main_window::is_closed(cx)));
    let shell = k.shell.clone();
    shell.update(&mut k.main_cx, |s, _| assert!(s.confirm().is_some()));
    k.main_cx.settle();
    let yes = k.main_cx.debug_bounds("confirm-yes").unwrap();
    k.main_cx.simulate_click(yes.center(), Modifiers::none());
    app.run_until_parked();
    assert_eq!(k.quits.get(), 1);
}

/// GF49 (GA100): each visit to a tab says which prompt it waits on.
#[test]
fn going_to_a_tab_announces_its_waiting_prompt() {
    let mut app = app();
    let (shell, _main, mut cx) = open(&mut app);
    let source = FixturePromptSource::new();
    let ids = tabs(&shell, &mut cx);
    let here = primary_tab(&shell, &mut cx).unwrap();
    let there = ids.iter().find(|id| **id != here).unwrap().clone();
    let waiting = source.session(&there);
    source.session(&here);
    shell.update(&mut cx, |s, cx| s.set_prompt_source(source, cx));
    cx.settle();
    let said = |cx: &mut VisualTestContext, id: &str| {
        cx.read(|cx| {
            let prompts = shell.read(cx).chat_prompts(id).unwrap();
            let announcer = prompts.overlays.read(cx).announcer().clone();
            announcer.read(cx).message().to_owned()
        })
    };
    let go = |cx: &mut VisualTestContext, id: &str| {
        shell.update(cx, |s, cx| s.select_tab_routed(id, cx));
        cx.settle();
        // Each announcement clears the region first.
        assert_eq!(said(cx, id), "");
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        said(cx, id)
    };
    const SAID: &str = "Claude is waiting for your permission to use Bash.";
    go(&mut cx, &there);
    go(&mut cx, &here);
    // It arrives while another tab is on screen.
    waiting.event(samples::permission_bash("p1"));
    cx.settle();
    for _ in 0..2 {
        assert_eq!(go(&mut cx, &there), SAID);
        assert_eq!(go(&mut cx, &here), "");
    }
}

/// GF647: a closed tab's view and prompts go with it, another tab's stay.
#[test]
fn closing_a_tab_drops_its_view_and_prompts() {
    let mut app = app();
    let (shell, _main, mut cx) = open(&mut app);
    let source = FixturePromptSource::new();
    let ids = tabs(&shell, &mut cx);
    let here = primary_tab(&shell, &mut cx).unwrap();
    let there = ids.iter().find(|id| **id != here).unwrap().clone();
    source.session(&there);
    source.session(&here);
    shell.update(&mut cx, |s, cx| s.set_prompt_source(source, cx));
    cx.settle();
    for id in [&there, &here] {
        shell.update(&mut cx, |s, cx| s.select_tab_routed(id, cx));
        cx.settle();
    }
    let kept = |cx: &VisualTestContext, id: &str| {
        cx.read(|cx| {
            let s = shell.read(cx);
            (s.chat_view(id).is_some(), s.chat_prompts(id).is_some())
        })
    };
    assert_eq!(kept(&cx, &there), (true, true));
    let view = cx.read(|cx| shell.read(cx).chat_view(&there).unwrap().downgrade());
    shell.update(&mut cx, |s, cx| s.close_tab_routed(&there, cx));
    cx.settle();
    assert_eq!(kept(&cx, &there), (false, false));
    assert!(view.upgrade().is_none());
    assert_eq!(kept(&cx, &here), (true, true));
}

/// GF647: the transcript on screen is the one that isn't at rest, with no
/// prompt source and on the way to another page and back.
#[test]
fn only_the_transcript_on_screen_is_awake() {
    let mut app = app();
    let (shell, _main, mut cx) = open(&mut app);
    let ids = tabs(&shell, &mut cx);
    let here = primary_tab(&shell, &mut cx).unwrap();
    let there = ids.iter().find(|id| **id != here).unwrap().clone();
    let awake = |cx: &VisualTestContext, id: &str| {
        cx.read(|cx| shell.read(cx).chat_view(id).unwrap().read(cx).is_shown())
    };
    assert!(awake(&cx, &here));
    shell.update(&mut cx, |s, cx| s.select_tab_routed(&there, cx));
    cx.settle();
    assert_eq!((awake(&cx, &here), awake(&cx, &there)), (false, true));
    let chat = cx.read(|cx| shell.read(cx).state().route().clone());
    shell.update(&mut cx, |s, cx| s.open_url("/cost", cx));
    cx.settle();
    assert!(!awake(&cx, &there));
    shell.update(&mut cx, |s, cx| s.navigate(chat, cx));
    cx.settle();
    assert_eq!((awake(&cx, &here), awake(&cx, &there)), (false, true));
}

/// GF1122: a workspace's icon is freed when another takes its place.
#[test]
fn a_replaced_workspace_icon_is_freed() {
    use claudius_workspaces_ui::WorkspacesData as _;
    use futures::FutureExt as _;
    // A red pixel and a blue one.
    const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    const BLUE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYPgPAAEDAQAIicLsAAAAAElFTkSuQmCC";
    let data = FixtureShellData::builtin();
    let workspaces = data.workspaces_data();
    let id = data.snapshot().workspaces.active_id.clone().unwrap();
    let upload = |png: &str| {
        let bytes = claudius_core::asset_ingest::buffer_from_base64(png);
        assert!(workspaces.upload_icon(&id, bytes).now_or_never().unwrap());
    };
    upload(RED);
    let mut app = app();
    let (shell, _main, mut cx) = open_with(&mut app, Arc::new(data));
    let drawn = |cx: &VisualTestContext| {
        cx.read(|cx| shell.read(cx).icon_image(&id).and_then(|icon| icon.drawn()))
    };
    let first = drawn(&cx).expect("the icon is drawn");
    assert!(cx.update(|window, _| window.has_image_atlas_entry(&first)));
    upload(BLUE);
    // The list is read again as the window comes back.
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.settle();
    assert_ne!(drawn(&cx).expect("the new icon is drawn").id, first.id);
    assert!(!cx.update(|window, _| window.has_image_atlas_entry(&first)));
}

/// GF537: the app's pages and windows, asked for with a pop-out in front, come
/// up in the main window, closed or not.
#[test]
fn a_pop_outs_menu_items_work_in_the_main_window() {
    let mut app = app();
    let mut k = kept(&mut app);
    let data = claudius_workspaces_ui::fixture::FixtureWorkspacesData::demo();
    k.main_cx.update(|_, cx| {
        k.shell
            .update(cx, |s, cx| s.set_workspaces_data(Arc::new(data), cx))
    });
    let overlay = |k: &mut Kept| k.main_cx.read(|cx| k.shell.read(cx).overlay_kind());
    k.main_cx.dispatch_action(CloseWindow);
    app.run_until_parked();
    assert!(app.update(|cx| main_window::is_closed(cx)));

    k.popped.dispatch_action(OpenSettings);
    app.run_until_parked();
    assert!(!app.update(|cx| main_window::is_closed(cx)));
    let route = k
        .main_cx
        .read(|cx| k.shell.read(cx).state().route().clone());
    assert_eq!(route, Route::Settings);

    k.popped.dispatch_action(ToggleCommandPalette);
    app.run_until_parked();
    assert_eq!(overlay(&mut k), Some(OverlayKind::Palette));
    // Once more shows it, as it may be behind the pop-out.
    k.popped.dispatch_action(ToggleCommandPalette);
    app.run_until_parked();
    assert_eq!(overlay(&mut k), Some(OverlayKind::Palette));
    // The main window's own still closes it, once.
    k.main_cx.dispatch_action(ToggleCommandPalette);
    app.run_until_parked();
    assert_eq!(overlay(&mut k), None);

    k.popped.dispatch_action(OpenWorkspace);
    app.run_until_parked();
    k.main_cx.settle();
    let form = k.main_cx.read(|cx| k.shell.read(cx).workspace_form());
    assert!(form.is_some());
    k.popped.dispatch_action(WhatsNew);
    app.run_until_parked();
    assert!(k.main_cx.read(|cx| k.shell.read(cx).whats_new().is_some()));
    k.popped.dispatch_action(AboutClaudius);
    app.run_until_parked();
    assert!(k.main_cx.read(|cx| k.shell.read(cx).confirm().is_some()));
}

/// GF524: a chat started from a pop-out's menu is in its own workspace,
/// whatever the main window shows.
#[test]
fn a_chat_started_from_a_pop_out_is_in_its_workspace() {
    const W1: &str = "wks_3f2a9c81d0e4";
    const W2: &str = "wks_7b41e05c92aa";
    let mut app = app();
    let mut k = kept(&mut app);
    let strip = |k: &mut Kept, ws: &str| {
        k.main_cx.read(|cx| {
            let strip = k.shell.read(cx).state().strip(ws);
            strip.map(|s| s.tabs().len()).unwrap_or_default()
        })
    };
    let before = strip(&mut k, W1);
    k.main_cx.update(|_, cx| {
        k.shell
            .update(cx, |s, cx| s.update_state(cx, |st| st.select_workspace(W2)))
    });
    k.main_cx.settle();
    let other = strip(&mut k, W2);
    k.popped
        .dispatch_action(claudius_context_menu::native::StartNewChatWithText {
            text: "Explain this".into(),
        });
    app.run_until_parked();
    k.main_cx.settle();
    let at = k.main_cx.read(|cx| {
        let route = k.shell.read(cx).state().route().clone();
        route.workspace().map(str::to_owned)
    });
    assert_eq!(at.as_deref(), Some(W1));
    assert_eq!((strip(&mut k, W1), strip(&mut k, W2)), (before + 1, other));
}

/// GF538.
#[test]
fn a_pop_out_shows_the_quit_warning() {
    let mut app = app();
    let mut k = kept(&mut app);
    k.popped.dispatch_action(Quit);
    k.popped.settle();
    assert!(k.popped.drawn("quit-warning-toast"));
    k.popped
        .executor()
        .advance_clock(std::time::Duration::from_secs(3));
    k.popped.settle();
    assert!(!k.popped.drawn("quit-warning-toast"));
}

/// GF523.
#[test]
fn docking_asks_before_the_main_windows_text_goes() {
    let mut app = app();
    let mut k = kept(&mut app);
    let shell = k.shell.clone();
    k.main_cx.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.set_schedule_data(Arc::new(FixtureScheduleData::demo()), cx);
            let ws = s.state().active_workspace().unwrap().id.clone();
            s.open_url(&format!("/{ws}/schedule"), cx);
        })
    });
    k.main_cx.settle();
    let typed = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let s = shell.read(cx);
            let on_page = matches!(
                s.state().route(),
                Route::Workspace {
                    page: WorkspacePage::Schedule { .. },
                    ..
                }
            );
            let screen = s.schedule_screen().unwrap().read(cx);
            let form = screen.page().and_then(|p| p.form.as_ref());
            on_page && form.is_some_and(|f| f.dirty())
        })
    };
    let screen = k
        .main_cx
        .read(|cx| shell.read(cx).schedule_screen().unwrap());
    screen.update(&mut k.main_cx, |s, cx| {
        s.act(
            |p| {
                p.open_form();
                Vec::new()
            },
            cx,
        )
    });
    k.main_cx.settle();
    screen.update_in(&mut k.main_cx, |s, window, cx| {
        s.fill(Field::Name, "nightly", window, cx)
    });
    k.main_cx.settle();
    assert!(typed(&mut k.main_cx));
    dock(&mut k.popped);
    app.run_until_parked();
    k.main_cx.settle();
    assert!(typed(&mut k.main_cx), "it waits for the answer");
    k.main_cx.click("confirm-no");
    assert!(typed(&mut k.main_cx));
    assert_eq!(app.update(|cx| cx.windows().len()), 2);

    k.popped.settle();
    dock(&mut k.popped);
    app.run_until_parked();
    k.main_cx.settle();
    k.main_cx.click("confirm-yes");
    app.run_until_parked();
    assert_eq!(app.update(|cx| cx.windows()), [k.main]);
    assert_eq!(primary_tab(&k.shell, &mut k.main_cx), Some(k.chat.clone()));
}

/// GF348: with no menu bar (Linux, Windows), the window chords work in a
/// pop-out, and a changed Close chord too.
#[test]
fn a_pop_out_has_the_window_chords_without_a_menu_bar() {
    use claudius_app::{menu_bar, shortcuts, zoom};
    let mut app = app();
    app.update(|cx| {
        let mut keys = menu_bar::bindings_in(shortcuts::WINDOW_CONTEXT, false, cx);
        keys.extend(shortcuts::window_bindings(false, &Default::default(), cx));
        cx.bind_keys(keys);
        assert!(shortcuts::window_bindings(true, &Default::default(), cx).is_empty());
    });
    let (shell, _, mut main_cx) = open(&mut app);
    let id = primary_tab(&shell, &mut main_cx).unwrap();
    main_cx
        .update(|window, cx| shell.update(cx, |s, cx| assert!(s.pop_out_session(&id, window, cx))));
    let entry = main_cx
        .read(|cx| shell.read(cx).detached_window(&id).cloned())
        .unwrap();
    let mut child = VisualTestContext::from_window(entry.window, &app);
    child.settle();
    let level = |cx: &mut VisualTestContext| cx.read(zoom::level);
    let before = level(&mut child);
    child.simulate_keystrokes("ctrl--");
    assert!(level(&mut child) < before, "zoomed out");
    child.simulate_keystrokes("ctrl-w");
    main_cx.settle();
    assert!(main_cx.read(|cx| shell.read(cx).detached_windows().is_empty()));
}

/// GF150: an icon that couldn't be read is asked for again with the next list.
#[test]
fn an_icon_that_failed_is_read_again() {
    use claudius_workspaces_ui::WorkspacesData as _;
    use futures::FutureExt as _;
    const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
    let data = Arc::new(FixtureShellData::builtin());
    let id = data.snapshot().workspaces.active_id.clone().unwrap();
    let png = claudius_core::asset_ingest::buffer_from_base64(RED);
    let workspaces = data.workspaces_data();
    let uploaded = workspaces.upload_icon(&id, png.clone()).now_or_never();
    assert!(uploaded.unwrap());
    // It can't be read at first.
    data.set_icon_file(&id, None);
    let mut app = app();
    let (shell, _main, mut cx) = open_with(&mut app, data.clone());
    let drawn = |cx: &VisualTestContext| {
        cx.read(|cx| {
            shell
                .read(cx)
                .icon_image(&id)
                .and_then(|icon| icon.drawn())
                .is_some()
        })
    };
    assert!(!drawn(&cx));
    data.set_icon_file(&id, Some(png));
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.settle();
    assert!(drawn(&cx));
}

/// GF572: `app/layout.tsx` mounts `UpdaterBanner` in every window, so a
/// pop-out has its own, with its modal, over the app's one updater.
#[test]
fn a_pop_out_shows_the_update_banner_and_its_modal() {
    use claudius_updater::Updater;
    use claudius_updater::fixture::{Call, DEMO_LABEL, FixtureOps, available};
    let mut app = app();
    let mut k = kept(&mut app);
    let ops = FixtureOps::armed();
    ops.push_check(available(DEMO_LABEL));
    let updater = app.new(|_| Updater::new(ops.clone()));
    let shell = k.shell.clone();
    app.update(|cx| shell.update(cx, |s, cx| s.set_updater(updater, cx)));
    k.main_cx.settle();
    k.popped.settle();
    for cx in [&mut k.main_cx, &mut k.popped] {
        assert!(cx.debug_bounds("updater-banner-electron").is_some());
    }
    // One updater: one check.
    assert_eq!(ops.calls(), [Call::LaunchCheck, Call::Check]);
    k.popped.click("updater-open-modal");
    k.popped.settle();
    k.main_cx.settle();
    assert!(k.popped.debug_bounds("updater-update-modal").is_some());
    assert!(k.main_cx.debug_bounds("updater-update-modal").is_none());
    k.popped.click("updater-start-download");
    k.popped.settle();
    assert_eq!(ops.calls().last(), Some(&Call::Stage(DEMO_LABEL.into())));
    assert!(k.popped.debug_bounds("updater-update-modal").is_none());
}
