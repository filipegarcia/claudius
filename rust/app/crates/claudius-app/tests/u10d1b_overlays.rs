//! End-to-end headless tests for U10d1b's 5 wired slash overlays in `Shell`:
//! - `/output-style` (`cc-parity-2.1.269-output-style-command`)
//! - `/status` (`cc-parity-2.1.275-status-account`)
//! - `/rename` (`cc-parity-2.1.319-rename-warning`)
//! - `/worktrees`
//! - `/mobile`
//!
//! macOS (CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::state::{Effect, ShellState};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, SessionCall};
use claudius_git::fixture::FixtureGitData;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::data::{OverlayRequest, Reply};
use claudius_overlays::output_style::Body as OutputStyleBody;
use claudius_overlays::status::{
    Account, Value as StatusValue, memory_notices, rows as status_rows,
};
use claudius_overlays::{FixtureOverlayData, OverlaySources};
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::oneshot;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, point,
    px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// Wrapper over `FixtureComposer` that lets a test override `ChatState` fields
/// (account, cwd, model) and `SessionCall::RenameTitle` responses.
struct TestComposerTarget {
    inner: Arc<FixtureComposer>,
    account: Mutex<Option<Value>>,
    cwd: Mutex<Option<String>>,
    rename_reply: Mutex<Option<Value>>,
    renames: Mutex<Vec<String>>,
    output_style_reply: Mutex<Option<FetchOutcome>>,
    fetches: Mutex<Vec<(String, String, Option<String>)>>,
}

impl TestComposerTarget {
    fn new(inner: Arc<FixtureComposer>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            account: Mutex::new(None),
            cwd: Mutex::new(None),
            rename_reply: Mutex::new(None),
            renames: Mutex::new(Vec::new()),
            output_style_reply: Mutex::new(None),
            fetches: Mutex::new(Vec::new()),
        })
    }

    fn set_account(&self, account: Value) {
        *self.account.lock().unwrap() = Some(account);
    }

    fn clear_account(&self) {
        *self.account.lock().unwrap() = None;
    }

    fn set_cwd(&self, cwd: &str) {
        *self.cwd.lock().unwrap() = Some(cwd.to_owned());
    }

    fn set_rename_reply(&self, reply: Value) {
        *self.rename_reply.lock().unwrap() = Some(reply);
    }

    fn renames(&self) -> Vec<String> {
        self.renames.lock().unwrap().clone()
    }

    fn set_output_style_reply(&self, reply: FetchOutcome) {
        *self.output_style_reply.lock().unwrap() = Some(reply);
    }

    fn fetches(&self) -> Vec<(String, String, Option<String>)> {
        self.fetches.lock().unwrap().clone()
    }
}

impl ComposerTarget for TestComposerTarget {
    fn read(&self, id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let account = self.account.lock().unwrap().clone();
        let cwd = self.cwd.lock().unwrap().clone();
        self.inner.read(id, &mut |s| {
            if account.is_none() && cwd.is_none() {
                f(s);
                return;
            }
            let mut patched = s.clone();
            if patched.session_id.is_none() {
                patched.session_id = Some(id.to_owned());
            }
            if !patched.model.is_string() {
                patched.model = Value::String("claude-sonnet-4-6".into());
            }
            if let Some(a) = &account {
                patched.account = Some(a.clone());
            }
            if let Some(c) = &cwd {
                patched.cwd = Value::String(c.clone());
            }
            f(&patched);
        })
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        if let SessionCall::RenameTitle { ref title } = call {
            self.renames.lock().unwrap().push(title.clone());
            if let Some(reply) = self.rename_reply.lock().unwrap().clone() {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(reply);
                return rx;
            }
        }
        self.inner.call(id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.fetches.lock().unwrap().push((
            req.method.to_owned(),
            req.url.clone(),
            req.body.clone(),
        ));
        if req.url.ends_with("/output-style")
            && req.method == "PATCH"
            && let Some(reply) = self.output_style_reply.lock().unwrap().clone()
        {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(reply);
            return rx;
        }
        self.inner.fetch(req)
    }
}

struct Harness {
    shell: Entity<Shell>,
    composer: Arc<TestComposerTarget>,
    overlay_data: Arc<FixtureOverlayData>,
}

fn open(app: &mut TestAppContext) -> (Harness, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let composer = TestComposerTarget::new(fx);
    let overlay_data = Arc::new(FixtureOverlayData::demo());
    let git_data = Arc::new(FixtureGitData::demo());
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let composer_dyn: Arc<dyn ComposerTarget> = composer.clone();
    let sources = OverlaySources {
        data: overlay_data.clone(),
        git: git_data,
    };
    shell.update(cx, |s, cx| {
        s.set_composer_target(composer_dyn, cx);
        s.set_overlay_data(sources, cx);
    });
    settle(cx);
    (
        Harness {
            shell,
            composer,
            overlay_data,
        },
        cx,
    )
}

fn send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .and_then(|c| c.read(cx).toast().map(str::to_owned))
    })
}

fn kind(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<OverlayKind> {
    cx.read(|cx| shell.read(cx).overlay_kind())
}

/// `cc-parity-2.1.269-output-style-command`: `/output-style` opens the picker,
/// lists styles from `OverlayData`, clicking a style PATCHes the session,
/// shows the toast, and closes; reopening reflects the updated current style.
#[test]
fn output_style_command_opens_lists_picks_and_patches() {
    let mut app = app();
    let (h, cx) = open(&mut app);

    send(&h.shell, cx, "/output-style");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::OutputStyle));
    assert!(cx.debug_bounds("output-style-overlay").is_some());
    assert!(cx.debug_bounds("output-style-row-default").is_some());
    let concise = cx
        .debug_bounds("output-style-row-Concise")
        .expect("concise row rendered");

    // Picking a row sends PATCH /api/sessions/<id>/output-style, toasts, and closes.
    cx.simulate_click(concise.center(), Modifiers::none());
    settle(cx);

    assert_eq!(kind(&h.shell, cx), None);
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("Output style set to Concise")
    );
    let reqs = h.overlay_data.requests();
    assert!(
        reqs.iter()
            .any(|r| matches!(r, OverlayRequest::OutputStyles { .. })),
        "expected GET output-styles, got {reqs:?}"
    );
    assert!(
        reqs.iter().any(
            |r| matches!(r, OverlayRequest::SetOutputStyle { style, .. } if style == "Concise")
        ),
        "expected PATCH output-style=concise, got {reqs:?}"
    );

    // Reopening shows "Concise" as current, and Escape closes.
    send(&h.shell, cx, "/output-style");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::OutputStyle));
    let current = cx.read(|cx| {
        match h
            .shell
            .read(cx)
            .output_style_overlay()
            .unwrap()
            .read(cx)
            .model()
            .body()
        {
            OutputStyleBody::Rows(rows) => rows.into_iter().find(|r| r.current).map(|r| r.style),
            _ => None,
        }
    });
    assert_eq!(current.as_deref(), Some("Concise"));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
}

/// GF194: a tab switch under the open picker lists and PATCHes the new
/// session.
#[test]
fn an_open_output_style_follows_the_shown_tab() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    send(&h.shell, cx, "/output-style");
    let first = cx.read(|cx| h.shell.read(cx).chat_tab()).unwrap();
    h.shell
        .update(cx, |s, cx| s.update_state(cx, |s| s.cycle_tab(true)));
    settle(cx);
    let second = cx.read(|cx| h.shell.read(cx).chat_tab()).unwrap();
    assert_ne!(first, second);
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::OutputStyle));
    let concise = cx
        .debug_bounds("output-style-row-Concise")
        .expect("concise row rendered");
    cx.simulate_click(concise.center(), Modifiers::none());
    settle(cx);
    let set: Vec<String> = h
        .overlay_data
        .requests()
        .into_iter()
        .filter_map(|r| match r {
            OverlayRequest::SetOutputStyle { session_id, .. } => Some(session_id),
            _ => None,
        })
        .collect();
    assert_eq!(set, [second]);
}

/// GF194: the chat's overlays go with the chat, before the next frame; the
/// palette stays.
#[test]
fn the_chat_s_overlays_close_with_the_chat() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    let leaves: [fn(&mut ShellState) -> Vec<Effect>; 2] =
        [|s| s.nav("nav.git"), |s| s.cycle_workspace(true)];
    for name in [
        "context",
        "skills",
        "diff",
        "status",
        "rename",
        "worktrees",
        "output-style",
        "mobile",
        "cost",
    ] {
        for leave in leaves {
            h.shell.update_in(cx, |s, window, cx| {
                assert!(s.open_named_overlay(name, window, cx));
                assert!(s.overlay_kind().is_some(), "{name}");
                s.update_state(cx, leave);
                assert_eq!(s.overlay_kind(), None, "{name}");
            });
            settle(cx);
            h.shell
                .update(cx, |s, cx| s.update_state(cx, ShellState::back));
            settle(cx);
            assert_eq!(kind(&h.shell, cx), None, "{name}");
        }
    }
    h.shell.update_in(cx, |s, window, cx| {
        s.toggle_command_palette(window, cx);
        s.update_state(cx, |s| s.nav("nav.git"));
    });
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Palette));
}

/// `cc-parity-2.1.275-status-account`: `/status` opens the status card with
/// session, model, and account rows (including account drift note) and closes
/// on Escape or backdrop click.
#[test]
fn status_overlay_shows_session_model_and_account_rows() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    h.composer.set_account(json!({
        "id": "acct_1",
        "label": "work@example.com",
        "driftFromActive": { "label": "personal@example.com" }
    }));

    send(&h.shell, cx, "/status");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Status));
    assert!(cx.debug_bounds("status-overlay").is_some());
    assert!(cx.debug_bounds("status-account").is_some());

    let facts = cx.read(|cx| {
        h.shell
            .read(cx)
            .status_overlay()
            .expect("status overlay")
            .read(cx)
            .facts()
            .clone()
    });
    assert!(facts.session_id.is_some());
    assert_eq!(
        facts.account,
        Some(Account {
            label: "work@example.com".into(),
            drift_to: Some("personal@example.com".into()),
        })
    );
    let rows = status_rows(&facts);
    assert!(rows.iter().any(|r| r.label == "Session id"));
    assert!(rows.iter().any(|r| r.label == "Model"));
    assert!(rows.iter().any(|r| {
        r.label == "Account"
            && matches!(
                &r.value,
                StatusValue::Account { label, note }
                    if label == "work@example.com"
                        && note.as_deref() == Some("(switched default to “personal@example.com”)")
            )
    }));

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);

    // Backdrop click closes.
    send(&h.shell, cx, "/status");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Status));
    cx.simulate_click(point(px(20.), px(880.)), Modifiers::none());
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
}

/// `cc-parity-2.1.355-memory-limit`: the card's facts carry the chat's
/// workspace (`workspaceId={activeWorkspaceId}`, the route's), which picks
/// this project's MEMORY.md line out of every project's; the count stays
/// global.
#[test]
fn cc_parity_2_1_355_status_memory_limit_is_this_workspace_s() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    let ws = cx
        .read(|cx| {
            h.shell
                .read(cx)
                .state()
                .route()
                .workspace()
                .map(str::to_owned)
        })
        .expect("the fixture opens on a workspace's chat");
    let own = "MEMORY.md is 240 lines \u{2014} only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";
    let other = "MEMORY.md is 31.2KB \u{2014} only the first 25KB load. Move detail into topic files and keep MEMORY.md a short index.";
    h.overlay_data.set_doctor_files(Ok(Reply::json_ok(&json!({
        "problems": [
            // Another workspace's, listed first, at a root no chat has.
            {
                "kind": "memory",
                "reason": other,
                "workspace": { "id": "ws-other", "name": "other-project" },
                "projectRoot": "/Users/me/other-project"
            },
            {
                "kind": "memory",
                "reason": own,
                "workspace": { "id": ws, "name": "this" },
                // Not the session's cwd: the workspace id decides.
                "projectRoot": "/Users/me/elsewhere"
            }
        ]
    }))));

    send(&h.shell, cx, "/status");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Status));
    let (facts, problems) = cx.read(|cx| {
        let v = h.shell.read(cx).status_overlay().expect("status overlay");
        let v = v.read(cx);
        (v.facts().clone(), v.problems().cloned())
    });
    assert_eq!(facts.workspace_id.as_deref(), Some(ws.as_str()));
    let problems = problems.expect("the doctor files answer");
    assert_eq!(problems.count, 2);
    assert_eq!(
        memory_notices(
            &problems.memory,
            facts.workspace_id.as_deref(),
            facts.cwd.as_deref()
        ),
        [own]
    );
    assert!(cx.debug_bounds("status-problems").is_some());
    assert!(cx.debug_bounds("status-memory-limit").is_some());
    assert!(cx.debug_bounds("status-memory-limit-1").is_none());
}

/// `cc-parity-2.1.319-rename-warning`: bare `/rename` opens the rename form,
/// submits the trimmed title via `RenameTitle`, closes once settled, and
/// surfaces a rename warning toast when the server returns `{ ok: true, warning }`.
#[test]
fn rename_overlay_submits_title_and_surfaces_warning_toast() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    h.composer.set_rename_reply(json!({
        "ok": true,
        "warning": "Title saved locally; remote sync skipped"
    }));

    send(&h.shell, cx, "/rename");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Rename));
    assert!(cx.debug_bounds("rename-overlay").is_some());
    assert!(cx.debug_bounds("rename-field").is_some());

    // Save is disabled while empty.
    let can_save_empty = cx.read(|cx| {
        h.shell
            .read(cx)
            .rename_overlay()
            .unwrap()
            .read(cx)
            .model()
            .can_save()
    });
    assert!(!can_save_empty);

    // Type title and click Save.
    cx.update(|window, cx| {
        let v = h.shell.read(cx).rename_overlay().unwrap();
        v.update(cx, |v, cx| v.type_title("  Release prep  ", window, cx));
    });
    settle(cx);
    let save = cx.debug_bounds("rename-save").expect("save button");
    cx.simulate_click(save.center(), Modifiers::none());
    settle(cx);

    assert_eq!(kind(&h.shell, cx), None);
    assert_eq!(h.composer.renames(), vec!["Release prep".to_owned()]);
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("Renamed — title saved locally; remote sync skipped")
    );

    // Plain ok rename shows "Renamed".
    h.composer.set_rename_reply(json!({ "ok": true }));
    send(&h.shell, cx, "/rename");
    cx.update(|window, cx| {
        let v = h.shell.read(cx).rename_overlay().unwrap();
        v.update(cx, |v, cx| v.type_title("Final title", window, cx));
        v.update(cx, |v, cx| v.submit(cx));
    });
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
    assert_eq!(toast(&h.shell, cx).as_deref(), Some("Renamed"));
}

/// `/worktrees` opens the picker, lists worktrees for the session cwd,
/// supports Refresh and "Open session" (closing and toasting), and closes on Escape.
#[test]
fn worktrees_overlay_lists_refreshes_opens_and_closes() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    h.composer.set_cwd("/demo");

    send(&h.shell, cx, "/worktrees");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Worktrees));
    assert!(cx.debug_bounds("worktrees-overlay").is_some());
    assert!(cx.debug_bounds("worktree-0").is_some());
    assert!(cx.debug_bounds("worktree-current-0").is_some());
    assert!(cx.debug_bounds("worktree-1").is_some());

    // Refresh re-fetches worktrees.
    let before = h.overlay_data.requests().len();
    let refresh = cx
        .debug_bounds("worktrees-refresh")
        .expect("refresh button");
    cx.simulate_click(refresh.center(), Modifiers::none());
    settle(cx);
    assert_eq!(h.overlay_data.requests().len(), before + 1);

    // Clicking "Open session" on a non-current worktree closes and toasts.
    let open_btn = cx
        .debug_bounds("worktree-open-1")
        .expect("open button for row 1");
    cx.simulate_click(open_btn.center(), Modifiers::none());
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("New session in /demo/.claude/worktrees/search-ui")
    );

    // Reopening and pressing Escape closes.
    send(&h.shell, cx, "/worktrees");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Worktrees));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
}

/// GF290: opened before the session says its folder, the picker lists it once
/// it does.
#[test]
fn an_open_worktrees_lists_the_folder_the_session_comes_up_in() {
    let mut app = app();
    let (h, cx) = open(&mut app);
    h.composer.set_cwd("");
    send(&h.shell, cx, "/worktrees");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Worktrees));
    assert!(cx.debug_bounds("worktree-0").is_none());

    h.composer.set_cwd("/demo");
    h.shell.update(cx, |_, cx| cx.notify());
    settle(cx);
    settle(cx);
    assert!(cx.debug_bounds("worktree-0").is_some());
    assert!(cx.debug_bounds("worktree-current-0").is_some());
}

/// `/mobile` opens the QR overlay with the Claude mobile app URL, renders the
/// QR code and link, restores composer focus on Escape, and follows theme changes.
#[test]
fn mobile_overlay_renders_qr_and_restores_focus_on_escape() {
    let mut app = app();
    let (h, cx) = open(&mut app);

    // Focus composer first.
    cx.update(|window, cx| {
        let c = h.shell.read(cx).composer().expect("composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);

    send(&h.shell, cx, "/mobile");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::Mobile));
    assert!(cx.debug_bounds("mobile-overlay").is_some());
    assert!(cx.debug_bounds("mobile-qr").is_some());
    assert!(cx.debug_bounds("mobile-link").is_some());

    let (url, has_code) = cx.read(|cx| {
        let v = h.shell.read(cx).mobile_overlay().expect("mobile overlay");
        let v = v.read(cx);
        (v.url().to_owned(), v.code().is_some())
    });
    assert_eq!(url, claudius_overlays::mobile::URL);
    assert!(has_code);

    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);
    let composer_focused = cx.update(|window, cx| {
        h.shell
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(composer_focused, "focus returns to composer after Escape");
}

/// `cc-parity-2.1.269-output-style-command`: `/output-style` lists all four
/// styles, `/output-style concise`
/// PATCHes directly and confirms with `"Output style → Concise"`, and a 500
/// error reports `"Output style change failed: disk full"`.
#[test]
fn cc_parity_2_1_269_output_style_arg_switches_directly_and_reports_failure() {
    let mut app = app();
    let (h, cx) = open(&mut app);

    // 1. No args opens the picker with all 4 styles from the spec.
    send(&h.shell, cx, "/output-style");
    assert_eq!(kind(&h.shell, cx), Some(OverlayKind::OutputStyle));
    for style in ["default", "Proactive", "Concise", "Explanatory", "Learning"] {
        assert!(
            cx.debug_bounds(Box::leak(
                format!("output-style-row-{style}").into_boxed_str()
            ))
            .is_some(),
            "expected output-style-row-{style}"
        );
    }
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(kind(&h.shell, cx), None);

    // 2. `/output-style concise` switches directly without opening the overlay.
    h.composer.set_output_style_reply(FetchOutcome::Response {
        status: 200,
        body: json!({ "ok": true, "outputStyle": "Concise" }).to_string(),
    });
    send(&h.shell, cx, "/output-style concise");
    assert_eq!(kind(&h.shell, cx), None);
    let patch = h
        .composer
        .fetches()
        .into_iter()
        .rev()
        .find(|(m, u, _)| m == "PATCH" && u.ends_with("/output-style"))
        .expect("PATCH /output-style sent");
    assert_eq!(
        serde_json::from_str::<Value>(patch.2.as_deref().unwrap()).unwrap(),
        json!({ "outputStyle": "concise" })
    );
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("Output style \u{2192} Concise")
    );

    // 3. A failed PATCH surfaces the server's error message.
    h.composer.set_output_style_reply(FetchOutcome::Response {
        status: 500,
        body: json!({ "ok": false, "error": "disk full" }).to_string(),
    });
    send(&h.shell, cx, "/output-style concise");
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("Output style change failed: disk full")
    );
}

/// `cc-parity-2.1.275-status-account`: `/status` shows a named account,
/// names the drifted-to account when pinned off default, and falls back to
/// `"ambient environment"` (with no `status-account` selector) when unconfigured.
#[test]
fn cc_parity_2_1_275_status_account_named_drifted_and_ambient() {
    let mut app = app();
    let (h, cx) = open(&mut app);

    // 1. Named account without drift.
    h.composer
        .set_account(json!({ "id": "acct-1", "label": "Personal Max" }));
    send(&h.shell, cx, "/status");
    assert!(cx.debug_bounds("status-account").is_some());
    let rows = cx.read(|cx| {
        status_rows(
            h.shell
                .read(cx)
                .status_overlay()
                .expect("status overlay")
                .read(cx)
                .facts(),
        )
    });
    assert!(rows.iter().any(|r| {
        r.label == "Account"
            && matches!(
                &r.value,
                StatusValue::Account { label, note } if label == "Personal Max" && note.is_none()
            )
    }));
    cx.simulate_keystrokes("escape");
    settle(cx);

    // 2. Drifted account names both the pinned account and the active default.
    h.composer.set_account(json!({
        "id": "acct-1",
        "label": "Work",
        "driftFromActive": { "id": "acct-2", "label": "Personal Max" }
    }));
    send(&h.shell, cx, "/status");
    assert!(cx.debug_bounds("status-account").is_some());
    let rows = cx.read(|cx| {
        status_rows(
            h.shell
                .read(cx)
                .status_overlay()
                .expect("status overlay")
                .read(cx)
                .facts(),
        )
    });
    assert!(rows.iter().any(|r| {
        r.label == "Account"
            && matches!(
                &r.value,
                StatusValue::Account { label, note }
                    if label == "Work" && note.as_deref().is_some_and(|n| n.contains("Personal Max"))
            )
    }));
    cx.simulate_keystrokes("escape");
    settle(cx);

    // 3. No account profile: no `status-account`, falls back to "ambient environment".
    h.composer.clear_account();
    send(&h.shell, cx, "/status");
    assert!(cx.debug_bounds("status-overlay").is_some());
    assert!(cx.debug_bounds("status-account").is_none());
    let rows = cx.read(|cx| {
        status_rows(
            h.shell
                .read(cx)
                .status_overlay()
                .expect("status overlay")
                .read(cx)
                .facts(),
        )
    });
    assert!(rows.iter().any(|r| {
        r.label == "Account"
            && matches!(&r.value, StatusValue::Muted(s) if s == "ambient environment")
    }));
}

/// `cc-parity-2.1.319-rename-warning`: `/rename Auth audit` surfaces the
/// transcript-write warning, reports a failed rename, and shows plain `"Renamed"`
/// when it lands cleanly.
#[test]
fn cc_parity_2_1_319_rename_command_with_arg_warns_fails_and_succeeds() {
    let mut app = app();
    let (h, cx) = open(&mut app);

    // 1. Transcript write failed -> warning toast.
    h.composer.set_rename_reply(json!({
        "ok": true,
        "warning": "The new name may not last: the session transcript could not be updated"
    }));
    send(&h.shell, cx, "/rename Auth audit");
    assert_eq!(kind(&h.shell, cx), None);
    assert_eq!(
        h.composer.renames().last().map(String::as_str),
        Some("Auth audit")
    );
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some(
            "Renamed \u{2014} the new name may not last: the session transcript could not be updated"
        )
    );

    // 2. Rename failed -> error toast.
    h.composer.set_rename_reply(json!({
        "ok": false,
        "error": "disk I/O error"
    }));
    send(&h.shell, cx, "/rename Auth audit");
    assert_eq!(
        toast(&h.shell, cx).as_deref(),
        Some("Rename failed: disk I/O error")
    );

    // 3. Clean rename -> plain "Renamed".
    h.composer.set_rename_reply(json!({ "ok": true }));
    send(&h.shell, cx, "/rename Auth audit");
    assert_eq!(toast(&h.shell, cx).as_deref(), Some("Renamed"));
}
