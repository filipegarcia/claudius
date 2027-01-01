//! GF351, GF352 and GF362 in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI), with what the web version
//! leaves on disk: a workspace whose letter is half an emoji, one without a
//! `createdAt` and one without a name are all listed, and saving the first
//! from the rail's menu and from its page keeps the letter in
//! `workspaces.json`; a restored tab and the session page show every row of
//! a transcript that holds a message nested 200 levels deep; and a process
//! started in `/` leaves it, so no route falls back to it. macOS (the
//! CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::{OpenTabsPut, ShellData, Workspace};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::live::TransportSessionsData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_core::{js_string, paths, trusted_cwd};
use claudius_gpui_theme::ThemeName;
use claudius_transport::{CookieJar, Request};
use claudius_workspace_page::TransportWorkspacePageData;
use claudius_workspace_page::page::Field;
use claudius_workspaces_ui::TransportWorkspacesData;
use futures::executor::block_on;
use gpui::{Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use sessions_seed::project_dir;
use world::{World, world_with};

const LIMIT: Duration = Duration::from_secs(30);
const SESSION: &str = "d35d0000-0000-4000-8000-00000000000d";
/// What `"🚀 Rocket".match(/\S/)[0]` is: the first half of the emoji.
const HALF: u16 = 0xD83D;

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

fn press(cx: &mut VisualTestContext, selector: &'static str, button: MouseButton) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_mouse_down(b.center(), button, Modifiers::none());
    cx.simulate_mouse_up(b.center(), button, Modifiers::none());
    settle(cx);
}

fn store_file() -> std::path::PathBuf {
    paths::claudius_root().join("workspaces.json")
}

/// The stored entry `id`, half an emoji as its stand-in.
fn stored(id: &str) -> Value {
    let text = std::fs::read_to_string(store_file()).unwrap();
    let v = js_string::parse(&text).unwrap();
    let rows = v["workspaces"].as_array().unwrap();
    rows.iter().find(|w| w["id"] == id).unwrap().clone()
}

/// The file still spells the letter as the web version wrote it.
fn letter_is_whole(id: &str) {
    let text = std::fs::read_to_string(store_file()).unwrap();
    assert!(
        text.to_lowercase().contains("\\ud83d\""),
        "the letter's escape is gone: {text}"
    );
    assert!(!text.contains('\u{fffd}'), "{text}");
    assert!(
        !text.chars().any(|c| js_string::lone_unit(c).is_some()),
        "a stand-in was written: {text}"
    );
    assert_eq!(
        stored(id)["icon"]["letter"],
        json!(js_string::lone(HALF).to_string())
    );
}

/// The store as the web version leaves it: `a`'s letter is half an emoji,
/// `b` has a `null` `createdAt`, `c` has no name.
fn make_odd(a: &str, b: &str, c: &str) {
    let text = std::fs::read_to_string(store_file()).unwrap();
    let mut v = js_string::parse(&text).unwrap();
    for w in v["workspaces"].as_array_mut().unwrap() {
        let id = w["id"].as_str().unwrap().to_owned();
        let w = w.as_object_mut().unwrap();
        if id == a {
            w.insert("name".into(), json!("\u{1f680} Rocket"));
            w["icon"] = json!({
                "kind": "letter",
                "letter": js_string::lone(HALF).to_string(),
                "color": "#d97757",
            });
        } else if id == b {
            w.insert("createdAt".into(), Value::Null);
        } else if id == c {
            w.shift_remove("name");
        }
    }
    std::fs::write(store_file(), js_string::stringify_pretty(&v)).unwrap();
}

/// Four rows, the second an answer whose tool input nests 200 levels.
fn seed_deep(ws: &Workspace) {
    let deep = (0..200).fold(json!("core"), |v, _| json!([v]));
    let rows = [
        ("user", json!({"role": "user", "content": "first"})),
        (
            "assistant",
            json!({"id": "msg_1", "type": "message", "role": "assistant", "model": "claude-fake",
                "content": [{"type": "text", "text": "deep"},
                    {"type": "tool_use", "id": "toolu_1", "name": "Deep", "input": {"v": deep}}]}),
        ),
        ("user", json!({"role": "user", "content": "second"})),
        (
            "assistant",
            json!({"id": "msg_3", "type": "message", "role": "assistant", "model": "claude-fake",
                "content": [{"type": "text", "text": "last"}]}),
        ),
    ];
    let mut text = String::new();
    let mut parent = Value::Null;
    for (i, (kind, message)) in rows.into_iter().enumerate() {
        let id = format!("0000000d-5e55-4000-8000-{i:012x}");
        let line = json!({
            "parentUuid": parent, "isSidechain": false, "userType": "external",
            "cwd": ws.root_path, "sessionId": SESSION, "version": "2.1.0", "type": kind,
            "message": message, "uuid": id, "timestamp": "2026-12-30T10:00:00.000Z",
        });
        text.push_str(&format!("{line}\n"));
        parent = json!(id);
    }
    let dir = project_dir(&ws.root_path);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{SESSION}.jsonl")), text).unwrap();
}

/// Started in `/`, as Finder starts an app: what a request without a cwd
/// falls back to isn't there.
fn nothing_under_the_root(w: &World) {
    std::env::set_current_dir("/").unwrap();
    claudius_app::engine::leave_filesystem_root().unwrap();
    let cwd = std::env::current_dir().unwrap();
    let home = w.root.path().canonicalize().unwrap();
    assert!(cwd.starts_with(&home), "{cwd:?}");
    // Somewhere else already: it stays.
    claudius_app::engine::leave_filesystem_root().unwrap();
    assert_eq!(std::env::current_dir().unwrap(), cwd);

    let default = trusted_cwd::resolve_trusted_cwd(None).unwrap();
    assert_eq!(Path::new(&default), cwd);
    let t = w.data.front().clone();
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(Request::get("/api/settings/full")).await })
        .unwrap();
    for scope in res.read_json().unwrap()["scopes"].as_array().unwrap() {
        let path = scope["path"].as_str().unwrap();
        assert!(!path.starts_with("/.claude"), "{path}");
    }
}

#[test]
fn odd_workspaces_and_deep_messages_show_and_save_whole() {
    let fake = test_bins::fake_claude();
    let w = world_with(fake, &["Rocket", "Beta", "Gamma"], true);
    nothing_under_the_root(&w);
    let [a, b, c] = [0, 1, 2].map(|i| w.workspaces[i].clone());
    make_odd(&a.id, &b.id, &c.id);
    letter_is_whole(&a.id);
    seed_deep(&a);
    block_on(w.data.put_open_tabs(
        &a.id,
        OpenTabsPut {
            tabs: Some(vec![SESSION.into()]),
            active_id: Some(Some(SESSION.into())),
            pinned: Some(vec![]),
            label_max_width: None,
        },
    ))
    .unwrap();
    block_on(w.data.select_workspace(&a.id)).unwrap();

    let page = |jar| w.backend.transport(jar);
    let jar = || Arc::new(CookieJar::new());
    let sessions: Arc<dyn SessionsData> =
        Arc::new(TransportSessionsData::new(page(jar()), w.backend.handle()));
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
        .with_sessions(sessions, window, cx)
    });
    shell.update(cx, |s, cx| {
        s.set_workspaces_data(
            Arc::new(TransportWorkspacesData::new(
                page(jar()),
                w.backend.handle(),
            )),
            cx,
        );
        s.set_workspace_page_data(
            Arc::new(TransportWorkspacePageData::new(
                page(jar()),
                w.backend.handle(),
            )),
            cx,
        );
    });
    cx.simulate_resize(size(px(1440.), px(1800.)));

    // ── GF351: the three are listed, the letter a neutral one
    let rows = wait(cx, "the workspaces", |cx| {
        let rows = cx.read(|cx| shell.read(cx).state().workspaces().to_vec());
        (!rows.is_empty()).then_some(rows)
    });
    let ids: Vec<&str> = rows.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, [&a.id, &b.id, &c.id]);
    assert_eq!(rows[0].letter(), "?");
    assert_eq!(rows[1].created_at, 0.);
    assert_eq!(rows[2].name, "");
    for tile in ["ws-0", "ws-1", "ws-2"] {
        assert!(cx.debug_bounds(tile).is_some(), "{tile}");
    }

    // ── GF352: the restored tab shows the four rows
    let n = wait(cx, "the restored tab", |cx| {
        cx.read(|cx| {
            let resting = shell.read(cx).live_chat()?.resting()?;
            resting.transcript.as_ref().map(|t| t.messages.len())
        })
    });
    assert_eq!(n, 4);

    // ── and so does the session page
    shell.update(cx, |s, cx| {
        let page = WorkspacePage::Session {
            id: SESSION.into(),
            dir: Some(a.root_path.clone()),
        };
        s.navigate(Route::page(&a.id, page), cx)
    });
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());
    let (rows, error) = wait(cx, "the session page", |cx| {
        cx.read(|cx| {
            let d = screen.read(cx).detail()?;
            (!d.loading()).then(|| (d.rows().len(), d.error().map(str::to_owned)))
        })
    });
    assert_eq!((rows, error), (4, None));

    // ── GF351: a color from the rail's menu keeps the letter
    press(cx, "ws-0", MouseButton::Right);
    press(cx, "ws-menu-color-2e9d8f", MouseButton::Left);
    wait(cx, "the color on disk", |_| {
        (stored(&a.id)["icon"]["color"] == "#2e9d8f").then_some(())
    });
    letter_is_whole(&a.id);

    // ── and so does a save of another field on its page
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&a.id, WorkspacePage::Workspace), cx)
    });
    let form = wait(cx, "the workspace page", |cx| {
        cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
        let f = cx.read(|cx| shell.read(cx).workspace_screen())?;
        cx.debug_bounds("workspace-save").map(|_| f)
    });
    cx.update(|window, cx| {
        form.update(cx, |s, cx| {
            s.type_into(Field::Name, "\u{1f680} Rocket two", window, cx)
        })
    });
    settle(cx);
    press(cx, "workspace-save", MouseButton::Left);
    wait(cx, "the name on disk", |_| {
        (stored(&a.id)["name"] == "\u{1f680} Rocket two").then_some(())
    });
    letter_is_whole(&a.id);
}
