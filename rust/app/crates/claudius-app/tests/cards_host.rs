//! The transcript cards' host (U06a), over the fixture: a path link opens
//! the Files route in the route's workspace, "Open" opens the saved
//! editor's URL, `claudius.showPreviews` hides the file previews, and an
//! answered AskUserQuestion's pill resurrects its question (or toasts
//! when its input has none) and the live one's scrolls to the inline ask,
//! as `MessageList` / `ChatSurface` wire them.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts, ids};
use claudius_chat::script::Script;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::{FixturePromptSource, FixturePrompts, PromptSource};
use gpui::{
    Entity, ListOffset, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// The demo session's workspace (`fixtures/shell.json`).
const WS: &str = "wks_3f2a9c81d0e4";
const ROOT: &str = "/Users/demo/src/claudius";

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// The demo session holding one tool call (and its result).
fn one_call(name: &str, input: serde_json::Value, result: Option<&str>) -> Vec<EventLine> {
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.tool("msg_1", "toolu_1", name, input);
    if let Some(content) = result {
        s.tool_result("toolu_1", content, false);
    }
    s.lines()
}

/// The shell over the fixture, the demo session holding `lines`, the
/// store holding `saved`, the demo's prompt cards from a fixture source.
fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    saved: &[(&str, &str)],
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    let (shell, _, cx) = open_with_prompts(app, lines, saved);
    (shell, cx)
}

/// [`open`], with the demo's prompt cards' fixture.
fn open_with_prompts<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    saved: &[(&str, &str)],
) -> (
    Entity<Shell>,
    Arc<FixturePrompts>,
    &'a mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::new();
    src.insert(ids::DEMO, lines);
    let transcripts: Arc<dyn TranscriptSource> = Arc::new(src);
    let mut store = LocalStore::in_memory();
    for (k, v) in saved {
        store.set(k, v);
    }
    let prompts = FixturePromptSource::new();
    let demo = prompts.session(ids::DEMO);
    let prompts: Arc<dyn PromptSource> = prompts;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    (shell, demo, cx)
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn read_call() -> Vec<EventLine> {
    one_call(
        "Read",
        json!({"file_path": format!("{ROOT}/src/main.rs"), "offset": 12}),
        Some("fn main() {}"),
    )
}

#[test]
fn a_cards_path_opens_the_files_route_in_the_routes_workspace() {
    let mut app = app();
    let (shell, cx) = open(&mut app, &read_call(), &[]);
    // The link is the route's workspace (`FileLinkProvider`).
    let link = cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().unwrap();
        s.chat_view(&tab)
            .unwrap()
            .read(cx)
            .options()
            .file_link
            .clone()
    });
    let link = link.expect("the file link is set");
    assert_eq!((link.workspace_id.as_str(), link.cwd.as_str()), (WS, ROOT));

    click(cx, "tool-call-path");
    match route(&shell, cx) {
        Route::Workspace {
            id,
            page: WorkspacePage::Files { root, path, .. },
        } => {
            assert_eq!(id, WS);
            assert_eq!(root, None);
            assert_eq!(path.as_deref(), Some("src/main.rs"));
        }
        other => panic!("{other:?}"),
    }
}

/// U21p11 (`cc-parity-2.1.335-file-line-link`): a reply's inline code that
/// names a file of the route's workspace and a line (`README.md:84` in the
/// spec) opens the Files route at that line, in this window.
#[test]
fn a_replys_inline_code_path_opens_the_files_route_at_its_line() {
    let mut app = app();
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where does the README explain the dev setup?");
    s.text(
        "msg_1",
        "It's covered in `src/main.rs:12` \u{2014} the rest of that section walks through it.",
    );
    let (shell, cx) = open(&mut app, &s.lines(), &[]);
    click(cx, "inline-code-link:src/main.rs:12");
    match route(&shell, cx) {
        Route::Workspace {
            id,
            page: WorkspacePage::Files { root, path, line },
        } => {
            assert_eq!(id, WS);
            assert_eq!(root, None);
            assert_eq!(path.as_deref(), Some("src/main.rs"));
            assert_eq!(line, Some(12));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn open_goes_to_the_saved_editors_url() {
    let mut app = app();
    let (_shell, cx) = open(&mut app, &read_call(), &[("claudius.editor", "zed")]);
    click(cx, "tool-toggle:Read");
    click(cx, "tool-call-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(format!("zed://file/{ROOT}/src/main.rs:12").as_str())
    );
}

#[test]
fn an_unknown_saved_editor_is_vscode() {
    let mut app = app();
    let (_shell, cx) = open(&mut app, &read_call(), &[("claudius.editor", "emacs")]);
    click(cx, "tool-toggle:Read");
    click(cx, "tool-call-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(format!("vscode://file/{ROOT}/src/main.rs:12").as_str())
    );
}

/// What "Open" hands the OS for `path` with the editor set to the system
/// default.
fn system_open(path: &str) -> Option<String> {
    let mut app = app();
    let lines = one_call("Read", json!({ "file_path": path }), Some("x"));
    let (_shell, cx) = open(&mut app, &lines, &[("claudius.editor", "system")]);
    click(cx, "tool-toggle:Read");
    click(cx, "tool-call-open");
    cx.opened_url()
}

/// U18c4, GF458: the system default's "Open" hands over the file the card
/// names, its address escaped, and never one the system would run (the path
/// is the model's tool input).
#[test]
fn the_system_editor_opens_the_named_file_but_never_one_that_would_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = |name: &str| {
        let path = root.join(name);
        std::fs::write(&path, "x").unwrap();
        path.to_str().unwrap().to_owned()
    };
    let notes = file("notes.txt");
    assert_eq!(system_open(&notes), Some(format!("file://{notes}")));
    // `#` and `?` belong to the name, not to the address.
    let odd = file("a#b?c d.txt");
    assert_eq!(
        system_open(&odd),
        Some(format!("file://{}/a%23b%3Fc%20d.txt", root.display()))
    );
    // A name that isn't there opens nothing, whatever stands beside it.
    let script = file("run.command");
    for path in [format!("{script}#.txt"), format!("{script}?.txt")] {
        assert_eq!(system_open(&path), None, "{path}");
    }

    for path in [
        "/Users/demo/Downloads/run.command",
        "/Users/demo/Downloads/install.SH",
        "/Users/demo/Downloads/Setup.pkg",
        "/Users/demo/bin/tool",
        "~/notes.txt",
        "notes.txt",
    ] {
        assert_eq!(system_open(path), None, "{path}");
    }
}

/// An editor's own link names the same file: `#` and `?` in the path reach
/// it escaped.
#[test]
fn an_editors_url_keeps_the_whole_path() {
    let mut app = app();
    let lines = one_call(
        "Read",
        json!({"file_path": "/x/a#b?c.rs", "offset": 3}),
        Some("x"),
    );
    let (_shell, cx) = open(&mut app, &lines, &[("claudius.editor", "vscode")]);
    click(cx, "tool-toggle:Read");
    click(cx, "tool-call-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("vscode://file//x/a%23b%3Fc.rs:3")
    );
}

fn html_write() -> Vec<EventLine> {
    one_call(
        "Write",
        json!({"file_path": format!("{ROOT}/docs/index.html"), "content": "<p>hi</p>"}),
        Some("File created successfully"),
    )
}

#[test]
fn a_written_page_shows_its_preview() {
    let mut app = app();
    let (_shell, cx) = open(&mut app, &html_write(), &[]);
    assert!(drawn(cx, "file-preview-toggle"));
}

/// U06c: the written page's preview, expanded, is the sandboxed web view
/// pane in its 300 px frame, over the route's workspace and the page's
/// path (a fake factory: no web view is made in a test). Without one (as in
/// every other test) the frame shows its title.
#[test]
fn a_written_pages_preview_is_a_web_view_pane() {
    use claudius_webview::{NativePane, PaneFactory, PaneSpec};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Pane;
    impl NativePane for Pane {
        fn place(&mut self, _: gpui::Bounds<gpui::Pixels>, _: f32, _: bool) {}
        fn blur(&self) {}
    }
    struct Factory(Rc<RefCell<Vec<String>>>);
    impl PaneFactory for Factory {
        fn create(
            &self,
            spec: &PaneSpec,
            _: &mut gpui::Window,
            _: &mut gpui::App,
        ) -> anyhow::Result<Box<dyn NativePane>> {
            self.0.borrow_mut().push(format!(
                "{} {} {}",
                spec.workspace_id, spec.rel_path, spec.title
            ));
            Ok(Box::new(Pane))
        }
    }

    let mut app = app();
    let made: Rc<RefCell<Vec<String>>> = Rc::default();
    let factory = Rc::new(Factory(made.clone()));
    let (_shell, cx) = open(&mut app, &html_write(), &[]);
    assert!(!drawn(cx, "html-preview-frame"));
    cx.update(|_, cx| claudius_webview::set_factory(Some(factory), cx));
    click(cx, "file-preview-toggle");
    assert!(drawn(cx, "html-preview-frame"));
    assert_eq!(
        *made.borrow(),
        [format!("{WS} docs/index.html Preview of index.html")]
    );
}

#[test]
fn show_previews_false_hides_the_preview() {
    let mut app = app();
    let (_shell, cx) = open(
        &mut app,
        &html_write(),
        &[("claudius.showPreviews", "false")],
    );
    assert!(drawn(cx, "tool-call:Write"));
    assert!(!drawn(cx, "file-preview-toggle"));
}

#[test]
fn an_answered_questions_pill_resurrects_it() {
    let mut app = app();
    let lines = one_call(
        "AskUserQuestion",
        json!({"questions": [{
            "question": "Which database?",
            "header": "DB",
            "options": [
                {"label": "SQLite", "description": "One file"},
                {"label": "Postgres", "description": "A server"}
            ],
            "multiSelect": false
        }]}),
        Some("User has answered your questions: \"Which database?\"=\"SQLite\"."),
    );
    let (_shell, cx) = open(&mut app, &lines, &[]);
    assert!(!drawn(cx, "ask-user-question"));
    click(cx, "tool-call-answer-pill");
    assert!(drawn(cx, "ask-user-question"));
}

/// The live question's pill scrolls the transcript to the inline ask, its
/// last item (T07b2b), as ChatSurface scrolls `ask-user-question-inline`
/// into view. (The transcript's own state doesn't hold the ask here, so
/// the row keeps its pill; prompts after it make the list scroll.)
#[test]
fn the_live_questions_pill_scrolls_to_the_inline_ask() {
    let mut app = app();
    let questions = json!([{
        "question": "Which database?",
        "header": "DB",
        "options": [
            {"label": "SQLite", "description": "One file"},
            {"label": "Postgres", "description": "A server"}
        ],
        "multiSelect": false
    }]);
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.tool(
        "msg_1",
        "toolu_1",
        "AskUserQuestion",
        json!({ "questions": questions }),
    );
    for i in 0..40 {
        s.user(&format!("And {i}."));
    }
    let (shell, demo, cx) = open_with_prompts(&mut app, &s.lines(), &[]);
    demo.event(json!({
        "type": "ask_user_question",
        "requestId": "req-1",
        "toolUseId": "toolu_1",
        "questions": questions,
    }));
    settle(cx);
    assert!(drawn(cx, "ask-user-question-inline"));
    let view = cx
        .read(|cx| shell.read(cx).chat_view(ids::DEMO))
        .expect("the transcript");
    let following = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.following());
    view.update(cx, |v, _| {
        v.list_state().scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        })
    });
    settle(cx);
    assert!(!following(cx), "scrolled up");
    click(cx, "tool-call-answer-pill");
    assert!(following(cx), "the pill scrolls to the ask");
    assert!(
        cx.read(|cx| {
            let p = shell.read(cx).chat_prompts(ids::DEMO)?;
            Some(p.overlays.read(cx).resurrected().is_none())
        })
        .unwrap_or(false),
        "the live ask isn't resurrected"
    );
}

#[test]
fn a_question_without_questions_toasts() {
    let mut app = app();
    let lines = one_call("AskUserQuestion", json!({"oops": true}), Some("answered"));
    let (_shell, cx) = open(&mut app, &lines, &[]);
    click(cx, "tool-call-answer-pill");
    assert!(drawn(cx, "chat-toast"));
    assert!(!drawn(cx, "ask-user-question"));
}

/// "Close all tabs"' confirm is modal, as the browser's `confirm()` blocks
/// the page (U35a): a key the dialog doesn't take (a digit) doesn't reach
/// the resurrected question behind it, and does once the dialog closes.
#[test]
fn the_close_all_confirm_keeps_the_keys_from_the_question_behind_it() {
    let mut app = app();
    let lines = one_call(
        "AskUserQuestion",
        json!({"questions": [{
            "question": "Which database?",
            "header": "DB",
            "options": [
                {"label": "SQLite", "description": "One file"},
                {"label": "Postgres", "description": "A server"}
            ],
            "multiSelect": false
        }]}),
        Some("User has answered your questions: \"Which database?\"=\"SQLite\"."),
    );
    let (shell, cx) = open(&mut app, &lines, &[]);
    click(cx, "tool-call-answer-pill");
    let option = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let prompts = shell.read(cx).chat_prompts(ids::DEMO)?;
            let ask = prompts.overlays.read(cx).resurrected().cloned()?;
            Some(ask.read(cx).form().focused_option)
        })
    };
    assert_eq!(option(&shell, cx), Some(0));
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.close_all_tabs()));
    settle(cx);
    assert!(drawn(cx, "confirm-card"));
    cx.simulate_keystrokes("2");
    settle(cx);
    assert_eq!(option(&shell, cx), Some(0), "the dialog keeps the key");
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!drawn(cx, "confirm-card"));
    assert!(drawn(cx, "ask-user-question"));
    cx.simulate_keystrokes("2");
    settle(cx);
    assert_eq!(option(&shell, cx), Some(1));
}

/// GF847: after a press in a preview the keys are the page's: they leave the
/// message box's draft alone, and the app's menu shortcuts still work.
/// Covered, the page has no keys.
#[test]
fn keys_in_a_preview_leave_the_message_box_alone() {
    use claudius_app::overlays::OverlayKind;
    use claudius_webview::{NativePane, PaneFactory, PaneSpec, PressHandler};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Pane;
    impl NativePane for Pane {
        fn place(&mut self, _: gpui::Bounds<gpui::Pixels>, _: f32, _: bool) {}
        fn blur(&self) {}
    }
    #[derive(Default)]
    struct Factory(RefCell<Option<PressHandler>>);
    impl PaneFactory for Factory {
        fn create(
            &self,
            spec: &PaneSpec,
            _: &mut gpui::Window,
            _: &mut gpui::App,
        ) -> anyhow::Result<Box<dyn NativePane>> {
            *self.0.borrow_mut() = spec.on_press.clone();
            Ok(Box::new(Pane))
        }
    }

    assert_eq!(
        claudius_composer::focus::WEB_PAGE,
        claudius_webview::KEY_CONTEXT
    );
    let mut app = app();
    let (shell, prompts, cx) = open_with_prompts(&mut app, &html_write(), &[]);
    let factory = Rc::new(Factory::default());
    let installed = factory.clone();
    cx.update(|_, cx| claudius_webview::set_factory(Some(installed), cx));
    let fx = FixtureComposer::builtin(FixtureTranscripts::builtin(), None);
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    click(cx, "file-preview-toggle");
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    let text =
        |cx: &mut VisualTestContext| composer.read_with(cx, |c, _| c.model().value().to_owned());
    cx.update(|window, cx| {
        let f = gpui::Focusable::focus_handle(composer.read(cx), cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input("keep this");
    settle(cx);
    assert_eq!(text(cx), "keep this");

    let press = factory.0.borrow().clone().expect("the page is made");
    press();
    settle(cx);
    for keys in ["cmd-a", "cmd-backspace", "backspace", "x", "enter"] {
        cx.simulate_keystrokes(keys);
        settle(cx);
        assert_eq!(text(cx), "keep this", "{keys}");
    }

    cx.simulate_keystrokes("cmd-k");
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );
    cx.simulate_keystrokes("escape");
    settle(cx);
    press();
    settle(cx);

    // What covers the page hides it, and a hidden page keeps no keys.
    assert!(claudius_prompts::target::samples::seed(&prompts, "permission").is_empty());
    settle(cx);
    // Past the pause in which a new card takes no key.
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(prompts.posts().is_empty(), "{:?}", prompts.posts());
    assert_eq!(text(cx), "keep this");
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(prompts.posts().len(), 1, "{:?}", prompts.posts());
}

/// GF513: the files of a chat in a worktree of its own open from there, in
/// the workspace's Files page.
#[test]
fn a_forks_path_opens_its_own_file() {
    let fork = "/Users/demo/.claude/.claudius/fork-worktrees/fork-7";
    for (cwd, path, want) in [
        (
            fork,
            format!("{fork}/src/main.rs"),
            Some(format!("chat_{}", ids::DEMO)),
        ),
        // A folder in the workspace is the workspace's.
        (&*format!("{ROOT}/src"), format!("{ROOT}/src/main.rs"), None),
        // As is one that the CLI spells otherwise.
        ("/private/src/claudius", format!("{ROOT}/src/main.rs"), None),
    ] {
        let mut app = app();
        let mut s = Script::new(ids::DEMO, DEMO_START_MS);
        s.ready().replay_done();
        let init = json!({"cwd": cwd, "slashCommands": [], "agents": [], "skills": []});
        s.event(json!({"type": "session_snapshot", "init": init}));
        s.user("Go.");
        s.tool("msg_1", "toolu_1", "Read", json!({"file_path": path}));
        s.tool_result("toolu_1", "fn main() {}", false);
        let (shell, cx) = open(&mut app, &s.lines(), &[]);
        click(cx, "tool-call-path");
        match route(&shell, cx) {
            Route::Workspace {
                id,
                page: WorkspacePage::Files { root, path, .. },
            } => {
                assert_eq!((&*id, root), (WS, want));
                assert_eq!(path.as_deref(), Some("src/main.rs"));
            }
            other => panic!("{other:?}"),
        }
    }
}
