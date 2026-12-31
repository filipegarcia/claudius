//! GF138 in the shell, over the engine in this process (a temporary HOME
//! and config dir, the fake CLI): a tab restored from disk is woken by a
//! message and opens with its last 20 turns; scrolling to the top pages the
//! earlier ones in, in the main pane and in the split pane, each from its
//! own chat. macOS (the CoreText text system). One test: one world per
//! process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::{OpenTabsPut, ShellData, Workspace};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptView;
use claudius_chat::rows::Row;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use futures::executor::block_on;
use gpui::{
    Entity, Focusable as _, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use sessions_seed::{Spec, message_uuid, project_dir, transcript};

const LIMIT: Duration = Duration::from_secs(30);
const A: &str = "a23a0000-0000-4000-8000-00000000000a";
const B: &str = "b23b0000-0000-4000-8000-00000000000b";
/// Exchanges on disk: 80 messages, more than the live tail and a page.
const TURNS: usize = 40;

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
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx))) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn idle_for(cx: &mut VisualTestContext, d: Duration) {
    let t0 = Instant::now();
    while t0.elapsed() < d {
        settle(cx);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Session `id`'s transcript, as the desktop app's CLI left it.
fn seed_on_disk(ws: &Workspace, n: usize, id: &str) {
    let turns: Vec<(String, String)> = (0..TURNS)
        .map(|i| {
            (
                format!("question {i}"),
                format!("answer {i}\n\nin a few\n\nparagraphs"),
            )
        })
        .collect();
    let turns: Vec<(&str, &str)> = turns.iter().map(|(q, a)| (&**q, &**a)).collect();
    let spec = Spec {
        branch: "main",
        turns: &turns,
        ago: Duration::from_secs(600),
    };
    let (text, _) = transcript(&ws.root_path, n, &spec);
    let dir = project_dir(&ws.root_path);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.jsonl")),
        text.replace("$SESSION_ID", id),
    )
    .unwrap();
}

fn awake_on(chat: Option<&LiveChat>, id: &str) -> Option<LiveChat> {
    let chat = chat?;
    let st = chat.state();
    (!chat.is_resting()
        && st.session_id.as_deref() == Some(id)
        && st.ready
        && !st.replaying
        && !st.pending)
        .then(|| chat.clone())
}

fn has_more(st: &ChatState) -> bool {
    claudius_chat::text::truthy(st.has_more_above.as_ref())
}

fn uuids(st: &ChatState) -> Vec<String> {
    st.messages.iter().map(|m| m.uuid.clone()).collect()
}

/// One wheel event over `view`, `dy` px up.
fn wheel_up(cx: &mut VisualTestContext, view: &Entity<TranscriptView>, dy: f32) {
    let b = cx.read(|cx| view.read(cx).list_state().viewport_bounds());
    cx.simulate_event(ScrollEvent {
        position: b.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    settle(cx);
}

/// `chat` shows its live tail in `view`: scrolling to the top pages the
/// rest in, a page at a time, without moving what is read.
fn pages_in(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    view: &Entity<TranscriptView>,
    chat: &LiveChat,
    n: usize,
) {
    let tail = uuids(&chat.state());
    assert!(has_more(&chat.state()), "more above: {tail:?}");
    assert!(!tail.contains(&message_uuid(n, 0)));
    // Opened at the bottom: nothing is paged in by itself.
    idle_for(cx, Duration::from_millis(400));
    assert_eq!(uuids(&chat.state()), tail);
    assert!(cx.read(|cx| view.read(cx).following()));

    let above = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            f32::from(
                -view
                    .read(cx)
                    .list_state()
                    .scroll_px_offset_for_scrollbar()
                    .y,
            )
        })
    };
    let mut wheels = 0;
    // The engine can answer while the window settles.
    let asked = |c: &LiveChat| c.state().loading_older || c.state().messages.len() > tail.len();
    while !asked(chat) {
        let dy = (above(cx) - 249.).clamp(1., 300.);
        wheel_up(cx, view, dy);
        wheels += 1;
        assert!(wheels < 200, "never got near the top");
    }
    // The page lands above the old head, once, and the reader isn't
    // thrown to its start.
    wait(cx, shell, "the older page", |_| {
        let st = chat.state();
        (st.messages.len() > tail.len() && !st.loading_older).then_some(())
    });
    idle_for(cx, Duration::from_millis(400));
    let st = chat.state();
    let now = uuids(&st);
    assert!(now.ends_with(&tail), "the tail is as it was");
    assert!(now.len() <= tail.len() + 50, "one page: {}", now.len());
    assert!(above(cx) > 250., "the reader is away from the new top");
    let (first, rows) = cx.read(|cx| {
        let v = view.read(cx);
        let top = v.list_state().logical_scroll_top();
        (
            v.transcript().rows[top.item_ix].key(),
            v.transcript().rows.len(),
        )
    });
    assert!(rows > tail.len());
    assert!(
        tail[..4].iter().any(|u| first == format!("m:{u}")),
        "reading {first}"
    );

    // On to the beginning: every message, once.
    let t0 = Instant::now();
    while has_more(&chat.state()) {
        wheel_up(cx, view, 300.);
        assert!(t0.elapsed() < LIMIT, "never got to the beginning");
    }
    settle(cx);
    let all = uuids(&chat.state());
    assert_eq!(all[0], message_uuid(n, 0));
    let mut unique = all.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), all.len());
    let rows = cx.read(|cx| view.read(cx).transcript().rows.clone());
    assert!(matches!(rows[0], Row::Beginning), "{:?}", rows[0]);
}

fn send(cx: &mut VisualTestContext, shell: &Entity<Shell>, split: bool, text: &str) {
    let composer = cx.read(|cx| {
        let s = shell.read(cx);
        if split {
            s.split_composer()
        } else {
            s.composer()
        }
        .expect("a composer")
    });
    cx.update(|window, cx| {
        let f = composer.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    composer.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

#[test]
fn a_woken_tab_and_the_split_pane_page_older_messages_in() {
    let w = world::world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].clone();
    seed_on_disk(&ws, 0, A);
    seed_on_disk(&ws, 1, B);
    block_on(w.data.put_open_tabs(
        &ws.id,
        OpenTabsPut {
            tabs: Some(vec![A.into(), B.into()]),
            active_id: Some(Some(A.into())),
            pinned: Some(vec![]),
            label_max_width: None,
        },
    ))
    .unwrap();

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        std::sync::Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: std::sync::Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    // ── the restored tab rests on its picture off disk, which is whole
    wait(cx, &shell, "the chat resting on A", |s| {
        let r = s.live_chat()?.resting()?;
        (r.session == A && r.transcript.is_some() && s.has_transcript(A)).then_some(())
    });
    settle(cx);
    let view = cx.read(|cx| shell.read(cx).chat_view(A).expect("A's view"));
    assert!(!matches!(
        cx.read(|cx| view.read(cx).transcript().rows[0].clone()),
        Row::Older { .. }
    ));

    // ── a message wakes it: the live tail, with more above
    send(cx, &shell, false, "carry on");
    let chat = wait(cx, &shell, "the chat awake on A", |s| {
        awake_on(s.live_chat(), A).filter(|c| has_more(&c.state()))
    });
    pages_in(cx, &shell, &view, &chat, 0);

    // ── B in the split pane, on its own chat
    shell.update(cx, |s, cx| s.open_in_split(B, cx));
    settle(cx);
    let split = wait(cx, &shell, "the split pane's chat on B", |s| {
        awake_on(s.split_live_chat(), B).filter(|c| has_more(&c.state()))
    });
    assert!(!split.ptr_eq(&chat));
    let view = wait(cx, &shell, "the split pane's view", |s| {
        s.split_chat_view(B)
    });
    let main_before = uuids(&chat.state());
    pages_in(cx, &shell, &view, &split, 1);
    assert_eq!(uuids(&chat.state()), main_before, "only the split paged");

    w.shutdown();
}
