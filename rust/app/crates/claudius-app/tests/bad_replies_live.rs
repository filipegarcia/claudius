//! GF353, GF355 and GF362 in the shell, over a server that fails (a stub on
//! 127.0.0.1, as `CLAUDIUS_APP_REMOTE` reaches one): a workspace list that
//! can't be read shows `RedirectError`'s text, asks again on the next page
//! and on the window's focus, and shows the workspaces once a read lands;
//! with none known, Settings asks for the user's file alone; and a strip
//! whose read failed is never saved over the stored one, which comes back,
//! with the tab opened meanwhile, once a read lands. GF351: the bytes the
//! app sends to save a workspace whose letter is half an emoji (the engine
//! mends a stand-in on its way to disk, so `odd_replies_live` can't tell).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::engine::Backend;
use claudius_app::live::TransportShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_settings::{Scope, TransportSettingsData};
use claudius_transport::CookieJar;
use claudius_workspace_page::TransportWorkspacePageData;
use claudius_workspace_page::page::Field;
use claudius_workspaces_ui::TransportWorkspacesData;
use gpui::{
    Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const LIMIT: Duration = Duration::from_secs(30);
const WS: &str = "wks_0123456789ab";
const ONE: &str = "/api/workspaces/wks_0123456789ab";
const TABS: &str = "/api/sessions/open-tabs";

/// What the stub answers, and what it was asked.
#[derive(Default)]
struct Stub {
    workspaces: Mutex<(u16, String)>,
    tabs: Mutex<(u16, String)>,
    seen: Mutex<Vec<(String, String, String)>>,
    /// Reads of [`HELD`] wait while this is set; those waiting, by path.
    hold: AtomicBool,
    waiting: Mutex<Vec<String>>,
}

/// What every return to the window reads.
const HELD: [&str; 3] = ["/api/workspaces", "/api/customizations", "/api/settings"];

impl Stub {
    /// `method url body` of each request whose path starts with `path`.
    fn asked(&self, method: &str, path: &str) -> Vec<(String, String)> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|(m, u, _)| m == method && u.starts_with(path))
            .map(|(_, u, b)| (u.clone(), b.clone()))
            .collect()
    }

    fn answer(&self, method: &str, url: &str) -> (u16, String) {
        let path = url.split('?').next().unwrap();
        match (method, path) {
            ("GET", "/api/workspaces") => self.workspaces.lock().unwrap().clone(),
            ("GET", TABS) => self.tabs.lock().unwrap().clone(),
            ("GET" | "PATCH", ONE) => (200, odd_workspace()),
            ("PUT", TABS) => (200, r#"{"ok":true}"#.into()),
            ("POST", "/api/sessions") => (200, r#"{"id":"new-one"}"#.into()),
            ("GET", "/api/sessions") => (200, "[]".into()),
            ("GET", "/api/settings") => (200, r#"{"scope":"user","settings":{}}"#.into()),
            _ => (404, r#"{"error":"not found"}"#.into()),
        }
    }

    fn serve(self: &Arc<Self>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let stub = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let stub = stub.clone();
                std::thread::spawn(move || stub.one(stream));
            }
        });
        origin
    }

    /// Waits while the reads are held; `None` once the app hung up.
    fn wait_held(&self, stream: &TcpStream, path: String) -> Option<()> {
        self.waiting.lock().unwrap().push(path.clone());
        stream
            .set_read_timeout(Some(Duration::from_millis(10)))
            .ok()?;
        let mut gone = false;
        while !gone && self.hold.load(Ordering::SeqCst) {
            gone = matches!(stream.peek(&mut [0]), Ok(0));
        }
        let mut waiting = self.waiting.lock().unwrap();
        let at = waiting.iter().position(|p| *p == path)?;
        waiting.remove(at);
        (!gone).then_some(())
    }

    /// One request per connection.
    fn one(&self, stream: TcpStream) -> Option<()> {
        let mut input = BufReader::new(stream.try_clone().ok()?);
        let mut line = String::new();
        input.read_line(&mut line).ok()?;
        let mut head = line.split_whitespace();
        let (method, url) = (head.next()?.to_owned(), head.next()?.to_owned());
        let mut length = 0;
        loop {
            let mut h = String::new();
            input.read_line(&mut h).ok()?;
            let h = h.trim().to_ascii_lowercase();
            if h.is_empty() {
                break;
            }
            if let Some(n) = h.strip_prefix("content-length:") {
                length = n.trim().parse().ok()?;
            }
        }
        let mut body = vec![0; length];
        input.read_exact(&mut body).ok()?;
        let body = String::from_utf8(body).ok()?;
        self.seen
            .lock()
            .unwrap()
            .push((method.clone(), url.clone(), body));
        let (status, body) = self.answer(&method, &url);
        let path = url.split('?').next()?.to_owned();
        if method == "GET" && HELD.contains(&path.as_str()) {
            self.wait_held(&stream, path)?;
        }
        let mut out = stream;
        write!(
            out,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .ok()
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

fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The user leaves the window and comes back.
fn refocus(cx: &mut VisualTestContext) {
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    settle(cx);
}

fn good_list() -> (u16, String) {
    let list = json!({
        "workspaces": [{"id": WS, "name": "Alpha", "rootPath": "/tmp/alpha",
            "icon": {"kind": "letter", "letter": "A", "color": "#d97757"},
            "createdAt": 1, "updatedAt": 1}],
        "activeId": WS,
    });
    (200, list.to_string())
}

/// A workspace the web version made from the name "\u{1f680} Rocket".
fn odd_workspace() -> String {
    format!(
        r##"{{"id":"{WS}","name":"\ud83d\ude80 Rocket","rootPath":"/tmp/rocket","icon":{{"kind":"letter","letter":"\ud83d","color":"#d97757"}},"createdAt":1,"updatedAt":1}}"##
    )
}

/// The shell over `stub`, with the live Settings and workspace pages as
/// `main.rs` wires them.
fn shell(app: &mut TestAppContext, stub: &Arc<Stub>) -> (Entity<Shell>, VisualTestContext) {
    let backend = Arc::new(Backend::remote(&stub.serve()).unwrap());
    let settings = Arc::new(TransportSettingsData::new(
        backend.transport(Arc::new(CookieJar::new())),
        backend.handle(),
    ));
    let workspaces = Arc::new(TransportWorkspacesData::new(
        backend.transport(Arc::new(CookieJar::new())),
        backend.handle(),
    ));
    let page = Arc::new(TransportWorkspacePageData::new(
        backend.transport(Arc::new(CookieJar::new())),
        backend.handle(),
    ));
    let data: Arc<dyn ShellData> = Arc::new(TransportShellData::new(backend));
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    let mut cx = cx.clone();
    shell.update(&mut cx, |s, cx| {
        s.set_settings_data(settings, String::new(), cx);
        s.set_workspaces_data(workspaces, cx);
        s.set_workspace_page_data(page, cx);
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    (shell, cx)
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The message on screen (its text is the state's).
fn load_error(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> Option<String> {
    cx.debug_bounds("workspace-redirect-error")?;
    cx.read(|cx| {
        let s = shell.read(cx).state();
        s.workspaces_never_read().map(str::to_owned)
    })
}

fn listed(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> usize {
    cx.read(|cx| shell.read(cx).state().workspaces().len())
}

#[test]
fn an_unreadable_list_shows_the_error_until_a_read_lands() {
    let html = "<html>Bad gateway</html>";
    let cases = [
        ((500, r#"{"error":"boom"}"#), "HTTP 500"),
        ((200, ""), "Unexpected end of JSON input"),
        (
            (200, html),
            "Unexpected token '<', \"<html>Bad \"... is not valid JSON",
        ),
    ];
    for (i, ((status, body), message)) in cases.into_iter().enumerate() {
        let stub = Arc::new(Stub::default());
        *stub.workspaces.lock().unwrap() = (status, body.to_owned());
        *stub.tabs.lock().unwrap() = (200, r#"{"tabs":[],"activeId":null}"#.into());
        let mut app = app();
        let (shell, mut cx) = shell(&mut app, &stub);
        let cx = &mut cx;
        let shown = wait(cx, "the error", |cx| load_error(cx, &shell));
        assert_eq!(shown, message);
        assert!(cx.debug_bounds("placeholder").is_none());

        // With no workspace known, Settings reads the user's file alone.
        let asked = || stub.asked("GET", "/api/workspaces").len();
        let before = asked();
        shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
        wait(cx, "a read for the new page", |_| {
            (asked() > before).then_some(())
        });
        let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().unwrap());
        wait(cx, "the user's settings", |cx| {
            cx.read(|cx| screen.read(cx).saved(Scope::User).cloned())
        });
        screen.update(cx, |s, cx| {
            for scope in [Scope::Project, Scope::Local] {
                assert!(!s.scope_available(scope));
                s.show_scope(scope, cx);
                s.save_setting(scope, "model", json!("opus"), cx);
            }
        });
        settle(cx);
        for (url, _) in stub.asked("GET", "/api/settings") {
            assert_eq!(url, "/api/settings?scope=user&cwd=");
        }
        assert_eq!(stub.asked("PUT", "/api/settings"), []);

        // A good read, on the window's focus or the next page.
        *stub.workspaces.lock().unwrap() = good_list();
        if i == 0 {
            shell.update(cx, |s, cx| s.navigate(Route::Welcome, cx));
        } else {
            refocus(cx);
        }
        wait(cx, "the workspaces", |cx| {
            (listed(cx, &shell) == 1).then_some(())
        });
        settle(cx);
        assert!(cx.debug_bounds("workspace-redirect-error").is_none());
        assert!(cx.debug_bounds("ws-0").is_some());
        let route = cx.read(|cx| shell.read(cx).state().route().clone());
        if i == 0 {
            assert_eq!(route.workspace(), Some(WS), "{route:?}");
        } else {
            assert_eq!(route, Route::Settings, "the user stays on their page");
        }
    }
}

/// GF648: a return to the window replaces the last one's reads.
#[test]
fn ten_returns_leave_one_read_of_each_and_the_last_list_counts() {
    let stub = Arc::new(Stub::default());
    *stub.workspaces.lock().unwrap() = good_list();
    *stub.tabs.lock().unwrap() = (200, r#"{"tabs":[],"activeId":null}"#.into());
    let mut app = app();
    let (shell, mut cx) = shell(&mut app, &stub);
    let cx = &mut cx;
    wait(cx, "the workspaces", |cx| {
        (listed(cx, &shell) == 1).then_some(())
    });
    let backend = Backend::remote(&stub.serve()).unwrap();
    let settings = Arc::new(TransportSettingsData::new(
        backend.transport(Arc::new(CookieJar::new())),
        backend.handle(),
    ));
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(None, Some(settings), String::new(), cx);
    });
    wait(cx, "the first reads", |_| {
        stub.waiting.lock().unwrap().is_empty().then_some(())
    });

    stub.hold.store(true, Ordering::SeqCst);
    let asked = stub.asked("GET", "/api/workspaces").len();
    for i in 0..10 {
        let (status, list) = good_list();
        let list = list.replace("Alpha", &format!("Return {i}"));
        *stub.workspaces.lock().unwrap() = (status, list);
        refocus(cx);
        wait(cx, "the return's list", |_| {
            (stub.asked("GET", "/api/workspaces").len() > asked + i).then_some(())
        });
    }
    wait(cx, "one read of each", |_| {
        let waiting = stub.waiting.lock().unwrap();
        HELD.iter()
            .all(|p| waiting.iter().filter(|w| w == p).count() == 1)
            .then_some(())
    });
    stub.hold.store(false, Ordering::SeqCst);
    wait(cx, "the last list", |cx| {
        let name = cx.read(|cx| shell.read(cx).state().workspaces()[0].name.clone());
        (name == "Return 9").then_some(())
    });
}

#[test]
fn a_strip_that_failed_to_load_is_never_saved_empty() {
    let half = r#"{"tabs":["kept-1","kept-2"],"activeId":"kept-1","pinned":["kept-2"],"labelMaxWidth":1e400,"titles":{"kept-1":"\ud83d half"}}"#;
    // Not JSON, a server error, and a 200 without the tabs.
    for bad in [(200, "{"), (500, r#"{"error":"boom"}"#), (200, "{}")] {
        let stub = Arc::new(Stub::default());
        *stub.workspaces.lock().unwrap() = good_list();
        *stub.tabs.lock().unwrap() = (bad.0, bad.1.to_owned());
        let mut app = app();
        let (shell, mut cx) = shell(&mut app, &stub);
        let cx = &mut cx;
        let tabs = |cx: &mut VisualTestContext| -> Vec<String> {
            cx.read(|cx| {
                let strip = shell.read(cx).state().strip(WS)?;
                Some(strip.tabs().to_vec())
            })
            .unwrap_or_default()
        };
        // The chat boots a session of its own, whose tab would be saved.
        wait(cx, "the new session's tab", |cx| {
            (tabs(cx) == ["new-one"]).then_some(())
        });
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(500) {
            settle(cx);
        }
        assert_eq!(stub.asked("PUT", TABS), [], "saved over the stored strip");

        // Half an emoji and a number past f64 are a good read.
        *stub.tabs.lock().unwrap() = (200, half.to_owned());
        refocus(cx);
        wait(cx, "the stored tabs", |cx| {
            (tabs(cx) == ["kept-2", "kept-1", "new-one"]).then_some(())
        });
        let put = wait(cx, "the save", |_| stub.asked("PUT", TABS).pop());
        let put: Value = serde_json::from_str(&put.1).unwrap();
        assert_eq!(put["tabs"], json!(["kept-2", "kept-1", "new-one"]));
        assert_eq!(put["pinned"], json!(["kept-2"]));
    }
}

fn press(cx: &mut VisualTestContext, selector: &'static str, button: MouseButton) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_mouse_down(b.center(), button, Modifiers::none());
    cx.simulate_mouse_up(b.center(), button, Modifiers::none());
    settle(cx);
}

/// The body of the `n`th save, its letter spelled as a browser spells it.
fn saved_letter(cx: &mut VisualTestContext, stub: &Stub, n: usize) -> String {
    let body = wait(cx, "the save", |_| {
        stub.asked("PATCH", ONE).get(n).map(|(_, b)| b.clone())
    });
    assert!(body.contains(r#""letter":"\ud83d""#), "{n}: {body}");
    body
}

#[test]
fn a_letter_that_is_half_an_emoji_is_sent_as_it_was() {
    let stub = Arc::new(Stub::default());
    let list = format!(
        r#"{{"workspaces":[{}],"activeId":"{WS}"}}"#,
        odd_workspace()
    );
    *stub.workspaces.lock().unwrap() = (200, list);
    *stub.tabs.lock().unwrap() = (200, r#"{"tabs":[],"activeId":null}"#.into());
    let mut app = app();
    let (shell, mut cx) = shell(&mut app, &stub);
    let cx = &mut cx;
    wait(cx, "the workspace", |cx| cx.debug_bounds("ws-0"));

    // A color from the rail's menu.
    press(cx, "ws-0", MouseButton::Right);
    press(cx, "ws-menu-color-2e9d8f", MouseButton::Left);
    assert!(saved_letter(cx, &stub, 0).contains("#2e9d8f"));

    // Another field, on the workspace's page.
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(WS, WorkspacePage::Workspace), cx)
    });
    let form = wait(cx, "the workspace page", |cx| {
        let f = cx.read(|cx| shell.read(cx).workspace_screen())?;
        cx.debug_bounds("workspace-save").map(|_| f)
    });
    cx.update(|window, cx| {
        form.update(cx, |s, cx| {
            s.type_into(Field::Name, "Rocket two", window, cx)
        })
    });
    settle(cx);
    press(cx, "workspace-save", MouseButton::Left);
    assert!(saved_letter(cx, &stub, 1).contains("Rocket two"));
}
