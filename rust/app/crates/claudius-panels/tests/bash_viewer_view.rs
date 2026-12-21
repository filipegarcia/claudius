//! The output viewer (U28a, `BashViewer.tsx`) in a headless GPUI window
//! (`TestAppContext`, CoreText for real glyph widths) over a
//! [`FixtureStatus`]: its header (command, status chip, elapsed time, id),
//! the note, the output and its empty state; it follows the chat (a new
//! poll, a kill), its clock ticks, "Copy output" copies and turns
//! "Copied!", every way to close asks the host, and new output scrolls in
//! only while the reader is near the bottom. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_client::state::ChatState;
use claudius_client::types::{BackgroundBash, DisplayMessage};
use claudius_gpui_theme::ThemeName;
use claudius_panels::bash_viewer::{COPIED, COPY, EMPTY, NOTE};
use claudius_panels::{BashViewerEvent, BashViewerView};
use claudius_status::{FixtureStatus, StatusTarget};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// The fixture's clock: the shell started 75 s before.
const T0: f64 = 1_795_683_600_000.0;
const STARTED: f64 = T0 - 75_000.;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    cx
}

struct Host {
    viewer: Option<Entity<BashViewerView>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.viewer.clone())
    }
}

struct Opened<'a> {
    viewer: Entity<BashViewerView>,
    events: Arc<Mutex<Vec<BashViewerEvent>>>,
    cx: &'a mut VisualTestContext,
}

fn shell(bash_id: Option<&str>) -> BackgroundBash {
    BackgroundBash {
        tool_use_id: "toolu_b".into(),
        bash_id: bash_id.map(str::to_owned),
        command: "npm run dev -- --port 3000".into(),
        started_at: STARTED,
        killed: None,
        timed_out_after_ms: None,
        ends_with_agent_final_response: None,
    }
}

fn call(id: &str, name: &str, input: Value, result: &str) -> Arc<DisplayMessage> {
    Arc::new(
        serde_json::from_value(json!({
            "uuid": format!("m-{id}"),
            "role": "assistant",
            "blocks": [{"kind": "tool_use", "id": id, "name": name, "input": input,
                "result": {"content": result}}]
        }))
        .unwrap(),
    )
}

/// A chat with the shell launched (its ack naming `bash_7`) and polled once.
fn chat() -> Arc<FixtureStatus> {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| {
        s.background_bashes
            .insert("toolu_b".into(), shell(Some("bash_7")));
        s.messages = vec![
            call(
                "toolu_b",
                "Bash",
                json!({"command": "npm run dev", "run_in_background": true}),
                "bash_id: bash_7",
            ),
            call(
                "toolu_o1",
                "BashOutput",
                json!({"bash_id": "bash_7"}),
                "> dev\nready on :3000",
            ),
        ];
    });
    chat
}

fn open<'a>(
    app: &'a mut TestAppContext,
    chat: &Arc<FixtureStatus>,
    opened: BackgroundBash,
) -> Opened<'a> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let target: Arc<dyn StatusTarget> = chat.clone();
    // The window at its size first: the viewer opens at the bottom of
    // its first layout.
    let (host, cx) = app.add_window_view(|_, _| Host { viewer: None });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    let viewer = cx.update(|window, cx| {
        host.update(cx, |h, cx| {
            let viewer = cx.new(|cx| {
                let mut v = BashViewerView::new(target, opened, ThemeName::Dark, cx);
                v.set_now(T0, cx);
                v
            });
            cx.subscribe(&viewer, move |_, _, e: &BashViewerEvent, _| {
                ev.lock().unwrap().push(*e)
            })
            .detach();
            window.focus(&viewer.read(cx).focus_handle(), cx);
            h.viewer = Some(viewer.clone());
            cx.notify();
            viewer
        })
    });
    settle(cx);
    Opened { viewer, events, cx }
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

fn model<R>(
    o: &mut Opened,
    f: impl FnOnce(&claudius_panels::bash_viewer::BashViewerModel) -> R,
) -> R {
    let v = o.viewer.clone();
    o.cx.update(|_, cx| f(v.read(cx).model()))
}

#[test]
fn it_shows_the_command_its_status_elapsed_time_id_and_output() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, shell(None));
    for sel in [
        "bash-viewer",
        "bash-viewer-backdrop",
        "bash-viewer-title",
        "bash-viewer-command",
        "bash-viewer-subtitle",
        "bash-viewer-status",
        "bash-viewer-elapsed",
        "bash-viewer-id",
        "bash-viewer-note",
        "bash-viewer-output",
        "bash-viewer-copy",
        "bash-viewer-close-button",
        "bash-viewer-close",
    ] {
        assert!(drawn(o.cx, sel), "{sel}");
    }
    // The chat's copy of the shell (with its id), not the one handed over.
    let (title, status, elapsed, id, out) = model(&mut o, |m| {
        (
            m.title.clone(),
            m.status,
            m.elapsed.clone(),
            m.id.clone(),
            m.out.clone(),
        )
    });
    assert_eq!(title, "npm run dev -- --port 3000");
    assert_eq!(status, "running");
    assert_eq!(elapsed, "1m 15s");
    assert_eq!(id.as_deref(), Some("id bash_7"));
    assert_eq!(out, "bash_id: bash_7\n> dev\nready on :3000");
    assert_eq!(
        NOTE,
        "Output is captured from the agent's most recent BashOutput poll. Ask Claude to re-check the shell to see fresh lines."
    );
    // `width={720}` in a 1280 px window.
    let panel = o.cx.debug_bounds("bash-viewer").unwrap();
    assert_eq!(f32::from(panel.size.width), 720.);
    // The chip and the elapsed time sit in the subtitle's line, over the
    // title.
    let sub = o.cx.debug_bounds("bash-viewer-subtitle").unwrap();
    let chip = o.cx.debug_bounds("bash-viewer-status").unwrap();
    let title_box = o.cx.debug_bounds("bash-viewer-title").unwrap();
    assert!(sub.contains(&chip.center()));
    assert!(sub.bottom() <= title_box.top());
    // The output sits between the note and the footer.
    let note = o.cx.debug_bounds("bash-viewer-note").unwrap();
    let out_box = o.cx.debug_bounds("bash-viewer-output").unwrap();
    let copy = o.cx.debug_bounds("bash-viewer-copy").unwrap();
    assert!(note.bottom() <= out_box.top() && out_box.bottom() <= copy.top());
    // Close is pushed right (`ml-auto`).
    let close = o.cx.debug_bounds("bash-viewer-close-button").unwrap();
    assert!(close.left() > copy.right() + px(400.));
}

#[test]
fn a_shell_with_nothing_captured_shows_the_empty_note_and_no_id() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let mut o = open(&mut app, &chat, shell(None));
    let (id, out, shown) = model(&mut o, |m| {
        (m.id.clone(), m.out.clone(), m.shown().to_owned())
    });
    assert_eq!(id, None);
    assert_eq!(out, "");
    assert_eq!(shown, EMPTY);
    assert!(!drawn(o.cx, "bash-viewer-id"));
    assert!(drawn(o.cx, "bash-viewer-output"));
}

#[test]
fn without_the_chat_it_shows_the_shell_it_was_handed() {
    let mut app = app();
    let chat = FixtureStatus::with_state(None);
    let mut b = shell(Some("bash_9"));
    b.killed = Some(true);
    let mut o = open(&mut app, &chat, b);
    let (status, id, shown) = model(&mut o, |m| (m.status, m.id.clone(), m.shown().to_owned()));
    assert_eq!(status, "killed");
    assert_eq!(id.as_deref(), Some("id bash_9"));
    assert_eq!(shown, EMPTY);
}

#[test]
fn it_follows_the_chat_a_new_poll_and_a_kill() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, shell(None));
    chat.update(|s: &mut ChatState| {
        s.messages.push(call(
            "toolu_o2",
            "BashOutput",
            json!({"bash_id": "bash_7"}),
            "GET / 200",
        ));
    });
    settle(o.cx);
    assert_eq!(
        model(&mut o, |m| m.out.clone()),
        "bash_id: bash_7\n> dev\nready on :3000\nGET / 200"
    );
    chat.update(|s: &mut ChatState| {
        s.background_bashes.get_mut("toolu_b").unwrap().killed = Some(true);
    });
    settle(o.cx);
    assert_eq!(model(&mut o, |m| (m.status, m.killed)), ("killed", true));
    // The shell left the chat: the one handed over (no id), no matching
    // poll any more but the launch's own result.
    chat.update(|s: &mut ChatState| {
        s.background_bashes.clear();
    });
    settle(o.cx);
    assert_eq!(
        model(&mut o, |m| (m.status, m.id.clone(), m.out.clone())),
        ("running", None, "bash_id: bash_7".to_owned())
    );
}

#[test]
fn the_elapsed_time_ticks_every_second() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, shell(None));
    assert_eq!(model(&mut o, |m| m.elapsed.clone()), "1m 15s");
    let ticks = o.cx.update(|_, cx| o.viewer.read(cx).ticks());
    o.cx.executor().advance_clock(Duration::from_millis(1000));
    settle(o.cx);
    assert_eq!(model(&mut o, |m| m.elapsed.clone()), "1m 16s");
    o.cx.executor().advance_clock(Duration::from_millis(44_000));
    settle(o.cx);
    assert_eq!(model(&mut o, |m| m.elapsed.clone()), "2m");
    let after = o.cx.update(|_, cx| o.viewer.read(cx).ticks());
    assert_eq!(after - ticks, 45);
}

#[test]
fn copy_output_puts_the_output_on_the_clipboard_and_reads_copied() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, shell(None));
    let label = |o: &mut Opened| {
        let v = o.viewer.clone();
        o.cx.update(|_, cx| claudius_panels::bash_viewer::copy_label(v.read(cx).copies()))
    };
    assert_eq!(label(&mut o), COPY);
    click(o.cx, "bash-viewer-copy");
    let clip =
        o.cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(
        clip.as_deref(),
        Some("bash_id: bash_7\n> dev\nready on :3000")
    );
    assert_eq!(label(&mut o), COPIED);
    click(o.cx, "bash-viewer-copy");
    assert_eq!(o.cx.update(|_, cx| o.viewer.read(cx).copies()), 2);
    assert_eq!(label(&mut o), COPIED);
    // Copying never closes it.
    assert!(o.events.lock().unwrap().is_empty());
}

#[test]
fn copying_nothing_copies_the_empty_string() {
    let mut app = app();
    let chat = FixtureStatus::new("s1");
    let o = open(&mut app, &chat, shell(None));
    o.cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into())));
    click(o.cx, "bash-viewer-copy");
    let clip =
        o.cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    // `writeText("")`: what was there is gone.
    assert_eq!(clip.unwrap_or_default(), "");
}

#[test]
fn the_x_close_escape_and_the_backdrop_each_ask_to_close() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, shell(None));
    click(o.cx, "bash-viewer-close");
    assert_eq!(o.events.lock().unwrap().len(), 1);
    click(o.cx, "bash-viewer-close-button");
    assert_eq!(o.events.lock().unwrap().len(), 2);
    o.cx.simulate_keystrokes("escape");
    settle(o.cx);
    assert_eq!(o.events.lock().unwrap().len(), 3);
    // The dimmed layer outside the panel; a click on the panel doesn't.
    click(o.cx, "bash-viewer-note");
    assert_eq!(o.events.lock().unwrap().len(), 3);
    o.cx.simulate_click(point(px(20.), px(880.)), Modifiers::default());
    settle(o.cx);
    let events = o.events.lock().unwrap().clone();
    assert_eq!(events, vec![BashViewerEvent::Close; 4]);
}

/// A shell whose output is taller than the `<pre>`.
fn long_chat() -> Arc<FixtureStatus> {
    let chat = chat();
    let lines: Vec<String> = (0..200).map(|i| format!("line {i}")).collect();
    chat.update(|s| {
        s.messages.push(call(
            "toolu_o2",
            "BashOutput",
            json!({"bash_id": "bash_7"}),
            &lines.join("\n"),
        ));
    });
    chat
}

fn poll(chat: &FixtureStatus, id: &str, text: &str) {
    let (id, text) = (id.to_owned(), text.to_owned());
    chat.update(move |s| {
        s.messages
            .push(call(&id, "BashOutput", json!({"bash_id": "bash_7"}), &text));
    });
}

fn scroll(o: &mut Opened) -> (f32, f32) {
    let v = o.viewer.clone();
    o.cx.update(|_, cx| {
        let h = v.read(cx).scroll_handle();
        (f32::from(h.offset().y), f32::from(h.max_offset().y))
    })
}

#[test]
fn it_opens_at_the_bottom_and_new_output_follows_only_near_it() {
    let mut app = app();
    let chat = long_chat();
    let mut o = open(&mut app, &chat, shell(None));
    let (y, max) = scroll(&mut o);
    assert!(max > 100., "the output overflows: {max}");
    assert_eq!(y, -max, "opens at the bottom");
    assert!(o.cx.update(|_, cx| o.viewer.read(cx).near_bottom()));

    // Near the bottom: a new poll scrolls to the new bottom.
    poll(&chat, "toolu_o3", "more\nmore\nmore\nmore\nmore");
    settle(o.cx);
    let (y, max2) = scroll(&mut o);
    assert!(max2 > max);
    assert_eq!(y, -max2, "follows the new output");

    // Scrolled up: a new poll leaves the reader where they are.
    let v = o.viewer.clone();
    o.cx.update(|_, cx| {
        v.read(cx)
            .scroll_handle()
            .set_offset(point(px(0.), px(-40.)))
    });
    settle(o.cx);
    assert!(!o.cx.update(|_, cx| o.viewer.read(cx).near_bottom()));
    poll(&chat, "toolu_o4", "even more\nlines");
    settle(o.cx);
    let (y, max3) = scroll(&mut o);
    assert!(max3 > max2);
    assert_eq!(y, -40., "stays put");

    // 59 px from the bottom is near it again.
    o.cx.update(|_, cx| {
        v.read(cx)
            .scroll_handle()
            .set_offset(point(px(0.), px(-(max3 - 59.))))
    });
    settle(o.cx);
    poll(&chat, "toolu_o5", "last");
    settle(o.cx);
    let (y, max4) = scroll(&mut o);
    assert_eq!(y, -max4);
}

#[test]
fn an_unchanged_output_does_not_scroll() {
    let mut app = app();
    let chat = long_chat();
    let mut o = open(&mut app, &chat, shell(None));
    let v = o.viewer.clone();
    // Near the bottom but not at it: a change that leaves the output as it
    // was (a kill) doesn't move the reader.
    let (_, max) = scroll(&mut o);
    o.cx.update(|_, cx| {
        v.read(cx)
            .scroll_handle()
            .set_offset(point(px(0.), px(-(max - 30.))))
    });
    settle(o.cx);
    chat.update(|s| {
        s.background_bashes.get_mut("toolu_b").unwrap().killed = Some(true);
    });
    settle(o.cx);
    let (y, _) = scroll(&mut o);
    assert_eq!(y, -(max - 30.));
}

// Overlay.tsx's frame over BashViewer.tsx:87-93 (U22h4): the title is an
// element (Terminal icon + command), so the frame must name the Dialog
// explicitly from the command text (truncated at 64 UTF-16 units with "…").
#[test]
fn the_frame_is_a_modal_dialog_named_by_the_command() {
    probe::enable();
    let mut cx1 = app();
    let chat = chat();
    let o = open(&mut cx1, &chat, shell(Some("bash_7")));
    let frame =
        o.cx.update(|window, _| probe::find(window, "bash-viewer"))
            .expect("bash-viewer has a11y node");
    assert_eq!(frame.role(), Some(Role::Dialog));
    assert_eq!(frame.name(), Some("npm run dev -- --port 3000"));
    assert!(frame.modal());

    // A command longer than 64 UTF-16 units names the dialog with the same
    // ellipsized title drawn in the header.
    let mut cx2 = app();
    let long_cmd = format!("echo {}", "a".repeat(80));
    let expected = claudius_panels::bash_viewer::title(&long_cmd);
    let mut long_shell = shell(Some("bash_8"));
    long_shell.command = long_cmd;
    let long_chat = FixtureStatus::new("s2");
    long_chat.update(|s| {
        s.background_bashes
            .insert("toolu_b".into(), long_shell.clone());
    });
    let o = open(&mut cx2, &long_chat, long_shell);
    let frame =
        o.cx.update(|window, _| probe::find(window, "bash-viewer"))
            .expect("bash-viewer has a11y node");
    assert_eq!(frame.role(), Some(Role::Dialog));
    assert_eq!(frame.name(), Some(expected.as_str()));
    assert!(frame.modal());
}

#[test]
fn output_becomes_a_keyboard_stop_when_a_poll_overflows_it() {
    probe::enable();
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, shell(Some("bash_7")));
    let output = |cx: &mut VisualTestContext| {
        cx.update(|window, _| probe::find(window, "bash-viewer-output"))
            .unwrap()
    };
    assert!(!output(o.cx).focusable());
    poll(&chat, "toolu_o2", &"long output\n".repeat(150));
    settle(o.cx);
    let node = output(o.cx);
    assert_eq!(node.role(), Some(Role::Group));
    assert!(node.focusable());
}
