//! Flow batch 3, the tabs and the shell (U21h): Playwright specs as native
//! flow tests on the headless driver (`claudius-ui-driver`) over the engine
//! in this process (a temporary HOME and config dir, the fake CLI, the
//! updater off). Each test is one spec, named after it, with the spec's
//! steps and assertions in its order and its lines cited; each runs in a
//! process of its own (`world_extra::own_process`). The conventions are
//! `flow_chat.rs`'s (U21f).
//!
//! What the native port reads from the model, where GPUI has no text query
//! (the drawn element is checked by its selector): a tab's label, the
//! chevron's count, the chat's messages and title. A control's `title` and
//! accessible name are read from its AccessKit node (`claudius_a11y::probe`).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use canned::{CannedShellData, CannedTransport, Reply};
use claudius_a11y::{Toggled, probe};
use claudius_app::chat::ChatPage;
use claudius_app::data::{
    DataFuture, IconImage, OpenTabs, OpenTabsPut, SessionSummary, ShellChange, ShellData,
    WorkspaceList,
};
use claudius_app::live::TransportShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::route::{DevPage, Resolution, Route, WorkspacePage};
use claudius_app::shell::Shell;
use claudius_app::shortcuts;
use claudius_app::store::{LAST_PATH_KEY, SIDEBAR_HIDDEN_KEY};
use claudius_app::tab_store::TabPage;
use claudius_app::tabs::{TabView, current_year, short_id};
use claudius_core::session_manager::session_manager;
use claudius_transport::{CookieJar, Request, Transport as _};
use claudius_ui_driver::{Drive as _, Role, app};
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use flow::{
    LIMIT, api, bound_session, canned_page, clear_open_tabs, close, dev_broadcast, goto,
    messages_saying, now_ms, page, spec_backend, wait_for_bound_session,
};
use futures::FutureExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, VisualTestContext, px, size};
use serde_json::{Value, json};
use world::World;
use world_extra::{own_process, world_env};

// ---- what the specs share -----------------------------------------------------

/// A request on the engine through the front door's cookie jar, the one the
/// shell's own workspace calls use (`page.request` shares the browser
/// context's cookies): the workspace routes, whose `activeId` and `select`
/// read and set that jar's workspace cookie.
fn front(w: &World, req: Request) -> (u16, Value) {
    let t = w.data.front().clone();
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    (
        res.status,
        serde_json::from_slice(&res.body).unwrap_or(Value::Null),
    )
}

/// `page.setViewportSize({width, height})`.
fn set_viewport(cx: &mut VisualTestContext, width: f32, height: f32) {
    cx.simulate_resize(size(px(width), px(height)));
    cx.settle();
}

/// `page.goto("/")` on the engine: a page over the store file `store` (the
/// same name again is a reload).
fn goto_root<'a>(
    app: &'a mut gpui::TestAppContext,
    w: &World,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = w.data.clone();
    page(app, w, data, store)
}

/// The strip's tabs as drawn, in strip order (the active workspace's).
fn tab_views(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<TabView> {
    cx.read(|cx| shell.read(cx).tab_views())
}

/// The index of session `id`'s tab in the strip (the `n` of its `tab-<n>`,
/// `tab-label-<n>`, `tab-pin-<n>` and `overflow-<n>`).
fn tab_index(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> Option<usize> {
    tab_views(shell, cx).iter().position(|t| t.id == id)
}

/// `[data-testid="session-tab"][data-tab-id="<id>"]
/// [data-testid="session-tab-label"]`'s text: the tab's label, while the
/// label is drawn in the strip.
fn tab_label(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> Option<String> {
    let views = tab_views(shell, cx);
    let i = views.iter().position(|t| t.id == id)?;
    cx.try_bounds(&format!("tab-label-{i}"))
        .map(|_| views[i].label.clone())
}

/// `[data-testid="session-tab"][data-tab-active="true"]
/// [data-testid="session-tab-label"]`'s text.
fn active_tab_label(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    let views = tab_views(shell, cx);
    let i = views.iter().position(|t| t.active)?;
    cx.try_bounds(&format!("tab-label-{i}"))
        .map(|_| views[i].label.clone())
}

// All tabs stay mounted. Check actual geometry independently of the
// shell's hidden-id list, with the browser's one-pixel tolerance.
fn visible_box(cx: &mut VisualTestContext, i: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
    let strip = cx.try_bounds("session-tabs-scroller")?;
    let b = cx.try_bounds(&format!("tab-{i}"))?;
    (b.left() >= strip.left() - gpui::px(1.) && b.right() <= strip.right() + gpui::px(1.))
        .then_some(b)
}

/// Session ids of the tabs drawn in the strip, left to right
/// (`visibleTabIds`: `[data-testid="session-tab"][data-tab-hidden="false"]`).
fn visible_tab_ids(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    let views = tab_views(shell, cx);
    let mut drawn: Vec<(f32, String)> = Vec::new();
    for (i, t) in views.iter().enumerate() {
        if let Some(b) = visible_box(cx, i) {
            drawn.push((f32::from(b.origin.x), t.id.clone()));
        }
    }
    drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
    drawn.into_iter().map(|(_, id)| id).collect()
}

/// The tabs the strip hides (`[data-tab-hidden="true"]`): in the strip's
/// list, outside the viewport.
fn hidden_tab_ids(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    let visible = visible_tab_ids(shell, cx);
    tab_views(shell, cx)
        .into_iter()
        .map(|t| t.id)
        .filter(|id| !visible.contains(id))
        .collect()
}

/// `page.locator('button[title="New session tab"]').click()`: the strip's
/// "+", queried by its accessible role and name.
fn click_new_tab(cx: &mut VisualTestContext) {
    cx.click_role(Role::Button, "New session tab");
}

/// The AccessKit node of the drawn element whose own id is `id` (its
/// `title` or `aria-label` is the node's name).
fn node(cx: &mut VisualTestContext, id: &str) -> Option<probe::Snapshot> {
    cx.update(|window, _| probe::find(window, id))
}

fn node_name(cx: &mut VisualTestContext, id: &str) -> Option<String> {
    node(cx, id).and_then(|n| n.name().map(str::to_owned))
}

/// `clickTab(page, id)` (session-tab-switch.spec.ts:105-109): the tab's
/// select button. A tab outside the viewport is picked from the chevron menu.
fn click_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) {
    let i = tab_index(shell, cx, id).unwrap_or_else(|| panic!("no tab for {id}"));
    if visible_box(cx, i).is_some() {
        cx.click(&format!("tab-{i}"));
    } else {
        cx.click("session-tabs-overflow");
        cx.click(&format!("overflow-{i}"));
    }
}

/// The chat's `session.sessionTitle`, which the recap banner draws
/// (`recap-banner-title`, U26's RecapBanner; [`recap_title`] reads it as
/// drawn).
fn session_title(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let st = shell.read(cx).live_chat()?.state();
        st.session_title.as_str().map(str::to_owned)
    })
}

// ---- session-tab-switch -------------------------------------------------------

/// `renameSession` (session-tab-switch.spec.ts:85-90).
fn rename_session(w: &World, ws: &str, session_id: &str, title: &str) {
    let body = json!({"sessionId": session_id, "title": title}).to_string();
    let (status, v) = api(w, ws, Request::post("/api/sessions/rename").json(body));
    assert_eq!(status, 200, "rename should succeed for {session_id}: {v}");
}

/// `pushAssistantText` (:48-71): `POST /api/sessions/<id>/dev-broadcast`.
fn push_assistant_text(session_id: &str, text: &str, uuid: &str) {
    dev_broadcast(
        session_id,
        json!({"type": "sdk", "message": {
            "type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
            "message": {
                "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": text}],
            },
        }}),
    );
}

/// `forceReap` (:76-82): `POST /api/sessions/<id>/dev-reap`, which is the
/// manager's `remove` behind the dev gate (`sessions.rs` `dev_reap`); the
/// session must have been in memory.
fn force_reap(w: &World, session_id: &str) {
    let existed = session_manager().get(session_id).is_some();
    assert!(
        existed,
        "session must have been in memory before the reap: {session_id}"
    );
    let id = session_id.to_owned();
    w.backend
        .handle()
        .block_on(async move { session_manager().remove(&id).await });
    assert!(session_manager().get(session_id).is_none());
}

/// `await expect(activeTabLabel).toHaveText(customTitle)` right after a
/// rename, with no tab switch (:134-137, :264-267): the ACTIVE tab's label
/// is the new title at once. ChatSurface.tsx:2358 labels the chat's tab
/// with `tabLabelFor(id, sessionsForTabs, session.sessionTitle)`, the title
/// the stream's `session_title` just set, ahead of the session list. The
/// label is read twice: as the shell hands it to the strip,
/// and as the strip drew it (the tab's node is named by its label).
fn wait_for_active_label(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str, title: &str) {
    cx.wait_until_real("the active tab's label after the rename", LIMIT, |cx| {
        active_tab_label(shell, cx).as_deref() == Some(title)
    });
    let active = tab_views(shell, cx)
        .into_iter()
        .find(|t| t.active)
        .expect("an active tab");
    assert_eq!(active.id, id, "the renamed session's tab is the active one");
    assert_eq!(
        node_name(cx, &format!("tab-{id}")).as_deref(),
        Some(title),
        "the tab as drawn"
    );
}

/// The spec's `beforeEach` (:112-122), then `page.goto("/")` and
/// `waitForBoundSession`.
fn switch_page<'a>(
    app: &'a mut gpui::TestAppContext,
    w: &World,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext, String) {
    let ws = w.workspaces[0].id.clone();
    clear_open_tabs(w, &ws);
    let (shell, cx) = goto_root(app, w, store);
    let id = wait_for_bound_session(&shell, cx, &ws, None);
    (shell, cx, id)
}

#[test]
fn session_tab_switch() {
    own_process("session_tab_switch", session_tab_switch_flow);
}

fn session_tab_switch_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // ── "custom title survives a tab switch (does NOT revert to prompt
    // text)" (:124-154)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-1.json");
    // :130-133
    let custom_title = "e2e custom k3v9x2";
    rename_session(&w, &ws, &id_a, custom_title);
    cx.wait_until_real("the title on the chat", LIMIT, |cx| {
        session_title(&shell, cx).as_deref() == Some(custom_title)
    });
    // :134-137: the active tab's label follows the rename at once.
    wait_for_active_label(&shell, cx, &id_a, custom_title);
    // :140-141: a second tab, so A becomes inactive.
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    // :147-150: back on A.
    click_tab(&shell, cx, &id_a);
    cx.wait_until_real("A bound again", LIMIT, |cx| {
        bound_session(&shell, cx, &ws).as_deref() == Some(&*id_a)
    });
    cx.wait_until_real("the title on the chat, back on A", LIMIT, |cx| {
        session_title(&shell, cx).as_deref() == Some(custom_title)
    });
    cx.wait_until_real("the active tab's label, back on A", LIMIT, |cx| {
        active_tab_label(&shell, cx).as_deref() == Some(custom_title)
    });
    // :152-153: B's id doesn't bleed into the URL.
    let url = cx.read(|cx| shell.read(cx).state().route().path());
    assert!(url.contains(&id_a), "{url}");
    assert!(!url.contains(&id_b), "{url}");
    close(cx);

    // ── "tab content reloads without a refresh (in-memory session)"
    // (:156-182)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-2.json");
    // :164-168
    let sentinel = "e2e sentinel k3v9x2";
    push_assistant_text(&id_a, sentinel, "00000000-0000-4000-a000-00000k3v9x2a");
    cx.wait_until_real("the sentinel", LIMIT, |cx| {
        cx.drawn("transcript") && messages_saying(&shell, cx, sentinel) > 0
    });
    // :171-174
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    assert_ne!(id_b, id_a);
    cx.wait_until_real("the sentinel gone", LIMIT, |cx| {
        messages_saying(&shell, cx, sentinel) == 0
    });
    // :179-181: back on A, the sentinel is there again with no reload.
    click_tab(&shell, cx, &id_a);
    cx.wait_until_real("A bound again", LIMIT, |cx| {
        bound_session(&shell, cx, &ws).as_deref() == Some(&*id_a)
    });
    cx.wait_until_real("the sentinel, back on A", LIMIT, |cx| {
        cx.drawn("transcript") && messages_saying(&shell, cx, sentinel) > 0
    });
    close(cx);

    // ── "tab content reloads after a reap (the actual user-reported
    // failure)" (:184-239)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-3.json");
    // :203-206
    let custom_title = "e2e reap k3v9x2";
    rename_session(&w, &ws, &id_a, custom_title);
    cx.wait_until_real("the title on the chat", LIMIT, |cx| {
        session_title(&shell, cx).as_deref() == Some(custom_title)
    });
    // :209-211
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    assert_ne!(id_b, id_a);
    // :215
    force_reap(&w, &id_a);
    // :221-222
    click_tab(&shell, cx, &id_a);
    cx.wait_until_real("A bound again", LIMIT, |cx| {
        bound_session(&shell, cx, &ws).as_deref() == Some(&*id_a)
    });
    // :226: the title set before the reap survives it.
    cx.wait_until_real("the title on the chat, after the reap", LIMIT, |cx| {
        session_title(&shell, cx).as_deref() == Some(custom_title)
    });
    // :229-233
    cx.wait_until_real("the active tab's label, after the reap", LIMIT, |cx| {
        active_tab_label(&shell, cx).as_deref() == Some(custom_title)
    });
    // :237-238: the session reached "ready": the status line isn't
    // "Starting".
    cx.wait_until_real("the status line past Starting", LIMIT, |cx| {
        if !cx.drawn("status-line-text") {
            return false;
        }
        let label = cx.read(|cx| {
            let m = shell.read(cx).status_view()?.read(cx).model()?;
            Some(m.label)
        });
        label.is_some_and(|l| !l.to_lowercase().contains("starting"))
    });
    close(cx);

    // ── "INACTIVE tab strip label shows the rename for a REAPED session
    // (the actual bug)" (:241-302)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-4.json");
    // :262-267
    let custom_title = "e2e inactive k3v9x2";
    rename_session(&w, &ws, &id_a, custom_title);
    cx.wait_until_real("the title on the chat", LIMIT, |cx| {
        session_title(&shell, cx).as_deref() == Some(custom_title)
    });
    // :264-267
    wait_for_active_label(&shell, cx, &id_a, custom_title);
    // :270-272
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    assert_ne!(id_b, id_a);
    // :280
    force_reap(&w, &id_a);
    // :285: reload.
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, "switch-4.json");
    // :290-293: A's tab, inactive now, has the custom title.
    cx.wait_until_real("the reaped tab's label", LIMIT, |cx| {
        tab_label(&shell, cx, &id_a).as_deref() == Some(custom_title)
    });
    // :299-301: and not the id's prefix.
    assert_ne!(tab_label(&shell, cx, &id_a), Some(short_id(&id_a)));
    assert!(
        tab_views(&shell, cx)
            .iter()
            .any(|t| t.id == id_a && !t.active)
    );
    close(cx);

    // ── "inactive tab label survives a full page reload (HMR-equivalent)"
    // (:304-346)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-5.json");
    // :314-315
    let custom_title = "e2e reload k3v9x2";
    rename_session(&w, &ws, &id_a, custom_title);
    // :319-321
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    assert_ne!(id_b, id_a);
    // :328: reload.
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, "switch-5.json");
    // :331-336: both tabs are in the strip.
    cx.wait_until_real("both tabs", LIMIT, |cx| {
        let visible = visible_tab_ids(&shell, cx);
        visible.contains(&id_a) && visible.contains(&id_b)
    });
    // :342-345
    cx.wait_until_real("A's label after the reload", LIMIT, |cx| {
        tab_label(&shell, cx, &id_a).as_deref() == Some(custom_title)
    });
    close(cx);

    // ── "rename → switch → switch back: inactive label remains the rename
    // throughout" (:348-386)
    let (shell, cx, id_a) = switch_page(&mut app, &w, "switch-6.json");
    // :361-362
    let custom_title = "e2e stress k3v9x2";
    rename_session(&w, &ws, &id_a, custom_title);
    // :369-371: B opens; A is inactive.
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    cx.wait_until_real("A's label with B open", LIMIT, |cx| {
        tab_label(&shell, cx, &id_a).as_deref() == Some(custom_title)
    });
    // :374-376: C opens.
    click_new_tab(cx);
    let id_c = wait_for_bound_session(&shell, cx, &ws, Some(&id_b));
    cx.wait_until_real("A's label with C open", LIMIT, |cx| {
        tab_label(&shell, cx, &id_a).as_deref() == Some(custom_title)
    });
    // :382-385: back to A.
    click_tab(&shell, cx, &id_a);
    cx.wait_until_real("A bound again", LIMIT, |cx| {
        bound_session(&shell, cx, &ws).as_deref() == Some(&*id_a)
    });
    cx.wait_until_real("A's label, back on A", LIMIT, |cx| {
        tab_label(&shell, cx, &id_a).as_deref() == Some(custom_title)
    });
    assert_ne!(id_c, id_a);
    close(cx);
    w.shutdown();
}

// ---- session-management -------------------------------------------------------

/// `recap-banner-title`'s text: the RecapBanner's title, as drawn (the
/// title button's AccessKit node is named by the text it draws,
/// `chat_surface_banners.rs`'s `pressable(…, display_title, …)`).
fn recap_title(cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("recap-banner-title") {
        return None;
    }
    node_name(cx, "recap-banner-button")
}

/// `session-picker-label`'s text, while drawn: the status line's session
/// picker, whose node is named `Session: <its label>` (`seams_view.rs`).
fn picker_label(cx: &mut VisualTestContext) -> Option<String> {
    if !cx.drawn("session-picker-label") {
        return None;
    }
    node_name(cx, "session-picker-button")
        .and_then(|n| n.strip_prefix("Session: ").map(str::to_owned))
}

/// `Session <8 hex>` (session-management.spec.ts:75).
fn is_short_session_label(label: &str) -> bool {
    label
        .strip_prefix("Session ")
        .is_some_and(|h| h.len() == 8 && h.chars().all(|c| c.is_ascii_hexdigit()))
}

#[test]
fn session_management() {
    own_process("session_management", session_management_flow);
}

/// session-management.spec.ts, "Chat resumes the last-active session,
/// refresh keeps it, naming persists" (:30-119). `page.reload()` is the
/// window closed and a new one opened on the same store file;
/// `waitForTimeout` is a real sleep, then a settle.
fn session_management_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();
    let pause = |cx: &mut VisualTestContext| {
        std::thread::sleep(Duration::from_millis(500));
        cx.settle();
    };

    // ── 1. (:32-38) the first auto-bound session.
    clear_open_tabs(&w, &ws);
    let (shell, cx) = goto_root(&mut app, &w, "management.json");
    let id_a = wait_for_bound_session(&shell, cx, &ws, None);
    pause(cx);

    // ── 2. (:40-46) "+" opens a fresh session.
    click_new_tab(cx);
    let id_b = wait_for_bound_session(&shell, cx, &ws, Some(&id_a));
    assert_ne!(id_b, id_a);

    // ── 3. (:48-57) away to /sessions, then the Chat tile resumes B.
    pause(cx);
    goto(&shell, cx, "/sessions");
    cx.wait_until_real("the sessions page", LIMIT, |cx| {
        matches!(
            cx.read(|cx| shell.read(cx).state().route().clone()),
            Route::Workspace {
                page: WorkspacePage::Sessions,
                ..
            }
        )
    });
    // `getByTitle("Chat").first()`: the rail's Chat tile, a link named
    // by its label (its title adds the chord).
    assert_eq!(node_name(cx, "nav-nav.chat").as_deref(), Some("Chat"));
    cx.click("nav-nav.chat");
    let after_chat = wait_for_bound_session(&shell, cx, &ws, None);
    assert_eq!(after_chat, id_b, "Chat resumes the last-active session");

    // ── 4. (:59-66) a reload keeps the session.
    pause(cx);
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, "management.json");
    let after_reload = wait_for_bound_session(&shell, cx, &ws, None);
    assert_eq!(after_reload, id_b, "the same session after the reload");

    // ── 5. (:68-76) the picker shows the session's short id.
    cx.wait_until_real("the session picker", LIMIT, |cx| {
        picker_label(cx).is_some_and(|l| l.ends_with(&id_b[..8]))
    });
    let before_rename = picker_label(cx).unwrap();
    assert!(is_short_session_label(&before_rename), "{before_rename}");
    assert_eq!(before_rename, format!("Session {}", &id_b[..8]));

    // ── 6. (:78-95) the rename, in the RecapBanner's inline editor.
    let desired = "E2E Test k3v9x2";
    cx.wait_until_real("the recap banner", LIMIT, |cx| {
        recap_title(cx).as_deref() == Some("Untitled session")
    });
    cx.click("recap-banner-button");
    cx.wait_until_real("the title editor", LIMIT, |cx| {
        cx.drawn("recap-title-input")
    });
    cx.fill("recap-title-input", desired);
    cx.press("enter");
    // :94: the banner shows the new title; :95: the picker doesn't change.
    cx.wait_until_real("the renamed recap title", LIMIT, |cx| {
        recap_title(cx).as_deref() == Some(desired)
    });
    assert_eq!(session_title(&shell, cx).as_deref(), Some(desired));
    assert!(!cx.drawn("recap-title-input"));
    assert_eq!(picker_label(cx).as_deref(), Some(&*before_rename));
    // :97-102: the active tab's label is the title.
    wait_for_active_label(&shell, cx, &id_b, desired);

    // ── 7. (:104-118) a reload keeps the title, on the banner and the tab.
    pause(cx);
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, "management.json");
    let after_rename_reload = wait_for_bound_session(&shell, cx, &ws, None);
    assert_eq!(after_rename_reload, id_b);
    cx.wait_until_real("the recap title after the reload", LIMIT, |cx| {
        recap_title(cx).as_deref() == Some(desired)
    });
    cx.wait_until_real("the active tab's label after the reload", LIMIT, |cx| {
        active_tab_label(&shell, cx).as_deref() == Some(desired)
    });
    let active = tab_views(&shell, cx)
        .into_iter()
        .find(|t| t.active)
        .expect("an active tab");
    assert_eq!(active.id, id_b);
    assert_eq!(picker_label(cx).as_deref(), Some(&*before_rename));
    close(cx);
    w.shutdown();
}

// ---- session-tabs-pin ---------------------------------------------------------

/// `[data-testid="session-tab-pin"][data-tab-pinned="true"]` inside session
/// `id`'s tab: how many are drawn (0 or 1). The pin's `data-tab-pinned` is
/// its node's toggle (`aria-pressed`, SessionTabs.tsx:856-858).
fn pinned_pins(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> usize {
    let Some(i) = tab_index(shell, cx, id) else {
        return 0;
    };
    if !cx.drawn(&format!("tab-pin-{i}")) {
        return 0;
    }
    let toggled = node(cx, &format!("tab-pin-{id}")).and_then(|n| n.toggled());
    usize::from(toggled == Some(Toggled::True))
}

#[test]
fn session_tabs_pin() {
    own_process("session_tabs_pin", session_tabs_pin_flow);
}

/// "pin moves a tab to the front, persists across reload, and survives
/// close-all" (session-tabs-pin.spec.ts:37-110).
fn session_tabs_pin_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // :44-46
    clear_open_tabs(&w, &ws);
    // :49-52: a wide viewport, so the tabs never overflow.
    let (shell, cx) = goto_root(&mut app, &w, "pin.json");
    set_viewport(cx, 1600., 800.);
    let id_a = wait_for_bound_session(&shell, cx, &ws, None);
    // :54-59
    let mut last = id_a.clone();
    for _ in 0..2 {
        click_new_tab(cx);
        last = wait_for_bound_session(&shell, cx, &ws, Some(&last));
    }
    // :60-63
    let id_c = last;
    let before = cx.wait_until_real("three tabs", LIMIT, |cx| {
        Some(visible_tab_ids(&shell, cx)).filter(|v| v.len() == 3)
    });
    assert_eq!(before.len(), 3);
    assert_eq!(before.last(), Some(&id_c));
    assert_eq!(pinned_pins(&shell, cx, &id_c), 0);

    // :66-68: hover the last tab, click its pin.
    let i = tab_index(&shell, cx, &id_c).expect("C's tab");
    cx.hover(&format!("tab-{i}"));
    assert_eq!(
        node_name(cx, &format!("tab-pin-{id_c}")).as_deref(),
        Some("Pin tab")
    );
    cx.click(&format!("tab-pin-{i}"));
    // :71-76: it jumps to the front and reports pinned.
    cx.wait_until_real("the pinned tab first", LIMIT, |cx| {
        visible_tab_ids(&shell, cx).first() == Some(&id_c)
    });
    assert_eq!(pinned_pins(&shell, cx, &id_c), 1);

    // :81-90: the server has the pin.
    cx.wait_until_real("the pin saved", Duration::from_secs(10), |_| {
        let (_, body) = api(&w, &ws, Request::get("/api/sessions/open-tabs"));
        body["pinned"]
            .as_array()
            .is_some_and(|p| p.iter().any(|x| x.as_str() == Some(&*id_c)))
    });
    // :91-95: a reload restores the pinned-first order.
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, "pin.json");
    set_viewport(cx, 1600., 800.);
    wait_for_bound_session(&shell, cx, &ws, None);
    cx.wait_until_real("the pinned tab first, reloaded", LIMIT, |cx| {
        visible_tab_ids(&shell, cx).first() == Some(&id_c)
    });
    // :96-100
    assert_eq!(pinned_pins(&shell, cx, &id_c), 1);

    // :103-104: "Close all tabs", accepting the confirm.
    cx.click_role(Role::Button, "Close all tabs");
    cx.click("confirm-yes");
    // :106-109: only the pinned tab is left.
    cx.wait_until_real("one tab left", Duration::from_secs(10), |cx| {
        visible_tab_ids(&shell, cx).len() == 1
    });
    assert_eq!(visible_tab_ids(&shell, cx), [id_c]);
    close(cx);
    w.shutdown();
}

// ---- session-tabs-overflow ----------------------------------------------------

/// The chevron's count (`Number(overflowBtn.textContent)`), once it is drawn:
/// the number its `title` names ("<n> tab(s) out of view"),
/// which is the number it draws.
fn chevron_count(cx: &mut VisualTestContext) -> Option<usize> {
    if !cx.drawn("session-tabs-overflow") {
        return None;
    }
    let name = node_name(cx, "tabs-overflow")?;
    let (n, rest) = name.split_once(' ')?;
    assert!(
        rest == "tab out of view" || rest == "tabs out of view",
        "{name}"
    );
    n.parse().ok()
}

/// Opens `extra` more tabs with "+", each bound before the next
/// (session-tabs-overflow.spec.ts:44-51).
fn open_tabs(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    ws: &str,
    first: &str,
    extra: usize,
) -> Vec<String> {
    let mut ids = vec![first.to_owned()];
    for _ in 0..extra {
        let before = ids.last().cloned();
        click_new_tab(cx);
        ids.push(wait_for_bound_session(shell, cx, ws, before.as_deref()));
    }
    ids
}

#[test]
fn session_tabs_overflow() {
    own_process("session_tabs_overflow", session_tabs_overflow_flow);
}

/// "opens many tabs in a narrow viewport, the chevron lists hidden ones"
/// (session-tabs-overflow.spec.ts:26-105).
fn session_tabs_overflow_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // :31-33
    clear_open_tabs(&w, &ws);
    // :36-39: a narrow viewport, so even ~6 tabs overflow.
    let (shell, cx) = goto_root(&mut app, &w, "overflow.json");
    set_viewport(cx, 700., 800.);
    let id_a = wait_for_bound_session(&shell, cx, &ws, None);
    // :44-52
    let ids = open_tabs(&shell, cx, &ws, &id_a, 6);
    assert_eq!(ids.len(), 7);

    // :55-58: the chevron shows, with a count.
    let count = cx.wait_until_real("the overflow chevron", Duration::from_secs(5), |cx| {
        chevron_count(cx)
    });
    assert!(count > 0);
    // :61-70: visible + hidden is every tab, and the count is the hidden.
    let visible = visible_tab_ids(&shell, cx);
    let hidden = hidden_tab_ids(&shell, cx);
    assert_eq!(visible.len() + hidden.len(), ids.len());
    assert_eq!(hidden.len(), count);
    let mut all: Vec<String> = visible.iter().chain(&hidden).cloned().collect();
    all.sort();
    let mut want = ids.clone();
    want.sort();
    assert_eq!(all, want);
    // :72-75: the active (most recent) tab is one of the visible ones.
    let active: Vec<String> = tab_views(&shell, cx)
        .into_iter()
        .filter(|t| t.active)
        .map(|t| t.id)
        .collect();
    assert_eq!(active, [ids[6].clone()]);
    assert!(visible.contains(&active[0]));

    // :78-81: the popover lists exactly the hidden ones.
    cx.click("session-tabs-overflow");
    assert!(cx.read(|cx| shell.read(cx).overflow_open()));
    assert!(cx.drawn("tabs-overflow-menu"));
    let menu = node(cx, "tabs-overflow-menu").expect("session-tabs-overflow-menu");
    assert_eq!(
        menu.name(),
        Some(format!("Tabs out of view ({})", hidden.len()).as_str())
    );
    let items = cx.members("session-tabs-overflow-item");
    assert_eq!(items.len(), hidden.len());
    let views = tab_views(&shell, cx);
    let listed: Vec<String> = items
        .iter()
        .map(|sel| {
            let i: usize = sel.trim_start_matches("overflow-").parse().unwrap();
            views[i].id.clone()
        })
        .collect();
    assert_eq!(listed, hidden);
    // All tabs stay laid out at their actual widths even off-screen.
    let viewport = cx.bounds("session-tabs-scroller");
    let boxes: Vec<_> = (0..ids.len())
        .map(|i| cx.bounds(&format!("tab-{i}")))
        .collect();
    assert!(boxes.iter().all(|b| b.size.width > gpui::px(0.)));
    assert!(boxes.last().unwrap().right() - boxes[0].left() > viewport.size.width);
    assert_eq!(listed[0], ids[0]);
    let first_hidden = listed[0].clone();
    assert!(ids.contains(&first_hidden));
    assert_ne!(first_hidden, ids[6]);
    cx.click(&items[0]);
    // :91: the menu closes after the pick.
    assert!(!cx.read(|cx| shell.read(cx).overflow_open()));
    assert!(!cx.drawn("tabs-overflow-menu"));
    assert!(node(cx, "tabs-overflow-menu").is_none());
    // :94-99: the picked tab is active and visible in the strip.
    wait_for_bound_session(&shell, cx, &ws, None);
    cx.wait_until_real("the picked tab active", Duration::from_secs(5), |cx| {
        tab_views(&shell, cx)
            .iter()
            .any(|t| t.id == first_hidden && t.active)
    });
    assert!(visible_tab_ids(&shell, cx).contains(&first_hidden));
    // Jumping back to the first tab must move the viewport over the strip.
    assert!(cx.bounds("tab-0").left() > boxes[0].left());
    let strip = cx.bounds("session-tabs");
    assert!(viewport.left() >= strip.left() && viewport.right() <= strip.right());
    close(cx);
    w.shutdown();
}

// ---- session-tabs-new-button-position -----------------------------------------

/// `lastVisibleTabBox` (session-tabs-new-button-position.spec.ts:40-49): the
/// rightmost tab drawn in the strip.
fn last_visible_tab_box(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> gpui::Bounds<gpui::Pixels> {
    let views = tab_views(shell, cx);
    let mut boxes: Vec<gpui::Bounds<gpui::Pixels>> = (0..views.len())
        .filter_map(|i| visible_box(cx, i))
        .collect();
    assert!(
        !boxes.is_empty(),
        "at least one visible tab is required for this assertion"
    );
    boxes.sort_by(|a, b| f32::from(a.origin.x).total_cmp(&f32::from(b.origin.x)));
    boxes.pop().unwrap()
}

/// `plus.x - (lastTab.x + lastTab.width)`.
fn plus_gap(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> f32 {
    let last = last_visible_tab_box(shell, cx);
    let plus = cx.role_bounds(Role::Button, "New session tab");
    f32::from(plus.origin.x) - f32::from(last.origin.x + last.size.width)
}

#[test]
fn session_tabs_new_button_position() {
    own_process(
        "session_tabs_new_button_position",
        session_tabs_new_button_position_flow,
    );
}

fn session_tabs_new_button_position_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // ── "no overflow: '+' hugs the last tab, NOT pinned to the bar's far
    // right" (:52-110)
    // :60-62
    clear_open_tabs(&w, &ws);
    // :65-68
    let (shell, cx) = goto_root(&mut app, &w, "plus-1.json");
    set_viewport(cx, 1600., 800.);
    let id_a = wait_for_bound_session(&shell, cx, &ws, None);
    // :70-81: three tabs, far from overflowing.
    open_tabs(&shell, cx, &ws, &id_a, 2);
    cx.wait_until_real("three tabs", LIMIT, |cx| {
        visible_tab_ids(&shell, cx).len() == 3
    });
    // :84: no chevron at this width.
    assert_eq!(cx.count("session-tabs-overflow"), 0);
    // :86-92
    let last_tab = last_visible_tab_box(&shell, cx);
    let plus = cx.role_bounds(Role::Button, "New session tab");
    let close_all = cx.role_bounds(Role::Button, "Close all tabs");
    // :98-100: "+" sits flush after the last tab.
    let gap = f32::from(plus.origin.x) - f32::from(last_tab.origin.x + last_tab.size.width);
    assert!(
        gap < 8.,
        "expected '+' to sit flush after the last tab: gap was {gap}px"
    );
    assert!(gap >= -1., "gap must be non-negative: {gap}");
    // :105-109: and not at the bar's far right.
    let trailing = f32::from(close_all.origin.x) - f32::from(plus.origin.x + plus.size.width);
    assert!(
        trailing > 200.,
        "expected empty space between '+' and '[x]': was {trailing}px"
    );
    close(cx);

    // ── "overflow: '+' hugs the last VISIBLE tab and still sits inside the
    // strip" (:112-173)
    // :118-120
    clear_open_tabs(&w, &ws);
    // :124-127
    let (shell, cx) = goto_root(&mut app, &w, "plus-2.json");
    set_viewport(cx, 700., 800.);
    let id_a = wait_for_bound_session(&shell, cx, &ws, None);
    // :129-134
    open_tabs(&shell, cx, &ws, &id_a, 6);
    // :137-138
    cx.wait_until_real("the overflow chevron", Duration::from_secs(5), |cx| {
        cx.drawn("session-tabs-overflow")
    });
    // :140-143
    let hidden = hidden_tab_ids(&shell, cx);
    assert!(
        !hidden.is_empty(),
        "test only makes sense when something overflowed"
    );
    // :148-157
    cx.wait_until_real(
        "'+' flush after the last visible tab",
        Duration::from_secs(5),
        |cx| plus_gap(&shell, cx) < 8.,
    );
    // :159-168
    let plus = cx.role_bounds(Role::Button, "New session tab");
    let chevron = cx.bounds("session-tabs-overflow");
    let close_all = cx.role_bounds(Role::Button, "Close all tabs");
    let gap = plus_gap(&shell, cx);
    assert!(gap >= -1., "{gap}");
    // :171-172: "+" stays left of the chevron and of "Close all".
    let plus_right = f32::from(plus.origin.x + plus.size.width);
    assert!(plus_right <= f32::from(chevron.origin.x) + 1.);
    assert!(plus_right < f32::from(close_all.origin.x));
    close(cx);
    w.shutdown();
}

// ---- cc-parity-2.1.196-readable-session-names ---------------------------------

/// `SESSION_ID` (cc-parity-2.1.196-readable-session-names.spec.ts:38).
const READABLE_SID: &str = "aaaaaaaa-bbbb-cccc-dddd-000000002196";

/// The shell's data on the spec's page: the chat and the strip on the canned
/// page (`CannedShellData`), and the session list too. `GET /api/sessions`
/// is the request the spec stubs (:96-114); the engine's own
/// `TransportShellData::sessions` would go round the page's routes.
struct PageShellData {
    canned: CannedShellData,
    t: CannedTransport,
    live: Arc<TransportShellData>,
}

impl ShellData for PageShellData {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.canned.workspaces()
    }
    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.canned.select_workspace(id)
    }
    fn open_tabs(&self, ws: &str) -> DataFuture<OpenTabs> {
        self.canned.open_tabs(ws)
    }
    fn put_open_tabs(&self, ws: &str, body: OpenTabsPut) -> DataFuture<()> {
        self.canned.put_open_tabs(ws, body)
    }
    /// `TransportShellData::sessions`, through the page's routes.
    fn sessions(&self, ws: &str) -> DataFuture<Vec<SessionSummary>> {
        let t = self.t.clone();
        let url = format!("/api/sessions?workspaceId={ws}");
        let task = self.live.backend().handle().spawn(async move {
            let res = t
                .fetch(Request::get(url))
                .await
                .map_err(|e| anyhow::anyhow!("{}", e.page_text()))?;
            let rows: Vec<Value> = serde_json::from_slice(&res.body)?;
            Ok(rows
                .into_iter()
                .filter_map(|r| serde_json::from_value(r).ok())
                .collect())
        });
        async move { task.await.map_err(|e| anyhow::anyhow!("{e}"))? }.boxed()
    }
    fn create_session(&self, ws: &str) -> DataFuture<String> {
        self.canned.create_session(ws)
    }
    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        self.canned.workspace_icon(id)
    }
    fn customizations(&self) -> DataFuture<Option<Vec<String>>> {
        self.canned.customizations()
    }
    fn open_chat(&self, ws: &str, href: &str, pathname: &str) -> Option<ChatPage> {
        self.canned.open_chat(ws, href, pathname)
    }
    fn open_chat_on(
        &self,
        ws: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
    ) -> Option<ChatPage> {
        self.canned.open_chat_on(ws, href, pathname, page)
    }
    fn open_resting_chat(
        &self,
        ws: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> Option<ChatPage> {
        self.canned
            .open_resting_chat(ws, href, pathname, page, session)
    }
    fn has_live_chat(&self) -> bool {
        true
    }
    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.canned.subscribe()
    }
}

/// The spec's `beforeEach` (:45-155): the routes, then the page on
/// `/?session=<SESSION_ID>`.
fn readable_page<'a>(
    app: &'a mut gpui::TestAppContext,
    w: &World,
    store: &str,
    created_at: u64,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let ws = w.workspaces[0].id.clone();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    // :96-114: the session list answers one session with `createdAt` and no
    // title. The glob takes every GET under /api/sessions, as in the spec.
    let list = json!([{
        "id": READABLE_SID,
        "cwd": "/tmp/test",
        "model": null,
        "title": null,
        "status": "idle",
        "createdAt": created_at,
    }])
    .to_string();
    t.route("**/api/sessions**", move |r| {
        (r.method == "GET").then(|| Reply::json(list.clone()))
    });
    // :118-124
    t.route("**/api/sessions/all**", |_| {
        Some(Reply::json(r#"{"sessions":[]}"#))
    });
    // :127-136
    t.route(
        &format!("**/api/sessions/{READABLE_SID}/prompt-draft"),
        |r| (r.method == "GET").then(|| Reply::json(r#"{"text":"","images":[]}"#)),
    );
    // :138-144
    t.route(
        &format!("**/api/sessions/{READABLE_SID}/prompt-color"),
        |_| Some(Reply::json(r#"{"color":null}"#)),
    );
    // :146-152
    t.route(
        &format!("**/api/sessions/{READABLE_SID}/commands**"),
        |_| Some(Reply::json(r#"{"commands":[]}"#)),
    );
    // :53-91: `FakeES`, in place of every session's EventSource: it opens
    // and says `{type: "ready"}`.
    t.route("**/api/sessions/*/stream*", |_| {
        Some(Reply::sse(&[json!({"type": "ready"})]))
    });
    let data: Arc<dyn ShellData> = Arc::new(PageShellData {
        canned: CannedShellData::new(w.data.clone(), t.clone()),
        t,
        live: w.data.clone(),
    });
    let (shell, cx) = page(app, w, data, store);
    // :154: `page.goto("/?session=<id>")`. A window has no address bar: the
    // session's deep link opens that URL (as `flow_chat.rs::session_resume`).
    let link = vec![format!("claudius://session/{READABLE_SID}")];
    shell.update(cx, |s, cx| s.open_deep_links(link, cx));
    cx.settle();
    (shell, cx)
}

#[test]
fn cc_parity_2_1_196_readable_session_names() {
    own_process(
        "cc_parity_2_1_196_readable_session_names",
        readable_session_names_flow,
    );
}

fn readable_session_names_flow() {
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // ── "tab strip shows a readable date label for an untitled session (CC
    // 2.1.196)" (:157-173)
    let created_at = now_ms();
    let (shell, cx) = readable_page(&mut app, &w, "readable-1.json", created_at);
    // :161-164: the fake session's tab label is drawn.
    let label = cx.wait_until_real("the tab's label", Duration::from_secs(15), |cx| {
        tab_label(&shell, cx, READABLE_SID)
    });
    // :168: " at ", the separator of both of `readableSessionLabel`'s forms.
    assert!(label.contains(" at "), "{label}");
    // The whole label: this year's form, "<Mon D> at <h:mm> <AM|PM>".
    assert_eq!(
        label,
        claudius_app::tabs::readable_session_label(created_at as f64, current_year())
    );
    // :171-172: not the old 8-character id prefix.
    assert_ne!(label, short_id(READABLE_SID));
    assert_ne!(label, "aaaaaaaa");
    close(cx);

    // ── "screenshot — readable session label in tab strip (CC 2.1.196)"
    // (:175-187): the same two checks on a fresh page; the screenshot isn't
    // taken.
    let created_at = now_ms();
    let (shell, cx) = readable_page(&mut app, &w, "readable-2.json", created_at);
    let label = cx.wait_until_real("the tab's label", Duration::from_secs(15), |cx| {
        tab_label(&shell, cx, READABLE_SID)
    });
    assert!(label.contains(" at "), "{label}");
    close(cx);
    w.shutdown();
}

// ---- focus-mode ---------------------------------------------------------------

/// `FAKE_SESSION_ID` (focus-mode.spec.ts:19).
const FOCUS_SID: &str = "f0c05f0c-0000-4000-8000-f0c05f0c0001";

/// `userEvent(uuid, text)` (:30-40).
fn focus_user(uuid: &str, text: &str) -> Value {
    json!({"type": "sdk", "message": {
        "type": "user", "uuid": uuid, "parent_tool_use_id": null,
        "message": {"content": [{"type": "text", "text": text}]},
    }})
}

/// `assistantEvent(uuid, text, outputTokens)` (:43-57).
fn focus_assistant(uuid: &str, text: &str, output_tokens: u64) -> Value {
    json!({"type": "sdk", "message": {
        "type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
        "message": {
            "model": "claude-sonnet-4-6",
            "content": [{"type": "text", "text": text}],
            "usage": {"input_tokens": 1200, "output_tokens": output_tokens},
        },
    }})
}

/// `resultEvent(uuid, totalCostUsd, numTurns)` (:59-72).
fn focus_result(uuid: &str, total_cost_usd: f64, num_turns: u64) -> Value {
    json!({"type": "sdk", "message": {
        "type": "result", "uuid": uuid, "subtype": "success",
        "total_cost_usd": total_cost_usd, "num_turns": num_turns,
        "duration_ms": 1234, "duration_api_ms": 1234,
    }})
}

/// `CONVERSATION` (:79-107).
fn focus_conversation() -> Vec<Value> {
    vec![
        json!({"type": "ready", "sessionId": FOCUS_SID}),
        json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-1", "model": "claude-sonnet-4-6"}}),
        json!({"type": "session_title", "title": "Migrate checkout to the new payments API"}),
        json!({"type": "replay_done", "hasMoreAbove": false}),
        focus_user(
            "u1",
            "Refactor the checkout flow to use our new payments API.",
        ),
        focus_assistant(
            "a1",
            "Done. I moved `lib/server/checkout.ts` onto the new `PaymentsClient`: the three direct \
             Stripe calls collapsed into a single `client.charge()`, and the webhook handler now verifies \
             signatures with `PAYMENTS_WEBHOOK_SECRET`. All 14 checkout tests pass.",
            320,
        ),
        focus_result("r1", 0.21, 1),
        focus_user("u2", "Nice. Did you handle declined cards?"),
        focus_assistant(
            "a2",
            "Yes \u{2014} a declined charge now throws `CardDeclinedError` carrying the issuer's decline code, and \
             the checkout UI shows a retry prompt instead of a generic failure. I also added a regression \
             test covering the `insufficient_funds` path.",
            280,
        ),
        focus_result("r2", 0.39, 2),
    ]
}

/// `toggle`'s `data-focus-level` (:180): the native toggle carries its level
/// in its selector (`focus-toggle-<level>`).
fn focus_level(cx: &mut VisualTestContext) -> Option<&'static str> {
    let drawn: Vec<&'static str> = ["off", "focus", "zen"]
        .into_iter()
        .filter(|l| cx.drawn(&format!("focus-toggle-{l}")))
        .collect();
    assert!(drawn.len() < 2, "{drawn:?}");
    drawn.first().copied()
}

/// Clicks `focus-toggle` and waits for `data-focus-level` to be `level`.
fn click_focus_toggle(cx: &mut VisualTestContext, level: &str) {
    cx.click("focus-toggle");
    cx.wait_until_real("the focus level", Duration::from_secs(5), |cx| {
        focus_level(cx) == Some(level)
    });
}

#[test]
fn focus_mode() {
    own_process("focus_mode", focus_mode_flow);
}

/// "cycles off → focus → zen, hiding more chrome at each level"
/// (focus-mode.spec.ts:167-216).
fn focus_mode_flow() {
    // :162-165: the Claudius workspace is the active one, and the chat's
    // backend is mocked.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();
    let t = CannedTransport::new(Some(w.data.page(&ws)));
    spec_backend(&t, FOCUS_SID, focus_conversation());
    // :168
    let (shell, cx) = canned_page(&mut app, &w, &t, "focus.json");
    // :171: the conversation rendered from the mocked stream.
    cx.wait_until_real("the conversation", Duration::from_secs(20), |cx| {
        cx.drawn("transcript") && messages_saying(&shell, cx, "All 14 checkout tests pass.") > 0
    });

    // ── off: everything visible (:180-184)
    cx.wait_until_real("the focus toggle", LIMIT, |cx| cx.drawn("focus-toggle"));
    assert_eq!(focus_level(cx), Some("off"));
    assert!(cx.drawn("nav-rail"), "left-nav");
    assert!(cx.drawn("right-rail"), "right-rail");
    assert!(cx.drawn("workspace-rail"), "workspace-switcher");
    assert!(cx.drawn("session-header"));

    // ── focus: the nav rail and the activity panel go, the workspace rail
    // stays (:187-192)
    click_focus_toggle(cx, "focus");
    assert_eq!(cx.count("nav-rail"), 0);
    assert_eq!(cx.count("right-rail"), 0);
    assert!(cx.drawn("workspace-rail"));
    assert!(cx.drawn("session-header"));

    // ── zen: the workspace rail, the session header and every other header
    // control go; only the toggle stays, relabelled "Zen Mode" (:196-201)
    click_focus_toggle(cx, "zen");
    assert_eq!(cx.count("workspace-rail"), 0);
    assert_eq!(cx.count("session-header"), 0);
    assert_eq!(cx.count("verbose-selector"), 0);
    assert!(cx.drawn("focus-toggle-label"));
    // The label's text is the level's (`Focus::label`, which the toggle
    // draws beside its `focus-toggle-zen` icon).
    assert_eq!(focus_level(cx), Some("zen"));
    assert_eq!(claudius_status::seams::Focus::Zen.label(), "Zen Mode");
    let level = cx.read(|cx| shell.read(cx).state().focus());
    assert_eq!(level, FocusLevel::Zen);

    // ── back to off (:212-215)
    click_focus_toggle(cx, "off");
    assert!(cx.drawn("nav-rail"));
    assert!(cx.drawn("right-rail"));
    close(cx);
    w.shutdown();
}

// ---- sidebar-toggle -------------------------------------------------------------

#[test]
fn sidebar_toggle() {
    own_process("sidebar_toggle", sidebar_toggle_flow);
}

/// The rail's flag in the page's store (`localStorage['claudius.sidebar.hidden']`).
fn sidebar_flag(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get(SIDEBAR_HIDDEN_KEY)
            .map(str::to_owned)
    })
}

/// "⌘B hides and shows the left navigation rail, and a reload keeps it"
/// (sidebar-toggle.spec.ts, U18a2). The browser's ⌘B is the menu's
/// accelerator here: View → Toggle Sidebar's action, by its chord and by
/// the menu.
fn sidebar_toggle_flow() {
    let w = world_env(test_bins::fake_claude(), &["claudius"], false, &[]);
    let mut app = app();
    probe::enable();
    let store = "sidebar.json";

    // `page.goto("/settings")`: the rail is drawn, the flag unset.
    let (shell, cx) = goto_root(&mut app, &w, store);
    goto(&shell, cx, "/settings");
    cx.wait_until_real("the side nav", LIMIT, |cx| cx.drawn("nav-rail"));
    assert_eq!(sidebar_flag(&shell, cx), None);

    // ⌘B: the rail goes, the workspace rail stays, the flag is "1".
    cx.press("cmd-b");
    assert_eq!(cx.count("nav-rail"), 0);
    assert!(cx.drawn("workspace-rail"));
    assert_eq!(sidebar_flag(&shell, cx).as_deref(), Some("1"));
    assert!(cx.read(|cx| shell.read(cx).sidebar_hidden()));

    // The command palette still opens and closes with the rail hidden.
    cx.press("cmd-k");
    cx.wait_until_real("the palette", LIMIT, |cx| cx.drawn("command-palette"));
    cx.press("escape");
    assert_eq!(cx.count("command-palette"), 0);
    assert_eq!(cx.count("nav-rail"), 0);

    // `page.reload()`: still hidden.
    close(cx);
    let (shell, cx) = goto_root(&mut app, &w, store);
    cx.wait_until_real("the workspace rail", LIMIT, |cx| cx.drawn("workspace-rail"));
    assert_eq!(cx.count("nav-rail"), 0);
    assert_eq!(sidebar_flag(&shell, cx).as_deref(), Some("1"));

    // ⌘B again: the rail is back and the flag gone.
    cx.press("cmd-b");
    cx.wait_until_real("the side nav", LIMIT, |cx| cx.drawn("nav-rail"));
    assert_eq!(sidebar_flag(&shell, cx), None);

    // The menu item (View → Toggle Sidebar) does what the chord does.
    cx.dispatch_action(shortcuts::ToggleSidebar);
    cx.settle();
    assert_eq!(cx.count("nav-rail"), 0);
    assert_eq!(sidebar_flag(&shell, cx).as_deref(), Some("1"));
    cx.dispatch_action(shortcuts::ToggleSidebar);
    cx.settle();
    assert!(cx.drawn("nav-rail"));
    assert_eq!(sidebar_flag(&shell, cx), None);

    // `page.reload()`: still shown.
    close(cx);
    let (_shell, cx) = goto_root(&mut app, &w, store);
    cx.wait_until_real("the side nav", LIMIT, |cx| cx.drawn("nav-rail"));
    close(cx);
    w.shutdown();
}

// ---- the workspace specs' helpers ---------------------------------------------

/// `page.request.post("/api/workspaces", {data})`: a scratch workspace over
/// a new folder in the world's root (`mkdtempSync`); its id.
fn create_workspace(w: &World, name: &str, icon: Option<Value>) -> String {
    let dir = w.root.path().join("scratch").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut data = json!({
        "name": name,
        "rootPath": dir.canonicalize().unwrap().display().to_string(),
    });
    if let Some(icon) = icon {
        data["icon"] = icon;
    }
    let (status, ws) = front(w, Request::post("/api/workspaces").json(data.to_string()));
    // `res.ok()`: the route answers 201.
    assert!(
        (200..300).contains(&status),
        "creating workspace {name}: {status} {ws}"
    );
    ws["id"]
        .as_str()
        .expect("the new workspace's id")
        .to_owned()
}

/// `GET /api/workspaces`.
fn list_workspaces(w: &World) -> Value {
    let (status, v) = front(w, Request::get("/api/workspaces"));
    assert_eq!(status, 200);
    v
}

/// The rail's workspaces, in rail order: `(id, name)`.
fn rail(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        s.workspaces()
            .iter()
            .map(|w| (w.id.clone(), w.name.clone()))
            .collect()
    })
}

/// A page once its rail lists `n` workspaces.
fn wait_for_rail(shell: &Entity<Shell>, cx: &mut VisualTestContext, n: usize) {
    cx.wait_until_real("the workspace rail", LIMIT, |cx| {
        cx.drawn("workspace-rail") && rail(shell, cx).len() == n && cx.count("ws-{n}") == n
    });
}

/// `findWorkspaceTile(page, id)` (workspace-route-memory.spec.ts:186-199):
/// the rail's tile whose `title` starts with the workspace's name, then a
/// new line (`^<name>(\n|$)`). The tile's `title` is its node's description
/// (WorkspaceSwitcher.tsx:445); its selector carries its place in the rail.
fn find_workspace_tile(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> String {
    let rail = rail(shell, cx);
    let i = rail
        .iter()
        .position(|(w, _)| w == id)
        .unwrap_or_else(|| panic!("workspace {id} not found in the rail"));
    let title = tile_title(cx, id);
    let name = &rail[i].1;
    assert!(
        title == *name || title.starts_with(&format!("{name}\n")),
        "{title:?}"
    );
    format!("ws-{i}")
}

/// A workspace tile's `title`.
fn tile_title(cx: &mut VisualTestContext, id: &str) -> String {
    let n = node(cx, &format!("ws-tile-{id}")).unwrap_or_else(|| panic!("no tile for {id}"));
    n.description().unwrap_or_default().to_owned()
}

/// The page's route.
fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

// ---- workspace-shortcut-numbers -----------------------------------------------

/// `new RegExp("Shortcut: .*<n>$", "m")` on a tile's `title`.
fn names_shortcut(title: &str, n: usize) -> bool {
    title.lines().any(|l| {
        l.find("Shortcut: ")
            .is_some_and(|at| l[at + "Shortcut: ".len()..].ends_with(&n.to_string()))
    })
}

/// `new RegExp("\\b<n>$")` on a tile's accessible name.
fn ends_with_number(name: &str, n: usize) -> bool {
    let n = n.to_string();
    name.strip_suffix(&n).is_some_and(|rest| {
        rest.chars()
            .last()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

#[test]
fn workspace_shortcut_numbers() {
    own_process(
        "workspace_shortcut_numbers",
        workspace_shortcut_numbers_flow,
    );
}

/// "first nine tiles are numbered 1–9 in rail order; the rest are not"
/// (workspace-shortcut-numbers.spec.ts:20-82).
///
/// The chips (:42-45, :59) are found by the TS test id
/// (`workspace-shortcut-number-<id>`, WorkspaceSwitcher.tsx:475); GPUI has
/// no text query, so a chip's text is what the rail draws in it
/// (`shortcuts::workspace_chip`, `{idx + 1}`), with the chip checked drawn
/// on its own tile.
fn workspace_shortcut_numbers_flow() {
    let w = world_env(test_bins::fake_claude(), &["claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // :30-38: ten scratch workspaces, so the rail has more than nine tiles.
    let created: Vec<String> = (0..10)
        .map(|i| create_workspace(&w, &format!("ws-num-{i}-k3v9x2"), None))
        .collect();
    // :40-41
    let (shell, cx) = goto_root(&mut app, &w, "numbers.json");
    wait_for_rail(&shell, cx, 11);
    let rail = rail(&shell, cx);
    assert_eq!(
        rail.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        std::iter::once(w.workspaces[0].id.clone())
            .chain(created.iter().cloned())
            .collect::<Vec<_>>(),
        "the rail is in the store's order"
    );

    // :42-45: `[data-testid^="workspace-shortcut-number-"]` has count 9
    // and the texts "1".."9", in rail order.
    let chips: Vec<(usize, String)> = rail
        .iter()
        .enumerate()
        .filter(|(_, (id, _))| cx.drawn(&format!("workspace-shortcut-number-{id}")))
        .map(|(i, (id, _))| (i, id.clone()))
        .collect();
    assert_eq!(chips.len(), 9);
    let texts: Vec<String> = chips
        .iter()
        .map(|(i, _)| {
            cx.read(|cx| shortcuts::workspace_chip(*i, shortcuts::active(cx)))
                .expect("a drawn chip has a text")
        })
        .collect();
    assert_eq!(texts, ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
    // :48 (`chips.nth(n - 1).locator("xpath=ancestor::button[1]")`): the
    // n-th chip sits on the n-th tile, at its bottom right corner.
    for (n, (i, id)) in chips.iter().enumerate() {
        assert_eq!(*i, n, "the chips are on the first nine tiles, in order");
        let chip = cx.bounds(&format!("workspace-shortcut-number-{id}"));
        let tile = cx.bounds(&format!("ws-{n}"));
        assert!(
            tile.contains(&chip.origin) && chip.bottom() == tile.bottom() + px(2.),
            "chip {n}: {chip:?} on {tile:?}"
        );
    }

    // :49-54: each of the first nine tiles names its own place's chord in
    // its tooltip, and its accessible name doesn't end with the digit.
    for n in 1..=9 {
        let (id, name) = &rail[n - 1];
        assert!(cx.drawn(&format!("ws-{}", n - 1)));
        let tile = node(cx, &format!("ws-tile-{id}")).expect("the tile");
        let title = tile.description().unwrap_or_default().to_owned();
        assert!(names_shortcut(&title, n), "tile {n}: {title:?}");
        for other in (1..=9).filter(|o| *o != n) {
            assert!(!names_shortcut(&title, other), "tile {n}: {title:?}");
        }
        assert_eq!(tile.name(), Some(name.as_str()));
        assert!(!ends_with_number(name, n), "{name}");
        // The chord itself: ⌘⌥<n> (`workspace.go<n>`).
        assert_eq!(
            tile.keyboard_shortcut(),
            Some(format!("\u{2318}\u{2325}{n}").as_str())
        );
    }

    // :58-59: a tile past the ninth (the last one made) has no chord.
    let last = created.last().unwrap();
    assert_eq!(rail[10].0, *last);
    // :59: and therefore no chip.
    assert!(cx.hidden(&format!("workspace-shortcut-number-{last}")));
    assert_eq!(
        cx.read(|cx| shortcuts::workspace_chip(10, shortcuts::active(cx))),
        None
    );
    for (id, _) in &rail[9..] {
        let tile = node(cx, &format!("ws-tile-{id}")).expect("the tile");
        let title = tile.description().unwrap_or_default().to_owned();
        assert!(!title.contains("Shortcut:"), "{title:?}");
        assert_eq!(tile.keyboard_shortcut(), None);
    }
    close(cx);
    w.shutdown();
}

// ---- workspace-route-memory ---------------------------------------------------

/// `localStorage["claudius.workspace.lastPath"][id]` (:59-74).
fn stored_last_path(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> Option<String> {
    cx.read(|cx| {
        let raw = shell.read(cx).store().get(LAST_PATH_KEY)?.to_owned();
        let map: Value = serde_json::from_str(&raw).ok()?;
        map.get(id)?.as_str().map(str::to_owned)
    })
}

#[test]
fn workspace_route_memory() {
    own_process("workspace_route_memory", workspace_route_memory_flow);
}

/// "clicking a workspace tile returns to its last-visited URL"
/// (workspace-route-memory.spec.ts:24-177).
fn workspace_route_memory_flow() {
    let w = world_env(test_bins::fake_claude(), &["claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // :30-41
    let ws_a = create_workspace(&w, "route-test-A-k3v9x2", None);
    let ws_b = create_workspace(&w, "route-test-B-k3v9x2", None);

    // :52-54: activate A, open /git.
    let (status, _) = front(&w, Request::post(format!("/api/workspaces/{ws_a}/select")));
    assert_eq!(status, 200, "selecting workspace via API");
    let (shell, cx) = goto_root(&mut app, &w, "route-memory.json");
    wait_for_rail(&shell, cx, 3);
    goto(&shell, cx, "/git");
    assert_eq!(route(&shell, cx), Route::page(&ws_a, WorkspacePage::Git));
    // :59-74: the tracker wrote /git under A.
    cx.wait_until_real("A's last path", Duration::from_secs(5), |cx| {
        stored_last_path(&shell, cx, &ws_a).as_deref() == Some("/git")
    });

    // :81-85: B's tile; its last URL is unset, so it lands on B's root.
    let tile_b = find_workspace_tile(&shell, cx, &ws_b);
    cx.click(&tile_b);
    cx.wait_until_real("B's root", Duration::from_secs(10), |cx| {
        matches!(
            route(&shell, cx),
            Route::Workspace { id, page: WorkspacePage::Chat { .. } } if id == ws_b
        )
    });

    // :89-106: /files inside B; the tracker writes it under B.
    goto(&shell, cx, "/files");
    assert_eq!(
        route(&shell, cx),
        Route::page(
            &ws_b,
            WorkspacePage::Files {
                root: None,
                path: None,
                line: None,
            }
        )
    );
    cx.wait_until_real("B's last path", Duration::from_secs(5), |cx| {
        stored_last_path(&shell, cx, &ws_b).as_deref() == Some("/files")
    });

    // :112-114: A's tile goes back to /git, A's last URL.
    let tile_a = find_workspace_tile(&shell, cx, &ws_a);
    cx.click(&tile_a);
    cx.wait_until_real("A's /git", Duration::from_secs(10), |cx| {
        route(&shell, cx) == Route::page(&ws_a, WorkspacePage::Git)
    });
    assert_eq!(route(&shell, cx).path(), format!("/{ws_a}/git"));
    close(cx);
    w.shutdown();
}

// ---- workspace-context-menu ---------------------------------------------------

#[test]
fn workspace_context_menu() {
    own_process("workspace_context_menu", workspace_context_menu_flow);
}

/// "right-click → color swatch persists a new icon color"
/// (workspace-context-menu.spec.ts:23-127).
fn workspace_context_menu_flow() {
    let w = world_env(test_bins::fake_claude(), &["claudius"], false, &[]);
    let mut app = app();
    probe::enable();

    // :29-44: a scratch workspace with a known letter-icon color.
    let starting_color = "#d97757";
    let target_color = "#5588dd";
    let name = "ctx-menu-k3v9x2";
    let ws = create_workspace(
        &w,
        name,
        Some(json!({"kind": "letter", "letter": "C", "color": starting_color})),
    );
    let (_, made) = front(&w, Request::get(format!("/api/workspaces/{ws}")));
    assert_eq!(made["icon"]["color"], starting_color);

    // :47: the page, with the workspace dialogs on the engine as main.rs
    // wires them.
    let (shell, cx) = goto_root(&mut app, &w, "context-menu.json");
    let ws_data: Arc<dyn WorkspacesData> = Arc::new(TransportWorkspacesData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    shell.update(cx, |s, cx| s.set_workspaces_data(ws_data, cx));
    wait_for_rail(&shell, cx, 2);
    // :51-52
    let tile = find_workspace_tile(&shell, cx, &ws);
    assert!(cx.drawn(&tile));

    // :56-59: right-click the tile; the menu shows.
    cx.right_click(&tile);
    let menu_selector = format!("workspace-context-menu-{ws}");
    cx.wait_until_real("the context menu", LIMIT, |cx| cx.drawn(&menu_selector));
    // :62: its header names the workspace.
    let menu = cx
        .read(|cx| shell.read(cx).workspace_menu())
        .expect("the menu");
    let (header, current) = cx.read(|cx| {
        let m = menu.read(cx).model();
        (
            m.workspace.name.clone(),
            m.current_color().map(str::to_owned),
        )
    });
    assert_eq!(header, name);
    assert_eq!(current.as_deref(), Some(starting_color));

    // :67-69: `menu.getByLabel("Use color #5588dd")` (`Role::MenuItem`).
    let swatch = format!("Use color {target_color}");
    assert!(cx.has_role(Role::MenuItem, &swatch));
    cx.click_role(Role::MenuItem, &swatch);
    // :74: the menu closes.
    cx.wait_until_real("the menu to close", LIMIT, |cx| {
        cx.hidden(&menu_selector) && cx.read(|cx| shell.read(cx).workspace_menu().is_none())
    });
    // :79-93: the server reports the new color.
    cx.wait_until_real("the new icon color", LIMIT, |_| {
        let (status, data) = front(&w, Request::get(format!("/api/workspaces/{ws}")));
        status == 200 && data["icon"]["kind"] == "letter" && data["icon"]["color"] == target_color
    });
    close(cx);
    w.shutdown();
}

// ---- sidenav-reorder ----------------------------------------------------------

/// The first `n` side-nav tiles as drawn, top to bottom, by action id
/// (`[data-testid^='sidenav-tile-']` in document order, :81-90). The native
/// tile's selector is `nav-<actionId>`.
fn sidenav_order(shell: &Entity<Shell>, cx: &mut VisualTestContext, n: usize) -> Vec<String> {
    let ids: Vec<&'static str> = cx.read(|cx| {
        let s = shell.read(cx).state();
        s.nav_items().iter().map(|it| it.action_id).collect()
    });
    let mut drawn: Vec<(f32, String)> = Vec::new();
    for id in ids {
        if let Some(b) = cx.try_bounds(&format!("nav-{id}")) {
            drawn.push((f32::from(b.origin.y), id.to_owned()));
        }
    }
    drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
    drawn.into_iter().take(n).map(|(_, id)| id).collect()
}

#[test]
fn sidenav_reorder() {
    own_process("sidenav_reorder", sidenav_reorder_flow);
}

/// "saved navOrder is honored on reload" (sidenav-reorder.spec.ts:20-114).
/// The spec leaves the drag itself out; `nav_drag.rs` drives the native
/// one over the fixture (U21h3).
fn sidenav_reorder_flow() {
    let w = world_env(test_bins::fake_claude(), &["claudius"], false, &[]);
    let seeded = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // :33-47: the active workspace.
    let initial = list_workspaces(&w);
    let ws_id = initial["activeId"]
        .as_str()
        .or_else(|| initial["workspaces"][0]["id"].as_str())
        .expect("an active workspace must exist")
        .to_owned();
    assert_eq!(ws_id, seeded);
    assert!(initial["workspaces"][0].get("navOrder").is_none());

    // The default order first (a page before the PATCH): Chat on top.
    let (shell, cx) = goto_root(&mut app, &w, "sidenav-0.json");
    cx.wait_until_real("the side nav", Duration::from_secs(10), |cx| {
        cx.drawn("nav-nav.chat")
    });
    let default_order = sidenav_order(&shell, cx, 4);
    assert_eq!(default_order[0], "nav.chat");
    close(cx);

    // :53-59
    let custom_order = ["nav.git", "nav.files", "nav.sessions", "nav.chat"];
    assert_ne!(default_order, custom_order);
    let (status, v) = front(
        &w,
        Request::new("PATCH", format!("/api/workspaces/{ws_id}"))
            .json(json!({"navOrder": custom_order}).to_string()),
    );
    assert_eq!(status, 200, "PATCH navOrder must succeed: {v}");

    // :61-66
    let (shell, cx) = goto_root(&mut app, &w, "sidenav-1.json");
    cx.wait_until_real("the side nav", Duration::from_secs(10), |cx| {
        cx.drawn("nav-nav.chat")
    });
    // :78-95: the first four tiles are in the saved order.
    cx.wait_until_real("the saved order", Duration::from_secs(5), |cx| {
        sidenav_order(&shell, cx, 4) == custom_order
    });
    // :98-101: the server reports the saved order back.
    let (_, fetched) = front(&w, Request::get(format!("/api/workspaces/{ws_id}")));
    assert_eq!(fetched["navOrder"], json!(custom_order));
    close(cx);

    // :102-113: the spec's cleanup (`navOrder: []`), which is "no custom
    // order": a page after it draws the default order again.
    let (status, _) = front(
        &w,
        Request::new("PATCH", format!("/api/workspaces/{ws_id}")).json(r#"{"navOrder":[]}"#),
    );
    assert_eq!(status, 200);
    let (shell, cx) = goto_root(&mut app, &w, "sidenav-2.json");
    cx.wait_until_real("the default order again", Duration::from_secs(10), |cx| {
        cx.drawn("nav-nav.chat") && sidenav_order(&shell, cx, 4) == default_order
    });
    close(cx);
    w.shutdown();
}

// ---- workspace-redirects ------------------------------------------------------

/// The engine's data, noting which workspace each chat and strip call is
/// for: what a page under a workspace id asks the server
/// (workspace-redirects.spec.ts:87-91 counts the session POSTs of the stale
/// id's page).
struct Watched {
    live: Arc<TransportShellData>,
    calls: Mutex<Vec<(&'static str, String)>>,
}

impl Watched {
    fn note(&self, what: &'static str, ws: &str) {
        self.calls.lock().unwrap().push((what, ws.to_owned()));
    }

    fn calls_for(&self, ws: &str) -> Vec<&'static str> {
        let calls = self.calls.lock().unwrap();
        calls.iter().filter(|c| c.1 == ws).map(|c| c.0).collect()
    }
}

impl ShellData for Watched {
    fn workspaces(&self) -> DataFuture<WorkspaceList> {
        self.live.workspaces()
    }
    fn select_workspace(&self, id: &str) -> DataFuture<()> {
        self.note("select", id);
        self.live.select_workspace(id)
    }
    fn open_tabs(&self, ws: &str) -> DataFuture<OpenTabs> {
        self.note("open-tabs", ws);
        self.live.open_tabs(ws)
    }
    fn put_open_tabs(&self, ws: &str, body: OpenTabsPut) -> DataFuture<()> {
        self.note("put-open-tabs", ws);
        self.live.put_open_tabs(ws, body)
    }
    fn sessions(&self, ws: &str) -> DataFuture<Vec<SessionSummary>> {
        self.note("sessions", ws);
        self.live.sessions(ws)
    }
    fn create_session(&self, ws: &str) -> DataFuture<String> {
        self.note("create-session", ws);
        self.live.create_session(ws)
    }
    fn workspace_icon(&self, id: &str) -> DataFuture<Option<IconImage>> {
        self.live.workspace_icon(id)
    }
    fn customizations(&self) -> DataFuture<Option<Vec<String>>> {
        self.live.customizations()
    }
    fn open_chat(&self, ws: &str, href: &str, pathname: &str) -> Option<ChatPage> {
        self.note("chat", ws);
        self.live.open_chat(ws, href, pathname)
    }
    fn open_chat_on(
        &self,
        ws: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
    ) -> Option<ChatPage> {
        self.note("chat", ws);
        self.live.open_chat_on(ws, href, pathname, page)
    }
    fn open_resting_chat(
        &self,
        ws: &str,
        href: &str,
        pathname: &str,
        page: TabPage,
        session: &str,
    ) -> Option<ChatPage> {
        self.note("chat", ws);
        self.live
            .open_resting_chat(ws, href, pathname, page, session)
    }
    fn has_live_chat(&self) -> bool {
        true
    }
    fn subscribe(&self) -> UnboundedReceiver<ShellChange> {
        self.live.subscribe()
    }
}

/// `activeId(page)` (:19-25): the workspace `/` resolves to.
fn active_id(w: &World) -> String {
    list_workspaces(w)["activeId"]
        .as_str()
        .expect("a seeded workspace is active")
        .to_owned()
}

/// One of the spec's navigations: a fresh page whose first URL is `url`
/// (the window opens on `/` and has no address bar, so `url` is opened on
/// it once it is up). The spec's `waitForURL(exactUrl(..))` is the pair
/// this checks: the redirect the rules answer for `url` (the URL with its
/// query, which a native route doesn't carry), and the page it lands on.
fn lands_on(
    app: &mut gpui::TestAppContext,
    w: &World,
    store: &str,
    url: &str,
    redirect: &str,
    page_route: Route,
) {
    let (shell, cx) = goto_root(app, w, store);
    wait_for_rail(&shell, cx, w.workspaces.len());
    let step = cx.read(|cx| claudius_app::route::resolve_step(url, shell.read(cx).state()));
    assert_eq!(step, Resolution::Redirect(redirect.to_owned()), "{url}");
    goto(&shell, cx, url);
    cx.wait_until_real("the redirect's page", LIMIT, |cx| {
        // The chat writes `?session=` into its own URL once bound.
        let at = route(&shell, cx);
        let at = match at {
            Route::Workspace {
                id,
                page: WorkspacePage::Chat { .. },
            } => Route::chat(&id),
            other => other,
        };
        at == page_route
    });
    // The redirect's own target is that page.
    let landed = cx.read(|cx| claudius_app::route::resolve(redirect, shell.read(cx).state()));
    assert_eq!(landed, page_route);
    close(cx);
}

#[test]
fn workspace_redirects() {
    own_process("workspace_redirects", workspace_redirects_flow);
}

fn workspace_redirects_flow() {
    // :32-34: `activateClaudiusWorkspace`. A second workspace, so "the
    // active one" isn't just "the only one".
    let w = world_env(test_bins::fake_claude(), &["other", "claudius"], false, &[]);
    let claudius = w.workspaces[1].id.clone();
    let (status, _) = front(
        &w,
        Request::post(format!("/api/workspaces/{claudius}/select")),
    );
    assert_eq!(status, 200);
    let mut app = app();
    probe::enable();

    // ── "the chat root goes to the active workspace and keeps the query"
    // (:36-40)
    let id = active_id(&w);
    assert_eq!(id, claudius);
    lands_on(
        &mut app,
        &w,
        "redirects-1.json",
        "/?probe=1",
        &format!("/{id}?probe=1"),
        Route::chat(&id),
    );

    // ── "a bare path with no workspace cookie goes under the active
    // workspace" (:42-53). A window has no cookie to clear: its page's
    // workspace is the one the store's hint named when it opened.
    lands_on(
        &mut app,
        &w,
        "redirects-2.json",
        "/git?probe=1",
        &format!("/{id}/git?probe=1"),
        Route::page(&id, WorkspacePage::Git),
    );

    // ── "a bare catch-all path keeps its tail" (:55-60)
    lands_on(
        &mut app,
        &w,
        "redirects-3.json",
        "/dev/chat-empty?probe=1",
        &format!("/{id}/dev/chat-empty?probe=1"),
        Route::page(&id, WorkspacePage::Dev(DevPage::ChatEmpty)),
    );

    // ── "/welcome goes to the active workspace once one exists, without
    // showing the splash" (:62-78)
    let (shell, cx) = goto_root(&mut app, &w, "redirects-4.json");
    wait_for_rail(&shell, cx, 2);
    assert!(cx.hidden("welcome-splash"));
    // :73-74. R5 answers `/`, which R1 sends to the active workspace.
    let step = cx.read(|cx| claudius_app::route::resolve_step("/welcome", shell.read(cx).state()));
    assert_eq!(step, Resolution::Redirect("/".into()));
    shell.update(cx, |s, cx| s.open_url("/welcome", cx));
    // :75-77: the splash is never drawn, from the first frame on.
    for _ in 0..10 {
        cx.settle();
        assert!(cx.hidden("welcome-splash"));
        assert!(cx.read(|cx| shell.read(cx).welcome_screen().is_none()));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(
        route(&shell, cx),
        Route::Workspace { id: at, page: WorkspacePage::Chat { .. } } if at == id
    ));
    close(cx);

    // ── "an unknown workspace id goes to the active workspace, starting no
    // session on the way" (:80-98)
    let stale = "wks_000000000000";
    assert_ne!(stale, id);
    let watched = Arc::new(Watched {
        live: w.data.clone(),
        calls: Mutex::default(),
    });
    let data: Arc<dyn ShellData> = watched.clone();
    let (shell, cx) = page(&mut app, &w, data, "redirects-5.json");
    wait_for_rail(&shell, cx, 2);
    let before = wait_for_bound_session(&shell, cx, &id, None);
    let sessions_before = session_manager().list().len();
    // :92-95
    let step = cx
        .read(|cx| claudius_app::route::resolve_step(&format!("/{stale}"), shell.read(cx).state()));
    assert_eq!(step, Resolution::Redirect("/".into()));
    goto(&shell, cx, &format!("/{stale}"));
    cx.wait_until_real("the active workspace's chat", LIMIT, |cx| {
        matches!(
            route(&shell, cx),
            Route::Workspace { id: at, page: WorkspacePage::Chat { .. } } if at == id
        )
    });
    // :96: the composer is there.
    cx.wait_until_real("prompt-input", LIMIT, |cx| cx.drawn("prompt-input"));
    // :97: nothing was asked for the stale id: no chat mounted on it, no
    // session made for it, and the engine has the sessions it had.
    std::thread::sleep(Duration::from_millis(300));
    cx.settle();
    assert_eq!(watched.calls_for(stale), Vec::<&str>::new());
    assert!(watched.calls_for(&id).contains(&"chat"));
    assert_eq!(session_manager().list().len(), sessions_before);
    let bound = cx.read(|cx| {
        let s = shell.read(cx).state();
        s.strip(&id).and_then(|s| s.bound().map(str::to_owned))
    });
    assert_eq!(
        bound.as_deref(),
        Some(&*before),
        "the chat kept its session"
    );
    close(cx);
    w.shutdown();
}
