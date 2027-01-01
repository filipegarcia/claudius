//! The Keybindings page (U13h) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater
//! off): a fresh HOME has no `~/.claude/keybindings.json` ("— file does not
//! exist yet", no bindings), Add and typing (the key warning comes and
//! goes) then Save write the file, the raw JSON saves the whole file and
//! the form keeps its other keys, a draft the route refuses shows `save
//! failed: data required`, and a file that isn't JSON says so. macOS (the
//! CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_keybindings::data::Reply;
use claudius_keybindings::page::KeybindingsPage;
use claudius_keybindings::types::Field;
use claudius_keybindings::{KeybindingsData, KeybindingsScreen, TransportKeybindingsData};
use claudius_transport::CookieJar;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Keybindings page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&KeybindingsPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).keybindings_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn screen_do(
    cx: &mut VisualTestContext,
    screen: &Entity<KeybindingsScreen>,
    f: impl FnOnce(&mut KeybindingsScreen, &mut gpui::Window, &mut gpui::Context<KeybindingsScreen>),
) {
    cx.update(|window, cx| screen.update(cx, |s, cx| f(s, window, cx)));
    settle(cx);
}

/// Waits for a save to land: the re-read done, nothing dirty.
fn saved(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> KeybindingsPage {
    wait(cx, shell, "the save", |_, p| {
        let p = p?;
        (!p.saving && !p.dirty && !p.loading).then(|| p.clone())
    })
}

#[test]
fn the_keybindings_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Keys"]);
    let ws = w.workspaces[0].clone();
    let file = w
        .root
        .path()
        .join("home")
        .join(".claude")
        .join("keybindings.json");

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1200.)));
    // As main.rs does: the live Keybindings data over the engine's
    // transport.
    let kb = Arc::new(TransportKeybindingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let kb_data: Arc<dyn KeybindingsData> = kb.clone();
    shell.update(cx, |s, cx| s.set_keybindings_data(kb_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    let route = Route::page(&ws.id, WorkspacePage::Keybindings);
    shell.update(cx, |s, cx| s.navigate(route.clone(), cx));

    // ── a fresh HOME: no file yet
    let p = wait(cx, &shell, "the first read", |_, p| {
        p.filter(|p| !p.loading).cloned()
    });
    assert_eq!(p.error, None);
    assert!(!p.exists);
    assert_eq!(Path::new(&p.path), file);
    assert_eq!(p.total(), 0);
    assert_eq!(p.raw_draft, "{}");
    for k in [
        "keybindings-no-file",
        "keybindings-empty",
        "keybindings-path",
    ] {
        assert!(cx.debug_bounds(sel(k)).is_some(), "{k}");
    }
    assert!(!file.exists());

    // ── Add, type (the warning comes and goes), Save: the file
    click(cx, "keybindings-add");
    assert!(cx.debug_bounds("keybinding-row-0").is_some());
    let screen = cx.read(|cx| shell.read(cx).keybindings_screen()).unwrap();
    screen_do(cx, &screen, |s, w, cx| {
        s.type_into(0, Field::Key, "ctrl+ k", w, cx)
    });
    assert!(cx.debug_bounds("keybinding-key-warning-0-0").is_some());
    screen_do(cx, &screen, |s, w, cx| {
        s.type_into(0, Field::Key, "ctrl+k", w, cx)
    });
    assert!(cx.debug_bounds("keybinding-key-warning-0-0").is_none());
    screen_do(cx, &screen, |s, w, cx| {
        s.type_into(0, Field::Command, "chat:clearInput", w, cx)
    });
    click(cx, "keybindings-save");
    let p = saved(cx, &shell);
    assert!(p.exists);
    assert_eq!(p.error, None);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\n  \"$schema\": \"https://www.schemastore.org/claude-code-keybindings.json\",\n  \"$docs\": \"https://code.claude.com/docs/en/keybindings\",\n  \"bindings\": [\n    {\n      \"context\": \"Chat\",\n      \"bindings\": {\n        \"ctrl+k\": \"chat:clearInput\"\n      }\n    }\n  ]\n}\n"
    );
    assert!(cx.debug_bounds("keybindings-no-file").is_none());

    // ── the raw JSON saves the whole file
    click(cx, "keybindings-toggle-raw");
    assert!(cx.debug_bounds("keybindings-raw").is_some());
    screen_do(cx, &screen, |s, w, cx| {
        s.type_raw(
            "{\"version\": 2, \"bindings\": [{\"chord\": \"ctrl+k\", \"key\": \"ctrl+c\", \"command\": \"/clear\"}]}",
            w,
            cx,
        )
    });
    click(cx, "keybindings-save");
    let p = saved(cx, &shell);
    assert_eq!(p.total(), 1);
    let want = "{\n  \"version\": 2,\n  \"bindings\": [\n    {\n      \"chord\": \"ctrl+k\",\n      \"key\": \"ctrl+c\",\n      \"command\": \"/clear\"\n    }\n  ]\n}";
    assert_eq!(p.raw_draft, want);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{want}\n"));

    // ── back to the form: an edit keeps the other keys, `bindings` last
    click(cx, "keybindings-toggle-raw");
    screen_do(cx, &screen, |s, w, cx| {
        s.type_into(0, Field::Key, "ctrl+e", w, cx)
    });
    click(cx, "keybindings-save");
    saved(cx, &shell);
    let on_disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        on_disk,
        json!({
            "$schema": "https://www.schemastore.org/claude-code-keybindings.json",
            "$docs": "https://code.claude.com/docs/en/keybindings",
            "version": 2,
            "bindings": [{"context": "Chat", "bindings": {"ctrl+e": "command:clear"}}]
        })
    );

    // ── a draft the route refuses: `data required`, 400
    click(cx, "keybindings-toggle-raw");
    screen_do(cx, &screen, |s, w, cx| s.type_raw("1", w, cx));
    click(cx, "keybindings-save");
    let p = wait(cx, &shell, "the refusal", |_, p| {
        let p = p?;
        (!p.saving && p.error.is_some()).then(|| p.clone())
    });
    assert_eq!(p.error.as_deref(), Some("save failed: data required"));
    assert!(p.dirty);
    assert!(cx.debug_bounds("keybindings-error").is_some());
    // The file is untouched.
    let now: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(now, on_disk);
    // Its text is thrown away, or it would be back with the page (GF375).
    screen_do(cx, &screen, |s, _, cx| s.act(|p| p.discard(), cx));
    saved(cx, &shell);

    // ── a file that isn't JSON: the route throws, the page says why
    std::fs::write(&file, "{").unwrap();
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws.id, WorkspacePage::Mcp), cx)
    });
    settle(cx);
    assert!(cx.read(|cx| screen.read(cx).page().is_none()));
    shell.update(cx, |s, cx| s.navigate(route.clone(), cx));
    let p = wait(cx, &shell, "the failed read", |_, p| {
        p.filter(|p| !p.loading).cloned()
    });
    let why = "keybindings.json can't be read: Expected property name or '}' in JSON at position 1 (line 1 column 2)";
    assert_eq!(p.error.as_deref(), Some(why));
    assert!(!p.can_add() && !p.can_save());
    assert_eq!(p.path, "");
    assert!(!p.exists);
    assert!(cx.debug_bounds("keybindings-error").is_some());

    // ── the route's answers, as the page reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(kb.write(&json!("x"))),
        Reply::Failed("data required".into())
    );
    assert_eq!(rt.block_on(kb.read()), Err(why.into()));
    assert_eq!(rt.block_on(kb.write(&json!([]))), Reply::Ok);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]\n");
    let d = rt.block_on(kb.read()).unwrap();
    assert!(d.exists);
    assert_eq!(d.data, json!([]));

    w.shutdown();
}
