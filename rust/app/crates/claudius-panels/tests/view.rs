//! The rail and the goal banner in a headless GPUI window
//! (`TestAppContext`, CoreText for real glyph widths) over a
//! [`FixtureRail`], beside the status line whose model picker the session
//! card opens: the to-dos follow `TodoWrite`, a todo's checkbox and the
//! eraser call their actions, the add form sends the append prompt (and
//! keeps its error), a running task's and a shell's timers tick and their
//! stops POST, a loop cancels, the plan usage bars, the goal banner shows,
//! hides (its stored setting too), edits and clears. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_client::state::{ChatState, GoalState};
use claudius_gpui_theme::ThemeName;
use claudius_panels::goal::Banner;
use claudius_panels::rail::Prefs;
use claudius_panels::usage::PlanCard;
use claudius_panels::{FixtureRail, GoalBannerView, RailEvent, RailPanel, RailTarget};
use claudius_status::view::{CARD_PICKER_MIN_W, PickerAnchor, Popup};
use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// The fixture's clock.
const T0: f64 = 1_795_683_600_000.0;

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

/// The status line over the chat, the goal row and the rail beside it.
struct Host {
    status: Entity<StatusLineView>,
    goal: Entity<GoalBannerView>,
    rail: Entity<RailPanel>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.status.clone())
                    .child(self.goal.clone()),
            )
            .child(self.rail.clone())
    }
}

struct Opened<'a> {
    rail: Entity<RailPanel>,
    goal: Entity<GoalBannerView>,
    status: Entity<StatusLineView>,
    events: Arc<Mutex<Vec<RailEvent>>>,
    /// The rail's `cx.notify()`s (each asks for a redraw).
    notifies: Arc<AtomicUsize>,
    cx: &'a mut VisualTestContext,
}

fn open<'a>(app: &'a mut TestAppContext, chat: &Arc<FixtureRail>, prefs: Prefs) -> Opened<'a> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let notifies = Arc::new(AtomicUsize::new(0));
    let n = notifies.clone();
    let target: Arc<dyn RailTarget> = chat.clone();
    let status_target: Arc<dyn StatusTarget> = chat.clone();
    let goal_pref = prefs.get(claudius_panels::goal::GOAL_HIDDEN_KEY).cloned();
    let (host, cx) = app.add_window_view(move |_, cx| {
        let status = cx.new(|cx| StatusLineView::new(status_target, ThemeName::Dark, cx));
        let rail = cx.new(|cx| {
            let mut r = RailPanel::new(
                target.clone(),
                Some(status.clone()),
                ThemeName::Dark,
                prefs,
                cx,
            );
            r.set_now(T0, cx);
            r
        });
        let goal =
            cx.new(|cx| GoalBannerView::new(target, ThemeName::Dark, goal_pref.as_deref(), cx));
        let (e1, e2) = (ev.clone(), ev.clone());
        cx.subscribe(&rail, move |_, _, e: &RailEvent, _| {
            e1.lock().unwrap().push(e.clone())
        })
        .detach();
        cx.subscribe(&goal, move |_, _, e: &RailEvent, _| {
            e2.lock().unwrap().push(e.clone())
        })
        .detach();
        cx.observe(&rail, move |_, _, _| {
            n.fetch_add(1, Ordering::SeqCst);
        })
        .detach();
        Host { status, goal, rail }
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    let (rail, goal, status) = host.read_with(cx, |h, _| {
        (h.rail.clone(), h.goal.clone(), h.status.clone())
    });
    Opened {
        rail,
        goal,
        status,
        events,
        notifies,
        cx,
    }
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

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(leak(selector.to_owned())).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(leak(selector.to_owned()))
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

/// A key's press and release (GPUI fires keyboard clicks on key-up).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    settle(cx);
}

/// A chat bound to `s1`, ready, idle.
fn chat() -> Arc<FixtureRail> {
    FixtureRail::new(FixtureStatus::new("s1"))
}

fn update(chat: &FixtureRail, f: impl FnOnce(&mut ChatState)) {
    chat.status.update(f);
}

fn body(b: &Option<String>) -> Value {
    serde_json::from_str(b.as_deref().expect("a body")).unwrap()
}

/// The chat actions' POSTs to `/api/sessions/s1/<what>`, their bodies.
fn posted(chat: &FixtureRail, what: &str) -> Vec<Value> {
    let url = format!("POST /api/sessions/s1/{what}");
    chat.status
        .posts()
        .iter()
        .filter(|(u, _)| *u == url)
        .map(|(_, b)| {
            b.as_deref()
                .map_or(Value::Null, |b| serde_json::from_str(b).unwrap())
        })
        .collect()
}

/// The rail's own POSTs to `/api/sessions/s1/<what>`.
fn requested(chat: &FixtureRail, what: &str) -> Vec<Value> {
    let url = format!("POST /api/sessions/s1/{what}");
    chat.requests()
        .iter()
        .filter(|(u, _)| *u == url)
        .map(|(_, b)| body(b))
        .collect()
}

fn todo_write(chat: &FixtureRail, todos: Value) {
    chat.status.event(json!({
        "type": "sdk",
        "at": 5,
        "message": {
            "type": "assistant",
            "uuid": "a-todo",
            "message": {
                "id": "m-todo",
                "role": "assistant",
                "content": [{ "type": "tool_use", "id": "toolu_todo", "name": "TodoWrite", "input": { "todos": todos } }]
            }
        }
    }));
}

fn three_todos() -> Value {
    json!([
        { "content": "Port the rail", "status": "completed", "activeForm": "Porting the rail" },
        { "content": "Write the tests", "status": "in_progress", "activeForm": "Writing the tests" },
        { "content": "Take the screenshots", "status": "pending", "activeForm": "Taking the screenshots" }
    ])
}

fn model(o: &mut Opened<'_>) -> claudius_panels::rail::RailModel {
    o.rail
        .read_with(o.cx, |r, _| r.model().cloned().expect("a chat"))
}

#[gpui::test]
fn todos_follow_todo_write() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "right-rail"));
    assert!(drawn(o.cx, "todos-empty"), "no todos: the empty line");
    assert_eq!(model(&mut o).todos.badge.as_deref(), Some("(0)"));

    todo_write(&chat, three_todos());
    settle(o.cx);
    assert!(!drawn(o.cx, "todos-empty"));
    for sel in [
        "rail-todo-completed-t0",
        "rail-todo-in_progress-t1",
        "rail-todo-pending-t2",
    ] {
        assert!(drawn(o.cx, sel), "{sel}");
    }
    let m = model(&mut o);
    assert_eq!(m.todos.badge.as_deref(), Some("(3)"));
    let texts: Vec<_> = m.todos.body.rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(
        texts,
        ["Port the rail", "Writing the tests", "Take the screenshots"]
    );
    assert!(drawn(o.cx, "todos-clear-button"), "something to clear");

    // A later TodoWrite replaces the list.
    todo_write(
        &chat,
        json!([{ "content": "Only this", "status": "pending" }]),
    );
    settle(o.cx);
    assert!(drawn(o.cx, "rail-todo-pending-t0"));
    assert!(!drawn(o.cx, "rail-todo-pending-t2"));
    assert_eq!(model(&mut o).todos.badge.as_deref(), Some("(1)"));
}

#[gpui::test]
fn a_todos_checkbox_and_the_eraser_call_their_actions() {
    let mut app = app();
    let chat = chat();
    todo_write(&chat, three_todos());
    let o = open(&mut app, &chat, Prefs::new());

    click(o.cx, "rail-todo-toggle-t2");
    assert_eq!(
        posted(&chat, "todos/t2"),
        vec![json!({ "action": "complete" })]
    );
    click(o.cx, "rail-todo-toggle-t0");
    assert_eq!(
        posted(&chat, "todos/t0"),
        vec![json!({ "action": "reopen" })]
    );
    o.rail.update(o.cx, |r, _| r.delete_todo("t1"));
    assert_eq!(
        posted(&chat, "todos/t1"),
        vec![json!({ "action": "delete" })]
    );

    click(o.cx, "todos-clear-button");
    assert_eq!(posted(&chat, "clear-todos").len(), 1);
}

#[gpui::test]
fn adding_todos_sends_the_append_prompt_then_closes() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();

    click(o.cx, "todos-add-button");
    assert!(drawn(o.cx, "add-todos-form"));
    assert!(
        !drawn(o.cx, "todos-empty"),
        "the form replaces the empty line"
    );
    // Nothing typed: Add says so.
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    settle(o.cx);
    assert!(drawn(o.cx, "add-todos-error"));
    assert!(chat.held().is_empty());

    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, "  Write tests ", w, cx)));
    // GF761: a row takes 200 UTF-16 units, and shows what it took.
    click(o.cx, "add-todo-another");
    let long = format!("{}\u{1f600}more", "x".repeat(199));
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(1, &long, w, cx)));
    settle(o.cx);
    assert_eq!(
        o.cx.read(|cx| rail.read(cx).add_row_text(1, cx)).as_deref(),
        Some("x".repeat(199).as_str())
    );
    assert!(drawn(o.cx, "add-todo-input-1"));
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(1, "Ship", w, cx)));
    settle(o.cx);
    click(o.cx, "add-todos-submit");
    let held = chat.held();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].0, "send");
    assert_eq!(
        held[0].1,
        "Use the TodoWrite tool to APPEND these item(s) to your current todo list.\n\
         Preserve every existing item unchanged. New items have status `pending`.\n\
         Do not run any other tool and do not write any text in your reply.\n\
         \n\
         Items to add:\n\
         - Write tests\n\
         - Ship"
    );
    assert!(rail.read_with(o.cx, |r, _| r.add_form().is_some_and(|f| f.submitting)));

    // Not delivered: the form stays, with the error.
    chat.answer(json!({ "ok": false, "error": "no active session" }));
    settle(o.cx);
    assert!(drawn(o.cx, "add-todos-form"));
    assert_eq!(
        rail.read_with(o.cx, |r, _| r.add_form().and_then(|f| f.error.clone())),
        Some("couldn't add todos: no active session".into())
    );

    // Sent: the form closes.
    click(o.cx, "add-todos-submit");
    chat.answer(json!({ "ok": true }));
    settle(o.cx);
    assert!(!drawn(o.cx, "add-todos-form"));
    assert!(drawn(o.cx, "todos-empty"));
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks,
/// so this names a pressable's own focus handle without running it.
fn press_focus(cx: &mut VisualTestContext, selector: &str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(leak(selector.to_owned()))
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Tab (what gpui-kit's `Root` binds it to) from `from`.
fn tab_from(cx: &mut VisualTestContext, from: &FocusHandle) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_next(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// While the prompt is on its way the form's buttons are `<button
/// disabled={submitting}>` (AddTodosForm.tsx:128-168), so no Tab stops
/// (T07b2d6): Tab from the last row's field passes its ×, "Add another",
/// Cancel and Add by, and stops on each again once the send fails.
#[gpui::test]
fn the_add_forms_buttons_leave_the_tab_order_while_it_sends() {
    probe::enable();
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    click(o.cx, "todos-add-button");
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, "Write tests", w, cx)));
    click(o.cx, "add-todo-another");
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(1, "Ship", w, cx)));
    settle(o.cx);
    let field = press_focus(o.cx, "add-todo-input-1").expect("the field is focusable");
    let buttons: Vec<FocusHandle> = [
        "add-todo-remove-1",
        "add-todo-another",
        "add-todos-cancel",
        "add-todos-submit",
    ]
    .into_iter()
    .map(|b| press_focus(o.cx, b).unwrap_or_else(|| panic!("{b} is focusable")))
    .collect();
    let mut at = field.clone();
    for b in &buttons {
        let next = tab_from(o.cx, &at).expect("a stop");
        assert_eq!(&next, b, "Tab walks the form's buttons in order");
        at = next;
    }

    click(o.cx, "add-todos-submit");
    assert!(rail.read_with(o.cx, |r, _| r.add_form().is_some_and(|f| f.submitting)));
    let next = tab_from(o.cx, &field).expect("a stop");
    assert!(
        !buttons.contains(&next),
        "Tab passes the disabled buttons by"
    );
    for id in ["add-todo-another", "add-todos-cancel", "add-todos-submit"] {
        let n =
            o.cx.update(|window, _| probe::find(window, id))
                .unwrap_or_else(|| panic!("{id} is drawn"));
        assert_eq!(n.role(), Some(Role::Button), "{id}");
        assert!(n.disabled() && !n.focusable() && !n.clickable(), "{id}");
    }
    // A press neither clicks nor sends again.
    click(o.cx, "add-todos-submit");
    click(o.cx, "add-todos-cancel");
    assert_eq!(chat.held().len(), 1);
    assert!(drawn(o.cx, "add-todos-form"));

    chat.answer(json!({ "ok": false, "error": "no active session" }));
    settle(o.cx);
    let mut at = field;
    for b in &buttons {
        let next = tab_from(o.cx, &at).expect("a stop");
        assert_eq!(&next, b, "the buttons are stops again");
        at = next;
    }
}

/// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
fn back_tab_from(cx: &mut VisualTestContext, from: &FocusHandle) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        window.focus_prev(cx);
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// The disabled rows (`<input disabled={submitting}>`, AddTodosForm.tsx:115)
/// are out of the Tab order too (T07b2d6f), so while the prompt is on its
/// way Tab and Shift-Tab pass the whole form by, from the row the focus was
/// in when it went; once the send fails the rows are stops again.
#[gpui::test]
fn the_add_rows_leave_the_tab_order_while_it_sends() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    click(o.cx, "todos-add-button");
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, "Write tests", w, cx)));
    click(o.cx, "add-todo-another");
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(1, "Ship", w, cx)));
    settle(o.cx);
    let rows: Vec<FocusHandle> = ["add-todo-input-0", "add-todo-input-1"]
        .into_iter()
        .map(|r| press_focus(o.cx, r).unwrap_or_else(|| panic!("{r} is focusable")))
        .collect();
    let remove = press_focus(o.cx, "add-todo-remove-0").expect("the x is focusable");
    assert_eq!(tab_from(o.cx, &rows[0]), Some(remove.clone()));
    assert_eq!(tab_from(o.cx, &remove), Some(rows[1].clone()));
    assert_eq!(back_tab_from(o.cx, &rows[1]), Some(remove));

    // ⌘/Ctrl+Enter's send, the focus left in the second row.
    o.cx.update(|window, cx| window.focus(&rows[1], cx));
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    settle(o.cx);
    assert!(rail.read_with(o.cx, |r, _| r.add_form().is_some_and(|f| f.submitting)));
    let after = tab_from(o.cx, &rows[1]).expect("a stop past the form");
    assert!(!rows.contains(&after), "Tab passes the first row by");
    let before = back_tab_from(o.cx, &after).expect("a stop before the form");
    assert!(!rows.contains(&before), "Shift-Tab passes both rows by");
    assert_eq!(tab_from(o.cx, &before), Some(after.clone()));
    assert_eq!(
        back_tab_from(o.cx, &rows[0]),
        Some(before.clone()),
        "Shift-Tab from the first row goes on before the form"
    );

    chat.answer(json!({ "ok": false, "error": "no active session" }));
    settle(o.cx);
    assert_eq!(
        tab_from(o.cx, &before),
        Some(rows[0].clone()),
        "the rows are stops again"
    );
    assert_ne!(back_tab_from(o.cx, &after), Some(before));
}

/// While the prompt is on its way the rows are `<input
/// disabled={submitting}>` (AddTodosForm.tsx:115, T07b2d6c): the focused
/// row takes no text, and Enter (a new row) and Escape (Cancel) do
/// nothing; it takes text again once the send fails.
#[gpui::test]
fn the_add_rows_take_no_keys_while_it_sends() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    let rows = |cx: &mut VisualTestContext| {
        rail.read_with(cx, |r, _| r.add_form().map(|f| f.rows.clone()))
    };
    // The form opens on its first row, focused.
    click(o.cx, "todos-add-button");
    o.cx.simulate_input("Ship");
    settle(o.cx);
    assert_eq!(
        rows(o.cx),
        Some(vec!["Ship".to_owned()]),
        "the row takes text"
    );

    // ⌘/Ctrl+Enter's send, the focus left in the row.
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    settle(o.cx);
    assert!(rail.read_with(o.cx, |r, _| r.add_form().is_some_and(|f| f.submitting)));
    o.cx.simulate_input("!");
    settle(o.cx);
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    o.cx.simulate_keystrokes("escape");
    settle(o.cx);
    assert_eq!(
        rows(o.cx),
        Some(vec!["Ship".to_owned()]),
        "the disabled row takes no text and Enter adds no row"
    );
    assert!(drawn(o.cx, "add-todos-form"), "Escape doesn't cancel");
    assert_eq!(chat.held().len(), 1);

    chat.answer(json!({ "ok": false, "error": "no active session" }));
    settle(o.cx);
    o.cx.simulate_input("!");
    settle(o.cx);
    assert_eq!(rows(o.cx), Some(vec!["Ship!".to_owned()]), "enabled again");
}

fn task(id: &str, status: &str, extra: Value) -> claudius_client::task_status::TaskInfo {
    let mut v = json!({ "taskId": id, "description": format!("desc {id}"), "status": status });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    serde_json::from_value(v).unwrap()
}

fn running_work(s: &mut ChatState) {
    s.tasks.insert(
        "a1".into(),
        task(
            "a1",
            "running",
            json!({ "taskType": "local_agent", "startedAt": T0 - 5000.0, "toolUseId": "tu_a1" }),
        ),
    );
    s.tasks.insert(
        "b1".into(),
        task(
            "b1",
            "running",
            json!({ "taskType": "local_bash", "toolUseId": "tb1" }),
        ),
    );
    s.background_bashes.insert(
        "tb1".into(),
        serde_json::from_value(
            json!({ "toolUseId": "tb1", "command": "bun run dev", "startedAt": T0 - 65_000.0 }),
        )
        .unwrap(),
    );
}

#[gpui::test]
fn a_running_task_and_a_shell_tick_and_stop() {
    let mut app = app();
    let chat = chat();
    update(&chat, running_work);
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "task-row-a1"));
    assert!(drawn(o.cx, "bash-row-tb1"));
    let m = model(&mut o);
    assert_eq!(
        m.tasks.as_ref().unwrap().body[0].elapsed.as_deref(),
        Some("5s")
    );
    assert_eq!(m.running.as_ref().unwrap().body.bashes[0].right, "1m 5s");
    assert_eq!(m.header.running.as_ref().map(|r| r.count), Some(2));
    assert!(drawn(o.cx, "activity-running-cue"));

    // The 1 Hz clock.
    assert!(o.rail.read_with(o.cx, |r, _| r.ticking()));
    advance(o.cx, 1000);
    let m = model(&mut o);
    assert_eq!(
        m.tasks.as_ref().unwrap().body[0].elapsed.as_deref(),
        Some("6s")
    );
    assert_eq!(m.running.as_ref().unwrap().body.bashes[0].right, "1m 6s");

    click(o.cx, "task-stop-a1");
    assert_eq!(
        requested(&chat, "stop-task"),
        vec![json!({ "taskId": "a1" })]
    );
    // The shell stops through its task.
    click(o.cx, "bash-stop-tb1");
    assert_eq!(
        requested(&chat, "stop-task"),
        vec![json!({ "taskId": "a1" }), json!({ "taskId": "b1" })]
    );

    // Stop all asks first.
    click(o.cx, "stop-all-tasks");
    assert!(drawn(o.cx, "stop-all-confirm"));
    click(o.cx, "stop-all-no");
    assert!(!drawn(o.cx, "stop-all-confirm"));
    assert_eq!(requested(&chat, "stop-task").len(), 2);
    click(o.cx, "stop-all-tasks");
    click(o.cx, "stop-all-yes");
    let ids: Vec<Value> = requested(&chat, "stop-task")[2..].to_vec();
    assert_eq!(
        ids,
        vec![json!({ "taskId": "a1" }), json!({ "taskId": "b1" })]
    );

    // The shell's command opens its viewer (a seam).
    click(o.cx, "bash-command-tb1");
    assert!(
        o.events
            .lock()
            .unwrap()
            .contains(&RailEvent::OpenBash("tb1".into()))
    );

    // The task ends: it leaves Tasks and lands in Earlier; the shell goes.
    update(&chat, |s| {
        s.tasks.get_mut("a1").unwrap().status = "completed".into();
        s.tasks.get_mut("b1").unwrap().status = "completed".into();
    });
    settle(o.cx);
    assert!(!drawn(o.cx, "task-row-a1"));
    assert!(!drawn(o.cx, "bash-row-tb1"));
    assert!(drawn(o.cx, "earlier-subagent-row-a1"));
    assert!(drawn(o.cx, "earlier-subagent-open-a1"));
    assert!(
        !drawn(o.cx, "earlier-subagent-message-a1"),
        "Message needs the host"
    );
}

fn a_loop(id: &str, kind: &str) -> claudius_client::loops::ScheduledLoop {
    serde_json::from_value(json!({
        "kind": kind, "id": id, "toolUseId": format!("tu_{id}"), "cron": "*/5 * * * *",
        "humanSchedule": "Every 5 minutes", "delaySeconds": null, "prompt": "check the build",
        "recurring": true, "durable": false, "startedAt": T0 - 120_000.0,
    }))
    .unwrap()
}

#[gpui::test]
fn a_loop_cancels() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.scheduled_loops.insert("c1".into(), a_loop("c1", "cron"));
    });
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "scheduled-loop-c1"));
    assert_eq!(
        model(&mut o).loops.as_ref().unwrap().badge.as_deref(),
        Some("(1)")
    );

    click(o.cx, "scheduled-loop-cancel-c1");
    let held = chat.held();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].0, "send");
    assert!(
        held[0].1.contains("CronDelete") && held[0].1.contains("c1"),
        "{}",
        held[0].1
    );
    // Cancelling at once: muted, no ×.
    assert!(!drawn(o.cx, "scheduled-loop-cancel-c1"));
    assert!(drawn(o.cx, "scheduled-loop-cancelled-c1"));
    assert_eq!(
        model(&mut o).loops.as_ref().unwrap().body[0].state,
        Some("cancelling\u{2026}")
    );
    // A second click can't send twice.
    o.rail.update(o.cx, |r, cx| r.cancel_loop("c1", cx));
    assert_eq!(chat.held().len(), 1);
    // Back on the page, it can be tried again (GF196).
    o.rail.update(o.cx, |r, cx| r.leave(cx));
    settle(o.cx);
    assert!(drawn(o.cx, "scheduled-loop-cancel-c1"));

    // The agent ran CronDelete.
    update(&chat, |s| {
        s.scheduled_loops.get_mut("c1").unwrap().cancelled = Some(true)
    });
    settle(o.cx);
    let m = model(&mut o);
    assert_eq!(m.loops.as_ref().unwrap().body[0].state, Some("cancelled"));
    assert_eq!(m.loops.as_ref().unwrap().badge.as_deref(), Some("(1)"));
}

/// The spec's `scheduleWakeup(n, input, atOffsetMs)`: the assistant's
/// `ScheduleWakeup` call, through the client.
fn schedule_wakeup(chat: &FixtureRail, n: u32, input: Value, at_offset_ms: f64) {
    chat.status.event(json!({
        "type": "sdk",
        "at": T0 + at_offset_ms,
        "message": {
            "type": "assistant",
            "uuid": format!("a-wakeup-{n}"),
            "parent_tool_use_id": null,
            "message": {
                "id": format!("msg_wakeup_{n}"),
                "model": "claude-sonnet-4-6",
                "content": [{ "type": "tool_use", "id": format!("toolu_wakeup_{n}"),
                              "name": "ScheduleWakeup", "input": input }],
                "usage": { "input_tokens": 40, "output_tokens": 20 }
            }
        }
    }));
}

/// `cc-parity-2.1.295-stop-self-paced-loop`: the wake-up chip's X asks for
/// a `ScheduleWakeup` stop, and the stop flips the chip to cancelled.
#[gpui::test]
fn a_self_paced_loop_stops() {
    const REASON: &str = "waiting on the CI run for the release branch";
    let mut app = app();
    let chat = chat();
    schedule_wakeup(
        &chat,
        1,
        json!({ "delaySeconds": 600, "reason": REASON, "prompt": "<<autonomous-loop-dynamic>>" }),
        0.,
    );
    let mut o = open(&mut app, &chat, Prefs::new());
    let loops = |o: &mut Opened<'_>| model(o).loops.expect("the loops section").body;

    // :156-159: the section, the chip's reason and its countdown.
    assert!(drawn(o.cx, "activity-section-loops"));
    let rows = loops(&mut o);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let id = rows[0].id.clone();
    assert_eq!(rows[0].reason, Some(format!("\u{b7} {REASON}")));
    assert_eq!(rows[0].cadence, "fires in 10m");
    // :162-166: one X, drawn, with the self-paced label; nothing cancelled.
    assert_eq!(
        rows[0].cancel.map(|c| c.0),
        Some("Ask the agent to stop this self-paced loop")
    );
    assert_eq!(rows[0].state, None);
    let cancel = format!("scheduled-loop-cancel-{id}");
    let cancelled = format!("scheduled-loop-cancelled-{id}");
    assert!(drawn(o.cx, &cancel));
    assert!(!drawn(o.cx, &cancelled));

    // :175-177: "cancelling..." at once.
    click(o.cx, &cancel);
    assert!(drawn(o.cx, &cancelled));
    assert!(!drawn(o.cx, &cancel));
    assert_eq!(loops(&mut o)[0].state, Some("cancelling\u{2026}"));
    // :179-183: what it asks the agent.
    let held = chat.held();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].0, "send");
    let text = &held[0].1;
    assert!(text.contains("ScheduleWakeup"), "{text}");
    assert!(text.contains("stop: true"), "{text}");
    assert!(!text.contains("CronDelete"), "{text}");

    // :186: the agent complies.
    schedule_wakeup(&chat, 2, json!({ "stop": true }), 5_000.);
    settle(o.cx);
    // :190-198: the same chip reads cancelled and stopped; no ghost chip,
    // no X, no countdown.
    let rows = loops(&mut o);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].state, Some("cancelled"));
    assert_eq!(rows[0].reason, Some(format!("\u{b7} {REASON}")));
    assert_eq!(rows[0].cancel, None);
    assert_eq!(rows[0].cadence, "stopped");
    assert!(drawn(o.cx, &format!("scheduled-loop-{id}")));
    assert!(drawn(o.cx, &cancelled));
    assert!(!drawn(o.cx, &cancel));
    // :196-197: still stopped just past its fire time (never "due now").
    o.rail.update(o.cx, |r, cx| r.set_now(T0 + 630_000., cx));
    settle(o.cx);
    assert_eq!(loops(&mut o)[0].cadence, "stopped");
}

/// The same stop without the click (the agent ends the loop itself): the
/// chip is cancelled, and a cancelled chip has no X.
#[gpui::test]
fn a_self_paced_loop_the_agent_stopped_has_no_x() {
    let mut app = app();
    let chat = chat();
    schedule_wakeup(
        &chat,
        1,
        json!({ "delaySeconds": 600, "reason": "polling", "prompt": "<<autonomous-loop-dynamic>>" }),
        0.,
    );
    let mut o = open(&mut app, &chat, Prefs::new());
    let id = model(&mut o).loops.expect("the loops section").body[0]
        .id
        .clone();
    let cancel = format!("scheduled-loop-cancel-{id}");
    assert!(drawn(o.cx, &cancel));

    schedule_wakeup(&chat, 2, json!({ "stop": true }), 5_000.);
    settle(o.cx);
    let rows = model(&mut o).loops.expect("the loops section").body;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].state, Some("cancelled"));
    assert_eq!(rows[0].cancel, None);
    assert!(!drawn(o.cx, &cancel));
    assert!(drawn(o.cx, &format!("scheduled-loop-cancelled-{id}")));
    assert!(chat.held().is_empty(), "nothing was asked of the agent");
}

/// U21j2: the loop rail's × is a named `claudius-a11y` pressable button
/// (with the exact accessible name from `rows.rs`), focusable/clickable, and
/// activates on click, Enter, and Space.
#[gpui::test]
fn loop_cancel_is_a_named_pressable_button_activated_by_click_enter_and_space() {
    probe::enable();

    // 1. Self-paced loop: probe Role::Button + exact aria-label, activate via click.
    {
        let mut app = app();
        let chat = chat();
        schedule_wakeup(
            &chat,
            1,
            json!({ "delaySeconds": 600, "reason": "polling", "prompt": "<<autonomous-loop-dynamic>>" }),
            0.,
        );
        let mut o = open(&mut app, &chat, Prefs::new());
        let id = model(&mut o).loops.expect("the loops section").body[0]
            .id
            .clone();
        let cancel_id = format!("scheduled-loop-cancel-{id}");

        let node =
            o.cx.update(|window, _| probe::find(window, &cancel_id))
                .expect("loop cancel button probed");
        assert_eq!(node.role(), Some(Role::Button));
        assert_eq!(
            node.name(),
            Some("Ask the agent to stop this self-paced loop")
        );
        assert!(node.focusable(), "loop cancel button should be focusable");
        assert!(node.clickable(), "loop cancel button should be clickable");

        click(o.cx, &cancel_id);
        let held = chat.held();
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held[0].1.contains("ScheduleWakeup") && held[0].1.contains("stop: true"));
        assert_eq!(
            model(&mut o).loops.as_ref().unwrap().body[0].state,
            Some("cancelling\u{2026}")
        );
    }

    // 2. Self-paced loop: Tab focuses it and Enter / Space each trigger cancel.
    for key in ["enter", "space"] {
        let mut app = app();
        let chat = chat();
        schedule_wakeup(
            &chat,
            1,
            json!({ "delaySeconds": 600, "reason": "polling", "prompt": "<<autonomous-loop-dynamic>>" }),
            0.,
        );
        let mut o = open(&mut app, &chat, Prefs::new());
        let id = model(&mut o).loops.expect("the loops section").body[0]
            .id
            .clone();
        let cancel_id = format!("scheduled-loop-cancel-{id}");

        let node =
            o.cx.update(|window, _| probe::find(window, &cancel_id))
                .expect("loop cancel button probed");
        assert_eq!(node.role(), Some(Role::Button));
        assert_eq!(
            node.name(),
            Some("Ask the agent to stop this self-paced loop")
        );
        assert!(node.focusable() && node.clickable());

        // The loop cancel button is the last tab stop in the rail; Shift-Tab
        // (focus_prev) from unfocused lands directly on it.
        o.cx.update(|window, cx| window.focus_prev(cx));
        settle(o.cx);
        press(o.cx, key);

        let held = chat.held();
        assert_eq!(held.len(), 1, "{key}: {held:?}");
        assert!(
            held[0].1.contains("ScheduleWakeup") && held[0].1.contains("stop: true"),
            "{key}: {}",
            held[0].1
        );
        assert!(!drawn(o.cx, &cancel_id), "{key}: cancel button hidden");
        assert_eq!(
            model(&mut o).loops.as_ref().unwrap().body[0].state,
            Some("cancelling\u{2026}"),
            "{key}: cancelling state"
        );
    }

    // 3. Regular cron loop: probe Role::Button + cron aria-label, activate via Enter.
    {
        let mut app = app();
        let chat = chat();
        update(&chat, |s| {
            s.scheduled_loops.insert("c1".into(), a_loop("c1", "cron"));
        });
        let mut o = open(&mut app, &chat, Prefs::new());
        let node =
            o.cx.update(|window, _| probe::find(window, "scheduled-loop-cancel-c1"))
                .expect("cron cancel button probed");
        assert_eq!(node.role(), Some(Role::Button));
        assert_eq!(node.name(), Some("Ask the agent to cancel this loop"));
        assert!(node.focusable() && node.clickable());

        o.cx.update(|window, cx| window.focus_prev(cx));
        settle(o.cx);
        press(o.cx, "enter");

        let held = chat.held();
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held[0].1.contains("CronDelete") && held[0].1.contains("c1"));
        assert_eq!(
            model(&mut o).loops.as_ref().unwrap().body[0].state,
            Some("cancelling\u{2026}")
        );
    }
}

fn plan(s: &mut ChatState) {
    s.plan_usage = json!({
        "subscriptionType": "max",
        "rateLimitsAvailable": true,
        "rateLimits": {
            "fiveHour": { "utilization": 12, "resetsAt": "2026-11-27T10:00:00.000Z" },
            "sevenDay": { "utilization": 81, "resetsAt": "2026-11-30T09:00:00.000Z" }
        }
    });
    s.model = json!("claude-opus-4-5");
}

#[gpui::test]
fn the_plan_usage_bars() {
    let mut app = app();
    let chat = chat();
    update(&chat, plan);
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "plan-usage-card"));
    for key in ["fiveHour", "sevenDay"] {
        let row =
            o.cx.debug_bounds(leak(format!("plan-usage-window-{key}")))
                .unwrap();
        let bar =
            o.cx.debug_bounds(leak(format!("plan-usage-bar-{key}")))
                .unwrap();
        let ratio = f32::from(bar.size.width) / f32::from(row.size.width);
        let want = if key == "fiveHour" { 0.12 } else { 0.81 };
        assert!((ratio - want).abs() < 0.02, "{key}: {ratio}");
    }
    let Some(PlanCard::Open {
        worst,
        rows,
        sonnet,
        threshold,
        ..
    }) = model(&mut o).plan
    else {
        panic!("the open card");
    };
    assert_eq!(worst.as_str(), "warning", "81% is past the 50% threshold");
    assert_eq!(rows[1].value, "81% used");
    assert!(
        rows[0]
            .reset
            .as_ref()
            .is_some_and(|(at, cd)| at == "resets Fri 10:00 AM" && cd.is_some())
    );
    assert!(sonnet && threshold);

    // "/model sonnet".
    click(o.cx, "plan-usage-sonnet");
    assert_eq!(posted(&chat, "model").len(), 1);

    // "change threshold" asks for Settings (GF288).
    click(o.cx, "plan-usage-threshold");
    assert!(o.events.lock().unwrap().contains(&RailEvent::OpenThreshold));

    // Minimize: one line, remembered.
    click(o.cx, "plan-usage-minimize");
    assert!(matches!(
        model(&mut o).plan,
        Some(PlanCard::Collapsed { .. })
    ));
    assert!(drawn(o.cx, "plan-usage-mini-window-fiveHour"));
    assert!(!drawn(o.cx, "plan-usage-window-fiveHour"));
    assert!(o.events.lock().unwrap().contains(&RailEvent::Pref {
        key: "claudius.activity.plan-usage.collapsed".into(),
        value: "1".into()
    }));
    click(o.cx, "plan-usage-card");
    assert!(drawn(o.cx, "plan-usage-window-fiveHour"));

    // A higher threshold calms it.
    let mut prefs = Prefs::new();
    prefs.insert("claudius.rateLimitWarningPct".into(), "90".into());
    let mut app2 = self::app();
    let mut o2 = open(&mut app2, &chat, prefs);
    let Some(PlanCard::Open { worst, sonnet, .. }) = model(&mut o2).plan else {
        panic!("the open card");
    };
    assert_eq!(worst.as_str(), "ok");
    assert!(!sonnet);
}

#[gpui::test]
fn sections_collapse_and_remember() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "tools-empty"));
    click(o.cx, "activity-section-toggle-tools");
    assert!(!drawn(o.cx, "tools-empty"));
    assert!(model(&mut o).tools.collapsed);
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Pref {
            key: "claudius.activity.tools.collapsed".into(),
            value: "1".into()
        })
    );
    // Again: open, and remembered open.
    click(o.cx, "activity-section-toggle-tools");
    assert!(drawn(o.cx, "tools-empty"));
    assert!(!model(&mut o).tools.collapsed);
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Pref {
            key: "claudius.activity.tools.collapsed".into(),
            value: "0".into()
        })
    );
    // A stored "1" starts collapsed.
    let mut prefs = Prefs::new();
    prefs.insert("claudius.activity.todos.collapsed".into(), "1".into());
    let mut app2 = self::app();
    let o2 = open(&mut app2, &chat, prefs);
    assert!(!drawn(o2.cx, "todos-empty"));
    assert!(drawn(o2.cx, "activity-section-todos"));
}

#[gpui::test]
fn the_card_opens_the_status_lines_model_picker() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.model = json!("claude-opus-4-5");
        s.cwd = json!("/Users/demo/projects/claudius/rust/app");
    });
    let mut o = open(&mut app, &chat, Prefs::new());
    assert_eq!(model(&mut o).card.model, "Opus 4.5");
    assert!(drawn(o.cx, "session-card-cwd"));
    click(o.cx, "model-picker-trigger");
    assert_eq!(
        o.status.read_with(o.cx, |s, _| s.open()),
        Some(Popup::Model)
    );
    // Again: closed (the press outside the popover closes it, the click
    // doesn't reopen it).
    click(o.cx, "model-picker-trigger");
    assert_eq!(o.status.read_with(o.cx, |s, _| s.open()), None);
}

/// A press and its release on `selector`, with a frame drawn between them
/// (as a real click has: the status line redraws when the press closes its
/// popover, before the release lands).
fn press_then_release(cx: &mut VisualTestContext, selector: &str) {
    let at = cx
        .debug_bounds(leak(selector.to_owned()))
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::default());
    settle(cx);
    cx.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::default());
    settle(cx);
}

fn picker(o: &mut Opened<'_>) -> Option<Popup> {
    o.status.read_with(o.cx, |s, _| s.open())
}

/// U09m. The header is the ModelPicker's anchor (`anchorRef` is the
/// header button, SessionCard.tsx:311), so its outside press skips it
/// (`anchorRef.current?.contains(t)`, ModelPicker.tsx:230) and the
/// header's own click toggles (`setPickerOpen((o) => !o)`, :247): with the
/// picker open, a press on the header leaves it closed, and the next press
/// opens it. Here the popover's outside press closes it on the press and
/// the header swallows that press's click; the picker opened another way
/// (a bare `/model`) is the same picker.
#[gpui::test]
fn a_press_on_the_card_header_with_the_picker_open_closes_it_and_the_next_opens_it() {
    let mut app = app();
    let chat = chat();
    // With a model, so the status line draws its chip and the popover.
    update(&chat, |s| s.model = json!("claude-opus-4-5"));
    let mut o = open(&mut app, &chat, Prefs::new());
    assert!(!drawn(o.cx, "model-picker-panel"));
    // Opened as the composer's bare `/model` opens it.
    o.status.update(o.cx, |s, cx| s.toggle(Popup::Model, cx));
    settle(o.cx);
    assert_eq!(picker(&mut o), Some(Popup::Model));
    assert!(drawn(o.cx, "model-picker-panel"));
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(
        picker(&mut o),
        None,
        "the press closes it, the click doesn't reopen it"
    );
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(
        picker(&mut o),
        Some(Popup::Model),
        "the next press toggles it open"
    );
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), None);
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), Some(Popup::Model));

    // A press on the header that's released elsewhere is no click: the
    // press still closes the picker, and the header's next click opens it
    // (each press reads the picker afresh).
    let at =
        o.cx.debug_bounds("model-picker-trigger")
            .expect("the header")
            .center();
    o.cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::default());
    settle(o.cx);
    let away =
        o.cx.debug_bounds("activity-section-toggle-todos")
            .expect("the to-dos' toggle")
            .center();
    o.cx.simulate_mouse_up(away, gpui::MouseButton::Left, Modifiers::default());
    settle(o.cx);
    assert_eq!(picker(&mut o), None);
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), Some(Popup::Model));
}

/// The picker's panel sits where ModelPicker.tsx:209-211 puts it for the
/// card header (`anchorRef={modelButtonRef}`, SessionCard.tsx:311):
/// `top: rect.bottom + 4`, its right edge on the header's (`left:
/// rect.right - width`), `Math.max(rect.width, 280)` wide.
fn assert_under_the_header(cx: &mut VisualTestContext) {
    let head = cx.debug_bounds("model-picker-trigger").expect("the header");
    let panel = cx
        .debug_bounds("model-picker-panel")
        .expect("the picker is drawn");
    assert_eq!(panel.top(), head.bottom() + px(4.), "{panel:?} {head:?}");
    assert_eq!(panel.right(), head.right(), "{panel:?} {head:?}");
    assert_eq!(CARD_PICKER_MIN_W, 280.);
    assert_eq!(
        panel.size.width,
        head.size.width.max(px(280.)),
        "{panel:?} {head:?}"
    );
}

/// U09p. Before the chat knows its model the status line draws no model
/// chip, yet the card's header opens its picker: the TS SessionCard hosts
/// its own ModelPicker anchored to the header (SessionCard.tsx:311), so it
/// draws under the header whatever the status line shows; the header's
/// click toggles it both ways (:247).
#[gpui::test]
fn without_a_model_the_card_header_draws_the_picker_under_itself() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, Prefs::new());
    assert_eq!(model(&mut o).card.model, "\u{2014}");
    assert!(!drawn(o.cx, "status-line-model"));
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), Some(Popup::Model));
    assert_eq!(
        o.status.read_with(o.cx, |s, _| s.picker_anchor()),
        PickerAnchor::Card
    );
    assert_under_the_header(o.cx);
    // The list loads into it (the fixture's models).
    assert!(drawn(o.cx, "model-picker-panel"));
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), None);
    assert!(!drawn(o.cx, "model-picker-panel"));
    // A press outside it closes it (`onClose()` on the document's
    // mousedown, ModelPicker.tsx:226-232).
    press_then_release(o.cx, "model-picker-trigger");
    assert!(drawn(o.cx, "model-picker-panel"));
    // (Left of the rail: the panel covers the sections under the card.)
    o.cx.simulate_click(gpui::point(px(10.), px(400.)), Modifiers::default());
    settle(o.cx);
    assert_eq!(picker(&mut o), None);
    assert!(!drawn(o.cx, "model-picker-panel"));
}

/// U09p. Each opener anchors the picker it opens: the card's header under
/// the header (SessionCard.tsx:311), the status line's chip under the
/// chip (StatusLine.tsx's own popover); a toggle from elsewhere (a bare
/// `/model`) under the card while it's on screen (`card_shown`), else the
/// chip.
#[gpui::test]
fn each_opener_anchors_the_picker() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| s.model = json!("claude-opus-4-5"));
    let mut o = open(&mut app, &chat, Prefs::new());
    let anchor = |o: &mut Opened<'_>| o.status.read_with(o.cx, |s, _| s.picker_anchor());

    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(anchor(&mut o), PickerAnchor::Card);
    assert_under_the_header(o.cx);
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), None);

    // The chip: under the chip, 320 px wide (its own popover).
    o.cx.simulate_resize(size(px(1920.), px(900.)));
    settle(o.cx);
    click(o.cx, "status-line-model");
    assert_eq!(picker(&mut o), Some(Popup::Model));
    assert_eq!(anchor(&mut o), PickerAnchor::Chip);
    let chip = o.cx.debug_bounds("status-line-model").expect("the chip");
    let panel = o.cx.debug_bounds("model-picker-panel").expect("drawn");
    assert_eq!(panel.top(), chip.bottom() + px(4.));
    assert_eq!(panel.left(), chip.left());
    assert_eq!(panel.size.width, px(320.));
    click(o.cx, "status-line-model");
    assert_eq!(picker(&mut o), None);

    // A bare toggle: the chip without the card on screen…
    o.status.update(o.cx, |s, cx| s.toggle(Popup::Model, cx));
    settle(o.cx);
    assert_eq!(anchor(&mut o), PickerAnchor::Chip);
    o.status.update(o.cx, |s, cx| s.toggle(Popup::Model, cx));
    settle(o.cx);
    assert_eq!(picker(&mut o), None);
    // …the card with it.
    o.status.update(o.cx, |s, cx| {
        s.set_host(
            StatusHost {
                card_shown: true,
                ..StatusHost::default()
            },
            cx,
        )
    });
    settle(o.cx);
    o.status.update(o.cx, |s, cx| s.toggle(Popup::Model, cx));
    settle(o.cx);
    assert_eq!(anchor(&mut o), PickerAnchor::Card);
    assert_under_the_header(o.cx);
    // The header's press closes the open picker whoever opened it, and its
    // click doesn't reopen it (U09m).
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), None);
    // The chip's own press anchors at the chip, card or not.
    click(o.cx, "status-line-model");
    assert_eq!(picker(&mut o), Some(Popup::Model));
    assert_eq!(anchor(&mut o), PickerAnchor::Chip);
    let chip = o.cx.debug_bounds("status-line-model").expect("the chip");
    let panel = o.cx.debug_bounds("model-picker-panel").expect("drawn");
    assert_eq!(panel.left(), chip.left());
}

/// U09m. The cached picker state is the model popover's, not any status
/// line popover's: with the mode menu open, a press on the header opens
/// the model picker (the menu's outside press closes the menu; the header
/// toggles, SessionCard.tsx:247).
#[gpui::test]
fn with_another_popover_open_the_card_header_opens_the_model_picker() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| s.model = json!("claude-opus-4-5"));
    let mut o = open(&mut app, &chat, Prefs::new());
    o.status.update(o.cx, |s, cx| s.toggle(Popup::Mode, cx));
    settle(o.cx);
    assert_eq!(picker(&mut o), Some(Popup::Mode));
    press_then_release(o.cx, "model-picker-trigger");
    assert_eq!(picker(&mut o), Some(Popup::Model));
}

/// The header's "N running" cue opens the section holding the work
/// (`reveal(..)` writes `collapsed` "0", BackgroundTasksPanel.tsx:494,
/// :506-509): Tasks for a subagent, Running for a shell alone.
#[gpui::test]
fn the_running_cue_opens_the_section_that_holds_the_work() {
    let mut app = app();
    let chat = chat();
    update(&chat, running_work);
    let mut prefs = Prefs::new();
    prefs.insert("claudius.activity.tasks.collapsed".into(), "1".into());
    prefs.insert("claudius.activity.running.collapsed".into(), "1".into());
    let mut o = open(&mut app, &chat, prefs.clone());
    assert!(model(&mut o).tasks.as_ref().unwrap().collapsed);
    click(o.cx, "activity-running-cue");
    assert!(!model(&mut o).tasks.as_ref().unwrap().collapsed);
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Pref {
            key: "claudius.activity.tasks.collapsed".into(),
            value: "0".into()
        })
    );
    assert!(model(&mut o).running.as_ref().unwrap().collapsed);

    // Only a shell: Running.
    let chat2 = self::chat();
    update(&chat2, |s| {
        running_work(s);
        s.tasks.shift_remove("a1");
    });
    let mut app2 = self::app();
    let mut o2 = open(&mut app2, &chat2, prefs);
    click(o2.cx, "activity-running-cue");
    assert!(!model(&mut o2).running.as_ref().unwrap().collapsed);
    assert_eq!(
        o2.events.lock().unwrap().last(),
        Some(&RailEvent::Pref {
            key: "claudius.activity.running.collapsed".into(),
            value: "0".into()
        })
    );
}

/// The hot card's levers: "/model sonnet"
/// (`onChangeModel(OPUS_OVERLOAD_NUDGE_SONNET_TARGET)`, PlanUsageCard.tsx:326,
/// the target "sonnet" at OpusOverloadNudgePanel.tsx:23) and "/effort
/// medium" (`onChangeEffort("medium")`, PlanUsageCard.tsx:336).
#[gpui::test]
fn the_usage_levers_switch_to_sonnet_and_to_medium_effort() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        plan(s);
        s.effort = json!("high");
    });
    let o = open(&mut app, &chat, Prefs::new());
    click(o.cx, "plan-usage-sonnet");
    let model = posted(&chat, "model");
    assert_eq!(model.len(), 1);
    assert_eq!(model[0]["model"], json!("sonnet"));
    click(o.cx, "plan-usage-effort");
    let effort = posted(&chat, "effort");
    assert_eq!(effort.len(), 1);
    assert_eq!(effort[0]["level"], json!("medium"));
}

/// An add row takes 200 UTF-16 units (`maxLength={200}`,
/// AddTodosForm.tsx:122).
#[gpui::test]
fn an_add_row_is_capped_at_two_hundred_utf16_units() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    click(o.cx, "todos-add-button");
    for (typed, kept) in [
        ("x".repeat(250), "x".repeat(200)),
        // An emoji is two units.
        ("\u{1f600}".repeat(101), "\u{1f600}".repeat(100)),
        ("y".repeat(200), "y".repeat(200)),
    ] {
        o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, &typed, w, cx)));
        let row = rail.read_with(o.cx, |r, _| r.add_form().unwrap().rows[0].clone());
        assert_eq!(row, kept);
    }
}

/// While the prompt is on its way the form can't send again (the Add
/// button and ⌘/Ctrl+Enter are `disabled={submitting}`,
/// AddTodosForm.tsx:168).
#[gpui::test]
fn a_second_add_while_one_is_in_flight_sends_nothing() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    click(o.cx, "todos-add-button");
    o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, "Ship", w, cx)));
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    settle(o.cx);
    assert_eq!(chat.held().len(), 1);
}

/// The answer is about the tasks the question counted (GF201): none that
/// started since, and none of another session.
#[gpui::test]
fn stop_all_stops_what_it_asked_about() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    update(&chat, |s| {
        running_work(s);
        s.tasks.shift_remove("b1");
        s.background_bashes.clear();
    });
    settle(o.cx);
    click(o.cx, "stop-all-tasks");
    update(&chat, running_work);
    settle(o.cx);
    rail.update(o.cx, |r, cx| r.confirm_stop_all(cx));
    settle(o.cx);
    assert_eq!(requested(&chat, "stop-task").len(), 1);

    click(o.cx, "stop-all-tasks");
    assert!(rail.read_with(o.cx, |r, _| r.confirming_stop_all()));
    update(&chat, |s| s.session_id = Some("another".into()));
    settle(o.cx);
    assert!(!rail.read_with(o.cx, |r, _| r.confirming_stop_all()));
}

/// Stop all only asks with something to stop
/// (`if (!sessionId || stoppableTaskIds.size === 0) return;`,
/// BackgroundTasksPanel.tsx:443), stops only once asked (the `confirm`,
/// :444-449), and an ask left open drops once nothing is left to stop.
#[gpui::test]
fn stop_all_asks_only_with_something_to_stop_and_stops_only_once_asked() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    rail.update(o.cx, |r, cx| r.ask_stop_all(cx));
    assert!(!rail.read_with(o.cx, |r, _| r.confirming_stop_all()));

    update(&chat, running_work);
    settle(o.cx);
    // Not asked: nothing stops.
    rail.update(o.cx, |r, cx| r.confirm_stop_all(cx));
    assert!(requested(&chat, "stop-task").is_empty());

    click(o.cx, "stop-all-tasks");
    assert!(drawn(o.cx, "stop-all-confirm"));
    // The work ends while the ask is open: the ask goes with the button.
    update(&chat, |s| {
        s.tasks.get_mut("a1").unwrap().status = "completed".into();
        s.tasks.get_mut("b1").unwrap().status = "completed".into();
    });
    settle(o.cx);
    assert!(!rail.read_with(o.cx, |r, _| r.confirming_stop_all()));
    assert!(!drawn(o.cx, "stop-all-confirm"));
}

/// Stop all is the browser's `confirm()` (BackgroundTasksPanel.tsx:445), the
/// shared modal dialog over the whole window (U35b), not an inline strip:
/// OK (the default button) has focus on open so Space presses it, Escape
/// cancels, Enter confirms even from Cancel, Tab moves between them, and
/// the focus goes back where it was (here: nowhere).
#[gpui::test]
fn stop_all_is_the_modal_confirm_with_the_browsers_keys() {
    let mut app = app();
    let chat = chat();
    update(&chat, running_work);
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    let stops = |chat: &FixtureRail| requested(chat, "stop-task").len();
    let focus = |cx: &mut VisualTestContext| {
        let rail = rail.clone();
        cx.update(|window, cx| {
            let d = rail
                .read(cx)
                .stop_all_dialog()
                .map(|d| d.has_focus(window, cx));
            (d, window.focused(cx).is_some())
        })
    };
    assert_eq!(focus(o.cx), (None, false));

    click(o.cx, "stop-all-tasks");
    // The pages' 420px card in the middle of the window, not the rail's.
    let card = o.cx.debug_bounds("stop-all-confirm").expect("the card");
    assert_eq!(f32::from(card.size.width), 420.);
    assert_eq!(f32::from(card.center().x), 640.);
    let backdrop = o.cx.debug_bounds("stop-all-dialog").expect("the backdrop");
    assert_eq!(backdrop.size, size(px(1280.), px(900.)));
    assert!(drawn(o.cx, "stop-all-confirm-message"));
    assert_eq!(focus(o.cx), (Some(true), true), "OK has focus");

    o.cx.simulate_keystrokes("escape");
    settle(o.cx);
    assert!(!drawn(o.cx, "stop-all-confirm"));
    assert!(!rail.read_with(o.cx, |r, _| r.confirming_stop_all()));
    assert_eq!(stops(&chat), 0);
    // `stop-all-tasks` is a focusable button, so closing the dialog returns
    // focus to it (`window.focused(cx)` is `Some`, outside the closed dialog).
    assert_eq!(focus(o.cx), (None, true), "the focus goes back to trigger");

    // OK → Tab → Cancel; Space presses Cancel.
    click(o.cx, "stop-all-tasks");
    o.cx.simulate_keystrokes("tab");
    settle(o.cx);
    assert_eq!(focus(o.cx), (Some(true), true));
    o.cx.simulate_keystrokes("space");
    settle(o.cx);
    assert!(!drawn(o.cx, "stop-all-confirm"));
    assert_eq!(stops(&chat), 0);

    // Space on open presses OK: every stoppable task stops.
    click(o.cx, "stop-all-tasks");
    o.cx.simulate_keystrokes("space");
    settle(o.cx);
    assert!(!drawn(o.cx, "stop-all-confirm"));
    assert_eq!(
        requested(&chat, "stop-task"),
        vec![json!({ "taskId": "a1" }), json!({ "taskId": "b1" })]
    );

    // Enter is OK, even with Cancel focused (as on macOS).
    click(o.cx, "stop-all-tasks");
    o.cx.simulate_keystrokes("tab");
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    assert!(!drawn(o.cx, "stop-all-confirm"));
    assert_eq!(stops(&chat), 4);
    assert_eq!(focus(o.cx), (None, true));
}

/// The usage card reads a minute clock (`useNowMs(60_000)`,
/// PlanUsageCard.tsx:187): a window whose reset passed half a minute ago
/// still shows until the minute turns (usage-windows.ts:93 drops it then).
#[gpui::test]
fn the_usage_card_drops_a_passed_window_on_its_minute_clock() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.plan_usage = json!({
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 12, "resetsAt": "2026-11-26T09:00:30.000Z" },
                "sevenDay": { "utilization": 40, "resetsAt": "2026-11-30T09:00:00.000Z" }
            }
        });
    });
    let o = open(&mut app, &chat, Prefs::new());
    assert!(drawn(o.cx, "plan-usage-window-fiveHour"));
    for _ in 0..45 {
        advance(o.cx, 1000);
    }
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.clock_ms()), T0 + 45_000.0);
    assert!(
        drawn(o.cx, "plan-usage-window-fiveHour"),
        "the minute clock hasn't turned"
    );
    for _ in 0..15 {
        advance(o.cx, 1000);
    }
    assert!(!drawn(o.cx, "plan-usage-window-fiveHour"));
    assert!(drawn(o.cx, "plan-usage-window-sevenDay"));
}

/// The card's session time counts from when it first saw a session
/// (`boundAt`, seeded once, SessionCard.tsx:146-151); an unbind clears it
/// (:136-140) and a rebind starts it again.
#[gpui::test]
fn the_cards_time_counts_from_the_bind_and_restarts_on_a_rebind() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| s.session_id = None);
    let mut o = open(&mut app, &chat, Prefs::new());
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.bound_at()), None);
    update(&chat, |s| s.session_id = Some("s1".into()));
    settle(o.cx);
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.bound_at()), Some(T0));
    for _ in 0..3 {
        advance(o.cx, 1000);
    }
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.bound_at()), Some(T0));
    assert_eq!(model(&mut o).card.elapsed, "3s");

    update(&chat, |s| s.session_id = None);
    settle(o.cx);
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.bound_at()), None);
    assert_eq!(model(&mut o).card.elapsed, "0s");

    update(&chat, |s| s.session_id = Some("s2".into()));
    settle(o.cx);
    assert_eq!(
        o.rail.read_with(o.cx, |r, _| r.bound_at()),
        Some(T0 + 3000.0)
    );
    advance(o.cx, 1000);
    advance(o.cx, 1000);
    assert_eq!(model(&mut o).card.elapsed, "2s");
}

#[gpui::test]
fn the_rail_redraws_only_when_what_it_shows_changes() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let before = o.notifies.load(Ordering::SeqCst);
    // Something the rail doesn't show.
    update(&chat, |s| s.session_title = json!("A new title"));
    settle(o.cx);
    assert_eq!(o.notifies.load(Ordering::SeqCst), before);
    todo_write(&chat, three_todos());
    settle(o.cx);
    assert_eq!(o.notifies.load(Ordering::SeqCst), before + 1);
    // A tick: the card's session timer moved, one redraw.
    advance(o.cx, 1000);
    assert_eq!(o.rail.read_with(o.cx, |r, _| r.ticks()), 1);
    assert_eq!(o.notifies.load(Ordering::SeqCst), before + 2);
}

/// The rail alone (no status line to follow): it reads the chat's change
/// feed itself. And the width the shell sizes its cached box with.
#[gpui::test]
fn a_rail_without_a_status_line_follows_the_chat_itself() {
    let mut app = app();
    let chat = chat();
    let target: Arc<dyn RailTarget> = chat.clone();
    let (rail, cx) = app.add_window_view(move |_, cx| {
        let mut r = RailPanel::new(target, None, ThemeName::Dark, Prefs::new(), cx);
        r.set_now(T0, cx);
        r
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    settle(cx);
    assert!(drawn(cx, "todos-empty"));
    todo_write(&chat, three_todos());
    settle(cx);
    let rows = rail.read_with(cx, |r, _| r.model().unwrap().todos.body.rows.len());
    assert_eq!(rows, 3);
    assert!(!drawn(cx, "todos-empty"));

    // `w-64 lg:w-72`.
    assert_eq!(rail.read_with(cx, |r, _| r.width()), 288.);
    rail.update(cx, |r, _| r.set_viewport_width(1023.));
    assert_eq!(rail.read_with(cx, |r, _| r.width()), 256.);
    rail.update(cx, |r, _| r.set_viewport_width(1024.));
    assert_eq!(rail.read_with(cx, |r, _| r.width()), 288.);
}

/// U21c2: the banner's rows sit in the chat column, `max-w-[var(--chat-col)]`
/// (GoalBanner.tsx:117, :168, :215): 48rem by default, then the width
/// Settings → Chat size saved. The text size doesn't move it.
#[gpui::test]
fn the_goal_banner_s_column_is_the_chat_column() {
    use claudius_theme::chat::ChatSize;
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    let cx = o.cx;
    assert_eq!(
        goal.read_with(cx, |g, _| g.chat_size()),
        ChatSize::default()
    );
    let column = |cx: &mut VisualTestContext| {
        cx.debug_bounds("session-header-column")
            .expect("the banner's column")
            .size
            .width
    };
    assert_eq!(column(cx), px(768.));
    // The view asks for a new frame once per new size.
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let n = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&goal, move |_, _| n.set(n.get() + 1)));
    for (size, wide) in [
        (
            ChatSize {
                col_rem: Some(40.),
                col_full: false,
                text_px: None,
            },
            640.,
        ),
        (
            ChatSize {
                col_rem: Some(36.),
                col_full: false,
                text_px: Some(20.),
            },
            576.,
        ),
    ] {
        goal.update(cx, |g, cx| g.set_chat_size(size, cx));
        settle(cx);
        assert_eq!(goal.read_with(cx, |g, _| g.chat_size()), size);
        assert_eq!(column(cx), px(wide));
        goal.update(cx, |g, cx| g.set_chat_size(size, cx));
        settle(cx);
    }
    assert_eq!(notified.get(), 2, "once per new size");
}

/// T07b2a1: embedded, as ChatSurface mounts it (its only mount), the
/// banner draws no frame of its own (GoalBanner.tsx:106, :164, :207 frame
/// only `!embedded`): the host's session header draws the border and the
/// background. Here (no header) its row starts right under the status line
/// and is the whole view: no padding above it, no border under it.
#[gpui::test]
fn the_goal_banner_draws_no_frame_of_its_own() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let cx = o.cx;
    let status = cx.debug_bounds("status-line").expect("the status line");
    let column = cx.debug_bounds("session-header-column").expect("the row");
    let row = cx.debug_bounds("goal-banner-empty").expect("the prompt");
    assert_eq!(column.top(), status.bottom(), "no padding above");
    assert_eq!(column, row, "the column is the row");
    assert_eq!(row.size.height, px(30.), "pt-0.5, its 20 px ×, pb-2");
    assert!(!drawn(cx, "session-header"), "the header is the host's");
}

#[gpui::test]
fn the_goal_banner_shows_hides_edits_and_clears() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    assert!(drawn(o.cx, "goal-banner-empty"));
    assert!(drawn(o.cx, "session-header-column"));

    // The ×: hidden, and remembered.
    click(o.cx, "goal-banner-hide");
    assert!(!drawn(o.cx, "goal-banner-empty"));
    assert!(!drawn(o.cx, "session-header-column"));
    assert!(o.events.lock().unwrap().contains(&RailEvent::Pref {
        key: "claudius.goalBannerHidden".into(),
        value: "1".into()
    }));
    goal.update(o.cx, |g, cx| g.set_hidden(false, cx));
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-empty"));
    // Shown again: the setting cleared (`removeItem`, a "0" here).
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Pref {
            key: "claudius.goalBannerHidden".into(),
            value: "0".into()
        })
    );

    // Set a goal: setGoal, then the opening prompt.
    click(o.cx, "goal-banner-set");
    assert!(drawn(o.cx, "goal-banner-editor"));
    o.cx.update(|w, cx| goal.update(cx, |g, cx| g.set_draft("  Ship the rail  ", w, cx)));
    goal.update(o.cx, |g, cx| g.submit(cx));
    settle(o.cx);
    assert_eq!(chat.held(), vec![("setGoal", "Ship the rail".to_owned())]);
    assert!(drawn(o.cx, "goal-banner"), "the goal shows at once");
    assert_eq!(posted(&chat, "goal").len(), 1);
    chat.answer(json!({ "ok": true }));
    settle(o.cx);
    assert_eq!(chat.held(), vec![("send", "Ship the rail".to_owned())]);
    assert!(chat.held_opts().is_some_and(|o| o.from_goal));

    // Achieved: the summary.
    update(&chat, |s| {
        s.goal = Some(GoalState {
            text: json!("Ship the rail"),
            achieved: true,
            summary: json!("Shipped with screenshots"),
            set_at: json!(T0),
            achieved_at: json!(T0),
            ended_by: Some(claudius_core::sessions_db::GoalEndedBy::Achieved),
        })
    });
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-achieved"));
    assert!(drawn(o.cx, "goal-banner-summary"));
    let edit = goal.read_with(o.cx, |g, _| g.banner().cloned());
    assert!(matches!(
        edit,
        Some(Banner::Goal {
            edit_label: "Set a new goal",
            ..
        })
    ));

    // The pencil prefills the editor; Escape-style cancel goes back.
    click(o.cx, "goal-banner-edit");
    assert_eq!(
        goal.read_with(o.cx, |g, cx| g.draft(cx)),
        Some("Ship the rail".into())
    );
    click(o.cx, "goal-banner-cancel");
    assert!(drawn(o.cx, "goal-banner"));

    // Clear.
    click(o.cx, "goal-banner-clear");
    assert_eq!(posted(&chat, "goal").len(), 2);
}

/// The goal row lives in the session header, drawn only on a bound session
/// (`{session.sessionId && !isZen && (..)}`, ChatSurface.tsx:2527).
#[gpui::test]
fn the_goal_row_draws_only_on_a_bound_session() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| s.session_id = None);
    let o = open(&mut app, &chat, Prefs::new());
    assert!(!drawn(o.cx, "goal-banner-empty"));
    assert!(o.goal.read_with(o.cx, |g, _| g.banner().is_none()));
    update(&chat, |s| s.session_id = Some("s1".into()));
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-empty"));
}

/// The goal editor submits on Enter, not on Shift+Enter (the composer's
/// "Enter submits, Shift+Enter inserts a plain newline",
/// PromptInput.tsx:1554-1556).
#[gpui::test]
fn shift_enter_in_the_goal_editor_does_not_submit() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    click(o.cx, "goal-banner-set");
    o.cx.update(|w, cx| goal.update(cx, |g, cx| g.set_draft("Ship", w, cx)));
    o.cx.simulate_keystrokes("shift-enter");
    settle(o.cx);
    assert!(chat.held().is_empty());
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    assert_eq!(chat.held(), vec![("setGoal", "Ship".to_owned())]);
}

/// GF30: pictures in the goal editor. Alone they are sent and leave the goal;
/// with a text the goal is the text without their tokens, then both go once.
#[gpui::test]
fn the_goal_editor_takes_pictures() {
    use claudius_composer::model::Incoming;
    for (text, goal) in [("", None), ("Ship it ", Some("Ship it"))] {
        let mut app = app();
        let chat = chat();
        let o = open(&mut app, &chat, Prefs::new());
        let goal_view = o.goal.clone();
        click(o.cx, "goal-banner-set");
        o.cx.simulate_input(text);
        settle(o.cx);
        let editor = goal_view
            .read_with(o.cx, |g, _| g.editor().cloned())
            .unwrap();
        editor.update_in(o.cx, |e, window, cx| {
            let picture = Incoming::Image {
                path: None,
                name: "a.png".into(),
                media_type: "image/png".into(),
                size: 3,
                data: Some("AAAA".into()),
            };
            e.ingest(vec![picture], window, cx);
        });
        settle(o.cx);
        assert!(drawn(o.cx, "goal-prompt-images"));
        let sent = editor.read_with(o.cx, |e, _| e.model().value().trim().to_owned());
        assert!(sent.contains("[Image #1]"), "{sent}");
        o.cx.simulate_keystrokes("enter");
        settle(o.cx);
        assert!(!drawn(o.cx, "goal-banner-editor"));
        if let Some(goal) = goal {
            assert_eq!(chat.held(), vec![("setGoal", goal.to_owned())]);
            chat.answer(json!({ "ok": true }));
            settle(o.cx);
        }
        assert_eq!(chat.held(), vec![("send", sent)]);
        assert_eq!(chat.held_images(), Some(1));
        assert_eq!(chat.held_opts().unwrap().from_goal, goal.is_some());
        assert_eq!(posted(&chat, "goal").len(), usize::from(goal.is_some()));
    }
}

/// GF30: `@` files and several lines in the goal editor, and no commands. It
/// keeps nothing in the session's draft.
#[gpui::test]
fn the_goal_editor_completes_files_and_runs_no_command() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.cwd = json!("/repo");
        s.goal = Some(GoalState {
            text: json!("one\ntwo"),
            achieved: false,
            summary: Value::Null,
            set_at: Value::Null,
            achieved_at: Value::Null,
            ended_by: None,
        });
    });
    let found = json!({ "entries": [{ "relPath": "src/main.rs", "type": "file" }] });
    let url = "/api/fs/list?q=mai&limit=50&cwd=%2Frepo";
    chat.status.reply(url, 200, found);
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    click(o.cx, "goal-banner-edit");
    let draft = |cx: &mut VisualTestContext| goal.read_with(cx, |g, cx| g.draft(cx)).unwrap();
    assert_eq!(draft(o.cx), "one\ntwo", "every line");
    o.cx.simulate_input(" @mai");
    o.cx.executor().advance_clock(Duration::from_secs(1));
    settle(o.cx);
    assert!(drawn(o.cx, "composer-at-picker"));
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    assert!(draft(o.cx).contains("@src/main.rs"), "{}", draft(o.cx));
    // Escape closes the menu first, then the editor.
    o.cx.simulate_input(" @mai");
    o.cx.executor().advance_clock(Duration::from_secs(1));
    settle(o.cx);
    assert!(drawn(o.cx, "composer-at-picker"), "{:?}", draft(o.cx));
    o.cx.simulate_keystrokes("escape");
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-editor"), "the editor stays");
    assert!(!drawn(o.cx, "composer-at-picker"), "the menu is gone");
    for text in ["/clear", "!ls"] {
        o.cx.update(|w, cx| goal.update(cx, |g, cx| g.set_draft(text, w, cx)));
        settle(o.cx);
        assert!(!drawn(o.cx, "composer-slash-picker"), "{text}");
    }
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    assert_eq!(chat.held(), vec![("setGoal", "!ls".to_owned())]);
    let asked = chat.requests();
    assert!(!asked.iter().any(|(u, _)| u.contains("draft")), "{asked:?}");
}

#[gpui::test]
fn a_hidden_goal_banner_stays_hidden_but_a_goal_shows() {
    let mut app = app();
    let chat = chat();
    let mut prefs = Prefs::new();
    prefs.insert("claudius.goalBannerHidden".into(), "1".into());
    let o = open(&mut app, &chat, prefs.clone());
    assert!(!drawn(o.cx, "goal-banner-empty"));
    assert!(o.goal.read_with(o.cx, |g, _| g.hidden()));
    // Only "1" hides.
    let mut app2 = self::app();
    let mut p2 = Prefs::new();
    p2.insert("claudius.goalBannerHidden".into(), "true".into());
    let o2 = open(&mut app2, &chat, p2);
    assert!(drawn(o2.cx, "goal-banner-empty"));
    // A goal shows whatever the setting.
    update(&chat, |s| {
        s.goal = Some(GoalState {
            text: json!("Ship"),
            achieved: false,
            summary: Value::Null,
            set_at: json!(T0),
            achieved_at: Value::Null,
            ended_by: None,
        })
    });
    let mut app3 = self::app();
    let o3 = open(&mut app3, &chat, prefs);
    assert!(drawn(o3.cx, "goal-banner"));
}

/// U28b: the plan usage card's "Details" button (shown only when `usage`
/// is present) and the session card's metrics row both emit
/// [`RailEvent::OpenCost`].
#[gpui::test]
fn rail_cost_triggers_emit_open_cost() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.plan_usage = json!({
            "subscriptionType": "max",
            "rateLimitsAvailable": true,
            "rateLimits": {
                "fiveHour": { "utilization": 42, "resetsAt": "2026-11-27T11:00:00.000Z" }
            }
        });
    });
    let o = open(&mut app, &chat, Prefs::new());
    // Without `usage`, "Details" is hidden (BackgroundTasksPanel.tsx:592),
    // while the session card's metrics strip is always clickable.
    assert!(!drawn(o.cx, "plan-usage-details"));
    assert!(drawn(o.cx, "session-card-cost"));

    click(o.cx, "session-card-cost");
    assert_eq!(o.events.lock().unwrap().last(), Some(&RailEvent::OpenCost));
    o.events.lock().unwrap().clear();

    // Once `usage` is present, "Details" appears and emits `OpenCost`.
    update(&chat, |s| {
        s.usage = json!({ "totalCostUsd": 0.25, "outputTokens": 500 });
    });
    settle(o.cx);
    assert!(drawn(o.cx, "plan-usage-details"));
    click(o.cx, "plan-usage-details");
    assert_eq!(o.events.lock().unwrap().last(), Some(&RailEvent::OpenCost));
}

// ---------------------------------------------------------------------------
// U21p: cc-parity-2.1.319-earlier-subagents (:150-197): the spec's three
// finished subagents, replayed as its stream sends them.

/// The spec's `subagent(n, …)` (:47-118): the Agent call, `task_started`,
/// `task_notification` (completed) and the tool result (its text doesn't
/// reach the rail).
fn earlier_subagent(chat: &FixtureRail, n: u32, description: &str) {
    let tool_use_id = format!("toolu_earlier_{n}");
    let task_id = format!("a0e9b2{n}");
    let at = T0 + f64::from(n) * 10.;
    chat.status.event(json!({
        "type": "sdk", "at": at,
        "message": {"type": "assistant", "uuid": format!("a-{n}"), "parent_tool_use_id": null,
            "message": {"id": format!("msg_{n}"), "model": "claude-sonnet-5-5",
                "content": [{"type": "tool_use", "id": tool_use_id, "name": "Agent",
                    "input": {"description": description, "prompt": format!("Please {}", description.to_lowercase()), "subagent_type": "general-purpose"}}],
                "usage": {"input_tokens": 40, "output_tokens": 20}}}
    }));
    chat.status.event(json!({
        "type": "sdk", "at": at + 1.,
        "message": {"type": "system", "subtype": "task_started", "uuid": format!("ts-{n}"),
            "task_id": task_id, "tool_use_id": tool_use_id, "description": description,
            "task_type": "local_agent"}
    }));
    chat.status.event(json!({
        "type": "sdk", "at": at + 2.,
        "message": {"type": "system", "subtype": "task_notification", "uuid": format!("tn-{n}"),
            "task_id": task_id, "tool_use_id": tool_use_id, "status": "completed",
            "summary": description,
            "usage": {"total_tokens": 1234, "tool_uses": 5, "duration_ms": 6789}}
    }));
    chat.status.event(json!({
        "type": "sdk", "at": at + 3.,
        "message": {"type": "user", "uuid": format!("u-{n}"), "parent_tool_use_id": null,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool_use_id,
                "content": [{"type": "text", "text": format!("{description}\nagentId: {task_id}")}]}]}}
    }));
}

#[gpui::test]
fn cc_2_1_319_finished_subagents_are_listed_under_earlier_with_open_and_message() {
    probe::enable();
    let mut app = app();
    let chat = chat();
    chat.status.event(json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-init-0", "model": "claude-sonnet-5-5"}}));
    chat.status.event(
        json!({"type": "sdk", "at": T0, "message": {"type": "user", "uuid": "u-0",
        "message": {"role": "user", "content": "Audit the auth module and the session store"}}}),
    );
    earlier_subagent(&chat, 1, "Audit auth module");
    earlier_subagent(&chat, 2, "Map session store writes");
    earlier_subagent(&chat, 3, "Check reaper timings");
    chat.status
        .event(json!({"type": "replay_done", "hasMoreAbove": false}));
    let mut o = open(&mut app, &chat, Prefs::new());
    // The shell's wiring (shell.rs: `set_message_wired(true)`).
    o.rail.update(o.cx, |r, cx| r.set_message_wired(true, cx));
    settle(o.cx);

    // The group and its header (:170-172).
    assert!(drawn(o.cx, "activity-section-earlier"));
    let header =
        o.cx.update(|window, _| probe::find(window, "activity-section-toggle-earlier"))
            .expect("the earlier header is probed");
    assert_eq!(header.role(), Some(Role::Button));
    assert_eq!(header.name(), Some("Earlier in this session"));
    // Uncapped, newest first (:173-177).
    let m = model(&mut o);
    let earlier = m.earlier.as_ref().expect("an earlier group");
    let rows: Vec<(&str, &str, &str)> = earlier
        .body
        .iter()
        .map(|r| {
            (
                r.task_id.as_str(),
                r.description.as_str(),
                r.status.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("a0e9b23", "Check reaper timings", "completed"),
            ("a0e9b22", "Map session store writes", "completed"),
            ("a0e9b21", "Audit auth module", "completed"),
        ]
    );
    let tops: Vec<f32> = ["a0e9b23", "a0e9b22", "a0e9b21"]
        .iter()
        .map(|id| {
            let b =
                o.cx.debug_bounds(leak(format!("earlier-subagent-row-{id}")))
                    .unwrap_or_else(|| panic!("the {id} row is drawn"));
            f32::from(b.top())
        })
        .collect();
    assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");
    // Finished subagents moved out of "Recent" (:179-180).
    assert!(m.recent.is_none());
    assert!(!drawn(o.cx, "activity-section-recent"));

    // Open → the subagent's Task call (:188-191).
    click(o.cx, "earlier-subagent-open-a0e9b21");
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::OpenTask("toolu_earlier_1".into()))
    );
    // Message → a SendMessage draft for that agent, unsent (:193-196).
    let message =
        o.cx.update(|window, _| probe::find(window, "earlier-subagent-message-a0e9b21"))
            .expect("Message is probed");
    assert_eq!(message.role(), Some(Role::Button));
    assert_eq!(message.name(), Some("Message"));
    click(o.cx, "earlier-subagent-message-a0e9b21");
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Draft(
            "Use SendMessage to send agent a0e9b21 this message: ".into()
        ))
    );
    assert!(chat.held().is_empty(), "nothing sent");
}

// ---------------------------------------------------------------------------
// U21p: goal.spec.ts's flows, the server's `goal_changed` events replayed
// (`Session.goalEvent()`, session.ts:4897).

const SPEC_GOAL: &str = "Ship the goal feature mj2k4x";
const SPEC_SUMMARY: &str = "Built the GoalBanner and wired the SDK tool.";

fn goal_changed(chat: &FixtureRail, achieved: bool, summary: Value) {
    chat.status.event(json!({
        "type": "goal_changed", "goal": SPEC_GOAL, "achieved": achieved, "summary": summary,
        "setAt": T0, "achievedAt": if achieved { json!(T0 + 1000.) } else { Value::Null },
    }));
}

/// The spec's goal, ended by its own stop condition (`endedBy: "limit"`,
/// CC 2.1.354).
fn goal_limit_reached(chat: &FixtureRail, summary: Value) {
    chat.status.event(json!({
        "type": "goal_changed", "goal": SPEC_GOAL, "achieved": true, "summary": summary,
        "setAt": T0, "achievedAt": T0 + 1000., "endedBy": "limit",
    }));
}

fn spec_banner(goal: &Entity<GoalBannerView>, cx: &mut VisualTestContext) -> Option<Banner> {
    goal.read_with(cx, |g, _| g.banner().cloned())
}

/// T07b2a1b: the "Goal achieved" badge as Chromium draws it in the goal
/// row's `text-xs` (`rust/scripts/tracking-chromium.test.mjs`, the TS's
/// markup): the Sparkles icon, `gap-1`, then the letters `tracking-wide`,
/// 0.25 px apart (82.80 px; 79.55 untracked), on the 13.33 px line
/// `text-[10px]` takes from `text-xs`'s unitless `calc(1 / 0.75)` (it was
/// the row's 16 px). Chromium's badge is 98.80 x 13.33; natively the
/// text's box is rounded up and the line snapped to the device pixel.
#[gpui::test]
fn the_goal_achieved_badge_is_tracked_wide_on_a_13_px_line() {
    /// The goal row under the app's root text style (claudius-app's
    /// `ui.rs`: Geist).
    struct GoalHost {
        goal: Entity<GoalBannerView>,
    }
    impl Render for GoalHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .font_family(claudius_gpui_theme::fonts::SANS)
                .child(self.goal.clone())
        }
    }
    let mut app = app();
    let chat = chat();
    let target: Arc<dyn RailTarget> = chat.clone();
    let (_, cx) = app.add_window_view(move |_, cx| GoalHost {
        goal: cx.new(|cx| GoalBannerView::new(target, ThemeName::Dark, None, cx)),
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    goal_changed(&chat, true, json!(SPEC_SUMMARY));
    settle(cx);
    let badge = cx
        .debug_bounds("goal-banner-achieved")
        .expect("the badge is drawn");
    let line = cx.update(|window, _| window.pixel_snap(px(10. * 4. / 3.)));
    assert_eq!(badge.size.width, px(12. + 4. + 83.));
    assert_eq!(badge.size.height, line);
    assert!((f32::from(line) - 13.328125).abs() <= 0.5, "{line:?}");
}

/// goal.spec.ts "goal state: set, show achievement, persist across
/// reload, and clear" (:28-99).
#[gpui::test]
fn goal_spec_set_achieved_after_a_reload_and_cleared() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    assert!(drawn(o.cx, "goal-banner-empty"));
    // The POST's broadcast (:58-62): the goal, not achieved.
    goal_changed(&chat, false, Value::Null);
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner"));
    assert!(drawn(o.cx, "goal-banner-text"));
    assert!(!drawn(o.cx, "goal-banner-achieved"), "data-achieved=0");
    assert_eq!(
        spec_banner(&goal, o.cx),
        Some(Banner::Goal {
            text: SPEC_GOAL.into(),
            achieved: false,
            limit_reached: false,
            summary: None,
            edit_label: "Edit goal",
        })
    );
    // The achievement broadcast (:64-82).
    goal_changed(&chat, true, json!(SPEC_SUMMARY));
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-achieved"), "data-achieved=1");
    assert!(drawn(o.cx, "goal-banner-summary"));
    assert_eq!(
        spec_banner(&goal, o.cx),
        Some(Banner::Goal {
            text: SPEC_GOAL.into(),
            achieved: true,
            limit_reached: false,
            summary: Some(SPEC_SUMMARY.into()),
            edit_label: "Set a new goal",
        })
    );

    // A reload (:84-94): a fresh state, the subscribe re-emit of the
    // in-memory goal (the achievement was only broadcast).
    let reloaded = self::chat();
    goal_changed(&reloaded, false, Value::Null);
    let mut app2 = self::app();
    let o2 = open(&mut app2, &reloaded, Prefs::new());
    let goal2 = o2.goal.clone();
    assert!(drawn(o2.cx, "goal-banner-text"));
    assert!(!drawn(o2.cx, "goal-banner-achieved"));
    assert_eq!(
        spec_banner(&goal2, o2.cx),
        Some(Banner::Goal {
            text: SPEC_GOAL.into(),
            achieved: false,
            limit_reached: false,
            summary: None,
            edit_label: "Edit goal",
        })
    );
    // Clear (:96-98): the banner goes at once, `{ goal: null }` posted.
    click(o2.cx, "goal-banner-clear");
    assert!(!drawn(o2.cx, "goal-banner"));
    assert_eq!(spec_banner(&goal2, o2.cx), Some(Banner::Empty));
    assert_eq!(posted(&reloaded, "goal"), vec![json!({ "goal": null })]);
}

/// goal.spec.ts "goal input: the header composer sets the goal and starts
/// a turn" (:100-131), typed: Set → the editor, focused → Enter.
#[gpui::test]
fn goal_spec_the_header_editor_sets_the_goal_and_starts_a_turn() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    click(o.cx, "goal-banner-set");
    assert!(drawn(o.cx, "goal-prompt-input"));
    o.cx.simulate_input("Composer goal mj2k4x");
    settle(o.cx);
    assert_eq!(
        goal.read_with(o.cx, |g, cx| g.draft(cx)),
        Some("Composer goal mj2k4x".into())
    );
    o.cx.simulate_keystrokes("enter");
    settle(o.cx);
    assert_eq!(
        chat.held(),
        vec![("setGoal", "Composer goal mj2k4x".to_owned())]
    );
    // The banner replaces the editor with the goal.
    assert!(!drawn(o.cx, "goal-prompt-input"));
    assert!(drawn(o.cx, "goal-banner-text"));
    assert!(matches!(
        spec_banner(&goal, o.cx),
        Some(Banner::Goal { text, achieved: false, .. }) if text == "Composer goal mj2k4x"
    ));
    // Then the goal goes out as a user message, `fromGoal` (the badge's
    // source).
    chat.answer(json!({ "ok": true }));
    settle(o.cx);
    assert_eq!(
        chat.held(),
        vec![("send", "Composer goal mj2k4x".to_owned())]
    );
    assert!(chat.held_opts().is_some_and(|o| o.from_goal));
}

/// `activity-panel-collapse.spec.ts`: the Activity header's collapse button
/// shrinks the rail to a slim stripe (`w-9`, 36 px) that still surfaces busy,
/// attention and unread-notification cues, emits the persisted pref, and
/// expands back on click.
#[gpui::test]
fn activity_panel_collapses_to_slim_stripe_with_cues_and_expands() {
    let mut app = app();
    let chat = chat();
    // Make the session busy with an attention item (pending turn + running bash).
    update(&chat, |s| {
        s.pending = true;
        s.background_bashes.insert(
            "bash-1".into(),
            serde_json::from_value(json!({
                "toolUseId": "bash-1",
                "command": "cargo test",
                "startedAt": T0
            }))
            .unwrap(),
        );
    });
    let o = open(&mut app, &chat, Prefs::new());
    o.rail
        .update(o.cx, |r, cx| r.set_unread_notifications(5, cx));
    settle(o.cx);

    // Expanded by default: collapse button is drawn, stripe is not.
    assert!(drawn(o.cx, "activity-panel-collapse"));
    assert!(!drawn(o.cx, "activity-panel-collapsed"));
    let expanded_w = o.cx.debug_bounds("right-rail").unwrap().size.width;
    assert!(expanded_w >= gpui::px(256.), "{expanded_w:?}");

    // Collapse from the header button.
    click(o.cx, "activity-panel-collapse");
    assert!(drawn(o.cx, "activity-panel-collapsed"));
    assert!(!drawn(o.cx, "activity-panel-collapse"));
    assert!(o.rail.read_with(o.cx, |r, _| r.is_collapsed()));
    let stripe_w =
        o.cx.debug_bounds("activity-panel-collapsed")
            .unwrap()
            .size
            .width;
    assert_eq!(
        stripe_w,
        gpui::px(claudius_panels::rail::COLLAPSED_RAIL_WIDTH)
    );
    assert!(stripe_w < expanded_w / 3.);
    // Busy spinner, attention count and unread notifications cues all show.
    assert!(drawn(o.cx, "activity-panel-collapsed-busy"));
    assert!(drawn(o.cx, "activity-panel-collapsed-attention"));
    assert!(drawn(o.cx, "activity-panel-collapsed-unread"));
    // Persisted pref was emitted.
    assert!(o.events.lock().unwrap().iter().any(|e| matches!(
        e,
        RailEvent::Pref { key, value }
            if key == claudius_panels::rail::ACTIVITY_PANEL_COLLAPSED_KEY && value == "1"
    )));

    // Expand via the top expand button.
    click(o.cx, "activity-panel-expand");
    assert!(!drawn(o.cx, "activity-panel-collapsed"));
    assert!(drawn(o.cx, "activity-panel-collapse"));
    assert!(!o.rail.read_with(o.cx, |r, _| r.is_collapsed()));

    // Collapse again and expand via the full-height stripe body.
    click(o.cx, "activity-panel-collapse");
    assert!(drawn(o.cx, "activity-panel-collapsed"));
    click(o.cx, "activity-panel-stripe");
    assert!(!drawn(o.cx, "activity-panel-collapsed"));
    assert!(drawn(o.cx, "activity-panel-collapse"));
}

// ---- U21p13n: the to-do rows --------------------------------------------------

/// U21p13n: a to-do row's field is the TS's `rounded border-transparent
/// bg-[var(--panel)] px-2 py-1 text-[11px]` box on the page's 1.5 line
/// (AddTodosForm.tsx:107-122, as headless Chromium draws it:
/// `rust/scripts/text-inputs-chromium.test.mjs`): 26.5 px, the text 9 px
/// in on a 16.5 px line (GPUI's 17) 5 px down; not gpui-component's 32 px
/// input.
#[gpui::test]
fn an_add_todo_row_is_the_ts_s_box() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    click(o.cx, "todos-add-button");
    let frame =
        o.cx.debug_bounds("add-todo-input-0")
            .expect("the row's field is drawn");
    let line =
        o.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        })
        .expect("the row holds a text field");
    let at = |v: gpui::Pixels| f32::from(v);
    let (h, x, l, y) = (
        at(frame.size.height),
        at(line.left() - frame.left()),
        at(line.size.height),
        at(line.top() - frame.top()),
    );
    let drawn = format!("{h} px tall, its text {x} px in on a {l} px line {y} px down");
    assert_eq!(h, 26.5, "{drawn}");
    assert!((x - 9.).abs() <= 0.5, "{drawn}");
    assert_eq!(l, 17., "{drawn}");
    // `py-1` under the border, the 17 px line centred on the 16.5.
    assert!((y - 4.75).abs() <= 0.5, "{drawn}");
}

/// CC 2.1.354, `cc-parity-2.1.355` "goal-limit-reached": a goal its own
/// stop condition ended shows the hourglass and "Goal ended — limit
/// reached" in the muted colour, with the summary, not the achievement.
#[gpui::test]
fn a_goal_ended_by_its_limit_is_a_neutral_strip() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    goal_limit_reached(
        &chat,
        json!("Stopped at the 20-turn limit: 11 of 13 checkout specs pass."),
    );
    settle(o.cx);
    assert!(drawn(o.cx, "goal-banner-limit"));
    assert!(drawn(o.cx, "goal-banner-hourglass"));
    assert!(drawn(o.cx, "goal-banner-summary"));
    assert!(!drawn(o.cx, "goal-banner-achieved"), "not celebrated");
    assert_eq!(
        spec_banner(&goal, o.cx),
        Some(Banner::Goal {
            text: SPEC_GOAL.into(),
            achieved: false,
            limit_reached: true,
            summary: Some("Stopped at the 20-turn limit: 11 of 13 checkout specs pass.".into()),
            edit_label: "Set a new goal",
        })
    );
    // The label sits `gap-2` after the goal's text.
    let text = o.cx.debug_bounds("goal-banner-text").unwrap();
    let label = o.cx.debug_bounds("goal-banner-limit").unwrap();
    assert_eq!(label.origin.x, text.origin.x + text.size.width + px(8.));
}

/// The limit-reached caps as Chromium draws them in the goal row's
/// `text-xs` (`rust/scripts/tracking-chromium.test.mjs`, `goalLimit`, the
/// TS's markup): `tracking-wide`, 158.67 px, on the 13.33 px line
/// `text-[10px]` takes from `text-xs`; natively the text's box is rounded
/// up and the line snapped to the device pixel.
#[gpui::test]
fn the_goal_limit_label_is_tracked_wide_on_a_13_px_line() {
    struct GoalHost {
        goal: Entity<GoalBannerView>,
    }
    impl Render for GoalHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .font_family(claudius_gpui_theme::fonts::SANS)
                .child(self.goal.clone())
        }
    }
    let mut app = app();
    let chat = chat();
    let target: Arc<dyn RailTarget> = chat.clone();
    let (_, cx) = app.add_window_view(move |_, cx| GoalHost {
        goal: cx.new(|cx| GoalBannerView::new(target, ThemeName::Dark, None, cx)),
    });
    cx.simulate_resize(size(px(1280.), px(900.)));
    goal_limit_reached(&chat, json!(SPEC_SUMMARY));
    settle(cx);
    let label = cx
        .debug_bounds("goal-banner-limit")
        .expect("the label is drawn");
    let line = cx.update(|window, _| window.pixel_snap(px(10. * 4. / 3.)));
    assert_eq!(label.size.width, px(159.));
    assert_eq!(label.size.height, line);
}

/// `startGoal`'s toasts from the goal editor (CC 2.1.354): a failed
/// `setGoal` says so and still sends (`sendIfGoalFails`, the editor has
/// closed); with no session nothing is asked of the agent.
#[gpui::test]
fn the_goal_editor_reports_a_failed_goal_and_still_starts_claude() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    click(o.cx, "goal-banner-set");
    o.cx.update(|w, cx| goal.update(cx, |g, cx| g.set_draft("Ship", w, cx)));
    goal.update(o.cx, |g, cx| g.submit(cx));
    settle(o.cx);
    assert_eq!(chat.held(), vec![("setGoal", "Ship".to_owned())]);
    chat.answer(json!({ "ok": false, "error": "http 500" }));
    settle(o.cx);
    assert_eq!(
        o.events.lock().unwrap().last(),
        Some(&RailEvent::Toast("Goal failed: http 500".into()))
    );
    assert_eq!(chat.held(), vec![("send", "Ship".to_owned())]);
    assert!(chat.held_opts().is_some_and(|o| o.from_goal));
}

#[gpui::test]
fn a_goal_set_while_the_session_changed_is_not_sent_to_the_new_one() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    let goal = o.goal.clone();
    click(o.cx, "goal-banner-set");
    o.cx.update(|w, cx| goal.update(cx, |g, cx| g.set_draft("Ship", w, cx)));
    goal.update(o.cx, |g, cx| g.submit(cx));
    settle(o.cx);
    update(&chat, |s| s.session_id = Some("s2".into()));
    chat.answer(json!({ "ok": true }));
    settle(o.cx);
    assert!(
        chat.held().is_empty(),
        "send refused: another session is bound"
    );
}

/// GF948: each new time on the card draws the window, so with nothing
/// running it moves once a minute after the first; a turn's moves each
/// second.
#[gpui::test]
fn an_idle_chats_time_moves_once_a_minute() {
    let mut app = app();
    let chat = chat();
    let mut o = open(&mut app, &chat, Prefs::new());
    for _ in 0..60 {
        advance(o.cx, 1000);
    }
    assert_eq!(model(&mut o).card.elapsed, "1m");
    let before = o.notifies.load(Ordering::SeqCst);
    for _ in 0..180 {
        advance(o.cx, 1000);
    }
    assert_eq!(o.notifies.load(Ordering::SeqCst) - before, 3);
    assert_eq!(model(&mut o).card.elapsed, "4m");
    advance(o.cx, 1000);
    update(&chat, |s| s.pending = true);
    settle(o.cx);
    advance(o.cx, 1000);
    assert_eq!(model(&mut o).card.elapsed, "4m 2s");
}

/// GF420: the form is the chat's it was opened in.
#[gpui::test]
fn the_add_form_closes_with_its_chat() {
    let mut app = app();
    let chat = chat();
    update(&chat, |s| s.session_id = Some("s1".into()));
    let o = open(&mut app, &chat, Prefs::new());
    let rail = o.rail.clone();
    click(o.cx, "todos-add-button");
    let fill = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(0, "Ship", w, cx)));
        settle(cx);
    };
    fill(o.cx);
    // No chat for a moment, then the same one.
    update(&chat, |s| s.session_id = None);
    settle(o.cx);
    update(&chat, |s| s.session_id = Some("s1".into()));
    settle(o.cx);
    assert!(drawn(o.cx, "add-todos-form"));
    // Sent before the rail has drawn the other chat.
    update(&chat, |s| s.session_id = Some("s2".into()));
    rail.update(o.cx, |r, cx| r.submit_add(cx));
    settle(o.cx);
    assert!(chat.held().is_empty());
    assert!(!drawn(o.cx, "add-todos-form"));
    click(o.cx, "todos-add-button");
    fill(o.cx);
    click(o.cx, "add-todos-submit");
    assert_eq!(chat.held().len(), 1);
}

/// GF289: the cue scrolls its section into view, also one that was closed or
/// is already open, and has the web's full name.
#[gpui::test]
fn the_running_cue_scrolls_to_the_section() {
    probe::enable();
    for collapsed in ["0", "1"] {
        let mut app = app();
        let chat = chat();
        update(&chat, |s| {
            running_work(s);
            s.tasks.shift_remove("a1");
        });
        let mut prefs = Prefs::new();
        prefs.insert(
            "claudius.activity.running.collapsed".into(),
            collapsed.into(),
        );
        let o = open(&mut app, &chat, prefs);
        o.cx.simulate_resize(size(px(1280.), px(260.)));
        settle(o.cx);
        let at = |cx: &mut VisualTestContext, s: &'static str| cx.debug_bounds(s).unwrap();
        let rail = at(o.cx, "rail-scroll");
        assert!(at(o.cx, "activity-section-running").top() > rail.bottom());
        click(o.cx, "activity-running-cue");
        let section = at(o.cx, "activity-section-running");
        assert!(section.top() >= rail.top(), "{collapsed}: {section:?}");
        assert!(
            section.bottom() <= rail.bottom(),
            "{collapsed}: {section:?}"
        );
        let name = o.cx.update(|window, _| {
            probe::find(window, "activity-running-cue").and_then(|n| n.name().map(str::to_owned))
        });
        assert_eq!(
            name.as_deref(),
            Some("1 background task running \u{2014} show them")
        );
    }
}

/// GF281: what runs turns, in the header, the to-dos, the tools and the
/// stripe; GF282: the rail's small texts have the web's `title`s.
#[gpui::test]
fn the_rail_spins_what_runs_and_explains_its_texts() {
    fn hover(cx: &mut VisualTestContext, selector: &str) {
        let at = cx
            .debug_bounds(leak(selector.to_owned()))
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        cx.simulate_mouse_move(at.center(), None, Modifiers::none());
        settle(cx);
        cx.executor().advance_clock(Duration::from_millis(600));
        settle(cx);
    }
    let mut app = app();
    let chat = chat();
    update(&chat, |s| {
        s.pending = true;
        running_work(s);
        s.tasks.insert(
            "a1".into(),
            task(
                "a1",
                "running",
                json!({ "taskType": "local_agent", "toolUseId": "tu_a1",
                        "outputFile": "/tmp/a1.out" }),
            ),
        );
        s.tool_history = [
            json!({ "toolUseId": "t1", "toolName": "Thinking", "startedAt": T0,
                    "kind": "thinking", "estimatedThinkingTokens": 1000 }),
            json!({ "toolUseId": "t2", "toolName": "Bash", "startedAt": T0, "done": true }),
        ]
        .map(|v| serde_json::from_value(v).unwrap())
        .into();
        let mut l = a_loop("c1", "cron");
        l.noop = Some(true);
        s.scheduled_loops.insert("c1".into(), l);
    });
    todo_write(&chat, three_todos());
    let mut o = open(&mut app, &chat, Prefs::new());
    o.cx.simulate_resize(size(px(1280.), px(2400.)));
    let waiting = format!("{} items needing attention", model(&mut o).header.attention);
    o.rail
        .update(o.cx, |r, cx| r.set_unread_notifications(120, cx));
    settle(o.cx);
    for (selector, spins) in [
        ("activity-spin", true),
        ("rail-todo-spin-t1", true),
        ("rail-todo-spin-t2", false),
        ("rail-tool-spin-t1", true),
        ("rail-tool-spin-t2", false),
    ] {
        assert_eq!(drawn(o.cx, selector), spins, "{selector}");
    }
    for (selector, title) in [
        (
            "loop-noop-c1",
            "The agent reported this tick changed nothing \u{2014} it checked and had nothing to report.",
        ),
        (
            "rail-tool-tokens-t1",
            "Estimated thinking tokens (approximate)",
        ),
        ("rail-task-output-a1", "/tmp/a1.out"),
    ] {
        hover(o.cx, selector);
        assert!(drawn(o.cx, &format!("tooltip: {title}")), "{selector}");
    }
    o.rail.update(o.cx, |r, cx| r.set_collapsed(true, cx));
    settle(o.cx);
    let seen: Vec<bool> = ["", "-busy", "-spin"]
        .map(|s| drawn(o.cx, &format!("activity-panel-collapsed{s}")))
        .into();
    assert_eq!(seen, [true; 3]);
    for (selector, title) in [
        ("activity-panel-collapsed-attention", waiting.as_str()),
        (
            "activity-panel-collapsed-unread",
            "120 unread notifications",
        ),
    ] {
        hover(o.cx, selector);
        assert!(drawn(o.cx, &format!("tooltip: {title}")), "{selector}");
    }
}

/// GF629: a row Enter adds is scrolled into view, as `focus()` does in a
/// browser.
#[gpui::test]
fn a_row_added_by_enter_is_scrolled_into_view() {
    let mut app = app();
    let chat = chat();
    let o = open(&mut app, &chat, Prefs::new());
    click(o.cx, "todos-add-button");
    let top = o.cx.debug_bounds("add-todo-input-0").unwrap().bottom();
    o.cx.simulate_resize(size(px(1280.), top + px(12.)));
    settle(o.cx);
    click(o.cx, "add-todo-input-0");
    let rail = o.rail.clone();
    for i in 1..=4 {
        o.cx.update(|w, cx| rail.update(cx, |r, cx| r.set_add_row(i - 1, "Ship", w, cx)));
        press(o.cx, "enter");
        let sel = leak(format!("add-todo-input-{i}"));
        let row = o.cx.debug_bounds(sel).unwrap_or_else(|| panic!("row {i}"));
        let rail = o.cx.debug_bounds("rail-scroll").unwrap();
        assert!(
            row.top() >= rail.top() && row.bottom() <= rail.bottom(),
            "{i}: {row:?} in {rail:?}"
        );
    }
}

/// A page that hands the rail its unread count as it draws, as the shell
/// does, with the rail cached beside it.
struct Page {
    rail: Entity<RailPanel>,
    unread: usize,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = self.unread;
        self.rail
            .update(cx, |r, cx| r.set_unread_notifications(unread, cx));
        let style = gpui::StyleRefinement::default().w(px(36.)).h_full();
        div()
            .size_full()
            .child(gpui::AnyView::from(self.rail.clone()).cached(style))
    }
}

/// GF657: the collapsed rail's badge follows by the page's own redraws.
#[test]
fn a_count_given_while_drawing_reaches_the_collapsed_rail() {
    let mut app = app();
    let target: Arc<dyn RailTarget> = chat();
    let (page, cx) = app.add_window_view(|_, cx| {
        let rail = cx.new(|cx| RailPanel::new(target, None, ThemeName::Dark, Prefs::new(), cx));
        rail.update(cx, |r, cx| r.set_collapsed(true, cx));
        Page { rail, unread: 0 }
    });
    cx.run_until_parked();
    assert!(drawn(cx, "activity-panel-collapsed"));
    assert!(!drawn(cx, "activity-panel-collapsed-unread"));
    page.update(cx, |p, cx| {
        p.unread = 5;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn(cx, "activity-panel-collapsed-unread"));
    claudius_a11y::redraw::assert_shown(cx, "the badge");
}
