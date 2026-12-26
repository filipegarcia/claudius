//! What the flow ports share (U21f): a Playwright page as a shell in a test
//! window, the spec helpers every chat spec repeats (`mockChatBackend`'s
//! five routes, `fill`, the bound session), and the transcript's scroll
//! geometry. `#[path]`-included after `canned` and `world`.
#![allow(dead_code)] // each includer uses a different part

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::types::Role;
use claudius_core::session_manager::session_manager;
use claudius_gpui_theme::ThemeName;
use claudius_settings::{Scope as SettingsScope, SettingsData, TransportSettingsData};
use claudius_transport::{CookieJar, Request};
use claudius_ui_driver::{Drive as _, Name, Role as A11yRole};
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use serde_json::{Value, json};

use crate::canned::{CannedShellData, CannedTransport, Reply};
use crate::world::World;

/// A wait's limit: the specs' own timeouts are 5 to 30 s.
pub const LIMIT: Duration = Duration::from_secs(30);

/// Playwright's viewport (playwright.config.ts): 1280 x 800.
pub const VIEWPORT: (f32, f32) = (1280., 800.);

/// A page: the shell in a test window of the viewport's size over `data`,
/// with the store file `store` (a browser context's `localStorage`: a new
/// name is a fresh context, the same name a reload).
pub fn page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    data: Arc<dyn ShellData>,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let store = LocalStore::open(w.root.path().join(store));
    let (shell, cx) =
        claudius_ui_driver::window(app, size(px(VIEWPORT.0), px(VIEWPORT.1)), |window, cx| {
            Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
        });
    cx.settle();
    (shell, cx)
}

/// A page whose chat and strip are on the canned transport `t`.
pub fn canned_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    t: &CannedTransport,
    store: &str,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(CannedShellData::new(w.data.clone(), t.clone()));
    page(app, w, data, store)
}

/// Closes the page's window (its chat unmounts, its stream closes).
pub fn close(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

/// `page.goto(url)` on an open page: the URL goes through the redirect
/// rules, as the front door's.
pub fn goto(shell: &Entity<Shell>, cx: &mut VisualTestContext, url: &str) {
    shell.update(cx, |s, cx| s.open_url(url, cx));
    cx.settle();
}

/// A request on the engine, as `page.request` sends it from workspace `ws`'s
/// page.
pub fn api(w: &World, ws: &str, req: Request) -> (u16, Value) {
    let t = w.data.page(ws);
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

/// `request.put("/api/sessions/open-tabs", {tabs: [], activeId: null, pinned:
/// []})`: the next page starts with no tab to restore.
pub fn clear_open_tabs(w: &World, ws: &str) {
    let (status, _) = api(
        w,
        ws,
        Request::new("PUT", "/api/sessions/open-tabs")
            .json(r#"{"tabs":[],"activeId":null,"pinned":[]}"#),
    );
    assert_eq!(status, 200);
}

/// The session the page is bound to (`waitForBoundSession`): the one the
/// page's URL names (`?session=<id>`), which the chat writes once it is
/// bound. A page that restored its tab (U23) rests on the session without a
/// URL of its own: the strip's bound tab names it.
pub fn bound_session(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    ws: &str,
) -> Option<String> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let in_url = match s.state().route() {
            Route::Workspace {
                page: WorkspacePage::Chat { session },
                ..
            } => session.clone(),
            _ => None,
        };
        let resting = s.live_chat().and_then(|c| c.resting()).map(|r| r.session);
        let bound = s.state().strip(ws)?.bound().map(str::to_owned)?;
        (in_url.as_ref() == Some(&bound) || resting.as_ref() == Some(&bound)).then_some(bound)
    })
}

/// `^[0-9a-f-]{36}$`.
pub fn looks_like_a_uuid(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `waitForBoundSession(page, {not})`: the bound session, once it isn't
/// `not`. `^[0-9a-f-]{36}$`, as the specs check.
pub fn wait_for_bound_session(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    ws: &str,
    not: Option<&str>,
) -> String {
    let id = cx.wait_until_real("the bound session", LIMIT, |cx| {
        bound_session(shell, cx, ws).filter(|id| Some(id.as_str()) != not)
    });
    assert!(looks_like_a_uuid(&id), "{id}");
    id
}

/// `POST /api/sessions/<id>/dev-broadcast` with `{event}`: the route is
/// `Session::broadcast` behind the dev gate (claudius-server `sessions.rs`
/// `dev_broadcast`), and the in-process engine keeps the dev routes off, so
/// the port calls the session's `broadcast` itself.
pub fn dev_broadcast(session_id: &str, event: Value) {
    let s = session_manager()
        .get(session_id)
        .unwrap_or_else(|| panic!("dev-broadcast should succeed for {session_id}"));
    s.broadcast(event);
}

/// `Date.now()`.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// The chat specs' own `mockChatBackend(page, events)`: the session POST
/// answers `session_id`, its stream is `events` as written (no trailing
/// `ready`, unlike `helpers/mock-chat.ts`), and open-tabs, pending-prompts
/// and limits answer empty.
pub fn spec_backend(t: &CannedTransport, session_id: &str, events: Vec<Value>) {
    let id = session_id.to_owned();
    t.route("**/api/sessions", move |r| {
        (r.method == "POST").then(|| Reply::json(serde_json::json!({ "id": id }).to_string()))
    });
    t.route(
        &format!("**/api/sessions/{session_id}/stream*"),
        move |_| Some(Reply::sse(&events)),
    );
    side_routes(t, session_id);
}

/// The three side endpoints every chat spec mocks the same way.
pub fn side_routes(t: &CannedTransport, session_id: &str) {
    t.route("**/api/sessions/open-tabs", |_| {
        Some(Reply::json(r#"{"activeId":null,"tabs":[]}"#))
    });
    t.route(
        &format!("**/api/sessions/{session_id}/pending-prompts"),
        |_| Some(Reply::json(r#"{"asks":[],"permissions":[]}"#)),
    );
    t.route("**/api/limits*", |_| {
        Some(Reply::json(
            r#"{"limits":{"sessionUsd":0,"projectDailyUsd":0}}"#,
        ))
    });
}

/// `expect(composer).toBeEnabled()`: `prompt-input` drawn and enabled (the
/// chat is ready and the box bound to its session).
pub fn open_composer(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.wait_until_real("the composer, enabled", LIMIT, |cx| {
        cx.drawn("prompt-input")
            && cx.read(|cx| {
                shell.read(cx).composer().is_some_and(|c| {
                    let v = c.read(cx);
                    v.model().session_id().is_some() && !v.model().input_disabled(v.session())
                })
            })
    });
}

/// `locator.fill(text)` on the composer.
pub fn fill(cx: &mut VisualTestContext, text: &str) {
    cx.fill("prompt-input", text);
}

/// `expect(composer).toHaveValue(..)`'s value.
pub fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).model().value().to_owned()
    })
}

/// The live chat's bound session, once it is ready (the TS writes it into
/// the URL as `?session=`).
pub fn ready_session(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let st = shell.read(cx).live_chat()?.state();
        st.session_id
            .clone()
            .filter(|id| st.ready && !id.is_empty())
    })
}

/// How many of the chat's messages have `text` in a block
/// (`page.getByText(text)`'s count, on the model; the transcript is checked
/// as drawn by its selector).
pub fn messages_saying(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) -> usize {
    cx.read(|cx| {
        shell.read(cx).live_chat().map_or(0, |c| {
            c.state()
                .messages
                .iter()
                .filter(|m| format!("{:?}", m.blocks).contains(text))
                .count()
        })
    })
}

/// The role of the chat's message `uuid`, if it has it
/// (`[data-message-uuid="<uuid>"]` attached): its own uuid, or one folded
/// into it.
pub fn message_role(shell: &Entity<Shell>, cx: &mut VisualTestContext, uuid: &str) -> Option<Role> {
    cx.read(|cx| {
        let chat = shell.read(cx).live_chat()?;
        let st = chat.state();
        st.messages
            .iter()
            .find(|m| {
                m.uuid == uuid
                    || m.folded_sdk_uuids
                        .as_ref()
                        .is_some_and(|f| f.contains(uuid))
            })
            .map(|m| m.role)
    })
}

/// The shown transcript's rows, by key (`m:<uuid>` a message's row,
/// `s:<uuid>` a system row), in the order they are drawn.
pub fn row_keys(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let Some(view) = s.chat_tab().and_then(|t| s.chat_view(&t)) else {
            return Vec::new();
        };
        let rows = &view.read(cx).transcript().rows;
        rows.iter().map(|r| r.key()).collect()
    })
}

/// The transcript's scroll geometry, as the specs' `scrollMetrics` reads
/// the MessageList's scroll container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub scroll_top: f32,
    pub dist_from_bottom: f32,
    pub scroll_height: f32,
    pub client_height: f32,
}

pub fn scroll_metrics(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Metrics> {
    cx.read(|cx| {
        let s = shell.read(cx);
        let view = s.chat_view(&s.chat_tab()?)?;
        let list = view.read(cx).list_state().clone();
        let max = f32::from(list.max_offset_for_scrollbar().y);
        let top = -f32::from(list.scroll_px_offset_for_scrollbar().y);
        let client = f32::from(list.viewport_bounds().size.height);
        Some(Metrics {
            scroll_top: top,
            dist_from_bottom: max - top,
            scroll_height: max + client,
            client_height: client,
        })
    })
}

/// A wheel scroll over the transcript, as a reader scrolls: positive `dy`
/// toward the top.
pub fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let b = cx.bounds("transcript");
    cx.simulate_event(ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.settle();
}

/// `readUserSettings(page)`: `GET /api/settings?scope=user`'s `settings`.
pub fn user_settings(w: &World) -> Value {
    let ws = w.workspaces[0].id.clone();
    let (status, body) = api(w, &ws, Request::get("/api/settings?scope=user"));
    assert_eq!(status, 200, "{body}");
    body["settings"].clone()
}

/// The user settings file, as it is on disk (`{}` before the first save).
pub fn user_settings_file() -> Value {
    let path = claudius_core::settings::path_for(claudius_core::settings::Scope::User, "");
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap(),
        Err(_) => json!({}),
    }
}

/// Scrolls the shell's page scroller (`screen`) until the bounds returned by
/// `target` have their vertical midpoint inside the viewport.
fn reveal_bounds(
    cx: &mut VisualTestContext,
    what: &str,
    mut target: impl FnMut(&mut VisualTestContext) -> gpui::Bounds<gpui::Pixels>,
) {
    let height = |cx: &mut VisualTestContext| {
        f32::from(cx.update(|window, _| window.viewport_size().height))
    };
    assert_eq!(height(cx), VIEWPORT.1, "the window keeps the spec's size");
    let mut last = f32::NAN;
    for _ in 0..20 {
        let y = f32::from(target(cx).center().y);
        let screen = cx.bounds("screen");
        let (lo, hi) = (
            f32::from(screen.top()) + 10.,
            f32::from(screen.bottom()) - 50.,
        );
        if y >= lo && y <= hi {
            return;
        }
        assert!(
            y != last,
            "a wheel over the page doesn't move {what} (its middle stays at y = {y})"
        );
        last = y;
        cx.simulate_event(ScrollEvent {
            position: point(px(VIEWPORT.0 / 2.), px(VIEWPORT.1 / 2.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(VIEWPORT.1 / 2. - y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.settle();
    }
    panic!("{what} never scrolled into view");
}

/// Playwright scrolls an element into view before it acts on it: wheels the
/// page until `selector`'s middle is inside the shell's page scroller
/// (`screen`). The window keeps the spec's size; a page the wheel doesn't
/// move fails here (U21g2: the Settings page didn't scroll in the shell).
pub fn reveal(cx: &mut VisualTestContext, selector: &str) {
    reveal_bounds(cx, selector, |cx| cx.bounds(selector));
}

/// A click on `selector`, scrolled into view first.
pub fn click_at(cx: &mut VisualTestContext, selector: &str) {
    reveal(cx, selector);
    cx.click(selector);
}

/// `locator.fill(text)` on the field drawn as `selector`, scrolled into view
/// first.
pub fn fill_field(cx: &mut VisualTestContext, selector: &str, text: &str) {
    reveal(cx, selector);
    cx.fill(selector, text);
}

/// Scrolls the element matching `(role, name)` into view in `screen`.
pub fn reveal_role<'a>(cx: &mut VisualTestContext, role: A11yRole, name: impl Into<Name<'a>>) {
    let name = name.into();
    let what = format!("Role::{role:?} named {name}");
    reveal_bounds(cx, &what, |cx| cx.role_bounds(role, name));
}

/// `getByRole(role, { name }).click()`, scrolled into view first.
pub fn click_role_at<'a>(cx: &mut VisualTestContext, role: A11yRole, name: impl Into<Name<'a>>) {
    let name = name.into();
    reveal_role(cx, role, name);
    cx.click_role(role, name);
}

/// Scrolls the element labeled `name` into view in `screen`.
pub fn reveal_label<'a>(cx: &mut VisualTestContext, name: impl Into<Name<'a>>) {
    let name = name.into();
    let what = format!("label {name}");
    reveal_bounds(cx, &what, |cx| cx.label_bounds(name));
}

/// `getByLabel(name).fill(text)`, scrolled into view first.
pub fn fill_label_at<'a>(cx: &mut VisualTestContext, name: impl Into<Name<'a>>, text: &str) {
    let name = name.into();
    reveal_label(cx, name);
    cx.fill_label(name, text);
}

/// `page.goto("/settings")` on an open page: wires the Settings page over
/// the engine as `main.rs` does, navigates to it, and waits for the user
/// settings to load.
pub fn goto_settings(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    w: &World,
) -> Entity<SettingsScreen> {
    let engine = w.backend.transport(Arc::new(CookieJar::new()));
    goto_settings_over(shell, cx, w, engine)
}

/// [`goto_settings`] with the page's settings reads and saves sent to
/// `transport` (a spec's mocked page: a `CannedTransport` whose fallback
/// is the engine).
pub fn goto_settings_over(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    w: &World,
    transport: Arc<dyn claudius_transport::Transport>,
) -> Entity<SettingsScreen> {
    let data: Arc<dyn SettingsData> =
        Arc::new(TransportSettingsData::new(transport, w.backend.handle()));
    let launch = w.root.path().display().to_string();
    shell.update(cx, |s, cx| s.set_settings_data(data, launch, cx));
    cx.wait_until_real("the workspace", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
    });
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().unwrap());
    // The page's default scope is the user's file; it has read it.
    cx.wait_until_real("the user settings", LIMIT, |cx| {
        cx.read(|cx| {
            let s = screen.read(cx);
            s.active_scope() == SettingsScope::User && s.saved(SettingsScope::User).is_some()
        })
    });
    screen
}

/// `page.goto("/settings")`: a page over the store file `store` (the same
/// name again is a reload) with the Settings page over the engine, as
/// `main.rs` wires it.
pub fn settings_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    store: &str,
) -> (
    Entity<Shell>,
    &'a mut VisualTestContext,
    Entity<SettingsScreen>,
) {
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(app, w, data, store);
    let screen = goto_settings(&shell, cx, w);
    (shell, cx, screen)
}

/// `getByLabel("Search settings").fill(text)`.
pub fn search_settings(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext, text: &str) {
    fill_label_at(cx, "Search settings", text);
    assert_eq!(cx.read(|cx| screen.read(cx).query().to_owned()), text);
}

/// The user scope's draft on the Settings page (what its controls show):
/// the edited copy, or the file as read.
pub fn user_draft(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) -> Value {
    cx.read(|cx| {
        let s = screen.read(cx);
        s.draft(SettingsScope::User)
            .or(s.saved(SettingsScope::User))
            .cloned()
            .unwrap_or(Value::Null)
    })
}

/// `getByRole("button", {name: /^Save$/}).click()`, enabled first.
pub fn save_settings(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) {
    assert!(cx.read(|cx| screen.read(cx).can_save()), "Save is enabled");
    click_role_at(cx, A11yRole::Button, "Save");
}
