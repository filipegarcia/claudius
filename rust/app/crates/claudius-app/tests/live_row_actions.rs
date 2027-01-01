//! The transcript rows' own controls over the live chat (U27), in a
//! headless GPUI window over the engine in this process (a temporary HOME,
//! the fake CLI answering `rewind_files` as scripted): a prompt's Restore
//! files previews and restores over `/api/sessions/<id>/rewind` (the CLI
//! sees a dry run, then the real one), the working row's tip runs its
//! command through the composer and × lands in the store's file, the
//! launch is counted there, and Rewind here forks the session over
//! `/api/sessions/fork` and opens the fork. macOS (the CoreText text
//! system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptView;
use claudius_chat::message_actions::RewindPhase;
use claudius_chat::spinner::Line;
use claudius_chat::view::RowAction;
use claudius_client::state::ChatState;
use claudius_client::{DisplayBlock, Role};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, Focusable as _, KeyUpEvent, Keystroke, Modifiers, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::{gated_turn, open_gate};

const LIMIT: Duration = Duration::from_secs(30);

const REWIND: &str = r#"{"control":{"rewind_files":{"canRewind":true,"filesChanged":["src/a.ts","b.md"],"insertions":3,"deletions":1,"skippedLinks":2}}}"#;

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

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Focus back in the composer's box (the dialog's buttons had it).
fn focus_composer(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let h = c.read(cx).editor().read(cx).focus_handle(cx);
        window.focus(&h, cx);
    });
    settle(cx);
}

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

fn view(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Entity<TranscriptView>> {
    cx.read(|cx| {
        let s = shell.read(cx);
        s.chat_view(&s.chat_tab()?)
    })
}

/// The user prompt `text`'s uuid.
fn prompt_uuid(st: &ChatState, text: &str) -> Option<String> {
    st.messages.iter().find_map(|m| {
        let t: String = m.blocks.iter().filter_map(DisplayBlock::as_text).collect();
        (m.role == Role::User && t == text).then(|| m.uuid.clone())
    })
}

/// The store's file, as the shell wrote it.
fn stored(root: &Path, key: &str) -> Option<String> {
    claudius_app::store::flush(Duration::from_secs(5));
    let text = std::fs::read_to_string(root.join("local-storage.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get(key)?.as_str().map(str::to_owned)
}

/// The `rewind_files` control requests the CLI saw.
fn rewinds(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(root.join("control-log.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["request"]["subtype"] == "rewind_files")
        .map(|v| v["request"].clone())
        .collect()
}

#[test]
fn the_rows_actions_reach_the_server_the_composer_and_the_store() {
    let w = world_extra::world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", REWIND)],
    );
    let root = w.root.path().to_path_buf();
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(root.join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── boot: the session is ready; this launch is counted in the store
    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    let v = wait(cx, "the transcript view", |cx| view(&shell, cx));
    assert_eq!(stored(&root, "claudius.startupCount").as_deref(), Some("1"));
    assert_eq!(cx.read(|cx| v.read(cx).tip_context().startup_count), 1.0);

    // ── a prompt
    cx.simulate_input("hello rows");
    cx.simulate_keystrokes("enter");
    let uuid = wait(cx, "the echo", |cx| {
        let st = chat(&shell, cx)?;
        (format!("{:?}", st.messages).contains("echo:hello rows") && !st.pending)
            .then(|| prompt_uuid(&st, "hello rows"))?
    });
    assert_eq!(
        cx.read(|cx| v.read(cx).chat_session_id().map(str::to_owned)),
        Some(s1.clone())
    );
    let key = format!("m:{uuid}");
    let hover = |cx: &mut VisualTestContext| {
        v.update(cx, |v, cx| v.set_hovered(&key, true, cx));
        settle(cx);
    };

    // ── Restore files: the dry run's preview, then the real rewind
    hover(cx);
    click(cx, "restore-files-button");
    wait(cx, "the preview", |cx| {
        cx.debug_bounds("restore-files-preview").map(|_| ())
    });
    assert!(cx.debug_bounds("restore-files-list").is_some());
    // Back from another app, the keys are still the dialog's (GF636).
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    settle(cx);
    assert!(cx.update(|window, cx| v.read(cx).restore_dialog_has_focus(window, cx)));
    click(cx, "restore-confirm");
    wait(cx, "the result", |cx| {
        cx.debug_bounds("restore-files-done").map(|_| ())
    });
    assert!(cx.debug_bounds("rewind-skipped-links-warning").is_some());
    let Some(RewindPhase::Done(r)) = cx.read(|cx| v.read(cx).rewind().map(|r| r.phase.clone()))
    else {
        panic!("the done phase");
    };
    assert_eq!(r.files_changed, ["src/a.ts", "b.md"]);
    assert_eq!(r.skipped_links, Some(2.0));
    click(cx, "restore-done");
    assert!(cx.debug_bounds("restore-files-dialog").is_none());

    let sent = rewinds(&root);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent.iter().all(|r| r["user_message_id"] == uuid.as_str()));
    assert_eq!(sent[0]["dry_run"], true, "the preview's dry run");
    assert_ne!(sent[1]["dry_run"], true, "the real rewind");

    // ── One Escape with the dialog over the find bar closes both: the
    // dialog's and ChatSurface's `keydown` listeners are both on `window`
    // and neither stops it (U27c)
    let find_open =
        |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).transcript_search_open());
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(find_open(cx));
    hover(cx);
    click(cx, "restore-files-button");
    wait(cx, "the preview, over the find bar", |cx| {
        cx.debug_bounds("restore-files-preview").map(|_| ())
    });
    assert!(find_open(cx));
    assert!(cx.update(|window, cx| v.read(cx).restore_dialog_has_focus(window, cx)));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("restore-files-dialog").is_none());
    assert!(!find_open(cx), "the find bar closes with the dialog");
    let focus_both = cx.update(|window, cx| window.focused(cx));
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
    });
    // Without the find bar, Escape still just closes the dialog.
    hover(cx);
    click(cx, "restore-files-button");
    wait(cx, "the preview", |cx| {
        cx.debug_bounds("restore-files-preview").map(|_| ())
    });
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("restore-files-dialog").is_none());
    assert!(!find_open(cx));
    // The focus goes back where the dialog alone leaves it.
    let focus_dialog = cx.update(|window, cx| window.focused(cx));
    assert!(focus_dialog.is_some());
    assert_eq!(focus_both, focus_dialog);
    // The find bar alone: its Escape (unchanged).
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(find_open(cx));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!find_open(cx));
    assert_eq!(rewinds(&root).len(), 4, "two more previews, each a dry run");

    // ── a turn that runs until its gate opens: the working row's tip
    // (the roll lands on /skills); its command opens the overlay through
    // the composer, × goes to the store's file
    let mut rolls: VecDeque<f64> = [0.1].into_iter().collect();
    v.update(cx, |v, _| {
        v.set_tip_rng(Box::new(move || rolls.pop_front().unwrap_or(0.5)))
    });
    let gate = root.join("gate-rows");
    focus_composer(&shell, cx);
    cx.simulate_input(&gated_turn(&gate));
    cx.simulate_keystrokes("enter");
    wait(cx, "the tip under the working row", |cx| {
        cx.debug_bounds("spinner-tip").map(|_| ())
    });
    let Some(Line::Tip { id, command, .. }) = cx.read(|cx| v.read(cx).tip_line()) else {
        panic!("a tip");
    };
    assert_eq!(
        (id.as_str(), command.as_deref()),
        ("skills", Some("/skills"))
    );
    click(cx, "spinner-tip-command");
    wait(cx, "the skills overlay", |cx| {
        cx.read(|cx| shell.read(cx).overlay_kind())
            .filter(|k| *k == OverlayKind::Skills)
    });
    cx.simulate_keystrokes("escape");
    settle(cx);
    click(cx, "spinner-tip-dismiss");
    wait(cx, "the dismissal in the store's file", |cx| {
        settle(cx);
        (stored(&root, "claudius.tipDismissals").as_deref() == Some(r#"["skills"]"#)).then_some(())
    });
    assert_ne!(
        cx.read(|cx| v.read(cx).tip_line()),
        None,
        "the row still shows a tip"
    );
    open_gate(&gate);
    wait(cx, "the turn's end", |cx| {
        let st = chat(&shell, cx)?;
        (!st.pending).then_some(())
    });
    assert_eq!(cx.read(|cx| v.read(cx).tip_line()), None);

    // ── Rewind here: the fork of the session's transcript opens
    let projects = root.join("config").join("projects").join("rows");
    std::fs::create_dir_all(&projects).unwrap();
    let line = json!({
        "type": "user", "uuid": uuid, "parentUuid": null, "sessionId": s1,
        "timestamp": "2026-12-06T10:00:00.000Z", "cwd": "/tmp",
        "message": {"role": "user", "content": "hello rows"},
    });
    std::fs::write(projects.join(format!("{s1}.jsonl")), format!("{line}\n")).unwrap();
    hover(cx);
    click(cx, "user-message-rewind");
    let forked = wait(cx, "the fork open", |cx| {
        let acts = cx.read(|cx| v.read(cx).row_actions().to_vec());
        if let Some(t) = acts.iter().find(|a| matches!(a, RowAction::Toast(_))) {
            panic!("the fork failed: {t:?}");
        }
        let st = chat(&shell, cx)?;
        st.session_id.clone().filter(|s| *s != s1)
    });
    assert!(projects.join(format!("{forked}.jsonl")).is_file());
    let route = cx.read(|cx| format!("{:?}", shell.read(cx).state().route()));
    assert!(route.contains(&forked), "{route}");

    w.shutdown();
}
