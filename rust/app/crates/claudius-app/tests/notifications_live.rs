//! The notifications center (U15a) in the shell over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off), seeded through the server's own bus (the in-process engine has no
//! dev routes): the boot counts paint the workspace tiles and the drawer
//! header, a live row reaches the drawer, its tile and the OS seam, the
//! drawer in the rail lists both workspaces' rows with the other one's
//! label, "Mark read" reads the row on disk, an actionable row for the
//! session on screen badges its tab, a row's click jumps to its workspace's
//! session, the tile menu's "Clear N notifications" reads a workspace's
//! rows, and the status line's "Send test notification" reaches the OS
//! seam. macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::split_view::SplitPaneId;
use claudius_app::store::LocalStore;
use claudius_core::notification_bus::{NotificationBus, SessionEventOpts};
use claudius_core::notifications_db::ListOpts;
use claudius_gpui_theme::ThemeName;
use claudius_notifications::os::{DeliverGate, OsNotifier};
use claudius_notifications::types::NotificationRow;
use claudius_notifications::{NotificationsData, TransportNotificationsData};
use claudius_transport::CookieJar;
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Os {
    rows: Mutex<Vec<(String, DeliverGate)>>,
    tests: Mutex<Vec<(String, String)>>,
    last: Mutex<Option<NotificationRow>>,
}

impl OsNotifier for Os {
    fn notify(&self, row: &NotificationRow, gate: DeliverGate) {
        self.rows.lock().unwrap().push((row.id.clone(), gate));
        *self.last.lock().unwrap() = Some(row.clone());
    }
    fn test(&self, title: &str, body: &str) -> bool {
        self.tests.lock().unwrap().push((title.into(), body.into()));
        true
    }
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers (the engine works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, &Entity<Shell>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx, shell) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn count(cx: &mut VisualTestContext, shell: &Entity<Shell>, ws: &str) -> u32 {
    cx.read(|cx| {
        shell
            .read(cx)
            .notification_center()
            .map_or(0, |c| c.read(cx).unread().count(ws))
    })
}

/// A permission request from `sid` in the workspace at `root`, as a
/// session's event reaches the bus.
fn ask(root: &str, sid: &str, request: &str, tool: &str) {
    NotificationBus::global().record_session_event(
        root,
        sid,
        &json!({
            "type": "permission_request",
            "requestId": request,
            "toolName": tool,
            "toolUseId": format!("toolu_{request}"),
            "input": { "command": "ls" },
        }),
        SessionEventOpts::default(),
    );
}

fn unread_on_disk(ws: &str) -> Vec<String> {
    NotificationBus::global()
        .list(
            ws,
            &ListOpts {
                limit: Some(50.),
                before: None,
                unread_only: true,
            },
        )
        .unwrap()
        .iter()
        .filter_map(|r| r.id.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_notifications_center_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let alpha = w.workspaces[0].clone();
    let beta = w.workspaces[1].clone();
    // ── before boot: one pending request in Beta
    ask(&beta.root_path, "sb1", "rb1", "Bash");
    assert_eq!(unread_on_disk(&beta.id).len(), 1);

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    // As main.rs does, with a recording OS seam (U15b's).
    let os = Arc::new(Os::default());
    let notifications: Arc<dyn NotificationsData> = Arc::new(TransportNotificationsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    // And the tile menu (U24) the Clear item lives in.
    let workspaces: Arc<dyn WorkspacesData> = Arc::new(TransportWorkspacesData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| {
        s.set_os_notifier(os.clone());
        s.set_notifications_data(notifications, cx);
        s.set_workspaces_data(workspaces, cx);
    });

    // ── boot: the counts paint Beta's tile and the drawer header
    let sid = wait(cx, &shell, "the session ready", |cx, s| {
        cx.read(|cx| {
            let st = s.read(cx).live_chat()?.state();
            (st.ready && !st.pending).then_some(st.session_id.clone()?)
        })
    });
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .state()
            .active_workspace()
            .map(|w| w.id.clone())),
        Some(alpha.id.clone())
    );
    wait(cx, &shell, "Beta's count", |cx, s| {
        (count(cx, s, &beta.id) == 1).then_some(())
    });
    assert!(drawn(
        cx,
        &format!("workspace-notification-badge-{}", beta.id)
    ));
    assert!(!drawn(
        cx,
        &format!("workspace-notification-badge-{}", alpha.id)
    ));
    wait(cx, &shell, "the drawer in the rail", |cx, _| {
        (drawn(cx, "rail-notifications") && drawn(cx, "notifications-drawer-badge")).then_some(())
    });
    let rail = cx.debug_bounds("right-rail").unwrap();
    let trigger = cx.debug_bounds("notifications-drawer-trigger").unwrap();
    assert!(rail.left() <= trigger.left() && trigger.right() <= rail.right());

    // ── live: a request from another Alpha session reaches the tile, the
    // drawer and the OS seam
    // The chat's list learns of a session made elsewhere only by reading
    // it again, which the new state makes it do (GF139): nothing runs, so
    // its 30 s poll doesn't.
    for _ in 0..15 {
        // The reads the boot's own states asked for come first.
        settle(cx);
        std::thread::sleep(Duration::from_millis(20));
    }
    let made = "6a0e55ed-0000-4000-8000-000000000001".to_owned();
    let dir = claudius_core::paths::sdk_projects_dir()
        .join(claudius_core::paths::encode_project_dir(&alpha.root_path));
    std::fs::create_dir_all(&dir).unwrap();
    let line = json!({
        "parentUuid": null, "isSidechain": false, "userType": "external",
        "cwd": alpha.root_path, "sessionId": made, "version": "2.1.0", "type": "user",
        "message": { "role": "user", "content": "from a terminal" },
        "uuid": "6a0e55ed-0000-4000-8000-000000000002",
        "timestamp": "2026-12-30T10:00:00.000Z",
    });
    std::fs::write(dir.join(format!("{made}.jsonl")), format!("{line}\n")).unwrap();
    let listed = |cx: &mut VisualTestContext, s: &Entity<Shell>| {
        cx.read(|cx| {
            let rows = s.read(cx).state().sessions(&alpha.id);
            rows.iter().any(|r| r.id == made)
        })
    };
    settle(cx);
    assert!(!listed(cx, &shell));
    ask(&alpha.root_path, "sa-other", "ra1", "Edit");
    wait(cx, &shell, "the chat's list read again", |cx, s| {
        listed(cx, s).then_some(())
    });
    wait(cx, &shell, "Alpha's live row", |cx, s| {
        (count(cx, s, &alpha.id) == 1).then_some(())
    });
    assert!(drawn(
        cx,
        &format!("workspace-notification-badge-{}", alpha.id)
    ));
    let seen = os.rows.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(
        seen[0].1,
        DeliverGate {
            attending: false,
            is_same_session: false,
            is_actionable_kind: true
        }
    );
    let alpha_row = seen[0].0.clone();

    // ── the drawer lists both, Beta's labelled
    click(cx, "notifications-drawer-trigger");
    let center = cx.read(|cx| shell.read(cx).notification_center()).unwrap();
    wait(cx, &shell, "two rows", |cx, _| {
        (cx.read(|cx| center.read(cx).drawer().items.len()) == 2).then_some(())
    });
    assert!(drawn(cx, "notifications-drawer-panel"));
    let rows = cx.read(|cx| center.read(cx).rows());
    let beta_row = rows.iter().find(|r| r.workspace_label.is_some()).unwrap();
    assert_eq!(beta_row.workspace_label.as_deref(), Some("Beta"));
    // The blocked-session peek: the request leads, the kind under it.
    assert!(beta_row.peek);
    assert_eq!(beta_row.primary, "Bash");
    assert_eq!(
        beta_row.secondary.as_deref(),
        Some("Claude needs permission")
    );
    assert!(beta_row.clock.starts_with("waiting "), "{}", beta_row.clock);
    let beta_row = beta_row.id.clone();
    assert!(drawn(cx, &format!("notification-row-{alpha_row}")));

    // ── Mark read: on disk, and the row leaves the list
    click(cx, &format!("notification-mark-read-{alpha_row}"));
    wait(cx, &shell, "the read", |cx, s| {
        (count(cx, s, &alpha.id) == 0 && cx.read(|cx| center.read(cx).drawer().items.len()) == 1)
            .then_some(())
    });
    assert!(unread_on_disk(&alpha.id).is_empty());
    assert!(!drawn(
        cx,
        &format!("workspace-notification-badge-{}", alpha.id)
    ));

    // ── an actionable row for the session on screen badges its tab
    ask(&alpha.root_path, &sid, "ra2", "Write");
    wait(cx, &shell, "the tab badge", |cx, _| {
        drawn(cx, "tab-unread-0").then_some(())
    });
    assert_eq!(unread_on_disk(&alpha.id).len(), 1, "not read on arrival");

    // ── a row's click: Beta's session, read. The drawer is still open
    // ("Mark read" keeps it); the trigger closes it and opens it again.
    assert!(cx.read(|cx| center.read(cx).drawer().open));
    click(cx, "notifications-drawer-trigger");
    assert!(!cx.read(|cx| center.read(cx).drawer().open));
    assert!(!drawn(cx, "notifications-drawer-panel"));
    click(cx, "notifications-drawer-trigger");
    wait(cx, &shell, "Beta's row", |cx, _| {
        drawn(cx, &format!("notification-row-{beta_row}")).then_some(())
    });
    click(cx, &format!("notification-row-{beta_row}"));
    wait(cx, &shell, "the jump", |cx, s| {
        let route = cx.read(|cx| s.read(cx).state().route().clone());
        (route
            == Route::page(
                &beta.id,
                WorkspacePage::Chat {
                    session: Some("sb1".into()),
                },
            ))
        .then_some(())
    });
    wait(cx, &shell, "Beta read", |cx, s| {
        (count(cx, s, &beta.id) == 0).then_some(())
    });
    assert!(unread_on_disk(&beta.id).is_empty());

    // ── the tile menu's "Clear 1 notification" reads Alpha's rows
    shell.update(cx, |s, cx| {
        s.open_workspace_menu(&alpha.id, (100., 100.), cx)
    });
    settle(cx);
    assert!(drawn(cx, "ws-menu-clear"));
    let label = cx.read(|cx| {
        shell
            .read(cx)
            .workspace_menu()
            .and_then(|m| m.read(cx).model().clear_label())
    });
    assert_eq!(label.as_deref(), Some("Clear 1 notification"));
    click(cx, "ws-menu-clear");
    wait(cx, &shell, "Alpha cleared", |cx, s| {
        (count(cx, s, &alpha.id) == 0).then_some(())
    });
    assert!(unread_on_disk(&alpha.id).is_empty());
    shell.update(cx, |s, cx| {
        s.open_workspace_menu(&beta.id, (100., 100.), cx)
    });
    settle(cx);
    assert!(!drawn(cx, "ws-menu-clear"), "nothing to clear: hidden");

    // ── the status line's "Send test notification": the OS seam
    shell.update(cx, |s, cx| {
        s.navigate(
            Route::page(&alpha.id, WorkspacePage::Chat { session: None }),
            cx,
        )
    });
    wait(cx, &shell, "the notify trigger", |cx, _| {
        drawn(cx, "session-notify-trigger").then_some(())
    });
    click(cx, "session-notify-trigger");
    wait(cx, &shell, "the notify menu", |cx, _| {
        drawn(cx, "session-notify-test").then_some(())
    });
    click(cx, "session-notify-test");
    assert_eq!(
        os.tests.lock().unwrap().clone(),
        vec![(
            "Claudius".to_owned(),
            "Test notification \u{2014} this is how Claude will ping you.".to_owned()
        )]
    );

    // ── GF316: a row of another session of the workspace on screen, with
    // its chat live: the chat goes to that session, its tab the active one
    let ready = |s: &Shell| {
        let chat = s.live_chat().filter(|c| c.workspace_id() == alpha.id)?;
        let st = chat.state();
        (st.ready && !st.pending).then_some(())?;
        chat.session_id()
    };
    let bound = |s: &Shell| s.state().strip(&alpha.id)?.bound().map(str::to_owned);
    let first = wait(cx, &shell, "Alpha's chat again", |cx, s| {
        cx.read(|cx| ready(s.read(cx)))
    });
    click(cx, "tabs-new");
    let second = wait(cx, &shell, "a second session", |cx, s| {
        cx.read(|cx| {
            let id = ready(s.read(cx)).filter(|id| *id != first)?;
            (bound(s.read(cx)).as_deref() == Some(id.as_str())).then_some(id)
        })
    });
    let row = |cx: &mut VisualTestContext, session: &str, request: &str| {
        *os.last.lock().unwrap() = None;
        ask(&alpha.root_path, session, request, "Edit");
        wait(cx, &shell, "the row", |_, _| {
            os.last.lock().unwrap().clone()
        })
    };
    let jump = |cx: &mut VisualTestContext, row: &NotificationRow| {
        center.update(cx, |c, cx| c.jump(row, cx));
        settle(cx);
    };
    let to_first = row(cx, &first, "ra3");
    jump(cx, &to_first);
    wait(cx, &shell, "the chat on the first session", |cx, s| {
        cx.read(|cx| {
            let s = s.read(cx);
            (ready(s)? == first && bound(s)? == first).then_some(())
        })
    });
    // In the split pane already, it only takes the focus.
    shell.update(cx, |s, cx| {
        s.open_in_split(&second, cx);
        s.focus_pane(SplitPaneId::Primary, cx);
    });
    settle(cx);
    let to_second = row(cx, &second, "ra4");
    jump(cx, &to_second);
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.focused_pane(), SplitPaneId::Split);
        assert_eq!(s.split_session_id().as_deref(), Some(second.as_str()));
        assert_eq!(bound(s).as_deref(), Some(first.as_str()));
    });
    // In a window of its own, that window comes to the front.
    cx.update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&second, window, cx)));
    settle(cx);
    cx.update(|window, _| window.activate_window());
    settle(cx);
    let own = cx.read(|cx| {
        let s = shell.read(cx);
        s.detached_window(&second).unwrap().window.window_id()
    });
    let front =
        |cx: &mut VisualTestContext| cx.update(|_, cx| cx.active_window().map(|w| w.window_id()));
    assert_ne!(front(cx), Some(own));
    jump(cx, &to_second);
    assert_eq!(front(cx), Some(own));
    assert_eq!(
        cx.read(|cx| bound(shell.read(cx))).as_deref(),
        Some(first.as_str())
    );
    w.shutdown();
}
