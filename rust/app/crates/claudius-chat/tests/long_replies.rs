//! GF622: a reply over 4 KB is parsed in the background, so its first
//! layout is empty. The chat scrolls through one, and "Show more" opens
//! one, without a jump. In a headless GPUI window (CoreText for real
//! heights), so macOS only.

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_chat::rows::Toggle;
use claudius_chat::{TranscriptChange, TranscriptSource, TranscriptView};
use claudius_client::FixedEnv;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{
    Bounds, Entity, Modifiers, Pixels, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct One {
    state: ChatState,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
}

impl TranscriptSource for One {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.state);
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }
}

/// 20 prompts, a reply of 6 KB, and `after` prompts.
fn chat(after: usize) -> Arc<One> {
    let mut state = ChatState::new("tab");
    let mut env = FixedEnv::new(1_800_000_000_000.0);
    let prompt = |uuid: String| json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": uuid } });
    let text: String = (0..60)
        .map(|i| format!("Paragraph {i} of the reply, {}\n\n", "words ".repeat(14)))
        .collect();
    assert!(text.len() > 6000);
    let mut messages: Vec<_> = (0..20).map(|i| prompt(format!("before-{i}"))).collect();
    messages.push(json!({ "type": "assistant", "uuid": "long", "message": {
        "id": "msg-long", "role": "assistant", "content": [{ "type": "text", "text": text }] } }));
    messages.extend((0..after).map(|i| prompt(format!("after-{i}"))));
    let mut events = vec![json!({ "type": "ready", "sessionId": "chat" })];
    events.extend(
        messages
            .into_iter()
            .map(|m| json!({ "type": "sdk", "message": m })),
    );
    events.push(json!({ "type": "replay_done" }));
    for mut ev in events {
        env.now += 1000.0;
        ev["at"] = json!(env.now);
        let _ = state.on_message(&ev.to_string(), &mut env);
    }
    state.session_id = Some("chat".into());
    Arc::new(One {
        state,
        subscribers: Mutex::default(),
    })
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// What waits runs, then the next frame, if one was asked for.
fn frame(cx: &mut VisualTestContext) {
    cx.run_until_parked();
}

fn open(
    app: &mut TestAppContext,
    after: usize,
) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let source: Arc<dyn TranscriptSource> = chat(after);
    let window = app.open_window(size(px(900.), px(500.)), |_, cx| {
        TranscriptView::new(source, "chat", ThemeName::Dark, cx)
    });
    let view = window.root(app).unwrap();
    let cx = VisualTestContext::from_window(window.into(), app).into_mut();
    for _ in 0..4 {
        draw(cx);
        frame(cx);
    }
    (view, cx)
}

fn wheel(cx: &mut VisualTestContext, dy: f32) {
    let position = cx
        .debug_bounds("transcript")
        .expect("the transcript")
        .center();
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
}

/// The rows on screen, by key, where the last frame painted them.
fn shown(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
) -> Vec<(String, Bounds<Pixels>)> {
    cx.update(|_, cx| {
        let v = view.read(cx);
        let list = v.list_state();
        (0..v.transcript().rows.len())
            .filter_map(|ix| Some((v.transcript().rows[ix].key(), list.bounds_for_item(ix)?)))
            .collect()
    })
}

/// The reply's end, as the last frame painted it.
fn reply(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    let rows = shown(view, cx);
    rows.into_iter().find(|r| r.0.contains("long")).map(|r| r.1)
}

/// One wheel step of `dy`: every row that stays on screen moves by it, in
/// the frame right after and once everything is parsed.
fn step(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, dy: f32) {
    let was = shown(view, cx);
    wheel(cx, dy);
    for when in ["at once", "later"] {
        draw(cx);
        for (key, now) in shown(view, cx) {
            let Some((_, was)) = was.iter().find(|r| r.0 == key) else {
                continue;
            };
            let moved = f32::from(now.bottom() - was.bottom());
            assert!(
                (moved - dy).abs() < 1.,
                "{key} moved {moved}px {when}, not {dy}"
            );
        }
        frame(cx);
    }
}

fn up_through_the_reply(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) {
    let (mut steps, mut height) = (0, 0.);
    for _ in 0..600 {
        // Fast until the reply is near.
        let near = reply(view, cx).is_some();
        step(view, cx, if near { 40. } else { 240. });
        match reply(view, cx) {
            Some(b) if b.top() > px(0.) => break,
            Some(b) => {
                steps += 1;
                height = f32::from(b.size.height);
            }
            None => assert_eq!(steps, 0, "the reply left the screen"),
        }
    }
    // Several screens tall, and no part of it was skipped.
    assert!(height > 1500., "{height}px, {:?}", shown(view, cx));
    let seen = steps as f32 * 40.;
    assert!(seen > height - 580., "{seen}px of {height}");
}

#[test]
fn scrolling_up_through_a_long_reply_skips_nothing() {
    let mut app = app();
    let (view, cx) = open(&mut app, 140);
    view.update(cx, |v, cx| {
        v.toggle(Toggle::Fold("msg-long".into(), 0).key(), cx)
    });
    draw(cx);
    up_through_the_reply(&view, cx);

    // Its parsed text went while the rows after it were drawn.
    let evicted = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).markdown_state("msg-long", 0).is_none())
    };
    for _ in 0..600 {
        if evicted(cx) {
            break;
        }
        step(&view, cx, -240.);
    }
    assert!(evicted(cx));
    up_through_the_reply(&view, cx);

    // Another width measures every row again.
    cx.simulate_resize(size(px(620.), px(500.)));
    view.update(cx, |v, cx| v.jump_to_latest(cx));
    for _ in 0..3 {
        draw(cx);
        frame(cx);
    }
    up_through_the_reply(&view, cx);
}

#[test]
fn show_more_opens_under_the_readers_line() {
    let mut app = app();
    // At the end of the chat, and with more after it.
    for after in [0, 30] {
        let (view, cx) = open(&mut app, after);
        let button = |cx: &mut VisualTestContext| {
            cx.debug_bounds("fold-more")
                .filter(|b| b.top() > px(60.) && b.bottom() < px(480.))
        };
        for _ in 0..200 {
            if button(cx).is_some() {
                break;
            }
            step(&view, cx, 40.);
        }
        let at = button(cx).expect("Show more is on screen").center();
        let was = reply(&view, cx).unwrap();
        cx.simulate_click(at, Modifiers::default());
        for _ in 0..4 {
            draw(cx);
            let now = reply(&view, cx).expect("the reply stays on screen");
            assert!(
                (now.top() - was.top()).abs() < px(1.),
                "{was:?} -> {now:?}, {after} after"
            );
            frame(cx);
        }
        let now = reply(&view, cx).unwrap();
        assert!(now.size.height > was.size.height + px(200.), "it opened");
    }
}

/// A chat the server holds, as its events come in.
struct Live {
    state: Mutex<ChatState>,
    env: Mutex<FixedEnv>,
    subscribers: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
}

impl TranscriptSource for Live {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.state.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }
}

impl Live {
    fn event(&self, event: serde_json::Value) {
        let (mut state, mut env) = (self.state.lock().unwrap(), self.env.lock().unwrap());
        let _ = state.on_message(&event.to_string(), &mut *env);
        state.session_id = Some("chat".into());
    }

    fn publish(&self, cx: &mut VisualTestContext) {
        for tx in self.subscribers.lock().unwrap().iter() {
            let _ = tx.unbounded_send(TranscriptChange {
                session_id: "chat".into(),
            });
        }
        cx.run_until_parked();
        draw(cx);
    }
}

/// The folded replies, by uuid.
fn folded(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<String> {
    use claudius_chat::rows::{AssistantBlock, Fold, Row};
    cx.update(|_, cx| {
        let rows = &view.read(cx).transcript().rows;
        let replies = rows.iter().filter_map(|r| match r {
            Row::Assistant(m) => Some(m),
            _ => None,
        });
        let is_folded = |b: &AssistantBlock| {
            matches!(
                b,
                AssistantBlock::Text {
                    fold: Fold::Folded { .. },
                    ..
                }
            )
        };
        replies
            .filter(|m| m.blocks.iter().any(is_folded))
            .map(|m| m.uuid.to_string())
            .collect()
    })
}

/// GF635: a replayed chat's finished replies open folded and the one being
/// written doesn't, whether the view draws during the replay or after it.
#[test]
fn a_replay_folds_the_same_replies_however_it_is_drawn() {
    let long = "words ".repeat(1000);
    let sdk = |m: serde_json::Value| json!({ "type": "sdk", "message": m });
    let part = |e: serde_json::Value| {
        sdk(
            json!({ "type": "stream_event", "uuid": "part", "parent_tool_use_id": null, "event": e }),
        )
    };
    let delta = |text: &str| {
        part(json!({ "type": "content_block_delta", "index": 0,
            "delta": { "type": "text_delta", "text": text } }))
    };
    let mut events = vec![json!({ "type": "ready", "sessionId": "chat" })];
    for i in 0..20 {
        events.push(sdk(json!({ "type": "user", "uuid": format!("p{i}"),
            "message": { "role": "user", "content": "go on" } })));
        events.push(sdk(json!({ "type": "assistant", "uuid": format!("r{i}"), "message": {
            "id": format!("r{i}"), "role": "assistant", "content": [{ "type": "text", "text": long }] } })));
    }
    events.push(part(
        json!({ "type": "message_start", "message": { "id": "now" } }),
    ));
    events.push(part(json!({ "type": "content_block_start", "index": 0,
        "content_block": { "type": "text", "text": "" } })));
    events.push(delta(&long));
    events.push(json!({ "type": "replay_done" }));
    let finished: Vec<String> = (0..20).map(|i| format!("r{i}")).collect();
    for every in [true, false] {
        let mut app = app();
        let source = Arc::new(Live {
            state: Mutex::new(ChatState::new("tab")),
            env: Mutex::new(FixedEnv::new(1_800_000_000_000.0)),
            subscribers: Mutex::default(),
        });
        let data: Arc<dyn TranscriptSource> = source.clone();
        let window = app.open_window(size(px(900.), px(500.)), |_, cx| {
            TranscriptView::new(data, "chat", ThemeName::Dark, cx)
        });
        let view = window.root(&mut app).unwrap();
        let cx = VisualTestContext::from_window(window.into(), &app).into_mut();
        for e in &events {
            source.event(e.clone());
            if every {
                source.publish(cx);
            }
        }
        source.publish(cx);
        assert_eq!(folded(&view, cx), finished, "drawn at each event: {every}");
        source.event(delta("and more "));
        source.publish(cx);
        assert_eq!(folded(&view, cx), finished, "drawn at each event: {every}");
    }
}
