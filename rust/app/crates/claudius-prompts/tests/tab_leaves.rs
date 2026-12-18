//! Tab and Shift-Tab leave every text field in `claudius-prompts` (U22i1b):
//! the plan overlay's editor, the permission card's deny feedback, the
//! AskUserQuestion "Other" box (right pane, inline under a preview, and
//! resurrected modal), and the MCP elicitation card's single-line inputs.
//! Headless under gpui-kit's `Root` (its Tab / Shift-Tab bindings, as the
//! app's windows); macOS (CoreText).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePrompts, PromptTarget};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState, TextareaState};
use serde_json::json;

struct Host {
    prompts: ChatPrompts,
    focus: FocusHandle,
    before: Entity<InputState>,
    after: Entity<InputState>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this: &mut Host, e: &KeyDownEvent, window, cx| {
                    if this.prompts.key_down(e, window, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            .child(div().w(px(200.)).child(Input::new(&self.before)))
            .child(self.prompts.banner.clone())
            .child(div().flex_1())
            .child(self.prompts.inline.clone())
            .child(self.prompts.overlays.clone())
            .child(div().w(px(200.)).child(Input::new(&self.after)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Before,
    Field,
    Field2,
    After,
    Other,
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, fixture: Arc<FixturePrompts>) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let target: Arc<dyn PromptTarget> = fixture;
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Host {
                    prompts: ChatPrompts::new(target, ThemeName::Dark, cx),
                    focus: cx.focus_handle(),
                    before: cx.new(|cx| InputState::new(window, cx)),
                    after: cx.new(|cx| InputState::new(window, cx)),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(800.)));
    let mut ui = Ui { host, cx };
    ui.focus_host();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn focus_host(&mut self) {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            window.activate_window();
            let focus = host.read(cx).focus.clone();
            window.focus(&focus, cx);
        });
        self.settle();
    }

    fn prompts(&mut self) -> ChatPrompts {
        let host = self.host.clone();
        self.cx.read(|cx| host.read(cx).prompts.clone())
    }

    fn at(&mut self, primary: Option<FocusHandle>, secondary: Option<FocusHandle>) -> Stop {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let h = host.read(cx);
            if h.before.read(cx).focus_handle(cx).is_focused(window) {
                Stop::Before
            } else if primary.as_ref().is_some_and(|f| f.is_focused(window)) {
                Stop::Field
            } else if secondary.as_ref().is_some_and(|f| f.is_focused(window)) {
                Stop::Field2
            } else if h.after.read(cx).focus_handle(cx).is_focused(window) {
                Stop::After
            } else {
                Stop::Other
            }
        })
    }

    /// Presses `key` until `want` non-`Other` landmark stops (`Before`,
    /// `Field`, `Field2`, `After`) have been visited, skipping intermediate
    /// focusable controls (`Stop::Other`, e.g. card buttons / selects) up to a
    /// generous step cap so any Tab trap still fails.
    fn walk_landmarks(
        &mut self,
        key: &'static str,
        want: usize,
        primary: Option<FocusHandle>,
        secondary: Option<FocusHandle>,
    ) -> Vec<Stop> {
        let mut landmarks = Vec::with_capacity(want);
        for _ in 0..64 {
            self.cx.simulate_keystrokes(key);
            self.settle();
            let s = self.at(primary.clone(), secondary.clone());
            if s != Stop::Other {
                landmarks.push(s);
                if landmarks.len() == want {
                    break;
                }
            }
        }
        landmarks
    }

    /// Types multi-line indented text into `area`, then asserts that both `tab`
    /// and `shift-tab` lap `[Before, Field, After]` two full laps each without
    /// indenting or outdenting `area`.
    fn assert_textarea_laps_both_ways(&mut self, area: Entity<TextareaState>) {
        let field = self.cx.read(|cx| area.focus_handle(cx));
        self.cx.update(|window, cx| {
            window.activate_window();
            window.focus(&field, cx);
        });
        self.settle();
        self.cx.simulate_input("one");
        self.settle();
        self.cx.simulate_keystrokes("enter");
        self.settle();
        self.cx.simulate_input("    two");
        self.settle();
        let expected = self.cx.read(|cx| area.read(cx).value().to_string());
        assert!(
            expected.contains("one\n    two"),
            "typed text landed in the textarea: {expected:?}"
        );

        self.focus_host();
        let fwd = [Stop::Before, Stop::Field, Stop::After];
        let fwd_twice: Vec<Stop> = fwd.iter().chain(fwd.iter()).copied().collect();
        assert_eq!(
            self.walk_landmarks("tab", fwd_twice.len(), Some(field.clone()), None),
            fwd_twice,
            "Tab laps the whole ring forwards through the textarea"
        );

        self.focus_host();
        let back = [Stop::After, Stop::Field, Stop::Before];
        let back_twice: Vec<Stop> = back.iter().chain(back.iter()).copied().collect();
        assert_eq!(
            self.walk_landmarks("shift-tab", back_twice.len(), Some(field), None),
            back_twice,
            "Shift-Tab laps the whole ring backwards through the textarea"
        );

        let text = self.cx.read(|cx| area.read(cx).value().to_string());
        assert_eq!(
            text, expected,
            "Tab / Shift-Tab neither indented nor outdented the textarea"
        );
    }
}

#[test]
fn plan_overlay_editor_laps_the_ring_both_ways_without_indenting() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    t.event(samples::plan("pl1"));
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let plan = ui
        .cx
        .read(|cx| prompts.overlays.read(cx).plan().cloned())
        .expect("plan overlay is shown");
    ui.cx.update(|window, cx| {
        plan.update(cx, |v, cx| v.edit(window, cx));
    });
    ui.settle();

    let editor = ui
        .cx
        .read(|cx| plan.read(cx).editor())
        .expect("plan editor is created");
    ui.assert_textarea_laps_both_ways(editor);
}

#[test]
fn permission_deny_feedback_laps_the_ring_both_ways_without_indenting() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    t.event(samples::permission_bash("p1"));
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let perm = ui
        .cx
        .read(|cx| prompts.overlays.read(cx).permission().cloned())
        .expect("permission card is shown");
    ui.cx.update(|window, cx| {
        perm.update(cx, |v, cx| v.toggle_deny(window, cx));
    });
    ui.settle();

    let feedback = ui
        .cx
        .read(|cx| perm.read(cx).feedback_input())
        .expect("deny feedback textarea is created");
    ui.assert_textarea_laps_both_ways(feedback);
}

#[test]
fn ask_inline_other_right_pane_laps_the_ring_both_ways_without_indenting() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_two("a1"));
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let ask = ui
        .cx
        .read(|cx| prompts.inline.read(cx).view().cloned())
        .expect("inline ask is shown");
    ui.cx.update(|_, cx| {
        ask.update(cx, |v, cx| v.pick_other(cx));
    });
    ui.settle();

    assert!(
        ui.cx.debug_bounds("ask-other-input").is_some(),
        "right-pane Other box is drawn"
    );
    let other = ui
        .cx
        .read(|cx| ask.read(cx).other_input())
        .expect("Other textarea is created");
    ui.assert_textarea_laps_both_ways(other);
}

#[test]
fn ask_inline_other_with_preview_laps_the_ring_both_ways_without_indenting() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    t.event(samples::ask_preview("a2"));
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let ask = ui
        .cx
        .read(|cx| prompts.inline.read(cx).view().cloned())
        .expect("inline ask with preview is shown");
    ui.cx.update(|_, cx| {
        ask.update(cx, |v, cx| v.pick_other(cx));
    });
    ui.settle();

    assert!(
        ui.cx.debug_bounds("ask-other-input-inline").is_some(),
        "inline Other box under preview is drawn"
    );
    let other = ui
        .cx
        .read(|cx| ask.read(cx).other_input())
        .expect("Other textarea is created");
    ui.assert_textarea_laps_both_ways(other);
}

#[test]
fn ask_resurrected_modal_other_laps_the_ring_both_ways_without_indenting() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let input = json!({
        "questions": [{
            "question": "Which storage should the cache use?",
            "header": "Storage",
            "options": [
                { "label": "SQLite", "description": "One file per project" },
                { "label": "In memory", "description": "Fast, gone on restart" }
            ],
            "multiSelect": false
        }]
    });
    ui.cx.update(|_, cx| {
        assert!(!prompts.reopen_ask("toolu_old", &input, cx));
    });
    ui.settle();

    let ask = ui
        .cx
        .read(|cx| prompts.overlays.read(cx).resurrected().cloned())
        .expect("resurrected ask modal is shown");
    ui.cx.update(|_, cx| {
        ask.update(cx, |v, cx| v.pick_other(cx));
    });
    ui.settle();

    let other = ui
        .cx
        .read(|cx| ask.read(cx).other_input())
        .expect("modal Other textarea is created");
    ui.assert_textarea_laps_both_ways(other);
}

#[test]
fn elicitation_single_line_inputs_lap_the_ring_both_ways() {
    let mut app = app();
    let t = FixturePrompts::new("s1");
    t.event(samples::elicitation_form("e1"));
    let mut ui = open(&mut app, t);

    let prompts = ui.prompts();
    let el = ui
        .cx
        .read(|cx| prompts.overlays.read(cx).elicitation().cloned())
        .expect("elicitation card is shown");
    let (title, estimate) = ui.cx.read(|cx| {
        let v = el.read(cx);
        (
            v.input("title").expect("title input").focus_handle(cx),
            v.input("estimate")
                .expect("estimate input")
                .focus_handle(cx),
        )
    });

    ui.focus_host();
    let fwd = [Stop::Before, Stop::Field, Stop::Field2, Stop::After];
    let fwd_twice: Vec<Stop> = fwd.iter().chain(fwd.iter()).copied().collect();
    assert_eq!(
        ui.walk_landmarks(
            "tab",
            fwd_twice.len(),
            Some(title.clone()),
            Some(estimate.clone())
        ),
        fwd_twice,
        "Tab laps the ring forwards through elicitation's inputs"
    );

    ui.focus_host();
    let back = [Stop::After, Stop::Field2, Stop::Field, Stop::Before];
    let back_twice: Vec<Stop> = back.iter().chain(back.iter()).copied().collect();
    assert_eq!(
        ui.walk_landmarks("shift-tab", back_twice.len(), Some(title), Some(estimate)),
        back_twice,
        "Shift-Tab laps the ring backwards through elicitation's inputs"
    );
}
