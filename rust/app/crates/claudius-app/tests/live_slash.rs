//! Slash commands typed in the composer over the live chat (U07d, U10c),
//! in a headless GPUI window over the engine in this process (a temporary
//! HOME, the fake CLI): `/compact` reaches the session as a slash command
//! (the server's `slash_invoked` pill, no user bubble) and the CLI gets
//! it; an unknown `/foo` toasts and never leaves; a path goes out as text;
//! `/help compact` opens the help overlay on `compact`, over the chat's
//! SDK commands (the fake CLI's init reports one Claudius doesn't know,
//! U09q); a bare `/fast`
//! (no model list yet) and `/model` open the status line's model picker
//! while the rail's card is shown, in focus mode `/model` toasts and
//! `/fast` goes to the SDK, as it does once the loaded list says the model
//! has no fast mode; a bare `/goal` opens the goal banner's editor
//! (not in zen); `/clear` moves the tab to a new session that
//! remembers the old one. macOS (the CoreText text system).
//! One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_client::types::Role;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::view::help::HelpContent;
use claudius_status::picker::ModelList;
use claudius_status::view::Popup;
use gpui::{Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use world::world_env;

const LIMIT: Duration = Duration::from_secs(30);

/// A command only the SDK reports (not in `SLASH_COMMANDS`).
const SDK_ONLY: &str = "fake-sdk-only";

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

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

fn transcript_has(st: &ChatState, text: &str) -> bool {
    format!("{:?}", st.messages).contains(text)
}

fn user_bubble(st: &ChatState, text: &str) -> bool {
    st.messages
        .iter()
        .filter(|m| m.role == Role::User)
        .any(|m| format!("{:?}", m.blocks).contains(text))
}

/// Types `text` and presses the Send button.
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

fn popup(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Popup> {
    cx.read(|cx| shell.read(cx).status_view().and_then(|v| v.read(cx).open()))
}

fn close_popup(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.read(|cx| shell.read(cx).status_view())
        .unwrap()
        .update(cx, |v, cx| v.close(cx));
    settle(cx);
}

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

#[test]
fn slash_commands_reach_the_live_session_as_the_ts_sends_them() {
    // The init's `slash_commands` gain an SDK-only command (the fake CLI's
    // default is `clear` / `compact`, both in Claudius's own table).
    let script = format!(r#"{{"init":{{"slash_commands":["clear","compact","{SDK_ONLY}"]}}}}"#);
    let w = world_env(
        test_bins::fake_claude(),
        &["Alpha"],
        false,
        &[("FAKE_CLAUDE_SCRIPT", &script)],
    );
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

    let s1 = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending && !st.slash_commands.is_empty()).then(|| st.session_id.clone())?
    });
    wait(cx, "the composer bound to it", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            (c.read(cx).model().session_id() == Some(s1.as_str())).then_some(())
        })
    });

    // ── `/compact` goes out as a slash command: the server's pill, no
    // user bubble, and the CLI gets the text
    send(&shell, cx, "/compact");
    wait(cx, "the slash pill and the CLI's reply", |cx| {
        let st = chat(&shell, cx)?;
        let pill = format!("{:?}", st.system_entries).contains("Running /compact");
        (pill && transcript_has(&st, "echo:/compact") && !st.pending).then_some(())
    });
    let st = chat(&shell, cx).unwrap();
    assert!(
        !user_bubble(&st, "/compact"),
        "a slash command has no user bubble"
    );

    // ── an unknown `/foo` toasts and never leaves
    send(&shell, cx, "/foo");
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("Unknown command: /foo \u{2014} type / to see what's available")
    );
    // … and stays in the box (GF1076)
    let left = cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).model().value().to_owned()
    });
    assert_eq!(left, "/foo");
    cx.simulate_keystrokes("cmd-a backspace");
    settle(cx);

    // ── a path is prose: it goes out as text, with its bubble
    send(&shell, cx, "/usr/bin/env ls");
    wait(cx, "the path's echo", |cx| {
        let st = chat(&shell, cx)?;
        (transcript_has(&st, "echo:/usr/bin/env ls") && !st.pending).then_some(())
    });
    let st = chat(&shell, cx).unwrap();
    assert!(user_bubble(&st, "/usr/bin/env ls"));
    assert!(
        !transcript_has(&st, "/foo"),
        "`/foo` never reached the session"
    );

    // ── `/help compact` opens the help overlay on its usage, over the
    // live chat's commands
    assert!(
        chat(&shell, cx)
            .unwrap()
            .slash_commands
            .iter()
            .any(|c| c == SDK_ONLY),
        "the init reported the SDK-only command"
    );
    send(&shell, cx, "/help compact");
    let help = cx.read(|cx| {
        let v = shell.read(cx).help_overlay()?;
        match v.read(cx).content() {
            HelpContent::Commands(m) => Some((
                m.topic().map(str::to_owned),
                m.all()
                    .iter()
                    .find(|c| c.name == SDK_ONLY)
                    .map(|c| c.description.clone()),
            )),
            HelpContent::Shortcuts(_) => None,
        }
    });
    // `HelpOverlay`'s `all` merges the session's commands
    // (`sdkSlashCommands={session.slashCommands}`, ChatSurface.tsx:3006;
    // slash-commands.ts:445 `mergeSuggestions`): the SDK-only command is
    // listed, as the SDK's.
    assert_eq!(
        help,
        Some((Some("compact".into()), Some("Provided by the SDK.".into())))
    );
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Help)
    );
    cx.simulate_keystrokes("escape");
    settle(cx);

    // ── the card (the rail) claims a bare `/fast` before its picker has
    // loaded a list (support unknown): the picker opens, nothing is sent
    wait(cx, "the rail's card", |cx| {
        cx.read(|cx| {
            let r = shell.read(cx).rail_view()?;
            r.read(cx).model().is_some().then_some(())
        })
    });
    let sent = chat(&shell, cx).unwrap().messages.len();
    send(&shell, cx, "/fast");
    assert_eq!(popup(&shell, cx), Some(Popup::Model));
    assert_eq!(chat(&shell, cx).unwrap().messages.len(), sent);
    close_popup(&shell, cx);

    // ── a bare `/model` opens the status line's model picker
    send(&shell, cx, "/model");
    assert_eq!(popup(&shell, cx), Some(Popup::Model));
    close_popup(&shell, cx);

    // ── focus mode hides the rail, so no card claims them: a bare
    // `/model` toasts, a bare `/fast` goes to the SDK; `/focus off` is back
    send(&shell, cx, "/focus focus");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Focus
    );
    send(&shell, cx, "/model");
    assert_eq!(popup(&shell, cx), None);
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("Pass a model id, e.g. /model claude-sonnet-4-6")
    );
    send(&shell, cx, "/fast");
    assert_eq!(popup(&shell, cx), None);
    wait(cx, "the `/fast` slash send", |cx| {
        let st = chat(&shell, cx)?;
        let pill = format!("{:?}", st.system_entries).contains("Running /fast");
        (pill && transcript_has(&st, "echo:/fast") && !st.pending).then_some(())
    });
    send(&shell, cx, "/focus off");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Off
    );

    // ── the card again, now with the list the first `/fast` loaded: the
    // fake's `fake-model` has no fast mode, so the card doesn't claim a
    // bare `/fast` and it goes to the SDK
    wait(cx, "the picker's model list", |cx| {
        cx.read(|cx| {
            let v = shell.read(cx).status_view()?;
            matches!(v.read(cx).models(), ModelList::Loaded(_)).then_some(())
        })
    });
    send(&shell, cx, "/fast");
    assert_eq!(popup(&shell, cx), None);
    wait(cx, "the second `/fast` slash send", |cx| {
        let st = chat(&shell, cx)?;
        let n = format!("{:?}", st.messages).matches("echo:/fast").count();
        (n == 2 && !st.pending).then_some(())
    });

    // ── a bare `/goal` opens the goal banner's editor; in zen the banner
    // isn't mounted and it does nothing
    let editing = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            shell
                .read(cx)
                .goal_view()
                .is_some_and(|g| g.read(cx).editing())
        })
    };
    assert!(!editing(cx));
    send(&shell, cx, "/goal");
    assert!(editing(cx));
    let goal = cx.read(|cx| shell.read(cx).goal_view()).unwrap();
    goal.update(cx, |g, cx| g.cancel_edit(cx));
    settle(cx);
    send(&shell, cx, "/zen");
    send(&shell, cx, "/goal");
    assert!(!editing(cx));
    send(&shell, cx, "/zen");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().focus()),
        FocusLevel::Off
    );

    // ── `/clear`: the tab moves to a new session, which remembers the
    // old one for `/rewind`
    send(&shell, cx, "/clear");
    let s2 = wait(cx, "the new session", |cx| {
        let st = chat(&shell, cx)?;
        let id = st.session_id.clone()?;
        (id != s1 && st.ready).then_some(id)
    });
    wait(cx, "the composer on the new session", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            let m = c.read(cx).model();
            (m.session_id() == Some(s2.as_str())
                && m.cleared_from(&s2).as_deref() == Some(s1.as_str()))
            .then_some(())
        })
    });

    w.shutdown();
}
