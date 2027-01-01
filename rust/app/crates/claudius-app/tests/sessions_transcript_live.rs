//! U11c over the engine in this process: a session whose transcript (as
//! the CLI writes it, by a fake-CLI turn's script) holds a fenced prompt, a
//! markdown reply with a code block and a tool call, its result and a last
//! reply. The shell's one-session page, over `TransportSessionsData` as
//! `main.rs` wires it, draws the texts with the chat's markdown, the tool
//! call as the viewer's closed details, swaps to the raw lines and back,
//! and "Rewind here" forks through the engine into a chat tab. A temp HOME
//! (its `.claude` the config dir) and the fake CLI only, never `~/.claude`
//! or the real `claude`. macOS (the CoreText text system). One test: one
//! world per process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::{LiveStatus, OpenTabsPut, ShellData, Workspace};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::live::TransportSessionsData;
use claudius_app::sessions::view::SessionsScreen;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use futures::executor::block_on;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use sessions_seed::project_dir;
use world::{World, wait_for, world_with};

const LIMIT: Duration = Duration::from_secs(30);

const PROMPT: &str =
    "Refactor this:\n\n```ts\nfunction add(a, b) {\n  return a + b;\n}\n```\n\n- add **types**";
const REPLY: &str = "Here's `sum`:\n\n```ts\nfunction sum(a: number, b: number): number {\n  return a + b;\n}\n```\n\n## Done\n\n1. **Typed**";

/// The transcript's lines, as the CLI writes them (its session id left as
/// the fake CLI's `$SESSION_ID`): the prompt, the reply with its tool
/// call, the call's result, a last reply.
fn transcript(cwd: &str) -> (String, Vec<String>) {
    let uuid = |i: usize| format!("0000000c-5e55-4000-8000-{i:012x}");
    let stamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let assistant = |i: usize, content: Value| {
        json!({"id": format!("msg_{i}"), "type": "message", "role": "assistant",
               "model": "claude-fake", "content": content, "stop_reason": "end_turn",
               "usage": {"input_tokens": 1, "output_tokens": 1}})
    };
    let messages = [
        ("user", json!({"role": "user", "content": PROMPT})),
        (
            "assistant",
            assistant(
                1,
                json!([
                    {"type": "text", "text": REPLY},
                    {"type": "tool_use", "id": "toolu_live_1", "name": "Edit",
                     "input": {"file_path": "src/math.ts", "old_string": "add", "new_string": "sum"}}
                ]),
            ),
        ),
        (
            "user",
            json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_live_1", "content": "Updated."}
            ]}),
        ),
        (
            "assistant",
            assistant(
                3,
                json!([{"type": "text", "text": "All **12** tests pass."}]),
            ),
        ),
    ];
    let mut lines = String::new();
    let mut uuids = Vec::new();
    let mut parent = Value::Null;
    for (i, (kind, message)) in messages.into_iter().enumerate() {
        let id = uuid(i);
        let line = json!({
            "parentUuid": parent, "isSidechain": false, "userType": "external",
            "cwd": cwd, "sessionId": "$SESSION_ID", "version": "2.1.0",
            "gitBranch": "main", "type": kind, "message": message,
            "uuid": id, "timestamp": stamp,
        });
        lines.push_str(&format!("{line}\n"));
        parent = json!(id);
        uuids.push(id);
    }
    (lines, uuids)
}

/// A new session whose one turn's script writes the transcript.
fn seed(w: &World, ws: &Workspace) -> (String, Vec<String>) {
    let id = block_on(w.data.create_session(&ws.id)).expect("POST /api/sessions");
    let idle = |id: &str| {
        let rows = block_on(w.data.sessions(&ws.id)).ok()?;
        rows.iter()
            .any(|r| r.id == id && r.status == Some(LiveStatus::Idle))
            .then_some(())
    };
    wait_for("the new session", LIMIT, || idle(&id));
    let dir = project_dir(&ws.root_path);
    let (text, uuids) = transcript(&ws.root_path);
    let file = dir.join(format!("{id}.jsonl"));
    let script = json!({
        "steps": [
            {"$fs": ["mkdir", dir.display().to_string()]},
            {"$fs": ["write", dir.join("$SESSION_ID.jsonl").display().to_string(), text]},
            {"$text": "All **12** tests pass."},
        ],
        "result": "done",
    });
    w.input(&ws.id, &id, &format!("script:{script}"));
    wait_for("the transcript", LIMIT, || file.is_file().then_some(()));
    wait_for("the turn's end", LIMIT, || idle(&id));
    (id, uuids)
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

/// Settles until `f` answers (the engine works on its own threads).
fn wait_ui<T>(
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn rendered(cx: &mut VisualTestContext, screen: &Entity<SessionsScreen>, key: &str) -> String {
    let state = cx
        .read(|cx| screen.read(cx).markdown_state(key))
        .unwrap_or_else(|| panic!("{key} has a state"));
    cx.read(|cx| state.read(cx).rendered_text().as_str().to_owned())
}

#[test]
fn the_one_session_page_draws_the_chats_markdown_over_the_engine() {
    let w = world_with(test_bins::fake_claude(), &["Transcript Live"], true);
    let ws = w.workspaces[0].clone();
    let root = ws.root_path.clone();
    let (id, uuids) = seed(&w, &ws);
    // The chat binds this session rather than making a new one.
    block_on(w.data.put_open_tabs(
        &ws.id,
        OpenTabsPut {
            tabs: Some(vec![id.clone()]),
            active_id: Some(Some(id.clone())),
            pinned: Some(vec![]),
            label_max_width: None,
        },
    ))
    .unwrap();

    let sessions: Arc<dyn SessionsData> = Arc::new(TransportSessionsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            shell_data,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        )
        .with_sessions(sessions, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1800.)));
    wait_ui(cx, "the workspace", |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
            .then_some(())
    });
    cx.update(|window, cx| shell.update(cx, |s, cx| s.make_all_pages(window, cx)));
    let screen = cx.read(|cx| shell.read(cx).sessions_screen().cloned().unwrap());

    // ── the page: the rows, their texts parsed as the chat's markdown
    shell.update(cx, |s, cx| {
        s.navigate(
            Route::page(
                &ws.id,
                WorkspacePage::Session {
                    id: id.clone(),
                    dir: Some(root.clone()),
                },
            ),
            cx,
        )
    });
    wait_ui(cx, "the transcript", |cx| {
        cx.read(|cx| {
            let d = screen.read(cx).detail()?;
            (!d.loading() && d.rows().len() == 3).then_some(())
        })
    });
    assert_eq!(
        cx.read(|cx| screen.read(cx).detail().unwrap().error().map(str::to_owned)),
        None
    );
    wait_ui(cx, "the rows", |cx| {
        (drawn(cx, "transcript-user-0")
            && drawn(cx, "transcript-text-1-0")
            && drawn(cx, "transcript-details-1-1")
            && drawn(cx, "transcript-text-2-0"))
        .then_some(())
    });
    let prompt = rendered(cx, &screen, "u:0");
    assert!(
        prompt.contains("function add(a, b) {") && !prompt.contains("```"),
        "{prompt}"
    );
    let reply = rendered(cx, &screen, "t:1:0");
    assert!(
        reply.contains("function sum(a: number, b: number): number {"),
        "{reply}"
    );
    assert!(reply.contains("Done") && !reply.contains("## "), "{reply}");
    assert!(!rendered(cx, &screen, "t:2:0").contains("**"));

    // ── the tool call: closed details, its input once clicked
    assert!(!drawn(cx, "transcript-tool-input-1-1"));
    click(cx, "transcript-details-1-1");
    assert!(drawn(cx, "transcript-tool-input-1-1"));

    // ── "Raw" and back
    click(cx, "session-raw");
    assert!(drawn(cx, "session-raw-text") && !drawn(cx, "transcript-user-0"));
    click(cx, "session-raw");
    assert!(drawn(cx, "transcript-user-0") && drawn(cx, "transcript-text-1-0"));

    // ── "Rewind here": a fork up to the prompt, opened as a chat tab
    click(cx, "transcript-rewind-0");
    let forked = wait_ui(cx, "the fork's tab", |cx| {
        cx.read(|cx| {
            let s = shell.read(cx).state();
            let active = s.strip(&ws.id)?.active()?.to_owned();
            (active != id).then_some(active)
        })
    });
    assert!(
        project_dir(&root).join(format!("{forked}.jsonl")).is_file(),
        "the fork's transcript"
    );
    let text = std::fs::read_to_string(project_dir(&root).join(format!("{forked}.jsonl"))).unwrap();
    assert!(
        text.contains("function add(a, b)"),
        "the prompt is in the fork"
    );
    assert!(
        !text.contains(&uuids[3]) && !text.contains("All **12** tests"),
        "{text}"
    );

    w.shutdown();
}
